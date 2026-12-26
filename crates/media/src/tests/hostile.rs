//! Hostile input: strangers flooding the media port over UDP and ICE-TCP, a seat sending more than audio
//! needs, and room-server's word arriving in the middle of it all.
use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use protocol::media::{ToMedia, MAX_CALLS};

use super::harness::Room;

const ORPHAN: Duration = Duration::from_secs(300);
/// How soon after room-server's word a seat's packets must stop.
const STOP_WITHIN: Duration = Duration::from_millis(100);

/// Strangers that keep `conns` ICE-TCP connections streaming full-size junk frames until dropped.
struct TcpFlood {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<u64>>,
}

impl TcpFlood {
    fn start(to: std::net::SocketAddr, conns: usize) -> TcpFlood {
        let stop = Arc::new(AtomicBool::new(false));
        let threads = (0..conns)
            .map(|i| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let mut frame = 2048u16.to_be_bytes().to_vec();
                    frame.extend((0..2048).map(|j| (i * 31 + j) as u8));
                    let mut sent = 0;
                    while !stop.load(Ordering::Relaxed) {
                        let Ok(mut stream) = TcpStream::connect(to) else {
                            continue;
                        };
                        while !stop.load(Ordering::Relaxed) && stream.write_all(&frame).is_ok() {
                            sent += 1;
                        }
                    }
                    sent
                })
            })
            .collect();
        TcpFlood { stop, threads }
    }

    fn stop(self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        self.threads
            .into_iter()
            .map(|t| t.join().expect("flood thread"))
            .sum()
    }
}

/// Opens `calls` more calls of twelve admitted seats whose browsers never answer: a busy media process.
fn fill_with_waiting_calls(room: &mut Room, calls: usize) {
    for c in 0..calls {
        let call = protocol::media::CallId(format!("{}-waiting-{c}", room.call));
        room.control.send(&ToMedia::Open {
            call: call.clone(),
            cap: 12,
        });
        for seat in 1..=12 {
            room.control.send(&ToMedia::Admit {
                call: call.clone(),
                seat,
                muted: false,
                screen: false,
            });
        }
        let by = super::harness::deadline(Duration::from_secs(20));
        room.control.offer_in(&call, 12, by, &mut room.frames);
    }
    room.frames.clear();
}

#[test]
fn a_drop_and_a_mute_land_within_100_ms_while_strangers_flood_ice_tcp() {
    let mut room = Room::open(4, 4, ORPHAN);
    fill_with_waiting_calls(&mut room, MAX_CALLS - 1);
    let flood = TcpFlood::start(room.media.addr(), 64);
    let warm = Instant::now();
    room.run_until("the flood is under way", Duration::from_secs(5), |r| {
        warm.elapsed() > Duration::from_millis(500) && r.media.status().discarded > 1000
    });
    let dropped = room.send(ToMedia::Drop {
        call: room.call.clone(),
        seat: 1,
    });
    let muted = room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 2,
        muted: true,
    });
    let (after_drop, after_mute) = (dropped + STOP_WITHIN, muted + STOP_WITHIN);
    room.run_until(
        "seat 3 hears seat 4 well after both",
        Duration::from_secs(10),
        |r| r.peer(3).heard_from_after(r.peer(4), after_mute) >= 25,
    );
    let sent = flood.stop();
    for listener in [3, 4] {
        let heard = room.peer(listener);
        assert_eq!(
            heard.heard_from_after(room.peer(1), after_drop),
            0,
            "seat {listener} heard the dropped seat"
        );
        assert_eq!(
            heard.heard_from_after(room.peer(2), after_mute),
            0,
            "seat {listener} heard the muted seat"
        );
    }
    assert!(sent > 1000, "the flood sent only {sent} frames");
}

