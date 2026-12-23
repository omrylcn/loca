//! Scribe's control socket: room-server's one connection, its versioned handshake and the frames both ways.
//!
//! A connection must open with `hello` within [`loca_sidecar::HELLO_WITHIN`]. A second room-server is
//! refused while one is connected; a frame that is not a known message ends the connection, as does a
//! room-server that stops reading. When room-server's connection ends, the engine drops every call:
//! nobody would hear it.
use loca_sidecar::{ControlEvent, ControlSpec, Opening};
use protocol::scribe::{FromScribe, ToScribe};
use tokio::net::UnixListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::engine::Event;

/// Frames queued for room-server; a room-server this far behind is disconnected.
const QUEUE: usize = 4096;

/// A connection that sent its `hello`.
pub(crate) type Hello = Opening<FromScribe>;

/// Room-server's live connection; dropping it closes the connection both ways.
pub(crate) struct Link {
    pub id: u64,
    pub writer: mpsc::Sender<FromScribe>,
    writer_task: AbortHandle,
    _cut: oneshot::Sender<()>,
}

impl Link {
    /// Keeps `hello`'s connection, telling its task so.
    pub(crate) fn keep(hello: Hello) -> Option<Link> {
        let Opening {
            link,
            writer,
            accepted,
            writer_task,
            cut,
            ..
        } = hello;
        accepted.send(true).ok()?;
        Some(Link {
            id: link,
            writer,
            writer_task,
            _cut: cut,
        })
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.writer_task.abort();
    }
}

/// What scribe's control socket speaks.
const SPEC: ControlSpec<ToScribe, FromScribe, Event> = ControlSpec {
    who: "loca-scribe",
    queue: QUEUE,
    hello: |msg| match msg {
        ToScribe::Hello { proto, server_boot } => Some((*proto, *server_boot)),
        _ => None,
    },
    event: |event| match event {
        ControlEvent::Opening(hello) => Event::Hello(hello),
        ControlEvent::Frame { link, msg } => Event::Control { link, msg },
        ControlEvent::Gone { link, why } => Event::ControlGone { link, why },
    },
};

/// Accepts control connections for as long as the engine runs.
pub(crate) async fn accept(listener: UnixListener, events: mpsc::Sender<Event>) {
    loca_sidecar::serve_control(SPEC, listener, events).await
}
