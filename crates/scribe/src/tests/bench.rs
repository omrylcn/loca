//! The test bench: scribe in a thread of the test, a stand-in media on the tap socket and a stand-in room-server.
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use protocol::media::tap::{TapFrame, TapPacket, TAP_PROTO};
use protocol::media::CallId;
use protocol::scribe::{
    decode_body, encode_frame, frame_body_len, FromScribe, ToScribe, SCRIBE_PROTO,
};

use crate::{Endpoint, Settings, Sockets};

static NEXT: AtomicU32 = AtomicU32::new(0);

pub(crate) fn dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "loca-scribe-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("test dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
    dir
}

/// Scribe serving in a thread of this test, stopped when dropped.
pub(crate) struct Scribe {
    pub dir: PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    /// Media's side of the tap: scribe connects to it.
    pub tap: UnixListener,
}

impl Scribe {
    pub(crate) fn start(url: &str, key: Option<&str>) -> Scribe {
        let dir = dir();
        let tap = UnixListener::bind(dir.join("tap.sock")).expect("tap socket");
        let sockets = Sockets {
            control: UnixListener::bind(dir.join("ctl.sock")).expect("control socket"),
            status: UnixListener::bind(dir.join("status.sock")).expect("status socket"),
        };
        let settings = Settings {
            endpoint: Endpoint {
                url: url.into(),
                key: key.map(str::to_string),
                model: "balbal".into(),
            },
            lang: "tr".into(),
            tap: dir.join("tap.sock"),
            health_every: Duration::from_millis(100),
        };
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("loca-scribe".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                let until = async {
                    // A dropped sender stops scribe as a sent one does.
                    let _either = stopped.await;
                };
                runtime
                    .block_on(crate::run(settings, sockets, until))
                    .expect("scribe runs");
            })
            .expect("scribe thread");
        Scribe {
            dir,
            stop: Some(stop),
            thread: Some(thread),
            tap,
        }
    }

    pub(crate) fn status(&self) -> crate::Status {
        crate::status::query(&self.dir.join("status.sock")).expect("status")
    }

    /// Takes scribe's connection to the tap and says hello as media does.
    pub(crate) fn media(&self) -> Media {
        let (mut stream, _) = self.tap.accept().expect("scribe connects to the tap");
        let hello = TapFrame::Hello {
            proto: TAP_PROTO,
            media_boot: 77,
        };
        stream
            .write_all(&hello.encode().expect("hello"))
            .expect("write hello");
        Media { stream }
    }

    /// A room-server through its handshake, with scribe's `hello` and first `stt`.
    pub(crate) fn room_server(&self) -> (RoomServer, FromScribe) {
        let mut rs = RoomServer::connect_raw(&self.dir.join("ctl.sock"));
        rs.send(&ToScribe::Hello {
            proto: SCRIBE_PROTO,
            server_boot: 5,
        });
        let hello = rs.next(Duration::from_secs(5)).expect("scribe's hello");
        assert!(
            matches!(
                hello,
                FromScribe::Hello {
                    proto: SCRIBE_PROTO,
                    ..
                }
            ),
            "{hello:?}"
        );
        (rs, hello)
    }

    /// Waits until the status says `done`, failing at `within`.
    pub(crate) fn wait_status(
        &self,
        what: &str,
        within: Duration,
        done: impl Fn(&crate::Status) -> bool,
    ) {
        let by = Instant::now() + within;
        loop {
            let status = self.status();
            if done(&status) {
                return;
            }
            assert!(Instant::now() < by, "not reached: {what}; {status:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Scribe {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _stopped = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let joined = thread.join();
            if !std::thread::panicking() {
                joined.expect("the scribe thread ends cleanly");
            }
        }
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            eprintln!("test dir {} left: {e}", self.dir.display());
        }
    }
}

/// The stand-in media: it writes tap frames.
pub(crate) struct Media {
    stream: UnixStream,
}

impl Media {
    pub(crate) fn send(&mut self, frame: &TapFrame) {
        self.stream
            .write_all(&frame.encode().expect("encode"))
            .expect("write tap frame");
    }

    /// Writes `packets` as they would come, `pace` apart (zero: all at once).
    pub(crate) fn play(&mut self, packets: &[TapPacket], pace: Duration) {
        for p in packets {
            self.send(&TapFrame::Packet(p.clone()));
            if !pace.is_zero() {
                std::thread::sleep(pace);
            }
        }
    }

    pub(crate) fn close(self) {
        // Dropping the stream closes it.
    }
}

/// The stand-in room-server on scribe's control socket.
pub(crate) struct RoomServer {
    stream: UnixStream,
    frames: mpsc::Receiver<Option<FromScribe>>,
    pub seen: Vec<FromScribe>,
    /// The number of the last `listen` sent by [`RoomServer::listen`].
    asks: u64,
}