#[test]
fn a_seat_sending_ten_times_the_audio_rate_is_forwarded_at_its_budget() {
    use crate::ingress::{MAX_PAYLOAD, PACKETS_PER_SEC, PACKET_BURST};
    let mut room = Room::open(3, 3, ORPHAN);
    room.silent.push(1);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        for _ in 0..10 {
            room.peer_mut(1).speak();
        }
        room.step();
        std::thread::sleep(Duration::from_millis(18));
    }
    let sending = start.elapsed().as_secs_f64();
    let sent = room.peer(1).sent_at.len();
    let after = Instant::now();
    room.run_until(
        "seats 2 and 3 still hear each other",
        Duration::from_secs(5),
        |r| {
            r.peer(2).heard_from_after(r.peer(3), after) >= 25
                && r.peer(3).heard_from_after(r.peer(2), after) >= 25
        },
    );
    let budget = PACKET_BURST + PACKETS_PER_SEC * sending;
    for listener in [2, 3] {
        let heard = room.peer(listener).heard_from(room.peer(1)) as f64;
        assert!(
            heard <= budget + 2.0,
            "seat {listener} heard {heard} of {sent} packets; the budget was {budget}"
        );
        assert!(
            heard >= budget * 0.8,
            "seat {listener} heard only {heard} packets of a {budget} budget"
        );
    }
    assert!(room.media.status().ingress_drops as usize >= sent - budget as usize - 2);
    let mark = room.peer(2).heard_from(room.peer(1));
    std::thread::sleep(Duration::from_secs(1));
    room.peer_mut(1).speak_sized(MAX_PAYLOAD + 1);
    room.peer_mut(1).speak_sized(MAX_PAYLOAD);
    let last = room.peer(1).sent_at.len() as u32 - 1;
    room.run_until(
        "the largest allowed payload arrives",
        Duration::from_secs(5),
        |r| {
            r.peer(2)
                .heard
                .iter()
                .any(|h| h.from == 1 && h.number == last)
        },
    );
    assert_eq!(
        room.peer(2).heard_from(room.peer(1)),
        mark + 1,
        "a payload over the limit was forwarded"
    );
}

#[test]
fn a_seat_reached_from_twelve_addresses_holds_at_most_eight_and_talks() {
    use super::harness::PeerOpts;
    let many = PeerOpts {
        udp_sockets: 12,
        ..PeerOpts::default()
    };
    let mut room = Room::open_with(
        3,
        ORPHAN,
        vec![many, PeerOpts::default(), PeerOpts::default()],
    );
    let start = Instant::now();
    room.run_until(
        "all hear all, and seat 1 has tried all its addresses",
        Duration::from_secs(15),
        |r| r.all_hear_all(start, 25) && start.elapsed() >= Duration::from_secs(2),
    );
    let status = room.media.status();
    assert!(
        status.routes <= crate::demux::MAX_ADDRESSES_PER_SEAT + 2,
        "{status:?}"
    );
}

/// Strangers that keep sending `datagram` to the media port from `sockets` sockets until dropped.
fn udp_flood(
    to: std::net::SocketAddr,
    sockets: usize,
    datagram: Vec<u8>,
    stop: Arc<AtomicBool>,
) -> Vec<std::thread::JoinHandle<u64>> {
    (0..sockets)
        .map(|_| {
            let (stop, datagram) = (stop.clone(), datagram.clone());
            std::thread::spawn(move || {
                let sock = std::net::UdpSocket::bind("127.0.0.1:0").expect("flood socket");
                let mut sent = 0;
                while !stop.load(Ordering::Relaxed) {
                    if sock.send_to(&datagram, to).is_ok() {
                        sent += 1;
                    }
                }
                sent
            })
        })
        .collect()
}

/// How many junk datagrams a second media discards while strangers flood it from four sockets.
fn junk_rate(room: &Room) -> f64 {
    let mut junk = vec![0x80, 111];
    junk.resize(100, 0x33);
    let stop = Arc::new(AtomicBool::new(false));
    let flood = udp_flood(room.media.addr(), 4, junk, stop.clone());
    std::thread::sleep(Duration::from_millis(300));
    let (t0, d0) = (Instant::now(), room.media.status().discarded);
    std::thread::sleep(Duration::from_secs(2));
    let (t1, d1) = (Instant::now(), room.media.status().discarded);
    stop.store(true, Ordering::Relaxed);
    for thread in flood {
        thread.join().expect("flood thread");
    }
    (d1 - d0) as f64 / (t1 - t0).as_secs_f64()
}

#[test]
fn junk_from_strangers_costs_the_same_however_many_seats_wait() {
    let mut room = Room::open(2, 2, ORPHAN);
    let few = junk_rate(&room);
    fill_with_waiting_calls(&mut room, MAX_CALLS - 1);
    let many = junk_rate(&room);
    eprintln!("junk discarded at {few:.0}/s with 2 seats held, {many:.0}/s with 182");
    // Junk costs one map read, so 180 waiting seats leave the rate about where it was (measured 0.5x to
    // 1.2x on a loaded machine); when each junk datagram asked every seat it fell tenfold.
    assert!(
        many >= few * 0.25,
        "182 waiting seats cut the junk rate from {few:.0}/s to {many:.0}/s"
    );
}

