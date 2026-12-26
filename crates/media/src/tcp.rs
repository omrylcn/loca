//! ICE-TCP on the media port (RFC 4571): accepting connections, their 2-byte length framing, and the
//! table of open ones.
//!
//! Connections no seat has claimed yet are capped, in all and per source address, and closed after a
//! few seconds; a claimed one lives as long as its seat.
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, Interest};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::DATAGRAM_BYTES;

/// The most connections no seat has claimed, in all; one more closes the oldest of the busiest source.
const MAX_UNCLAIMED: usize = 256;
/// The most unclaimed connections from one source (an IPv4 address, an IPv6 /64): a room of people
/// joining at once behind one NAT fits, one stranger cannot take the whole table.
const MAX_UNCLAIMED_PER_IP: usize = 16;
/// How long a connection may stay open before an ICE check on it reaches a seat. A browser sends its
/// first check as soon as the connection is up.
const UNCLAIMED_FOR: Duration = Duration::from_secs(5);
/// Packets queued for one connection's writer; past this a packet is dropped.
const WRITE_QUEUE: usize = 512;

/// What the system may hold of one connection beyond what is already on its way, in bytes. Left to itself it
/// takes megabytes: on a narrow line the screen's packets would fill it, and the sound would wait seconds
/// behind them where nothing can overtake. What does not fit waits in the writer's queue, which `Net::crowded`
/// watches.
const UNSENT: u32 = 16 * 1024;

/// Linux compares what is unsent with that limit only as it starts a buffer, and would put packets into one
/// buffer up to 64 KiB of them (half a megabyte on loopback). `MSG_EOR` closes the buffer after each packet.
#[cfg(target_os = "linux")]
const EACH_ALONE: i32 = 0x80;
#[cfg(not(target_os = "linux"))]
const EACH_ALONE: i32 = 0;

pub(crate) enum TcpEvent {
    Open {
        peer: SocketAddr,
        conn: TcpConn,
    },
    Data {
        peer: SocketAddr,
        data: Vec<u8>,
        at: Instant,
    },
    /// Connection `id` from `peer` ended; a newer connection from the same address stays.
    Closed {
        peer: SocketAddr,
        id: u64,
    },
}

pub(crate) struct TcpConn {
    /// Unique for the life of the process: tells this connection from a later one on the same address.
    id: u64,
    tx: mpsc::Sender<Vec<u8>>,
    reader: AbortHandle,
    /// Aborted too: a peer that stops reading leaves its writer stuck in a write that never ends.
    writer: AbortHandle,
    opened: Instant,
    claimed: bool,
}

impl Drop for TcpConn {
    fn drop(&mut self) {
        self.reader.abort();
        self.writer.abort();
    }
}

/// The source a connection counts against: its IPv4 address, or the /64 of its IPv6 address, which one
/// host usually holds whole.
fn source_of(peer: SocketAddr) -> IpAddr {
    match peer.ip() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let mut segments = v6.segments();
            segments[4..].fill(0);
            IpAddr::from(segments)
        }
    }
}

#[derive(Default)]
pub(crate) struct TcpConns {
    conns: HashMap<SocketAddr, TcpConn>,
}

impl TcpConns {
    /// Holds a new connection, or closes it when its source already holds its share of unclaimed
    /// ones. At the cap in all, the source holding the most unclaimed connections gives up its oldest:
    /// a newcomer's single connection goes only once every source is down to one, so pushing it out
    /// takes as many sources as the table holds.
    ///
    /// The share per source is a limit people behind one shared address (an office or carrier NAT)
    /// share too: one of them holding sixteen unclaimed connections keeps the others' ICE-TCP out
    /// until those close. That needs an insider on that address, and is accepted.
    pub(crate) fn open(&mut self, peer: SocketAddr, conn: TcpConn) -> bool {
        let mut held: HashMap<IpAddr, (usize, Instant, SocketAddr)> = HashMap::new();
        for (addr, c) in self.conns.iter().filter(|(_, c)| !c.claimed) {
            let entry = held.entry(source_of(*addr)).or_insert((0, c.opened, *addr));
            entry.0 += 1;
            if c.opened < entry.1 {
                (entry.1, entry.2) = (c.opened, *addr);
            }
        }
        if held
            .get(&source_of(peer))
            .is_some_and(|(n, _, _)| *n >= MAX_UNCLAIMED_PER_IP)
        {
            return false;
        }
        let all: usize = held.values().map(|(n, _, _)| n).sum();
        if all >= MAX_UNCLAIMED {
            let busiest = held
                .values()
                .max_by_key(|(n, oldest, _)| (*n, std::cmp::Reverse(*oldest)));
            if let Some((_, _, oldest)) = busiest {
                self.conns.remove(&oldest.clone());
            }
        }
        self.conns.insert(peer, conn);
        true
    }

    pub(crate) fn claim(&mut self, peer: SocketAddr) {
        if let Some(conn) = self.conns.get_mut(&peer) {
            conn.claimed = true;
        }
    }

    pub(crate) fn close(&mut self, peer: &SocketAddr) {
        self.conns.remove(peer);
    }

