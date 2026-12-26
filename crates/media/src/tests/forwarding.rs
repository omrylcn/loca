//! Forwarding between admitted seats: everyone hears everyone on the right slot, a muted seat is silent, a
//! dropped seat stops at once, and a panic in one seat's handling takes only that seat.
use std::time::{Duration, Instant};

use protocol::media::{FromMedia, SeatLink, ToMedia};

use super::faults::POISON;
use super::harness::Room;

const ORPHAN: Duration = Duration::from_secs(300);
/// How soon after room-server's word a seat's packets must stop.
const STOP_WITHIN: Duration = Duration::from_millis(100);
/// Packets another seat must be heard sending after the stop before silence counts.
const WITNESS: usize = 25;

#[test]
fn three_admitted_seats_hear_each_other_on_their_slots() {
    let mut room = Room::open(3, 12, ORPHAN);
    room.run_until(
        "every seat hears both others",
        Duration::from_secs(5),
        |r| {
            r.peers.iter().all(|me| {
                r.peers
                    .iter()
                    .filter(|o| o.seat != me.seat)
                    .all(|o| me.heard_from(o) >= 10)
            })
        },
    );
    for peer in &room.peers {
        peer.assert_slots_right();
    }
    let status = room.media.status();
    assert_eq!(
        (
            status.calls,
            status.seats,
            status.seats_connected,
            status.panics
        ),
        (1, 3, 3, 0)
    );
    let connected = room.frames.iter().filter(|f| {
        matches!(
            f,
            FromMedia::SeatState {
                state: SeatLink::Connected,
                ..
            }
        )
    });
    assert_eq!(connected.count(), 3, "{:?}", room.frames);
}

#[test]
fn a_muted_seat_is_silent_to_the_others_until_it_unmutes() {
    let mut room = Room::open(3, 12, ORPHAN);
    let muted = room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 1,
        muted: true,
    });
    let after = muted + STOP_WITHIN;
    room.run_until(
        "seat 2 hears seat 3 well after the mute",
        Duration::from_secs(5),
        |r| r.peer(2).heard_from_after(r.peer(3), after) >= WITNESS,
    );
    for listener in [2, 3] {
        assert_eq!(
            room.peer(listener).heard_from_after(room.peer(1), after),
            0,
            "seat {listener} heard the muted seat"
        );
    }
    assert!(room.media.status().muted_drops > 0);
    let unmuted = room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 1,
        muted: false,
    });
    room.run_until("seat 2 hears seat 1 again", Duration::from_secs(5), |r| {
        r.peer(2).heard_from_after(r.peer(1), unmuted) >= 5
    });
}

#[test]
fn a_dropped_seat_stops_hearing_and_being_heard_within_100_ms() {
    let mut room = Room::open(3, 12, ORPHAN);
    let dropped = room.send(ToMedia::Drop {
        call: room.call.clone(),
        seat: 1,
    });
    let after = dropped + STOP_WITHIN;
    room.run_until(
        "seats 2 and 3 hear each other well after the drop",
        Duration::from_secs(5),
        |r| {
            r.peer(2).heard_from_after(r.peer(3), after) >= WITNESS
                && r.peer(3).heard_from_after(r.peer(2), after) >= WITNESS
        },
    );
    for listener in [2, 3] {
        assert_eq!(
            room.peer(listener).heard_from_after(room.peer(1), after),
            0,
            "seat {listener} heard the dropped seat"
        );
    }
    for speaker in [2, 3] {
        assert_eq!(
            room.peer(1).heard_from_after(room.peer(speaker), after),
            0,
            "the dropped seat heard seat {speaker}"
        );
    }
    let status = room.media.status();
    assert_eq!((status.seats, status.seats_connected), (2, 2));
    let told = room.frames.iter().any(|f| {
        matches!(
            f,
            FromMedia::SeatState {
                seat: 1,
                state: SeatLink::Lost,
                ..
            }
        )
    });
    assert!(
        !told,
        "a drop room-server asked for is not reported back: {:?}",
        room.frames
    );
}