/// str0m keeps one receive stream per line and re-keys it when the SSRC changes (`map_dynamic_by_pt`,
/// `change_stream_rx_ssrc`), so a seat cycling through SSRCs grows nothing; each change is a handover on
/// its own slot only.
#[test]
fn a_seat_cycling_through_hundreds_of_ssrcs_costs_the_others_nothing() {
    let mut room = Room::open(3, 3, ORPHAN);
    room.silent.push(1);
    let start = Instant::now();
    for ssrc in 0..300u32 {
        room.peer_mut(1).change_ssrc(0x1000_0000 + ssrc);
        room.peer_mut(1).speak();
        room.step();
        std::thread::sleep(Duration::from_millis(9));
    }
    let after = Instant::now();
    room.run_until(
        "seats 2 and 3 still hear each other",
        Duration::from_secs(5),
        |r| {
            r.peer(2).heard_from_after(r.peer(3), after) >= 25
                && r.peer(3).heard_from_after(r.peer(2), after) >= 25
        },
    );
    let heard = room.peer(2).heard_from_after(room.peer(1), start);
    let status = room.media.status();
    eprintln!("seat 2 heard {heard} of 300 packets on 300 SSRCs; {status:?}");
    assert!(
        heard >= 250,
        "packets of a changing SSRC were lost: {heard} of 300"
    );
    assert_eq!((status.panics, status.seats_connected), (0, 3));
    room.peer(2).assert_slots_right();
}

/// An answer is parsed on the one thread: one over MAX_ANSWER_SDP_BYTES is refused unparsed, and one at
/// the limit holds the others up briefly (the times are printed).
#[test]
fn a_hostile_answer_is_refused_unparsed_over_the_limit_and_parsed_briefly_at_it() {
    use protocol::media::{MAX_ANSWER_SDP_BYTES, MAX_CONTROL_FRAME_BYTES};
    let mut room = Room::open(2, 3, ORPHAN);
    let line = "a=candidate:1 1 udp 2122260223 10.0.0.1 9 typ host\r\n";
    let mut results = Vec::new();
    let cases = [
        ("garbage of 250 KB", 250_000, 50),
        ("a well-formed answer padded to 250 KB", 250_000, 50),
        (
            "a well-formed answer at the answer limit",
            MAX_ANSWER_SDP_BYTES,
            200,
        ),
    ];
    for (name, size, within_ms) in cases {
        room.control.send(&ToMedia::Admit {
            call: room.call.clone(),
            seat: 3,
            muted: false,
            screen: false,
        });
        let by = super::harness::deadline(Duration::from_secs(5));
        let (n, offer) = room
            .control
            .offer_in(&room.call.clone(), 3, by, &mut room.frames);
        let body = if name.starts_with("garbage") {
            "x".repeat(size)
        } else {
            let (_, answer) = super::harness::Peer::answer(3, &offer);
            let at = answer.find("a=mid:").expect("a media section");
            let padding = line.repeat((size - answer.len()) / line.len());
            format!("{}{padding}{}", &answer[..at], &answer[at..])
        };
        assert!(body.len() + 200 < MAX_CONTROL_FRAME_BYTES);
        let idle = Instant::now();
        room.media.status();
        let round_trip = idle.elapsed();
        let sent = room.send(ToMedia::Answer {
            call: room.call.clone(),
            seat: 3,
            n,
            sdp: body,
        });
        room.media.status();
        let held = sent.elapsed().saturating_sub(round_trip);
        results.push(format!("{name}: {held:?}"));
        assert!(
            held < Duration::from_millis(within_ms),
            "{name} held the loop for {held:?}"
        );
    }
    let after = Instant::now();
    room.run_until("seats 1 and 2 still talk", Duration::from_secs(5), |r| {
        r.all_hear_all(after, 10)
    });
    eprintln!("an answer held the loop for {}", results.join(", "));
}

