//! The test client's screen: it sends one like a browser's and records the one it is sent.
//! The frames are VP8-shaped, with a key frame when one is asked for, and the client can sit behind a narrow line.
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use str0m::media::{KeyframeRequestKind, MediaKind, Mid};
use str0m::net::Protocol;
use str0m::rtp::{RtpPacket, RtpWrite, SeqNo};

use super::{Path, Peer};

/// Fifteen frames a second of 18 packets: about 2.4 Mbit/s, what a page is asked to stay under.
const FRAME_EVERY: Duration = Duration::from_millis(66);
const FRAME_PACKETS: usize = 18;
const KEY_PACKETS: usize = 90;
const PACKET_LEN: usize = 1_100;
const VP8: u8 = 96;
const MARK: &[u8; 2] = b"SC";

/// One packet of a screen a peer was sent.
#[derive(Debug, Clone, Copy)]
pub struct Shown {
    /// The seat the payload says sent it.
    pub from: u8,
    /// The frame it belongs to, its place in the frame, and whether it starts a key frame.
    pub frame: u32,
    pub part: u8,
    pub key: bool,
    pub last: bool,
    /// The extended RTP sequence number and media time the line carried.
    pub seq: u64,
    pub time: u64,
    pub at: Instant,
    /// How long it took from the sharer's socket to here.
    pub took: Duration,
}

/// The video lines of a peer and what goes over them.
#[derive(Default)]
pub struct ScreenSide {
    /// The line it sends its own screen on, and the one it is sent the shared one on.
    pub(super) to_media: Option<Mid>,
    pub(super) from_media: Option<Mid>,
    /// When the next frame is due, while it shares.
    next_frame: Option<Instant>,
    /// Frames are sent only when asked for: a screen that stands still.
    still: bool,
    owes_key: bool,
    frames: u32,
    seq: u64,
    pub shown: Vec<Shown>,
    /// When media asked this peer for a key frame.
    pub key_asks: Vec<Instant>,
}

impl ScreenSide {
    /// The side of an answer whose video lines are these.
    pub(super) fn on(to: Option<&(MediaKind, Mid)>, from: Option<&(MediaKind, Mid)>) -> Self {
        ScreenSide {
            to_media: to.map(|(_, mid)| *mid),
            from_media: from.map(|(_, mid)| *mid),
            ..ScreenSide::default()
        }
    }
}

/// A narrow line to the browser: packets wait their turn and those that find it full are lost.
pub struct Narrow {
    bytes_per_sec: f64,
    queue: Duration,
    free_at: Instant,
    waiting: VecDeque<(Instant, Datagram)>,
    pub lost: u64,
}

pub(super) type Datagram = (Protocol, SocketAddr, SocketAddr, Vec<u8>);

impl Narrow {
    /// How many bytes a TCP reader behind the line may take now, of at most `most`.
    pub(super) fn room(&mut self, most: usize) -> usize {
        // What it did not read for a while it does not catch up on at once.
        let now = Instant::now();
        self.free_at = self.free_at.max(now - Duration::from_millis(20));
        let room = (now - self.free_at).as_secs_f64() * self.bytes_per_sec;
        (room as usize).min(most)
    }

    pub(super) fn took(&mut self, bytes: usize) {
        self.free_at += Duration::from_secs_f64(bytes as f64 / self.bytes_per_sec);
    }

    /// Takes what entered the line and returns what has come out of it.
    pub(super) fn pass(&mut self, came: Vec<Datagram>) -> Vec<Datagram> {
        let now = Instant::now();
        for datagram in came {
            let start = self.free_at.max(now);
            if start - now > self.queue {
                self.lost += 1;
                continue;
            }
            let takes = datagram.3.len() as f64 / self.bytes_per_sec;
            self.free_at = start + Duration::from_secs_f64(takes);
            self.waiting.push_back((self.free_at, datagram));
        }
        let mut out = Vec::new();
        while self.waiting.front().is_some_and(|(at, _)| *at <= now) {
            out.extend(self.waiting.pop_front().map(|(_, datagram)| datagram));
        }
        out
    }
}

/// The video lines of an answer, in order: (kind, mid) of every line.
pub(super) fn lines(sdp: &str) -> Vec<(MediaKind, Mid)> {
    let mut kind = MediaKind::Audio;
    let mut lines = Vec::new();
    for line in sdp.lines() {
        if let Some(m) = line.strip_prefix("m=") {
            kind = if m.starts_with("video") {
                MediaKind::Video
            } else {
                MediaKind::Audio
            };
        }
        if let Some(mid) = line.strip_prefix("a=mid:") {
            lines.push((kind, Mid::from(mid.trim())));
        }
    }
    lines
}

impl Peer {
    /// From now on this peer sends a moving screen, as its page does once the roster names it.
    pub fn share(&mut self) {
        self.screen.next_frame = Some(Instant::now());
        self.screen.owes_key = true;
        self.screen.still = false;
    }

    /// From now on it sends one key frame when asked and nothing else.
    pub fn share_still(&mut self) {
        self.share();
        self.screen.still = true;
    }

    pub fn stop_sharing(&mut self) {
        self.screen.next_frame = None;
    }

