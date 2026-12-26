//! A str0m client standing in for one seat's browser, for media's own tests and room-server's end-to-end ones.
//!
//! It answers media's offer, connects over UDP or ICE-TCP (optionally through a lossy, reordering,
//! duplicating path), speaks marked Opus-shaped packets and records every packet it hears with its slot,
//! sequence and time. Built only for tests: `cfg(test)` here, the `test-support` feature elsewhere.
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use protocol::media::slot_of;
use str0m::change::SdpOffer;
use str0m::media::MediaKind;
use str0m::media::Mid;
use str0m::net::{Protocol, Receive};
use str0m::rtp::{ExtensionValues, RtpWrite, SeqNo};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

mod screen;
pub use screen::{Narrow, ScreenSide, Shown};

/// The clock every peer's screen packets are stamped by.
static BORN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// One packet every 20 ms, as Opus sends.
pub const PACKET_EVERY: Duration = Duration::from_millis(20);
/// Opus timestamp units per 20 ms packet.
pub const UNITS_PER_PACKET: u64 = 960;

pub fn deadline(within: Duration) -> Instant {
    Instant::now() + within
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Udp,
    /// ICE-TCP only: the client offers a TCP candidate and nothing else.
    Tcp,
    /// ICE-TCP, every frame written in pieces of this many bytes, each its own write.
    TcpInPieces(usize),
}

/// What the path between this client and media does to packets, both ways: each a chance from 0 to 1.
#[derive(Debug, Clone, Copy, Default)]
pub struct Impair {
    pub drop: f64,
    pub duplicate: f64,
    /// A packet held back and sent after the next one.
    pub reorder: f64,
}

pub struct PeerOpts {
    pub transport: Transport,
    pub impair: Impair,
    /// The first RTP sequence number and timestamp this client sends, to start near a wrap.
    pub seq_start: u64,
    pub ts_start: u32,
    /// UDP sockets, each a local candidate of its own, as a host with several addresses has.
    pub udp_sockets: usize,
    /// Send from this socket (another peer's, cloned) instead of one of its own: a spoofed source.
    pub spoof_from: Option<UdpSocket>,
    /// Its page takes screens: room-server admits it with the two video lines.
    pub screen: bool,
}

impl Default for PeerOpts {
    fn default() -> Self {
        PeerOpts {
            transport: Transport::Udp,
            impair: Impair::default(),
            seq_start: 1,
            ts_start: 0,
            udp_sockets: 1,
            spoof_from: None,
            screen: false,
        }
    }
}

struct Pipe {
    impair: Impair,
    rng: fastrand::Rng,
    held: Option<Vec<u8>>,
    dropped: u64,
}

impl Pipe {
    /// A path whose losses follow `seed`: the same seat loses by the same draws in every run, so a
    /// failure can be met again.
    fn new(impair: Impair, seed: u64) -> Self {
        Pipe {
            impair,
            rng: fastrand::Rng::with_seed(seed),
            held: None,
            dropped: 0,
        }
    }

    /// The packets to deliver now, in order, for one packet entering the path.
    fn pass(&mut self, data: Vec<u8>) -> Vec<Vec<u8>> {
        if self.rng.f64() < self.impair.drop {
            self.dropped += 1;
            return Vec::new();
        }
        if self.held.is_none() && self.rng.f64() < self.impair.reorder {
            self.held = Some(data);
            return Vec::new();
        }
        let mut out = vec![data];
        if self.rng.f64() < self.impair.duplicate {
            out.push(out[0].clone());
        }
        out.extend(self.held.take());
        out
    }
}

enum Path {
    /// One socket per local candidate.
    Udp(Vec<UdpSocket>),
    Tcp {
        stream: TcpStream,
        local: SocketAddr,
        remote: SocketAddr,
        read: Vec<u8>,
        piece: usize,
        /// Media closed the connection (it stopped or dropped the seat): the path carries nothing more.
        closed: bool,
    },
}

/// An ICE-TCP connection the other side ended, as against a fault of the test's own.
fn ended_by_peer(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        e.kind(),
        ConnectionReset | ConnectionAborted | BrokenPipe | NotConnected
    )
}

/// One packet a peer heard.
#[derive(Debug, Clone, Copy)]
pub struct Heard {
    pub slot: usize,
    /// The seat the payload says sent it.
    pub from: u8,
    /// The sender's send number.
    pub number: u32,
    /// The extended RTP sequence number and media time the slot carried.
    pub seq: u64,
    pub time: u64,
    pub at: Instant,
    /// Whether an RTCP sender report from media had reached this slot when the packet came.
    pub sender_report: bool,
    pub audio_level: Option<i8>,
}

const MARK: &[u8; 2] = b"LM";

