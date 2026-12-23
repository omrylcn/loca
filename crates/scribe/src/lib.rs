//! loca-scribe: turns a tapped meeting's speech into text, seat by seat, for room-server; it keeps no sound.
//!
//! Media copies the packets of a call room-server tapped to `tap.sock`; scribe decodes each seat, finds
//! where each person starts and stops speaking, and sends each utterance, as an in-memory WAV, to the
//! operator's speech-to-text endpoint. Room-server hears `said {call, seat, n, from_ms, to_ms, text}` and
//! maps it to a person: scribe knows call ids and seat numbers, never a loca or a person. A seat
//! room-server left out is decoded only to judge echo and never reaches the endpoint. Nothing is written
//! to disk. One task on one thread owns every call (see `engine`); two threads talk to the endpoint.
mod call;
mod control;
mod cut;
mod engine;
mod gate;
pub mod status;
mod stream;
mod stt;
mod tapin;
#[cfg(test)]
mod tests;
mod vad;
mod workers;

use std::future::Future;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;

pub use status::Status;
pub use stt::Endpoint;

/// How often the endpoint's health is asked by default.
pub const HEALTH_EVERY: Duration = Duration::from_secs(10);

pub struct Settings {
    pub endpoint: Endpoint,
    /// The language sent with each utterance when room-server names none.
    pub lang: String,
    /// Media's tap socket.
    pub tap: PathBuf,
    pub health_every: Duration,
}

/// The sockets scribe serves, bound by the caller: room-server's control socket and the status socket.
pub struct Sockets {
    pub control: UnixListener,
    pub status: UnixListener,
}

/// Serves until `shutdown` resolves. Must run inside a tokio runtime; the engine is one task.
pub async fn run(
    settings: Settings,
    sockets: Sockets,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    sockets.control.set_nonblocking(true)?;
    sockets.status.set_nonblocking(true)?;
    let control = tokio::net::UnixListener::from_std(sockets.control)?;
    let status = tokio::net::UnixListener::from_std(sockets.status)?;
    let (events, queue) = tokio::sync::mpsc::channel(engine::EVENT_QUEUE);
    let jobs = workers::start(&settings, events.clone());
    let tasks = [
        tokio::spawn(control::accept(control, events.clone())),
        tokio::spawn(tapin::connect(settings.tap.clone(), events.clone())),
        tokio::spawn(status::serve(status, events)),
    ];
    engine::Engine::new(&settings, jobs)
        .run(queue, shutdown)
        .await;
    for task in tasks {
        task.abort();
    }
    Ok(())
}