    pub fn has_screen_lines(&self) -> bool {
        self.screen.to_media.is_some() && self.screen.from_media.is_some()
    }

    /// Asks media for a key frame, as a browser does that lost too much.
    pub fn ask_for_key(&mut self) {
        let mid = self
            .screen
            .from_media
            .expect("a line for the shared screen");
        let mut api = self.rtc.direct_api();
        if let Some(rx) = api.stream_rx_by_mid(mid, None) {
            rx.request_keyframe(KeyframeRequestKind::Pli);
        }
        self.send_only();
    }

    /// Puts this peer behind a line of `bytes_per_sec` that queues packets for at most `queue`. Over ICE-TCP
    /// nothing is lost: it reads no faster than that, and what does not fit waits where media sent it from.
    pub fn narrow(&mut self, bytes_per_sec: f64, queue: Duration) {
        if let Path::Tcp { stream, .. } = &self.path {
            socket2::SockRef::from(stream)
                .set_recv_buffer_size(8 * 1024)
                .expect("a short receive buffer");
        }
        self.line = Some(Narrow {
            bytes_per_sec,
            queue,
            free_at: Instant::now(),
            waiting: VecDeque::new(),
            lost: 0,
        });
    }

    /// Frames of its own screen this peer has sent.
    pub fn screens_sent(&self) -> usize {
        self.screen.frames as usize
    }

    /// Frames of `from`'s screen that came whole.
    pub fn whole_frames(&self, from: u8) -> usize {
        let shown = &self.screen.shown;
        shown
            .iter()
            .filter(|s| s.from == from && s.last)
            .filter(|end| {
                let parts = shown
                    .iter()
                    .filter(|s| s.from == from && s.frame == end.frame);
                parts.count() == usize::from(end.part) + 1
            })
            .count()
    }

    /// Whether the screen this peer was sent is one stream a browser shows without a fault: it starts at
    /// a key frame and after any break of a frame's row goes on at one.
    pub fn assert_showable(&self) {
        let mut shown = self.screen.shown.clone();
        shown.sort_by_key(|s| s.seq);
        assert!(shown.first().is_none_or(|s| s.key), "no key frame first");
        for pair in shown.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert_eq!(b.seq, a.seq + 1, "a gap on the line: {a:?} {b:?}");
            assert!(b.time >= a.time, "time ran back: {a:?} {b:?}");
            let next_part = a.from == b.from && a.frame == b.frame && b.part == a.part + 1;
            let next_frame = a.from == b.from && a.last && b.frame == a.frame + 1 && b.part == 0;
            assert!(next_part || next_frame || b.key, "{a:?} then {b:?}");
        }
    }

    pub(super) fn screen_due(&mut self) {
        let Some(at) = self.screen.next_frame else {
            return;
        };
        if !self.connected || Instant::now() < at {
            return;
        }
        let key = std::mem::take(&mut self.screen.owes_key);
        self.screen.next_frame = Some(at.max(Instant::now() - FRAME_EVERY) + FRAME_EVERY);
        if key || !self.screen.still {
            self.send_frame(key);
        }
    }

    /// Sends one frame of a screen now, on the peer's own video line.
    pub fn send_frame(&mut self, key: bool) {
        let mid = self.screen.to_media.expect("a line for its own screen");
        let parts = if key { KEY_PACKETS } else { FRAME_PACKETS };
        let frame = self.screen.frames;
        self.screen.frames += 1;
        for part in 0..parts {
            let mut payload = vec![if part == 0 { 0x10 } else { 0 }, u8::from(!key)];
            payload.extend_from_slice(MARK);
            payload.extend_from_slice(&[self.seat, part as u8]);
            payload.extend_from_slice(&frame.to_be_bytes());
            payload.extend_from_slice(&(self.born.elapsed().as_micros() as u64).to_be_bytes());
            payload.resize(PACKET_LEN, 0x3c);
            self.screen.seq += 1;
            let write = RtpWrite::new(
                VP8.into(),
                SeqNo::from(self.screen.seq),
                frame.wrapping_mul(5_940),
                Instant::now(),
                payload,
            )
            .marker(part + 1 == parts)
            .nackable(true);
            let mut api = self.rtc.direct_api();
            let tx = api.stream_tx_by_mid(mid, None).expect("a screen stream");
            tx.write_rtp(write);
            self.drain();
        }
    }

    pub(super) fn take_shown(&mut self, packet: &RtpPacket) {
        let p = &packet.payload;
        assert!(p.len() >= 18 && &p[2..4] == MARK, "not a screen's packet");
        let sent = u64::from_be_bytes(p[10..18].try_into().expect("eight bytes"));
        let now = self.born.elapsed();
        self.screen.shown.push(Shown {
            from: p[4],
            part: p[5],
            frame: u32::from_be_bytes([p[6], p[7], p[8], p[9]]),
            key: p[0] == 0x10 && p[1] == 0,
            last: packet.header.marker,
            seq: *packet.seq_no,
            time: packet.time.numer(),
            at: Instant::now(),
            took: now.saturating_sub(Duration::from_micros(sent)),
        });
    }

    pub(super) fn key_asked(&mut self) {
        self.screen.key_asks.push(Instant::now());
        self.screen.owes_key = true;
    }
}
