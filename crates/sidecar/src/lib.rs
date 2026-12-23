//! The process plumbing loca-media and loca-scribe share: private Unix sockets, signals, the status socket, JSON frames.
//!
//! Both are helpers of room-server's, run from the same image: each binds Unix sockets only its own
//! user may use, answers `--status` and `--health` from a status socket of counts, stops cleanly on
//! SIGTERM, and talks to room-server in length-prefixed JSON frames (`protocol::media`'s framing).
use std::io::Read;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use protocol::media::{decode_body, encode_frame, frame_body_len};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

/// Binds a Unix socket only the process's own user may use. A socket file left by an earlier run is
/// replaced; any other file at that path is an error.
pub fn bind_private(path: &Path) -> Result<std::os::unix::net::UnixListener, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        Ok(_) => return Err(format!("{} exists and is not a socket", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    let listener = std::os::unix::net::UnixListener::bind(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(listener)
}

/// Resolves on SIGTERM or SIGINT; never, if neither can be watched (then only SIGKILL stops it).
pub async fn terminated(who: &str) {
    use tokio::signal::unix::{signal, SignalKind};
    match (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) {
        (Ok(mut term), Ok(mut int)) => {
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
        }
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{who}: signals cannot be watched ({e}); stop it with SIGKILL");
            std::future::pending::<()>().await
        }
    }
}

/// A helper binary's `main`: no argument serves; `--status` prints the counts of the running process
/// as JSON, `--health` exits 0 when it answers. The counts are read from the status socket.
pub fn main<T: Serialize + DeserializeOwned>(
    who: &str,
    serve: impl FnOnce() -> Result<(), String>,
    status_socket: impl FnOnce() -> Result<PathBuf, String>,
) -> ExitCode {
    let arg = std::env::args().nth(1);
    let result = match arg.as_deref() {
        None => serve(),
        Some(check @ ("--status" | "--health")) => status_socket().and_then(|path| {
            let status: T = query_status(&path)?;
            if check == "--status" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&status).map_err(|e| e.to_string())?
                );
            }
            Ok(())
        }),
        Some(other) => Err(format!(
            "unknown argument {other:?}; use --status, --health or none"
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{who}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Answers every connection to the status socket with one JSON line of counts, asked of the loop by
/// sending it `ask(reply)`.
pub async fn serve_status<T: Serialize, E>(
    who: &str,
    listener: UnixListener,
    events: mpsc::Sender<E>,
    ask: fn(oneshot::Sender<T>) -> E,
) {
    loop {
        let mut stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                eprintln!("{who}: status accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let (reply, counts) = oneshot::channel();
        if events.send(ask(reply)).await.is_err() {
            return;
        }
        let Ok(status) = counts.await else { return };
        let mut line = match serde_json::to_vec(&status) {
            Ok(line) => line,
            Err(e) => {
                eprintln!("{who}: status could not be written: {e}");
                continue;
            }
        };
        line.push(b'\n');
        if let Err(e) = stream.write_all(&line).await {
            eprintln!("{who}: status reader left: {e}");
        }
    }
}

/// Reads the counts of the process whose status socket is `path`.
pub fn query_status<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let mut stream =
        StdUnixStream::connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    stream
        .read_to_string(&mut line)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(line.trim()).map_err(|e| format!("{}: not a status: {e}", path.display()))
}

/// Accepts connections for as long as the caller runs, handing each to `take`; a failed accept is
/// logged and tried again shortly.
pub async fn accept_each(who: &str, listener: UnixListener, mut take: impl FnMut(UnixStream)) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => take(stream),
            Err(e) => {
                eprintln!("{who}: accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

/// Reads one control frame. serde's message can quote a value from the frame (an SDP, a name): the
/// error names only the kind.
pub async fn read_frame<T: DeserializeOwned>(read: &mut OwnedReadHalf) -> Result<T, String> {
    let mut header = [0u8; 4];
    read.read_exact(&mut header)
        .await
        .map_err(|e| format!("read: {e}"))?;
    let len = frame_body_len(header).map_err(|e| e.to_string())?;
    let mut body = vec![0u8; len];
    read.read_exact(&mut body)
        .await
        .map_err(|e| format!("read: {e}"))?;
    decode_body::<T>(&body).map_err(|_| "a frame that is not a known control message".to_string())
}

/// Writes every queued message as a frame until the queue ends or a write fails.
pub async fn write_frames<T: Serialize>(
    who: &str,
    mut write: OwnedWriteHalf,
    mut queue: mpsc::Receiver<T>,
) {
    while let Some(msg) = queue.recv().await {
        let frame = match encode_frame(&msg) {
            Ok(frame) => frame,
            Err(e) => {
                eprintln!("{who}: control: a frame could not be written: {e}");
                continue;
            }
        };
        if let Err(e) = write.write_all(&frame).await {
            return eprintln!("{who}: control: write failed: {e}");
        }
    }
}

/// How long a new control connection has to send its `hello`.
pub const HELLO_WITHIN: Duration = Duration::from_secs(5);

/// A control connection that sent its `hello`: the loop keeps it (`accepted` true) or refuses it.
/// Dropping `writer_task` (aborting it) and `cut` ends the connection both ways at once.
pub struct Opening<Out> {
    pub link: u64,
    pub proto: u32,
    /// The `boot` room-server named in its `hello`: it changes on every room-server start.
    pub boot: u64,
    pub writer: mpsc::Sender<Out>,
    pub accepted: oneshot::Sender<bool>,
    pub writer_task: tokio::task::AbortHandle,
    pub cut: oneshot::Sender<()>,
}

/// What a control connection brings the loop.
pub enum ControlEvent<In, Out> {
    Opening(Opening<Out>),
    Frame { link: u64, msg: In },
    Gone { link: u64, why: String },
}

/// What a control socket speaks: the frame types, how a `hello` reads, and how events reach the loop.
pub struct ControlSpec<In, Out, E> {
    pub who: &'static str,
    /// Frames queued for room-server; a room-server this far behind is disconnected by the loop.
    pub queue: usize,
    /// The version and boot a `hello` names; `None` for any other first frame.
    pub hello: fn(&In) -> Option<(u32, u64)>,
    pub event: fn(ControlEvent<In, Out>) -> E,
}

impl<In, Out, E> Clone for ControlSpec<In, Out, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<In, Out, E> Copy for ControlSpec<In, Out, E> {}

/// Accepts control connections for as long as the loop runs: each must open with `hello` within
/// [`HELLO_WITHIN`], is offered to the loop, and once kept hands it every frame until it ends.
pub async fn serve_control<In, Out, E>(
    spec: ControlSpec<In, Out, E>,
    listener: UnixListener,
    events: mpsc::Sender<E>,
) where
    In: DeserializeOwned + Send + 'static,
    Out: Serialize + Send + 'static,
    E: Send + 'static,
{
    let mut next = 0u64;
    accept_each(spec.who, listener, |stream| {
        next += 1;
        tokio::spawn(control_connection(spec, next, stream, events.clone()));
    })
    .await
}

async fn control_connection<In, Out, E>(
    spec: ControlSpec<In, Out, E>,
    link: u64,
    stream: UnixStream,
    events: mpsc::Sender<E>,
) where
    In: DeserializeOwned + Send + 'static,
    Out: Serialize + Send + 'static,
    E: Send + 'static,
{
    let who = spec.who;
    let (mut read, write) = stream.into_split();
    let first = tokio::time::timeout(HELLO_WITHIN, read_frame::<In>(&mut read)).await;
    let (proto, boot) = match first {
        Ok(Ok(msg)) => match (spec.hello)(&msg) {
            Some(hello) => hello,
            None => return eprintln!("{who}: control: the first frame was not hello; closed"),
        },
        Ok(Err(why)) => return eprintln!("{who}: control: closed before hello: {why}"),
        Err(_) => return eprintln!("{who}: control: no hello within {HELLO_WITHIN:?}; closed"),
    };
    let (writer, queue) = mpsc::channel(spec.queue);
    let writer_task = tokio::spawn(write_frames(who, write, queue)).abort_handle();
    let (accepted, verdict) = oneshot::channel();
    let (cut, mut cut_off) = oneshot::channel();
    let opening = Opening {
        link,
        proto,
        boot,
        writer,
        accepted,
        writer_task,
        cut,
    };
    let offered = events
        .send((spec.event)(ControlEvent::Opening(opening)))
        .await;
    if offered.is_err() || verdict.await != Ok(true) {
        return;
    }
    loop {
        let event = tokio::select! {
            frame = read_frame::<In>(&mut read) => match frame {
                Ok(msg) => ControlEvent::Frame { link, msg },
                Err(why) => ControlEvent::Gone { link, why },
            },
            _ = &mut cut_off => return,
        };
        let last = matches!(event, ControlEvent::Gone { .. });
        if events.send((spec.event)(event)).await.is_err() || last {
            return;
        }
    }
}
