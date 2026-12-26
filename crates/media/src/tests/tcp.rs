//! ICE-TCP: a TCP-only seat, a call of UDP and TCP seats, frames that arrive in pieces or with garbage
//! before the checks, an oversized frame, the connection cap and the unclaimed timeout.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use super::harness::{deadline, PeerOpts, Room, Transport};

const ORPHAN: Duration = Duration::from_secs(300);

fn over(transport: Transport) -> PeerOpts {
    PeerOpts {
        transport,
        ..PeerOpts::default()
    }
}

#[test]
fn a_call_of_udp_and_tcp_seats_forwards_every_way() {
    let peers = vec![
        over(Transport::Udp),
        over(Transport::Tcp),
        over(Transport::Tcp),
        over(Transport::Udp),
    ];
    let mut room = Room::open_with(4, ORPHAN, peers);
    let start = Instant::now();
    room.run_until(
        "every seat hears every other",
        Duration::from_secs(10),
        |r| r.all_hear_all(start, 25),
    );
    for peer in &room.peers {
        peer.assert_slots_right();
    }
    assert_eq!(room.media.status().tcp_connections, 2);
}

#[test]
fn frames_written_one_byte_at_a_time_still_make_a_call() {
    let peers = vec![
        over(Transport::TcpInPieces(1)),
        over(Transport::TcpInPieces(7)),
        over(Transport::Udp),
    ];
    let mut room = Room::open_with(3, ORPHAN, peers);
    let start = Instant::now();
    room.run_until(
        "every seat hears every other",
        Duration::from_secs(10),
        |r| r.all_hear_all(start, 25),
    );
}

/// One RFC 4571 frame.
fn frame(data: &[u8]) -> Vec<u8> {
    let mut frame = (data.len() as u16).to_be_bytes().to_vec();
    frame.extend_from_slice(data);
    frame
}

#[test]
fn garbage_frames_before_the_checks_cost_the_connection_nothing() {
    let mut room = Room::open(2, 3, ORPHAN);
    let before = room.media.status().discarded;
    room.control.send(&protocol::media::ToMedia::Admit {
        call: room.call.clone(),
        seat: 3,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(5));
    let (n, offer) = room
        .control
        .offer_in(&room.call.clone(), 3, by, &mut room.frames);
    let (mut peer, answer) =
        super::harness::Peer::answer_with(3, &offer, room.media.addr(), over(Transport::Tcp));
    let mut rng = fastrand::Rng::with_seed(7);
    for len in [1, 2, 19, 20, 100, 1200, 2048] {
        let garbage: Vec<u8> = (0..len).map(|_| rng.u8(..)).collect();
        peer.send_raw(room.media.addr(), &garbage);
    }
    room.control.send(&protocol::media::ToMedia::Answer {
        call: room.call.clone(),
        seat: 3,
        n,
        sdp: answer,
    });
    room.peers.push(peer);
    let start = Instant::now();
    room.run_until(
        "the TCP seat that sent garbage first is in the call",
        Duration::from_secs(10),
        |r| r.all_hear_all(start, 10),
    );
    assert!(room.media.status().discarded >= before + 7);
}

fn closed_within(stream: &mut TcpStream, within: Duration) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .expect("timeout");
    let by = deadline(within);
    let mut buf = [0u8; 64];
    while Instant::now() < by {
        match stream.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return true,
            Err(_) => {}
        }
    }
    false
}

#[test]
fn a_frame_longer_than_any_datagram_or_empty_closes_its_connection() {
    let room = Room::open(1, 2, ORPHAN);
    for header in [[0xff, 0xff], [0x08, 0x01], [0, 0]] {
        let mut stream = TcpStream::connect(room.media.addr()).expect("connect");
        stream.write_all(&header).expect("write");
        stream.write_all(&[1, 2, 3]).expect("write");
        assert!(
            closed_within(&mut stream, Duration::from_secs(2)),
            "a frame announcing {} bytes kept the connection open",
            u16::from_be_bytes(header)
        );
    }
    let by = deadline(Duration::from_secs(2));
    while room.media.status().tcp_connections > 0 {
        assert!(Instant::now() < by, "{:?}", room.media.status());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn one_address_holds_sixteen_unclaimed_connections_for_five_seconds_and_a_tcp_seat_still_joins() {
    let mut room = Room::open(1, 3, ORPHAN);
    let opened = Instant::now();
    let mut held: Vec<TcpStream> = (0..16)
        .map(|_| TcpStream::connect(room.media.addr()).expect("connect"))
        .collect();
    let by = deadline(Duration::from_secs(5));
    while room.media.status().tcp_connections < 16 {
        assert!(Instant::now() < by, "{:?}", room.media.status());
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut one_more = TcpStream::connect(room.media.addr()).expect("connect");
    one_more.write_all(&frame(b"hello")).expect("write");
    assert!(
        closed_within(&mut one_more, Duration::from_secs(2)),
        "a 17th unclaimed connection from one address was kept"
    );
    let status = room.media.status();
    assert_eq!((status.tcp_connections, status.tcp_refused), (16, 1));
    for stream in &mut held {
        assert!(
            closed_within(stream, Duration::from_secs(10)),
            "an unclaimed connection stayed open"
        );
    }
    let lived = opened.elapsed();
    assert!(
        lived >= Duration::from_secs(5),
        "unclaimed connections closed after {lived:?}"
    );
    assert_eq!(room.media.status().tcp_connections, 0);
    let peer = room.admit_with(2, over(Transport::Tcp));
    room.peers.push(peer);
    let start = Instant::now();
    room.run_until(
        "a TCP seat joins once the strangers are gone",
        Duration::from_secs(10),
        |r| r.all_hear_all(start, 10),
    );
}