#[test]
fn a_panic_in_one_seat_takes_only_that_seat() {
    let mut room = Room::open(3, 12, ORPHAN);
    room.peer_mut(1).send_payload(POISON.to_vec());
    let poisoned = Instant::now();
    let lost = FromMedia::SeatState {
        call: room.call.clone(),
        seat: 1,
        state: SeatLink::Lost,
    };
    let after = poisoned + STOP_WITHIN;
    room.run_until(
        "seat 1 lost, seats 2 and 3 still hear each other",
        Duration::from_secs(5),
        |r| {
            r.frames.contains(&lost)
                && r.peer(2).heard_from_after(r.peer(3), after) >= WITNESS
                && r.peer(3).heard_from_after(r.peer(2), after) >= WITNESS
        },
    );
    let status = room.media.status();
    assert_eq!(
        (status.panics, status.seats, status.seats_connected),
        (1, 2, 2)
    );
    assert_eq!(room.peer(2).heard_from_after(room.peer(1), after), 0);
}

/// str0m already refuses a payload type the offer did not carry; media checks it again before forwarding.
#[test]
fn only_opus_is_forwarded() {
    let mut room = Room::open(2, 2, ORPHAN);
    room.silent.push(1);
    // Seat 1 may have spoken already, while seat 2 was still connecting.
    let refused = room.peer(1).sent_at.len() as u32;
    let mut marked = b"LM".to_vec();
    marked.push(1);
    marked.extend_from_slice(&refused.to_be_bytes());
    marked.resize(60, 0x5a);
    room.peer_mut(1).send_payload_as(0, marked);
    room.peer_mut(1).sent_at.push(Instant::now());
    room.peer_mut(1).speak();
    let heard = |r: &Room, number: u32| {
        r.peer(2)
            .heard
            .iter()
            .any(|h| h.from == 1 && h.number == number)
    };
    room.run_until(
        "the Opus packet after it arrives",
        Duration::from_secs(5),
        |r| heard(r, refused + 1),
    );
    assert!(
        !heard(&room, refused),
        "a packet that is not Opus was forwarded"
    );
}

#[test]
fn a_seat_admitted_muted_is_silent_until_it_unmutes() {
    let mut room = Room::open(2, 3, ORPHAN);
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 3,
        muted: true,
        screen: false,
    });
    let by = super::harness::deadline(Duration::from_secs(5));
    let (n, offer) = room
        .control
        .offer_in(&room.call.clone(), 3, by, &mut room.frames);
    let (peer, answer) = super::harness::Peer::answer(3, &offer);
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 3,
        n,
        sdp: answer,
    });
    room.peers.push(peer);
    let start = Instant::now();
    room.run_until(
        "seat 3 hears both others while muted",
        Duration::from_secs(10),
        |r| {
            r.peer(3).heard_from_after(r.peer(1), start) >= WITNESS
                && r.peer(3).heard_from_after(r.peer(2), start) >= WITNESS
                && r.peer(1).heard_from_after(r.peer(2), start) >= WITNESS
        },
    );
    assert!(
        room.peer(3).sent_at.len() >= WITNESS,
        "seat 3 was speaking all along"
    );
    for listener in [1, 2] {
        assert_eq!(
            room.peer(listener).heard_from(room.peer(3)),
            0,
            "seat {listener} heard seat 3 before it unmuted"
        );
    }
    let unmuted = room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 3,
        muted: false,
    });
    room.run_until(
        "seat 3 is heard once it unmutes",
        Duration::from_secs(5),
        |r| r.peer(1).heard_from_after(r.peer(3), unmuted) >= 5,
    );
}

#[test]
fn close_ends_every_seat_of_the_call_and_nothing_is_reported_back() {
    let mut room = Room::open(3, 3, ORPHAN);
    let closed = room.send(ToMedia::Close {
        call: room.call.clone(),
    });
    let after = closed + STOP_WITHIN;
    let by = super::harness::deadline(Duration::from_secs(5));
    while room.media.status().calls > 0 {
        assert!(Instant::now() < by, "{:?}", room.media.status());
        room.step();
    }
    let quiet = Instant::now();
    while quiet.elapsed() < Duration::from_millis(500) {
        room.step();
    }
    for listener in &room.peers {
        for speaker in &room.peers {
            assert_eq!(
                listener.heard_from_after(speaker, after),
                0,
                "seat {} heard seat {} after close",
                listener.seat,
                speaker.seat
            );
        }
    }
    let status = room.media.status();
    assert_eq!((status.calls, status.seats, status.routes), (0, 0, 0));
    assert!(
        status.discarded > 0,
        "the closed seats' packets were not discarded"
    );
    let told = room.frames.iter().any(|f| {
        matches!(
            f,
            FromMedia::SeatState {
                state: SeatLink::Lost,
                ..
            }
        )
    });
    assert!(!told, "a close room-server asked for was reported back");
}

