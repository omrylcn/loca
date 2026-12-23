//! The tap socket: copies of a tapped call's packets for the transcriber, one reader at a time, never waited on.
//!
//! Room-server turns a call's tap on with `tap` (control version 2). The media loop then hands each
//! packet it forwards from that call, after the mute and ingress checks, to a bounded queue a writer task
//! drains. A full queue, or no reader, drops the copy and counts it: the loop never waits on the reader.
//! Media still decodes nothing and learns no loca or person; the frames are `protocol::media::tap`'s.
use protocol::media::tap::{TapFrame, TapPacket, TAP_PROTO};
use protocol::media::CallId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

use crate::engine::Event;

/// Frames queued for the reader: about 2 s of sixteen calls of twelve seats all talking (9,600 packets a
/// second), far longer for one meeting. Tests take a short one, to fill it in seconds.
pub(crate) const QUEUE: usize = if cfg!(test) { 256 } else { 16_384 };

/// One packet the media loop copies: what a step of a tapped call forwarded.
pub(crate) struct Copy {
    pub seat: u8,
    pub n: u32,
    pub seq: u64,
    pub ts: u32,
    pub payload: Vec<u8>,
}

/// The tap's side of the media loop: the reader's queue, if one is connected, and the counts.
pub(crate) struct TapOut {
    reader: Option<mpsc::Sender<Vec<u8>>>,
    media_boot: u64,
    pub copies: u64,
    pub drops: u64,
    /// Readers turned away because another was connected.
    pub refused: u64,
}

impl TapOut {
    pub(crate) fn new(media_boot: u64) -> Self {
        TapOut {
            reader: None,
            media_boot,
            copies: 0,
            drops: 0,
            refused: 0,
        }
    }

    /// Whether a reader is connected now; one whose writer ended is forgotten.
    pub(crate) fn connected(&mut self) -> bool {
        if self.reader.as_ref().is_some_and(mpsc::Sender::is_closed) {
            self.reader = None;
        }
        self.reader.is_some()
    }

    /// Takes a new reader unless one is connected; a refused one's writer ends, closing its connection.
    pub(crate) fn attach(&mut self, reader: mpsc::Sender<Vec<u8>>) {
        if self.connected() {
            self.refused += 1;
            return eprintln!("loca-media: tap: a second reader refused while one is connected");
        }
        let hello = TapFrame::Hello {
            proto: TAP_PROTO,
            media_boot: self.media_boot,
        };
        if let Ok(frame) = hello.encode() {
            // A fresh queue has room; a reader gone already is forgotten at the next send.
            let _queued = reader.try_send(frame);
        }
        eprintln!("loca-media: tap: a reader connected");
        self.reader = Some(reader);
    }

    /// Queues `frame` without waiting; false when there is no reader or no room.
    fn send(&mut self, frame: &TapFrame) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        let Ok(bytes) = frame.encode() else {
            return false;
        };
        match reader.try_send(bytes) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => false,
            Err(mpsc::error::TrySendError::Closed(_)) => {
                eprintln!("loca-media: tap: the reader left");
                self.reader = None;
                false
            }
        }
    }

    /// Copies what one step of tapped `call` forwarded, stamped `at_ms`.
    pub(crate) fn copy(&mut self, call: &CallId, copies: Vec<Copy>, at_ms: u64) {
        for c in copies {
            let frame = TapFrame::Packet(TapPacket {
                call: call.clone(),
                seat: c.seat,
                n: c.n,
                seq: c.seq,
                ts: c.ts,
                at_ms,
                payload: c.payload,
            });
            if self.send(&frame) {
                self.copies += 1;
            } else {
                self.drops += 1;
            }
        }
    }

    /// Tells the reader that the occupant of `call`'s `seat` left.
    pub(crate) fn gone(&mut self, call: &CallId, seat: u8) {
        let frame = TapFrame::Gone {
            call: call.clone(),
            seat,
        };
        // A lost `gone` costs nothing the reader cannot see: the seat's packets stop.
        let _sent = self.send(&frame);
    }

    /// Tells the reader that no more packets of `call` come: it closed, or its tap went off.
    pub(crate) fn closed(&mut self, call: &CallId) {
        // A lost `closed` costs nothing the reader cannot see: the call's packets stop.
        let _sent = self.send(&TapFrame::Closed { call: call.clone() });
    }
}

/// Unix milliseconds now: the `at_ms` of a copy.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Accepts tap readers for as long as the media loop runs; the loop keeps one and turns away the rest.
pub(crate) async fn accept(listener: UnixListener, events: mpsc::Sender<Event>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let (reader, queue) = mpsc::channel(QUEUE);
                tokio::spawn(write(stream, queue));
                if events.send(Event::TapReader(reader)).await.is_err() {
                    return;
                }
            }
            Err(e) => {
                eprintln!("loca-media: tap accept failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
}

/// Writes the queue to one reader until either ends. The reader never writes: anything it sends, or its
/// end, closes the connection, so a reader that went away is noticed even while nothing is tapped.
async fn write(stream: UnixStream, mut queue: mpsc::Receiver<Vec<u8>>) {
    let (mut read, mut write) = stream.into_split();
    let mut byte = [0u8; 1];
    loop {
        tokio::select! {
            frame = queue.recv() => match frame {
                Some(frame) => {
                    if let Err(e) = write.write_all(&frame).await {
                        return eprintln!("loca-media: tap: write failed: {e}");
                    }
                }
                None => return,
            },
            // The reader hung up (0) or broke the rule by writing: either way the connection ends.
            _ = read.read(&mut byte) => return,
        }
    }
}