/// A str0m client standing in for one seat's browser.
pub struct Peer {
    pub seat: u8,
    rtc: Rtc,
    path: Path,
    mic: Mid,
    slots: Vec<Mid>,
    pub screen: ScreenSide,
    /// The narrow line it sits behind, if it does.
    pub line: Option<Narrow>,
    born: Instant,
    up: Pipe,
    down: Pipe,
    pub connected: bool,
    /// When ICE first found a working pair, and when DTLS completed after it (`connected`).
    pub ice_connected_at: Option<Instant>,
    pub connected_at: Option<Instant>,
    pub heard: Vec<Heard>,
    /// When each packet this peer sent left it, by send number.
    pub sent_at: Vec<Instant>,
    seq: u64,
    ts: u32,
    /// When the client's own timers next need it.
    next_timeout: Instant,
}

impl Peer {
    /// A UDP client for `offer`; returns it and its answer.
    pub fn answer(seat: u8, offer: &str) -> (Peer, String) {
        Peer::answer_with(
            seat,
            offer,
            SocketAddr::from(([127, 0, 0, 1], 0)),
            PeerOpts::default(),
        )
    }

    /// A client for `offer` reaching media at `media` as `opts` says; returns it and its answer.
    pub fn answer_with(seat: u8, offer: &str, media: SocketAddr, opts: PeerOpts) -> (Peer, String) {
        str0m::crypto::from_feature_flags().install_process_default();
        let (path, locals, proto) = match opts.transport {
            Transport::Udp => {
                let socks: Vec<UdpSocket> = match opts.spoof_from {
                    Some(sock) => vec![sock],
                    None => (0..opts.udp_sockets)
                        .map(|_| {
                            let sock = UdpSocket::bind("127.0.0.1:0").expect("peer socket");
                            sock.set_nonblocking(true).expect("nonblocking peer socket");
                            sock
                        })
                        .collect(),
                };
                let locals = socks
                    .iter()
                    .map(|s| s.local_addr().expect("peer address"))
                    .collect();
                (Path::Udp(socks), locals, "udp")
            }
            Transport::Tcp | Transport::TcpInPieces(_) => {
                let piece = match opts.transport {
                    Transport::TcpInPieces(n) => n,
                    _ => usize::MAX,
                };
                let stream = TcpStream::connect(media).expect("connect ICE-TCP");
                stream.set_nonblocking(true).expect("nonblocking ICE-TCP");
                stream.set_nodelay(true).expect("nodelay");
                let local = stream.local_addr().expect("peer address");
                let path = Path::Tcp {
                    stream,
                    local,
                    remote: media,
                    read: Vec::new(),
                    piece,
                    closed: false,
                };
                (path, vec![local], "tcp")
            }
        };
        let mut rtc = Rtc::builder().set_rtp_mode(true).build(Instant::now());
        for local in &locals {
            rtc.add_local_candidate(Candidate::host(*local, proto).expect("candidate"));
        }
        let offer = SdpOffer::from_sdp_string(offer).expect("offer SDP");
        let answer = rtc.sdp_api().accept_offer(offer).expect("accept offer");
        let (audio, video): (Vec<_>, Vec<_>) = screen::lines(&answer.to_sdp_string())
            .into_iter()
            .partition(|(kind, _)| *kind == MediaKind::Audio);
        let mids: Vec<Mid> = audio.into_iter().map(|(_, mid)| mid).collect();
        let (mic, slots) = mids.split_first().expect("a microphone line");
        let peer = Peer {
            seat,
            rtc,
            path,
            mic: *mic,
            slots: slots.to_vec(),
            screen: ScreenSide::on(video.first(), video.get(1)),
            line: None,
            born: *BORN,
            up: Pipe::new(opts.impair, u64::from(seat) * 2),
            down: Pipe::new(opts.impair, u64::from(seat) * 2 + 1),
            connected: false,
            ice_connected_at: None,
            connected_at: None,
            heard: Vec::new(),
            sent_at: Vec::new(),
            seq: opts.seq_start,
            ts: opts.ts_start,
            next_timeout: Instant::now(),
        };
        (peer, answer.to_sdp_string())
    }

