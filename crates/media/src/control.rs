//! The control socket: room-server's one connection, its versioned handshake, the frames both ways, and
//! the orphan rule.
//!
//! The orphan rule closes every call once room-server has been gone too long.
//!
//! A connection must open with `hello` within [`HELLO_WITHIN`]. A second room-server is refused while one
//! is connected; a frame that is not a known message ends the connection, as does a room-server that stops
//! reading its frames.
use std::time::{Duration, Instant};

use protocol::media::{
    decode_body, encode_frame, frame_body_len, negotiate, FromMedia, ToMedia, MEDIA_PROTO,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::engine::Event;

/// How long a new connection has to send its `hello`.
pub(crate) const HELLO_WITHIN: Duration = Duration::from_secs(5);
/// Frames queued for room-server; a room-server this far behind is disconnected.
const QUEUE: usize = 4096;

pub(crate) struct Hello {
    pub link: u64,
    pub proto: u32,
    pub server_boot: u64,
    pub writer: mpsc::Sender<FromMedia>,
    pub accepted: oneshot::Sender<bool>,
    /// The connection's writer task and its reader's cut: dropping the link ends both, so a room-server
    /// that is cut off is closed both ways at once.
    pub writer_task: AbortHandle,
    pub cut: oneshot::Sender<()>,
}

struct Link {
    id: u64,
    writer: mpsc::Sender<FromMedia>,
    writer_task: AbortHandle,
    _cut: oneshot::Sender<()>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.writer_task.abort();
    }
}

/// Who controls media now, and since when nobody has.
pub(crate) struct Controller {
    link: Option<Link>,
    orphan_at: Option<Instant>,
    orphan_after: Duration,
}

impl Controller {
    pub(crate) fn new(orphan_after: Duration) -> Self {
        Controller {
            link: None,
            orphan_at: None,
            orphan_after,
        }
    }

    pub(crate) fn connected(&self) -> bool {
        self.link.is_some()
    }

    /// Whether `link` is room-server's live connection; frames from any other are stale.
    pub(crate) fn is_link(&self, link: u64) -> bool {
        self.link.as_ref().is_some_and(|l| l.id == link)
    }

    /// Answers a connection's `hello` with `reply` and keeps it when its version is spoken and no other
    /// room-server is connected. A version not spoken still gets `reply`, so room-server can log both
    /// versions, and is then closed; a second room-server is closed without one.
    pub(crate) fn hello(&mut self, hello: Hello, reply: FromMedia) {
        let Hello {
            link,
            proto,
            server_boot,
            writer,
            accepted,
            writer_task,
            cut,
        } = hello;
        if self.link.is_some() {
            return refuse(accepted, "another room-server is connected".into());
        }
        let told = writer.try_send(reply).is_ok();
        if negotiate(proto).is_none() {
            return refuse(
                accepted,
                format!(
                    "control version {proto} is not spoken here (we speak up to {MEDIA_PROTO})"
                ),
            );
        }
        if !told || accepted.send(true).is_err() {
            eprintln!("loca-media: control: room-server left during the handshake");
            return;
        }
        eprintln!(
            "loca-media: control: room-server connected (boot {server_boot}, version {proto})"
        );
        self.link = Some(Link {
            id: link,
            writer,
            writer_task,
            _cut: cut,
        });
        self.orphan_at = None;
    }

    pub(crate) fn send(&mut self, msg: FromMedia, now: Instant) {
        let Some(link) = &self.link else { return };
        if let Err(e) = link.writer.try_send(msg) {
            eprintln!("loca-media: control: room-server is not reading ({e}); disconnecting it");
            self.lose(now);
        }
    }

    /// The connection `link` ended; the orphan clock starts if it was room-server's.
    pub(crate) fn gone(&mut self, link: u64, why: &str, now: Instant) {
        if self.is_link(link) {
            eprintln!("loca-media: control: room-server disconnected: {why}");
            self.lose(now);
        }
    }

