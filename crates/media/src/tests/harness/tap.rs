//! A stand-in transcriber on media's tap socket: it reads every frame in a thread of its own, or stalls.
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use protocol::media::tap::{tap_body_len, TapFrame};

pub(crate) struct TapReader {
    stream: UnixStream,
    frames: mpsc::Receiver<Option<TapFrame>>,
    /// Every frame taken so far, in order.
    pub seen: Vec<TapFrame>,
}

impl TapReader {
    /// A reader that takes every frame media writes.
    pub(crate) fn connect(path: &Path) -> TapReader {
        let stream = UnixStream::connect(path).expect("connect tap");
        let mut reader = stream.try_clone().expect("tap reader");
        let (tx, frames) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let mut header = [0u8; 4];
                if reader.read_exact(&mut header).is_err() {
                    break;
                }
                let len = tap_body_len(header).expect("tap frame length");
                let mut body = vec![0u8; len];
                if reader.read_exact(&mut body).is_err() {
                    break;
                }
                let frame = TapFrame::decode(&body).expect("a known tap frame");
                if tx.send(Some(frame)).is_err() {
                    return;
                }
            }
            // The test may have stopped listening; then nobody needs the end either.
            let _end = tx.send(None);
        });
        TapReader {
            stream,
            frames,
            seen: Vec::new(),
        }
    }

    /// A reader that connects and never reads: media's queue to it fills.
    pub(crate) fn stalled(path: &Path) -> UnixStream {
        UnixStream::connect(path).expect("connect tap")
    }

    /// Takes what has arrived; false once media closed the connection.
    pub(crate) fn drain(&mut self) -> bool {
        loop {
            match self.frames.try_recv() {
                Ok(Some(frame)) => self.seen.push(frame),
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => return false,
                Err(mpsc::TryRecvError::Empty) => return true,
            }
        }
    }

    /// Waits until media closes the connection, failing at `within`.
    pub(crate) fn closed_within(&mut self, within: Duration) -> bool {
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

    pub(crate) fn close(&self) {
        self.stream
            .shutdown(std::net::Shutdown::Both)
            .expect("close tap");
    }
}