/// At 50 packets a second, 60,000 packets is a twenty-minute mute; the browser keeps sending through it.
/// Past 2^15 a receiver would guess the wrong SRTP rollover counter if the slot's numbers jumped with the
/// browser's.
#[test]
fn speech_after_a_twenty_minute_mute_is_heard_by_every_other_seat() {
    let mut room = Room::open(3, 3, ORPHAN);
    let start = Instant::now();
    room.run_until(
        "seat 1 is heard before the mute",
        Duration::from_secs(10),
        |r| r.all_hear_all(start, WITNESS),
    );
    let muted = room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 1,
        muted: true,
    });
    room.run_until("the mute is in force", Duration::from_secs(5), |r| {
        r.media.status().muted_drops > 10
    });
    room.silent.push(1);
    let by = Instant::now() + Duration::from_secs(240);
    while room.media.status().muted_drops < 60_000 {
        for _ in 0..50 {
            room.peer_mut(1).speak();
        }
        room.step();
        assert!(Instant::now() < by, "{:?}", room.media.status());
    }
    room.silent.clear();
    room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 1,
        muted: false,
    });
    let unmuted = Instant::now();
    room.run_until(
        "both others hear seat 1 again",
        Duration::from_secs(10),
        |r| {
            r.peer(2).heard_from_after(r.peer(1), unmuted) >= WITNESS
                && r.peer(3).heard_from_after(r.peer(1), unmuted) >= WITNESS
        },
    );
    let sent_at = |h: &super::harness::Heard| room.peer(1).sent_at[h.number as usize];
    for listener in [2, 3] {
        let slot = &room.peer(listener).by_slot()[&0];
        let before = slot
            .iter()
            .rfind(|h| sent_at(h) < muted)
            .expect("heard before the mute");
        let after = slot
            .iter()
            .find(|h| sent_at(h) > unmuted)
            .expect("heard after the unmute");
        assert_eq!(
            after.seq,
            before.seq + 1,
            "seat {listener}: the slot did not continue at +1 across the mute"
        );
        assert!(
            slot.windows(2)
                .all(|w| w[1].seq > w[0].seq && w[1].seq - w[0].seq <= 1_000),
            "seat {listener} saw its slot's sequence jump"
        );
    }
}

/// A sender's packet reaches its receivers rebuilt: its audio level is carried, the line it came on is
/// the receiver's own slot, and media's own numbers replace the sender's.
#[test]
fn a_forwarded_packet_keeps_its_audio_level_on_the_receivers_own_slot() {
    use str0m::rtp::ExtensionValues;
    let mut room = Room::open(3, 3, ORPHAN);
    room.silent.push(1);
    // What seat 1 said while the room opened carries no level, and may still
    // be on its way: only packets sent from here on are looked at.
    let first = room.peer(1).sent_at.len() as u32;
    let marked_heard = |room: &Room, listener: u8| {
        room.peer(listener)
            .heard
            .iter()
            .find(|h| h.from == 1 && h.number >= first)
            .map(|h| h.audio_level)
    };
    let exts = ExtensionValues {
        audio_level: Some(-42),
        voice_activity: Some(true),
        ..ExtensionValues::default()
    };
    let by = Instant::now() + Duration::from_secs(10);
    while marked_heard(&room, 2).is_none() || marked_heard(&room, 3).is_none() {
        let number = room.peer(1).sent_at.len() as u32;
        let mut marked = b"LM".to_vec();
        marked.push(1);
        marked.extend_from_slice(&number.to_be_bytes());
        marked.resize(60, 0x5a);
        room.peer_mut(1)
            .send_payload_with(111, marked, exts.clone());
        room.peer_mut(1).sent_at.push(Instant::now());
        room.step();
        std::thread::sleep(Duration::from_millis(20));
        assert!(Instant::now() < by, "{}", room.summary());
    }
    for listener in [2, 3] {
        assert_eq!(
            marked_heard(&room, listener),
            Some(Some(-42)),
            "seat {listener}"
        );
        room.peer(listener).assert_slots_right();
    }
}