    fn lose(&mut self, now: Instant) {
        self.link = None;
        self.orphan_at = Some(now + self.orphan_after);
    }

    pub(crate) fn orphan_at(&self) -> Option<Instant> {
        self.orphan_at
    }

    /// True once, when room-server has been gone for the whole orphan time.
    pub(crate) fn orphaned(&mut self, now: Instant) -> bool {
        if self.orphan_at.is_some_and(|at| at <= now) {
            self.orphan_at = None;
            return true;
        }
        false
    }
}

fn refuse(accepted: oneshot::Sender<bool>, why: String) {
    eprintln!("loca-media: control: connection refused: {why}");
    // The connection's task may have ended already; it is closed either way.
    let _closed = accepted.send(false);
}

/// Accepts control connections for as long as the media loop runs.
pub(crate) async fn accept(listener: UnixListener, events: mpsc::Sender<Event>) {
    let mut next = 0u64;
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                next += 1;
                let (read, write) = stream.into_split();
                tokio::spawn(connection(next, read, write, events.clone()));
            }
            Err(e) => {
                eprintln!("loca-media: control accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

async fn connection(
    link: u64,
    mut read: OwnedReadHalf,
    write: OwnedWriteHalf,
    events: mpsc::Sender<Event>,
) {
    let (proto, server_boot) = match tokio::time::timeout(HELLO_WITHIN, read_frame(&mut read)).await
    {
        Ok(Ok(ToMedia::Hello { proto, server_boot })) => (proto, server_boot),
        Ok(Ok(_)) => {
            return eprintln!("loca-media: control: the first frame was not hello; closed")
        }
        Ok(Err(why)) => return eprintln!("loca-media: control: closed before hello: {why}"),
        Err(_) => {
            return eprintln!("loca-media: control: no hello within {HELLO_WITHIN:?}; closed")
        }
    };
    let (writer, queue) = mpsc::channel(QUEUE);
    let writer_task = tokio::spawn(write_frames(write, queue)).abort_handle();
    let (accepted, verdict) = oneshot::channel();
    let (cut, mut cut_off) = oneshot::channel();
    let hello = Hello {
        link,
        proto,
        server_boot,
        writer,
        accepted,
        writer_task,
        cut,
    };
    if events.send(Event::Hello(hello)).await.is_err() || verdict.await != Ok(true) {
        return;
    }
    loop {
        let event = tokio::select! {
            frame = read_frame(&mut read) => match frame {
                Ok(msg) => Event::Control { link, msg },
                Err(why) => Event::ControlGone { link, why },
            },
            _ = &mut cut_off => return,
        };
        let last = matches!(event, Event::ControlGone { .. });
        if events.send(event).await.is_err() || last {
            return;
        }
    }
}

async fn read_frame(read: &mut OwnedReadHalf) -> Result<ToMedia, String> {
    let mut header = [0u8; 4];
    read.read_exact(&mut header)
        .await
        .map_err(|e| format!("read: {e}"))?;
    let len = frame_body_len(header).map_err(|e| e.to_string())?;
    let mut body = vec![0u8; len];
    read.read_exact(&mut body)
        .await
        .map_err(|e| format!("read: {e}"))?;
    // serde's message can quote a value from the frame (an SDP, say): the log gets only the kind.
    decode_body::<ToMedia>(&body)
        .map_err(|_| "a frame that is not a known control message".to_string())
}

async fn write_frames(mut write: OwnedWriteHalf, mut queue: mpsc::Receiver<FromMedia>) {
    while let Some(msg) = queue.recv().await {
        let frame = match encode_frame(&msg) {
            Ok(frame) => frame,
            Err(e) => {
                eprintln!("loca-media: control: a frame could not be written: {e}");
                continue;
            }
        };
        if let Err(e) = write.write_all(&frame).await {
            return eprintln!("loca-media: control: write failed: {e}");
        }
    }
}