impl RoomServer {
    pub(crate) fn connect_raw(path: &std::path::Path) -> RoomServer {
        let stream = UnixStream::connect(path).expect("connect control");
        let mut reader = stream.try_clone().expect("reader");
        let (tx, frames) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let mut header = [0u8; 4];
                if reader.read_exact(&mut header).is_err() {
                    break;
                }
                let len = frame_body_len(header).expect("length");
                let mut body = vec![0u8; len];
                if reader.read_exact(&mut body).is_err() {
                    break;
                }
                if tx
                    .send(Some(decode_body(&body).expect("a known message")))
                    .is_err()
                {
                    return;
                }
            }
            let _end = tx.send(None);
        });
        RoomServer {
            stream,
            frames,
            seen: Vec::new(),
            asks: 1_000,
        }
    }

    pub(crate) fn send(&mut self, msg: &ToScribe) {
        self.stream
            .write_all(&encode_frame(msg).expect("encode"))
            .expect("write control");
    }

    /// A `listen`, numbered after the last; its confirmation is read with the rest.
    pub(crate) fn listen(&mut self, call: &CallId, out: &[u8], hotwords: &[&str]) {
        self.asks += 1;
        self.send(&ToScribe::Listen {
            call: call.clone(),
            ask: self.asks,
            out: out.to_vec(),
            hotwords: hotwords.iter().map(|h| h.to_string()).collect(),
            lang: None,
        });
    }

    /// A `listen` numbered `ask`, and scribe's answer to it.
    pub(crate) fn listen_confirmed(&mut self, call: &CallId, ask: u64, out: &[u8]) -> FromScribe {
        self.send(&ToScribe::Listen {
            call: call.clone(),
            ask,
            out: out.to_vec(),
            hotwords: Vec::new(),
            lang: None,
        });
        self.confirmation(ask)
    }

    /// Scribe's answer to the message numbered `ask`, waited for.
    pub(crate) fn confirmation(&mut self, ask: u64) -> FromScribe {
        let answer = |f: &FromScribe| matches!(f, FromScribe::Listening { ask: a, .. } | FromScribe::Stopped { ask: a, .. } if *a == ask);
        self.until("the confirmation", Duration::from_secs(5), |seen| {
            seen.iter().any(answer)
        });
        self.seen.iter().find(|f| answer(f)).cloned().expect("seen")
    }

    pub(crate) fn next(&mut self, within: Duration) -> Option<FromScribe> {
        let frame = self.frames.recv_timeout(within).ok().flatten();
        if let Some(f) = &frame {
            self.seen.push(f.clone());
        }
        frame
    }

    /// Reads frames until `done` holds over all seen, failing at `within`.
    pub(crate) fn until(
        &mut self,
        what: &str,
        within: Duration,
        done: impl Fn(&[FromScribe]) -> bool,
    ) {
        let by = Instant::now() + within;
        while !done(&self.seen) {
            let left = by.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "not reached: {what}; seen {:?}", self.seen);
            self.next(left.min(Duration::from_millis(50)));
        }
    }

    /// Whether scribe closes the connection within `within`, reading what comes meanwhile.
    pub(crate) fn ended_within(&mut self, within: Duration) -> bool {
        let by = Instant::now() + within;
        loop {
            let left = by.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(Some(frame)) => self.seen.push(frame),
                Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => return true,
                Err(mpsc::RecvTimeoutError::Timeout) => return false,
            }
        }
    }

    /// Reads whatever comes for `period`.
    pub(crate) fn soak(&mut self, period: Duration) {
        let by = Instant::now() + period;
        while Instant::now() < by {
            self.next(Duration::from_millis(20));
        }
    }

    pub(crate) fn close(&self) {
        self.stream
            .shutdown(std::net::Shutdown::Both)
            .expect("close control");
    }
}

pub(crate) fn said(seen: &[FromScribe]) -> Vec<(u8, u32, u64, u64, String)> {
    seen.iter()
        .filter_map(|f| match f {
            FromScribe::Said {
                seat,
                n,
                from_ms,
                to_ms,
                text,
                ..
            } => Some((*seat, *n, *from_ms, *to_ms, text.clone())),
            _ => None,
        })
        .collect()
}

pub(crate) fn gaps(seen: &[FromScribe]) -> Vec<(Option<u8>, protocol::scribe::GapWhy)> {
    seen.iter()
        .filter_map(|f| match f {
            FromScribe::Gap { seat, why, .. } => Some((*seat, *why)),
            _ => None,
        })
        .collect()
}