/// A STUN binding request naming `username`, with a MESSAGE-INTEGRITY that is not the HMAC.
fn forged_check(username: &str, rng: &mut fastrand::Rng) -> Vec<u8> {
    let mut attrs: Vec<(u16, Vec<u8>)> = vec![
        (0x0006, username.as_bytes().to_vec()),
        (0x0024, vec![0x6e, 0, 0x1e, 0xff]),
    ];
    attrs.push((0x802a, (0..8).map(|_| rng.u8(..)).collect()));
    attrs.push((0x0008, (0..20).map(|_| rng.u8(..)).collect()));
    let mut body = Vec::new();
    for (kind, value) in attrs {
        body.extend_from_slice(&kind.to_be_bytes());
        body.extend_from_slice(&(value.len() as u16).to_be_bytes());
        body.extend_from_slice(&value);
        body.resize(body.len().div_ceil(4) * 4, 0);
    }
    let mut msg = vec![0, 1];
    msg.extend_from_slice(&(body.len() as u16).to_be_bytes());
    msg.extend_from_slice(&[0x21, 0x12, 0xa4, 0x42]);
    msg.extend((0..12).map(|_| rng.u8(..)));
    msg.extend_from_slice(&body);
    msg
}

/// Datagrams of every kind the port can see, mangled: random bytes, STUN, DTLS and RTP headers.
fn junk(rng: &mut fastrand::Rng, ufrag: &str) -> Vec<u8> {
    let len = rng.usize(0..1400);
    let mut data: Vec<u8> = (0..len).map(|_| rng.u8(..)).collect();
    match rng.u8(0..5) {
        0 => return forged_check(&format!("{ufrag}:{}", rng.u32(..)), rng),
        1 if len > 20 => {
            data[..8].copy_from_slice(&[0, 1, 0, (len - 20) as u8, 0x21, 0x12, 0xa4, 0x42])
        }
        2 if len > 13 => data[..3].copy_from_slice(&[22, 0xfe, 0xfd]),
        3 if len > 12 => data[..2].copy_from_slice(&[0x80, 111]),
        _ => {}
    }
    data
}

#[test]
fn strangers_flooding_every_kind_of_datagram_are_unanswered_and_learn_nothing() {
    let mut room = Room::open(3, 4, ORPHAN);
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 4,
        muted: false,
        screen: false,
    });
    let by = super::harness::deadline(Duration::from_secs(5));
    let (_, offer) = room
        .control
        .offer_in(&room.call.clone(), 4, by, &mut room.frames);
    let ufrag = offer
        .lines()
        .find_map(|l| l.strip_prefix("a=ice-ufrag:"))
        .expect("ufrag")
        .trim()
        .to_string();
    let strangers: Vec<std::net::UdpSocket> = (0..64)
        .map(|_| {
            let sock = std::net::UdpSocket::bind("127.0.0.1:0").expect("stranger");
            sock.set_nonblocking(true).expect("nonblocking");
            sock
        })
        .collect();
    let before = room.media.status();
    let mut rng = fastrand::Rng::with_seed(42);
    let start = Instant::now();
    let mut sent = 0u64;
    while start.elapsed() < Duration::from_secs(3) {
        for sock in &strangers {
            if sock
                .send_to(&junk(&mut rng, &ufrag), room.media.addr())
                .is_ok()
            {
                sent += 1;
            }
        }
        room.step();
    }
    room.run_until(
        "seats keep hearing each other after the flood",
        Duration::from_secs(5),
        |r| r.all_hear_all(start + Duration::from_secs(3), 10),
    );
    let after = room.media.status();
    let mut buf = [0u8; 2048];
    for sock in &strangers {
        assert!(
            sock.recv_from(&mut buf).is_err(),
            "media answered a stranger"
        );
    }
    assert_eq!(
        after.routes, before.routes,
        "a stranger's address was learned"
    );
    assert_eq!((after.seats_connected, after.panics), (3, 0));
    let discarded = after.discarded - before.discarded;
    eprintln!("{sent} junk datagrams sent, {discarded} discarded");
    // What the kernel took in was all discarded; the rest overflowed the socket buffer on the way.
    assert!(
        discarded as f64 >= sent as f64 * 0.5,
        "{discarded} of {sent} discarded"
    );
}

#[test]
fn garbage_from_a_seats_own_address_does_not_end_the_seat() {
    let mut room = Room::open(3, 3, ORPHAN);
    let mut rng = fastrand::Rng::with_seed(9);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        let media = room.media.addr();
        for _ in 0..50 {
            let data = junk(&mut rng, "none");
            room.peer_mut(1).send_raw(media, &data);
        }
        room.step();
    }
    let after = Instant::now();
    room.run_until(
        "seat 1 still talks both ways",
        Duration::from_secs(5),
        |r| r.all_hear_all(after, 25),
    );
    let status = room.media.status();
    assert_eq!((status.seats_connected, status.panics), (3, 0));
}

