//! The control socket: room-server's one connection, its versioned handshake, the frames both ways, and
//! the orphan rule.
//!
//! The orphan rule closes every call once room-server has been gone too long.
//!
//! A connection must open with `hello` within [`loca_sidecar::HELLO_WITHIN`]. A second room-server is refused while one
//! is connected; a frame that is not a known message ends the connection, as does a room-server that stops
//! reading its frames.
use std::time::{Duration, Instant};

use loca_sidecar::{ControlEvent, ControlSpec, Opening};
use protocol::media::{negotiate, speaks_screen, FromMedia, ToMedia, MEDIA_PROTO};
use tokio::net::UnixListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::engine::Event;

/// Frames queued for room-server; a room-server this far behind is disconnected.
const QUEUE: usize = 4096;

/// A connection that sent its `hello`. Its writer task and its reader's cut go with the link: dropping
/// the link ends both, so a room-server that is cut off is closed both ways at once.
pub(crate) type Hello = Opening<FromMedia>;

struct Link {
    id: u64,
    /// Its version knows of a shared screen.
    screens: bool,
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

    /// Whether room-server's version knows of a shared screen; an older one takes no word of it.
    pub(crate) fn speaks_screen(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.screens)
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
            boot: server_boot,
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
            screens: speaks_screen(proto),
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

/// What media's control socket speaks.
const SPEC: ControlSpec<ToMedia, FromMedia, Event> = ControlSpec {
    who: "loca-media",
    queue: QUEUE,
    hello: |msg| match msg {
        ToMedia::Hello { proto, server_boot } => Some((*proto, *server_boot)),
        _ => None,
    },
    event: |event| match event {
        ControlEvent::Opening(hello) => Event::Hello(hello),
        ControlEvent::Frame { link, msg } => Event::Control { link, msg },
        ControlEvent::Gone { link, why } => Event::ControlGone { link, why },
    },
};

/// Accepts control connections for as long as the media loop runs.
pub(crate) async fn accept(listener: UnixListener, events: mpsc::Sender<Event>) {
    loca_sidecar::serve_control(SPEC, listener, events).await
}