    /// Closes the connection on `peer` if it is connection `id`; `false` when a newer one holds the
    /// address.
    pub(crate) fn close_if(&mut self, peer: &SocketAddr, id: u64) -> bool {
        if self.conns.get(peer).is_some_and(|c| c.id == id) {
            self.conns.remove(peer);
            return true;
        }
        false
    }

    /// Closes every connection no seat has claimed within [`UNCLAIMED_FOR`].
    pub(crate) fn close_unclaimed(&mut self, now: Instant) {
        self.conns
            .retain(|_, c| c.claimed || now.saturating_duration_since(c.opened) < UNCLAIMED_FOR);
    }

    pub(crate) fn send(&mut self, dest: SocketAddr, data: &[u8]) -> bool {
        self.conns
            .get(&dest)
            .is_some_and(|c| c.tx.try_send(data.to_vec()).is_ok())
    }

    /// How many packets wait for the connection to `dest`.
    pub(crate) fn waiting(&self, dest: &SocketAddr) -> usize {
        self.conns
            .get(dest)
            .map_or(0, |c| c.tx.max_capacity() - c.tx.capacity())
    }

    pub(crate) fn len(&self) -> usize {
        self.conns.len()
    }
}

#[cfg(target_os = "linux")]
fn keep_unsent_short(stream: &tokio::net::TcpStream) -> std::io::Result<()> {
    socket2::SockRef::from(stream).set_tcp_notsent_lowat(UNSENT)
}

/// Where the system has no such limit, its whole send buffer is kept short.
#[cfg(not(target_os = "linux"))]
fn keep_unsent_short(stream: &tokio::net::TcpStream) -> std::io::Result<()> {
    socket2::SockRef::from(stream).set_send_buffer_size(4 * UNSENT as usize)
}

/// Accepts ICE-TCP connections for as long as the media loop runs.
pub(crate) async fn accept(listener: TcpListener, events: mpsc::Sender<TcpEvent>) {
    let mut next_id = 0u64;
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                eprintln!("loca-media: ICE-TCP accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        if let Err(e) = stream.set_nodelay(true) {
            eprintln!("loca-media: ICE-TCP nodelay refused: {e}");
        }
        if let Err(e) = keep_unsent_short(&stream) {
            eprintln!("loca-media: ICE-TCP send limit refused: {e}");
        }
        let (read, write) = stream.into_split();
        let (tx, rx) = mpsc::channel(WRITE_QUEUE);
        let writer = tokio::spawn(write_frames(write, rx)).abort_handle();
        next_id += 1;
        let id = next_id;
        let reader = tokio::spawn(read_frames(read, peer, id, events.clone())).abort_handle();
        let conn = TcpConn {
            id,
            tx,
            reader,
            writer,
            opened: Instant::now(),
            claimed: false,
        };
        if events.send(TcpEvent::Open { peer, conn }).await.is_err() {
            return;
        }
    }
}

async fn write_frames(write: tokio::net::tcp::OwnedWriteHalf, mut rx: mpsc::Receiver<Vec<u8>>) {
    while let Some(packet) = rx.recv().await {
        let Ok(len) = u16::try_from(packet.len()) else {
            continue;
        };
        let mut frame = Vec::with_capacity(packet.len() + 2);
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&packet);
        if write_frame(write.as_ref(), &frame).await.is_err() {
            return;
        }
    }
}

async fn write_frame(stream: &tokio::net::TcpStream, mut frame: &[u8]) -> std::io::Result<()> {
    while !frame.is_empty() {
        let send = || socket2::SockRef::from(stream).send_with_flags(frame, EACH_ALONE);
        match stream.async_io(Interest::WRITABLE, send).await? {
            0 => return Err(std::io::ErrorKind::WriteZero.into()),
            sent => frame = &frame[sent..],
        }
    }
    Ok(())
}