/// A seat holder who can spoof source addresses sends valid checks for its own seat from another live
/// seat's address. Media keeps that address with the seat that learned it.
#[test]
fn a_live_seats_address_is_not_moved_by_another_seats_checks() {
    use super::harness::{deadline, Peer, PeerOpts};
    let mut room = Room::open(3, 4, ORPHAN);
    let start = Instant::now();
    room.run_until("all hear all", Duration::from_secs(10), |r| {
        r.all_hear_all(start, 10)
    });
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 4,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(5));
    let (n, offer) = room
        .control
        .offer_in(&room.call.clone(), 4, by, &mut room.frames);
    let opts = PeerOpts {
        spoof_from: Some(room.peer(1).socket()),
        ..PeerOpts::default()
    };
    let (mut spoofer, answer) = Peer::answer_with(4, &offer, room.media.addr(), opts);
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 4,
        n,
        sdp: answer,
    });
    let spoofing = Instant::now();
    while spoofing.elapsed() < Duration::from_secs(3) {
        spoofer.send_only();
        room.step();
    }
    let spoken = room
        .peer(1)
        .sent_at
        .iter()
        .filter(|t| **t > spoofing)
        .count();
    for other in [2, 3] {
        let heard = room.peer(other).heard_from_after(room.peer(1), spoofing);
        eprintln!("while spoofed, seat {other} heard {heard} of {spoken} from seat 1");
        assert!(
            heard * 10 >= spoken * 8,
            "seat {other} heard {heard} of {spoken} from the spoofed seat"
        );
    }
    assert_eq!(
        room.media.status().seats_connected,
        3,
        "the spoofer's seat connected"
    );
}

/// Junk DTLS records from a seat's own address between its ICE check and the end of its DTLS
/// handshake break that handshake in dimpl (str0m's DTLS): a spoofer on the seat's exact address in its
/// join window can stop that join. Media then loses the seat at once and says so, so its browser joins
/// again with fresh credentials, and nobody else is touched. A spoofer who keeps doing it, on each new
/// address and join window, stops each rejoin too; it needs the exact address and the timing, and is
/// accepted.
#[test]
fn junk_dtls_from_a_seats_address_during_its_handshake() {
    use super::harness::{deadline, Peer, PeerOpts};
    use protocol::media::{FromMedia, SeatLink};
    let mut room = Room::open(2, 3, ORPHAN);
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 3,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(5));
    let (n, offer) = room
        .control
        .offer_in(&room.call.clone(), 3, by, &mut room.frames);
    let (mut joining, answer) =
        Peer::answer_with(3, &offer, room.media.addr(), PeerOpts::default());
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 3,
        n,
        sdp: answer,
    });
    let routes = room.media.status().routes;
    while room.media.status().routes == routes {
        joining.send_only();
        std::thread::sleep(Duration::from_millis(1));
        assert!(
            Instant::now() < by,
            "the joining seat's check never arrived"
        );
    }
    let mut rng = fastrand::Rng::with_seed(5);
    let media = room.media.addr();
    for i in 0..200u16 {
        let kind = [20u8, 21, 23][usize::from(i % 3)];
        let mut record = vec![kind, 0xfe, 0xfd, 0, 0];
        record.extend((0..6).map(|_| rng.u8(..)));
        let body: Vec<u8> = (0..rng.usize(1..300)).map(|_| rng.u8(..)).collect();
        record.extend_from_slice(&(body.len() as u16).to_be_bytes());
        record.extend_from_slice(&body);
        joining.send_raw(media, &record);
    }
    room.peers.push(joining);
    let lost = FromMedia::SeatState {
        call: room.call.clone(),
        seat: 3,
        state: SeatLink::Lost,
    };
    let start = Instant::now();
    room.run_until(
        "the joining seat is reported lost",
        Duration::from_secs(5),
        |r| r.frames.contains(&lost),
    );
    let after = Instant::now();
    room.run_until("the others talk on", Duration::from_secs(5), |r| {
        r.peer(1).heard_from_after(r.peer(2), after) >= 25
            && r.peer(2).heard_from_after(r.peer(1), after) >= 25
    });
    eprintln!(
        "junk DTLS during the handshake: the joining seat was reported lost after {:?}",
        after - start
    );
    assert_eq!(room.media.status().seats, 2);
}
