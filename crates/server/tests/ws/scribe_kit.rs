//! A fake transcriber for the socket tests: speaks scribe's control protocol over a Unix socket, records what room-server asks, and says lines on demand.
//!
//! It answers `hello` with no calls (as a scribe that just started) and an
//! engine that is up, keeps the newest `listen` of each call until a
//! `stop`, confirms each numbered `listen` and `stop` as scribe does
//! (`listening`, `stopped`) unless a test holds the confirmations back
//! ([`FakeScribe::hold`]), and sends whatever a test hands to
//! [`FakeScribe::say`] on the live connection.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use protocol::media::CallId;
use protocol::scribe::{
    decode_body, encode_frame, frame_body_len, FromScribe, SttState, ToScribe, SCRIBE_PROTO,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::meeting_kit::DEADLINE;

#[derive(Default)]
pub(super) struct Heard {
    /// Every message room-server sent, in order, across connections.
    pub(super) received: Vec<ToScribe>,
    /// The calls listened to now: their `out` seats and hotwords.
    pub(super) listening: BTreeMap<CallId, (Vec<u8>, Vec<String>)>,
    pub(super) hellos: usize,
    /// Confirmations held back while [`FakeScribe::hold`] is on.
    pub(super) held: Vec<FromScribe>,
    holding: bool,
    out: Option<mpsc::UnboundedSender<FromScribe>>,
}

pub(super) struct FakeScribe {
    pub(super) path: PathBuf,
    pub(super) heard: Arc<Mutex<Heard>>,
    listener: JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl FakeScribe {
    pub(super) async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ctl.sock");
        let heard = Arc::new(Mutex::new(Heard::default()));
        let listener = UnixListener::bind(&path).unwrap();
        let shared = heard.clone();
        let listener = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, shared.clone()));
            }
        });
        Self {
            path,
            heard,
            listener,
            _dir: dir,
        }
    }

    pub(super) fn env(&self) -> (&'static str, String) {
        (
            "LOCA_SCRIBE_SOCKET",
            self.path.to_string_lossy().into_owned(),
        )
    }

    /// Send one message to room-server on the live connection.
    pub(super) fn say(&self, message: FromScribe) {
        let heard = self.heard.lock().unwrap();
        heard
            .out
            .as_ref()
            .expect("a live connection")
            .send(message)
            .unwrap();
    }

    /// Hold confirmations back (`true`), or send the held ones and confirm
    /// at once again (`false`).
    pub(super) fn hold(&self, on: bool) {
        let mut heard = self.heard.lock().unwrap();
        heard.holding = on;
        if !on {
            for confirmation in std::mem::take(&mut heard.held) {
                if let Some(out) = &heard.out {
                    let _gone = out.send(confirmation);
                }
            }
        }
    }

    /// Wait until `pred` holds of what scribe heard.
    pub(super) async fn until(&self, what: &str, pred: impl Fn(&Heard) -> bool) {
        let ok = tokio::time::timeout(DEADLINE, async {
            loop {
                if pred(&self.heard.lock().unwrap()) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        if ok.is_err() {
            let heard = self.heard.lock().unwrap();
            panic!("scribe never heard {what}: received {:?}", heard.received);
        }
    }
}

impl Drop for FakeScribe {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

async fn serve(stream: UnixStream, heard: Arc<Mutex<Heard>>) {
    let (mut read, mut write) = stream.into_split();
    let Ok(ToScribe::Hello { proto, .. }) = read_frame(&mut read).await else {
        return;
    };
    assert_eq!(proto, SCRIBE_PROTO);
    let (tx, mut rx) = mpsc::unbounded_channel();
    {
        let mut heard = heard.lock().unwrap();
        heard.hellos += 1;
        heard.listening.clear();
        heard.out = Some(tx.clone());
    }
    for first in [
        FromScribe::Hello {
            proto: SCRIBE_PROTO,
            scribe_boot: 1,
            calls: Vec::new(),
            engine: "balbal".into(),
        },
        FromScribe::Stt {
            state: SttState::Up,
        },
    ] {
        if write
            .write_all(&encode_frame(&first).unwrap())
            .await
            .is_err()
        {
            return;
        }
    }
    let writer = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            if write
                .write_all(&encode_frame(&message).unwrap())
                .await
                .is_err()
            {
                return;
            }
        }
    });
    while let Ok(message) = read_frame(&mut read).await {
        let mut heard = heard.lock().unwrap();
        heard.received.push(message.clone());
        let asked = message.asked().map(|(call, ask)| (call.clone(), ask));
        match message {
            ToScribe::Listen {
                call,
                out,
                hotwords,
                ..
            } => {
                heard.listening.insert(call, (out, hotwords));
            }
            ToScribe::Stop { call, .. } => {
                heard.listening.remove(&call);
            }
            ToScribe::Hello { .. } => {}
        }
        if let Some((call, ask)) = asked {
            let confirmation = match heard.listening.get(&call) {
                Some((out, _)) => FromScribe::Listening {
                    call,
                    ask,
                    out: out.clone(),
                },
                None => FromScribe::Stopped { call, ask },
            };
            if heard.holding {
                heard.held.push(confirmation);
            } else {
                let _gone = tx.send(confirmation);
            }
        }
    }
    writer.abort();
}

async fn read_frame(read: &mut tokio::net::unix::OwnedReadHalf) -> Result<ToScribe, ()> {
    let mut header = [0u8; 4];
    read.read_exact(&mut header).await.map_err(|_| ())?;
    let len = frame_body_len(header).map_err(|_| ())?;
    let mut body = vec![0u8; len];
    read.read_exact(&mut body).await.map_err(|_| ())?;
    Ok(decode_body(&body).expect("room-server sends known messages"))
}