    /// Datagrams waiting on the path, as (protocol, source, destination, bytes).
    fn receive_all(&mut self) -> Vec<(Protocol, SocketAddr, SocketAddr, Vec<u8>)> {
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        match &mut self.path {
            Path::Udp(socks) => {
                for sock in socks.iter() {
                    let local = sock.local_addr().expect("peer address");
                    loop {
                        match sock.recv_from(&mut buf) {
                            Ok((len, source)) => {
                                got.push((Protocol::Udp, source, local, buf[..len].to_vec()))
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(e) => panic!("peer socket: {e}"),
                        }
                    }
                }
            }
            Path::Tcp {
                stream,
                local,
                remote,
                read,
                closed,
                ..
            } => {
                while !*closed {
                    let most = buf.len();
                    let room = self.line.as_mut().map_or(most, |l| l.room(most));
                    if room == 0 {
                        break;
                    }
                    match stream.read(&mut buf[..room]) {
                        Ok(0) => *closed = true,
                        Ok(len) => {
                            read.extend_from_slice(&buf[..len]);
                            if let Some(line) = &mut self.line {
                                line.took(len);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(e) if ended_by_peer(&e) => *closed = true,
                        Err(e) => panic!("peer ICE-TCP: {e}"),
                    }
                }
                let (source, local) = (*remote, *local);
                while read.len() >= 2 {
                    let len = usize::from(u16::from_be_bytes([read[0], read[1]]));
                    if read.len() < 2 + len {
                        break;
                    }
                    got.push((Protocol::Tcp, source, local, read[2..2 + len].to_vec()));
                    read.drain(..2 + len);
                }
            }
        }
        got
    }

    /// A clone of this peer's first UDP socket, for another client to send from.
    pub fn socket(&self) -> UdpSocket {
        match &self.path {
            Path::Udp(socks) => socks[0].try_clone().expect("clone socket"),
            Path::Tcp { .. } => panic!("a TCP peer has no UDP socket"),
        }
    }

    /// Lets the client's timers run and sends what it has to, reading nothing.
    pub fn send_only(&mut self) {
        self.rtc
            .handle_input(Input::Timeout(Instant::now()))
            .expect("peer timer");
        self.drain();
    }

    /// Feeds every datagram waiting on the path, then the timer, draining the output after each: str0m
    /// keeps one input's events only until the next input.
    pub fn pump(&mut self) {
        let mut came = self.receive_all();
        if let (Some(line), Path::Udp(_)) = (&mut self.line, &self.path) {
            came = line.pass(came);
        }
        for (proto, source, destination, data) in came {
            for packet in self.down.pass(data) {
                let Ok(contents) = packet.as_slice().try_into() else {
                    continue;
                };
                let input = Input::Receive(
                    Instant::now(),
                    Receive {
                        proto,
                        source,
                        destination,
                        contents,
                    },
                );
                self.rtc.handle_input(input).expect("peer input");
                self.drain();
            }
        }
        let now = Instant::now();
        if now >= self.next_timeout {
            self.rtc
                .handle_input(Input::Timeout(now))
                .expect("peer timer");
            self.drain();
        }
        self.screen_due();
    }

    fn drain(&mut self) {
        loop {
            match self.rtc.poll_output().expect("peer output") {
                Output::Timeout(at) => {
                    self.next_timeout = at;
                    return;
                }
                Output::Transmit(t) => {
                    for packet in self.up.pass(t.contents.to_vec()) {
                        self.transmit(t.source, t.destination, &packet);
                    }
                }
                Output::Event(Event::IceConnectionStateChange(
                    IceConnectionState::Connected | IceConnectionState::Completed,
                )) => {
                    self.ice_connected_at.get_or_insert_with(Instant::now);
                }
                Output::Event(Event::Connected) => {
                    self.connected = true;
                    self.connected_at.get_or_insert_with(Instant::now);
                }
                Output::Event(Event::RtpPacket(packet)) => {
                    let mid = self
                        .rtc
                        .direct_api()
                        .stream_rx(&packet.header.ssrc)
                        .map(|s| s.mid());
                    if mid.is_some() && mid == self.screen.from_media {
                        self.take_shown(&packet);
                        continue;
                    }
                    let slot = mid
                        .and_then(|m| self.slots.iter().position(|s| *s == m))
                        .expect("a slot's packet");
                    let p = &packet.payload;
                    if p.len() >= 7 && &p[..2] == MARK {
                        self.heard.push(Heard {
                            slot,
                            from: p[2],
                            number: u32::from_be_bytes([p[3], p[4], p[5], p[6]]),
                            seq: *packet.seq_no,
                            time: packet.time.numer(),
                            at: Instant::now(),
                            sender_report: packet.last_sender_info.is_some(),
                            audio_level: packet.header.ext_vals.audio_level,
                        });
                    }
                }
                Output::Event(Event::KeyframeRequest(_)) => self.key_asked(),
                Output::Event(_) => {}
            }
        }
    }

    fn transmit(&mut self, source: SocketAddr, dest: SocketAddr, data: &[u8]) {
        match &mut self.path {
            Path::Udp(socks) => {
                let sock = socks
                    .iter()
                    .find(|s| s.local_addr().ok() == Some(source))
                    .unwrap_or(&socks[0]);
                if let Err(e) = sock.send_to(data, dest) {
                    assert!(e.kind() == std::io::ErrorKind::WouldBlock, "peer send: {e}");
                }
            }
            Path::Tcp {
                stream,
                piece,
                closed,
                ..
            } => {
                if *closed {
                    return;
                }
                let mut frame = u16::try_from(data.len())
                    .expect("frame size")
                    .to_be_bytes()
                    .to_vec();
                frame.extend_from_slice(data);
                for part in frame.chunks(*piece) {
                    if let Err(e) = write_fully(stream, part) {
                        assert!(ended_by_peer(&e), "peer ICE-TCP write: {e}");
                        *closed = true;
                        return;
                    }
                }
            }
        }
    }

    /// Writes bytes straight onto this peer's own path, as anyone spoofing its address could.
    pub fn send_raw(&mut self, dest: SocketAddr, data: &[u8]) {
        let source = match &self.path {
            Path::Udp(socks) => socks[0].local_addr().expect("peer address"),
            Path::Tcp { local, .. } => *local,
        };
        self.transmit(source, dest, data);
    }

    /// Sends one marked packet on the microphone line.
    pub fn speak(&mut self) {
        self.speak_sized(60);
    }

    /// Sends one marked packet of `len` payload bytes on the microphone line.
    pub fn speak_sized(&mut self, len: usize) {
        let number = self.sent_at.len() as u32;
        let mut payload = MARK.to_vec();
        payload.push(self.seat);
        payload.extend_from_slice(&number.to_be_bytes());
        payload.resize(len, 0x5a);
        self.send_payload(payload);
        self.sent_at.push(Instant::now());
    }

    pub fn send_payload(&mut self, payload: Vec<u8>) {
        self.send_payload_as(111, payload);
    }

    /// Sends `payload` with RTP payload type `pt`, as a modified client could.
    pub fn send_payload_as(&mut self, pt: u8, payload: Vec<u8>) {
        self.send_payload_with(pt, payload, ExtensionValues::default());
    }

    /// Sends `payload` with payload type `pt` and header extension values `exts`.
    pub fn send_payload_with(&mut self, pt: u8, payload: Vec<u8>, exts: ExtensionValues) {
        let now = Instant::now();
        let (seq, ts) = (self.seq, self.ts);
        self.seq += 1;
        self.ts = self.ts.wrapping_add(UNITS_PER_PACKET as u32);
        let mut api = self.rtc.direct_api();
        let tx = api
            .stream_tx_by_mid(self.mic, None)
            .expect("a microphone stream");
        tx.write_rtp(RtpWrite::new(pt.into(), SeqNo::from(seq), ts, now, payload).ext_vals(exts));
        self.drain();
    }

    /// Moves the microphone stream to a new SSRC, as a modified client can at any packet.
    pub fn change_ssrc(&mut self, ssrc: u32) {
        let mut api = self.rtc.direct_api();
        api.reset_stream_tx(self.mic, None, ssrc.into(), None)
            .expect("a microphone stream");
    }

    /// From now on this peer's path, both ways, is `impair`: a path that turns bad during a call.
    pub fn impair(&mut self, impair: Impair) {
        self.up.impair = impair;
        self.down.impair = impair;
    }

    /// The packets this peer's path dropped, sending and receiving.
    pub fn path_drops(&self) -> u64 {
        self.up.dropped + self.down.dropped
    }

    pub fn heard_from(&self, from: &Peer) -> usize {
        self.heard.iter().filter(|h| h.from == from.seat).count()
    }

    /// Packets heard from `from` that it sent after `after`.
    pub fn heard_from_after(&self, from: &Peer, after: Instant) -> usize {
        self.heard
            .iter()
            .filter(|h| {
                h.from == from.seat
                    && from
                        .sent_at
                        .get(h.number as usize)
                        .is_some_and(|t| *t > after)
            })
            .count()
    }

    /// Every packet came on the slot its sender's seat maps to.
    pub fn assert_slots_right(&self) {
        for h in &self.heard {
            assert_eq!(
                Some(h.slot),
                slot_of(h.from, self.seat),
                "seat {} heard seat {} on slot {}",
                self.seat,
                h.from,
                h.slot
            );
        }
    }

    /// What this peer heard, by slot, in the order it heard it.
    pub fn by_slot(&self) -> BTreeMap<usize, Vec<Heard>> {
        let mut slots: BTreeMap<usize, Vec<Heard>> = BTreeMap::new();
        for h in &self.heard {
            slots.entry(h.slot).or_default().push(*h);
        }
        slots
    }
}

fn write_fully(stream: &mut TcpStream, mut bytes: &[u8]) -> std::io::Result<()> {
    let by = deadline(Duration::from_secs(5));
    while !bytes.is_empty() {
        match stream.write(bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < by, "ICE-TCP write stalled");
                std::thread::yield_now();
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