async fn read_frames(
    mut read: tokio::net::tcp::OwnedReadHalf,
    peer: SocketAddr,
    id: u64,
    events: mpsc::Sender<TcpEvent>,
) {
    let mut len = [0u8; 2];
    loop {
        if read.read_exact(&mut len).await.is_err() {
            break;
        }
        let size = usize::from(u16::from_be_bytes(len));
        if size == 0 || size > DATAGRAM_BYTES {
            break;
        }
        let mut data = vec![0u8; size];
        if read.read_exact(&mut data).await.is_err() {
            break;
        }
        let at = Instant::now();
        if events
            .send(TcpEvent::Data { peer, data, at })
            .await
            .is_err()
        {
            return;
        }
    }
    // The loop may already be gone; then there is nobody left to tell.
    let _closed = events.send(TcpEvent::Closed { peer, id }).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connection opened a microsecond after the one before it, so the oldest is well defined.
    fn conn(writer: AbortHandle) -> TcpConn {
        static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let (tx, _rx) = mpsc::channel(1);
        let reader = tokio::spawn(std::future::pending::<()>()).abort_handle();
        let after = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        TcpConn {
            id: after,
            tx,
            reader,
            writer,
            opened: Instant::now() + Duration::from_micros(after),
            claimed: false,
        }
    }

    fn idle() -> AbortHandle {
        tokio::spawn(std::future::pending::<()>()).abort_handle()
    }

    fn addr(ip: u8, port: u16) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, ip], port))
    }

    #[tokio::test]
    async fn one_source_holds_its_share_and_claimed_connections_do_not_count() {
        let mut conns = TcpConns::default();
        for port in 0..MAX_UNCLAIMED_PER_IP as u16 {
            assert!(conns.open(addr(1, port), conn(idle())));
        }
        assert!(
            !conns.open(addr(1, 999), conn(idle())),
            "one address took more"
        );
        conns.claim(addr(1, 0));
        assert!(
            conns.open(addr(1, 999), conn(idle())),
            "a claimed connection still counted"
        );
    }

    #[tokio::test]
    async fn an_ipv6_64_is_one_source() {
        let mut conns = TcpConns::default();
        let v6 = |host: u16| SocketAddr::from(([0x2001, 0xdb8, 0, 7, 0, 0, 0, host], 5000));
        for host in 0..MAX_UNCLAIMED_PER_IP as u16 {
            assert!(conns.open(v6(host + 1), conn(idle())));
        }
        assert!(
            !conns.open(v6(999), conn(idle())),
            "a /64 took more than one source's share"
        );
        let other = SocketAddr::from(([0x2001, 0xdb8, 0, 8, 0, 0, 0, 1], 5000));
        assert!(conns.open(other, conn(idle())), "another /64 was refused");
    }

    #[tokio::test]
    async fn at_the_cap_the_busiest_source_makes_room_and_a_newcomer_survives_churn() {
        let mut conns = TcpConns::default();
        let flooders = 32u8;
        let each = (MAX_UNCLAIMED / usize::from(flooders)) as u16;
        for ip in 0..flooders {
            for port in 0..each {
                assert!(conns.open(addr(ip + 1, port), conn(idle())));
            }
        }
        assert_eq!(conns.len(), MAX_UNCLAIMED);
        let newcomer = addr(200, 1);
        assert!(
            conns.open(newcomer, conn(idle())),
            "a newcomer was refused at the cap"
        );
        for round in 0..300u16 {
            let ip = (round % u16::from(flooders)) as u8 + 1;
            conns.open(addr(ip, 1000 + round), conn(idle()));
        }
        assert_eq!(conns.len(), MAX_UNCLAIMED);
        assert!(
            conns.conns.contains_key(&newcomer),
            "churn from 32 sources pushed the newcomer out"
        );
    }

    #[tokio::test]
    async fn closing_a_connection_ends_a_writer_stuck_in_a_write() {
        let writer = tokio::spawn(std::future::pending::<()>());
        let mut conns = TcpConns::default();
        assert!(conns.open(addr(1, 1), conn(writer.abort_handle())));
        conns.close(&addr(1, 1));
        let ended = tokio::time::timeout(Duration::from_secs(1), writer).await;
        assert!(
            matches!(ended, Ok(Err(e)) if e.is_cancelled()),
            "the writer was left running"
        );
    }

    /// What does not fit on the line waits in the writer's queue, where the screen can be held back for the
    /// sound, not in the system, where nothing can overtake.
    #[tokio::test]
    async fn a_line_that_takes_nothing_leaves_little_in_the_system() {
        const PACKETS: usize = 400;
        const PACKET: usize = 1_200;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = listener.local_addr().unwrap();
        let (events, mut opened) = mpsc::channel(4);
        let accepting = tokio::spawn(accept(listener, events));
        let client = tokio::net::TcpSocket::new_v4().unwrap();
        client.set_recv_buffer_size(4 * 1024).unwrap();
        let client = client.connect(to).await.unwrap();
        let Some(TcpEvent::Open { peer, conn }) = opened.recv().await else {
            panic!("no connection came");
        };
        let mut conns = TcpConns::default();
        assert!(conns.open(peer, conn));
        for _ in 0..PACKETS {
            assert!(conns.send(peer, &[7; PACKET]));
        }
        // Until the system takes no more: the same number waits for a fifth of a second.
        let (mut left, mut same) = (PACKETS, 0);
        while same < 20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let waiting = conns.waiting(&peer);
            same = if waiting == left { same + 1 } else { 0 };
            left = waiting;
        }
        let taken = (PACKETS - left) * PACKET;
        assert!(taken > 0, "nothing was written");
        assert!(
            taken < 5 * UNSENT as usize,
            "the system took {taken} bytes for a client that reads nothing"
        );
        accepting.abort();
        drop(client);
    }

    #[tokio::test]
    async fn the_end_of_an_old_connection_does_not_close_a_newer_one_on_its_address() {
        let mut conns = TcpConns::default();
        let old = conn(idle());
        let old_id = old.id;
        assert!(conns.open(addr(1, 1), old));
        assert!(conns.close_if(&addr(1, 1), old_id));
        let newer = conn(idle());
        let newer_id = newer.id;
        assert!(conns.open(addr(1, 1), newer));
        assert!(
            !conns.close_if(&addr(1, 1), old_id),
            "an old connection's end closed the newer one"
        );
        assert!(conns.close_if(&addr(1, 1), newer_id));
    }
}
