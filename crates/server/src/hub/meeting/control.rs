//! The control connections room-server keeps to its helper processes (media, scribe): reconnect with back-off, read and write framed JSON.
//!
//! Each helper listens on a Unix socket of its own; room-server connects,
//! says `hello`, and serves the connection until it ends, then connects
//! again after a back-off that resets only after a connection that lived
//! [`STABLE`] (one that says `hello` and drops at once must not reconnect
//! ten times a second; review S7). A frame is a 4-byte big-endian length
//! and one JSON object (`protocol::media`'s framing); a half-read frame is
//! never dropped by a `select!`, because frames are read by a task of their
//! own ([`spawn_reader`]).
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use protocol::media::{decode_body, encode_frame, frame_body_len};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

/// A helper must answer `hello`, and take a message, within this.
pub(super) const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF_MIN: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(2);
/// A connection that lived this long resets the back-off.
const STABLE: Duration = Duration::from_secs(10);

/// Connect to `path`, serve each connection with `serve` (it returns why the
/// connection ended), and connect again, for as long as the server runs.
/// `peer` names the helper in the log; `absent` says what is unavailable
/// while no process listens there.
pub(super) async fn keep_connected<F, Fut>(
    path: PathBuf,
    peer: &'static str,
    absent: &'static str,
    mut serve: F,
) where
    F: FnMut(UnixStream) -> Fut,
    Fut: Future<Output = String>,
{
    let mut backoff = BACKOFF_MIN;
    let mut failing = false;
    loop {
        match UnixStream::connect(&path).await {
            Ok(stream) => {
                failing = false;
                let began = std::time::Instant::now();
                let ended = serve(stream).await;
                tracing::warn!(why = %ended, "the {peer} control connection ended; reconnecting");
                backoff = next_backoff(backoff, Some(began.elapsed()));
            }
            Err(error) => {
                // No socket file in a folder that exists: the helper is not
                // running (docker-compose.yml names the socket whether or not
                // its profile is on). A missing folder is a mistyped path,
                // and warns.
                let off = error.kind() == std::io::ErrorKind::NotFound
                    && path.parent().is_some_and(|dir| dir.is_dir());
                if !failing && off {
                    tracing::info!(path = %path.display(), "no {peer} process at the control socket: {absent} until one starts");
                } else if !failing {
                    tracing::warn!(%error, path = %path.display(), "cannot reach the {peer} control socket; retrying");
                }
                failing = true;
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = next_backoff(backoff, None);
    }
}

/// The wait before the next connection: doubled up to [`BACKOFF_MAX`],
/// and back to [`BACKOFF_MIN`] only after a connection that lived [`STABLE`].
pub(super) fn next_backoff(current: Duration, lived: Option<Duration>) -> Duration {
    match lived {
        Some(lived) if lived >= STABLE => BACKOFF_MIN,
        _ => (current * 2).min(BACKOFF_MAX),
    }
}

/// Write one frame, within [`CONTROL_TIMEOUT`].
pub(super) async fn write_frame<T: Serialize>(
    write: &mut OwnedWriteHalf,
    message: &T,
    peer: &str,
) -> Result<(), String> {
    let frame = encode_frame(message).map_err(|error| error.to_string())?;
    match tokio::time::timeout(CONTROL_TIMEOUT, write.write_all(&frame)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(format!("writing to {peer} failed: {error}")),
        Err(_) => Err(format!("{peer} did not take a message in time")),
    }
}

/// Read one frame.
pub(super) async fn read_frame<T: DeserializeOwned>(
    read: &mut OwnedReadHalf,
    peer: &str,
) -> Result<T, String> {
    let mut header = [0u8; 4];
    read.read_exact(&mut header)
        .await
        .map_err(|error| format!("reading from {peer} failed: {error}"))?;
    let len = frame_body_len(header).map_err(|error| error.to_string())?;
    let mut body = vec![0u8; len];
    read.read_exact(&mut body)
        .await
        .map_err(|error| format!("reading from {peer} failed: {error}"))?;
    decode_body(&body).map_err(|error| error.to_string())
}

/// Read the connection's frames on a task of their own, in order, until
/// one fails (the failure is the last item).
pub(super) fn spawn_reader<T: DeserializeOwned + Send + 'static>(
    mut read: OwnedReadHalf,
    peer: &'static str,
) -> (
    tokio::task::JoinHandle<()>,
    mpsc::Receiver<Result<T, String>>,
) {
    let (tx, frames) = mpsc::channel::<Result<T, String>>(64);
    let reader = tokio::spawn(async move {
        loop {
            let frame = read_frame(&mut read, peer).await;
            let failed = frame.is_err();
            if tx.send(frame).await.is_err() || failed {
                return;
            }
        }
    });
    (reader, frames)
}

/// Carry a connection after its `hello`: each frame read goes to `take`
/// (an `Err` ends the connection), each message queued goes out, until
/// either side ends. Returns why it ended; the reader is stopped.
pub(super) async fn carry<In, Out: Serialize>(
    reader: tokio::task::JoinHandle<()>,
    mut frames: mpsc::Receiver<Result<In, String>>,
    mut outgoing: mpsc::Receiver<Out>,
    mut write: OwnedWriteHalf,
    peer: &'static str,
    mut take: impl FnMut(In) -> Result<(), String>,
) -> String {
    let why = loop {
        tokio::select! {
            frame = frames.recv() => match frame {
                Some(Ok(message)) => {
                    if let Err(why) = take(message) {
                        break why;
                    }
                }
                Some(Err(why)) => break why,
                None => break "the reader stopped".into(),
            },
            message = outgoing.recv() => match message {
                Some(message) => {
                    if let Err(why) = write_frame(&mut write, &message, peer).await {
                        break why;
                    }
                }
                None => break "the server let the connection go".into(),
            },
        }
    };
    reader.abort();
    why
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_back_off_resets_only_after_a_connection_that_lived() {
        let after =
            |lived: u64| next_backoff(Duration::from_millis(800), Some(Duration::from_secs(lived)));
        assert_eq!(
            after(0),
            Duration::from_millis(1_600),
            "one that dropped at once doubles"
        );
        assert_eq!(after(9), Duration::from_millis(1_600));
        assert_eq!(after(10), BACKOFF_MIN);
        assert_eq!(next_backoff(BACKOFF_MAX, None), BACKOFF_MAX);
    }
}
