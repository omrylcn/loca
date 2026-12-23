//! The tap: a tapped call's forwarded packets copied as they were sent, a muted seat and an over-budget packet
//! never copied, one reader at a time, and a reader that stalls or is missing never slowing forwarding.
use std::time::{Duration, Instant};

use protocol::media::tap::{TapFrame, TapPacket, TAP_PROTO};
use protocol::media::{CallId, ToMedia};

use super::harness::{Room, TapReader};

const ORPHAN: Duration = Duration::from_secs(300);
/// How soon after room-server's word a seat's packets must stop.
const STOP_WITHIN: Duration = Duration::from_millis(100);

/// The loop lag a quiet machine shows, under which a test's own baseline is not taken lower.
const QUIET_LAG: Duration = Duration::from_millis(50);
/// How much later than its own baseline the loop may run once the reader stalls: far less than a write
/// that waited on the reader, even once.
const STALL_ALLOWANCE: Duration = Duration::from_millis(150);

fn packets(seen: &[TapFrame]) -> impl Iterator<Item = &TapPacket> {
    seen.iter().filter_map(|f| match f {
        TapFrame::Packet(p) => Some(p),
        _ => None,
    })
}

/// The number a test peer wrote into a packet it spoke: the payload is "LM", the seat, then the number.
fn spoken_number(p: &TapPacket) -> Option<u32> {
    (p.payload.len() >= 7 && &p.payload[..2] == b"LM")
        .then(|| u32::from_be_bytes(p.payload[3..7].try_into().expect("four bytes")))
}

fn tap(room: &mut Room, on: bool) -> Instant {
    room.send(ToMedia::Tap {
        call: room.call.clone(),
        on,
    })
}

fn run_reading(
    room: &mut Room,
    reader: &mut TapReader,
    what: &str,
    done: impl Fn(&[TapFrame]) -> bool,
) {
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        room.step();
        reader.drain();
        if done(&reader.seen) {
            return;
        }
        assert!(
            Instant::now() < by,
            "not reached: {what}; {:?}",
            room.media.status()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_tapped_call_copies_every_forwarded_packet_as_it_was_sent() {
    let mut room = Room::open(3, 12, ORPHAN);
    let mut reader = TapReader::connect(&room.media.tap_path());
    tap(&mut room, true);
    run_reading(&mut room, &mut reader, "30 packets of every seat", |seen| {
        (1..=3).all(|s| packets(seen).filter(|p| p.seat == s).count() >= 30)
    });
    assert!(
        matches!(
            reader.seen.first(),
            Some(TapFrame::Hello {
                proto: TAP_PROTO,
                ..
            })
        ),
        "{:?}",
        reader.seen.first()
    );
    for seat in 1..=3u8 {
        let mine: Vec<&TapPacket> = packets(&reader.seen).filter(|p| p.seat == seat).collect();
        assert!(mine.iter().all(|p| p.call == room.call && p.n == mine[0].n));
        assert!(
            mine.windows(2).all(|w| w[1].seq > w[0].seq),
            "seat {seat} out of order"
        );
        assert!(mine
            .windows(2)
            .all(|w| w[1].ts.wrapping_sub(w[0].ts) == 960));
        // The payload is the one the seat sent, byte for byte: media decodes nothing.
        assert!(mine
            .iter()
            .all(|p| p.payload.len() == 60 && p.payload[2] == seat));
        let numbers: Vec<u32> = mine.iter().filter_map(|p| spoken_number(p)).collect();
        assert!(
            numbers.windows(2).all(|w| w[1] == w[0] + 1),
            "seat {seat}: {numbers:?}"
        );
    }
    let status = room.media.status();
    assert_eq!((status.tapped_calls, status.tap_clients), (1, 1));
    assert!(status.tap_copies >= 90);
    assert_eq!(status.tap_drops, 0);
}

#[test]
fn an_untapped_call_is_never_copied_and_tap_off_ends_it_with_closed() {
    let mut room = Room::open(2, 12, ORPHAN);
    let mut reader = TapReader::connect(&room.media.tap_path());
    room.run_until("a second of talk", Duration::from_secs(5), |r| {
        r.peer(1).heard_from(r.peer(2)) >= 50
    });
    reader.drain();
    assert_eq!(packets(&reader.seen).count(), 0, "copied before any tap");
    tap(&mut room, true);
    run_reading(&mut room, &mut reader, "packets once tapped", |seen| {
        packets(seen).count() >= 20
    });
    let off = tap(&mut room, false);
    run_reading(&mut room, &mut reader, "closed after tap off", |seen| {
        seen.iter().any(|f| matches!(f, TapFrame::Closed { .. }))
    });
    let quiet = off + STOP_WITHIN;
    room.run_until("talk well after tap off", Duration::from_secs(5), |r| {
        r.peer(1).heard_from_after(r.peer(2), quiet) >= 25
    });
    reader.drain();
    let closed_at = reader
        .seen
        .iter()
        .position(|f| matches!(f, TapFrame::Closed { .. }))
        .expect("closed");
    assert_eq!(
        packets(&reader.seen[closed_at..]).count(),
        0,
        "copied after the tap went off"
    );
    assert_eq!(room.media.status().tapped_calls, 0);
}

#[test]
fn a_muted_seat_is_never_copied() {
    let mut room = Room::open(2, 12, ORPHAN);
    let mut reader = TapReader::connect(&room.media.tap_path());
    tap(&mut room, true);
    let muted = room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 1,
        muted: true,
    });
    let after = muted + STOP_WITHIN;
    run_reading(
        &mut room,
        &mut reader,
        "seat 2 copied well after the mute",
        |seen| packets(seen).filter(|p| p.seat == 2).count() >= 40,
    );
    let first_after = room
        .peer(1)
        .sent_at
        .iter()
        .position(|at| *at > after)
        .expect("seat 1 kept sending") as u32;
    let leaked: Vec<u32> = packets(&reader.seen)
        .filter(|p| p.seat == 1)
        .filter_map(spoken_number)
        .filter(|n| *n >= first_after)
        .collect();
    assert!(
        leaked.is_empty(),
        "a muted seat's packets were copied: {leaked:?}"
    );
    assert!(room.media.status().muted_drops > 0);
}

#[test]
fn a_packet_over_the_ingress_budget_is_never_copied() {
    let mut room = Room::open(2, 12, ORPHAN);
    let mut reader = TapReader::connect(&room.media.tap_path());
    tap(&mut room, true);
    room.peer_mut(1).speak_sized(1_600);
    run_reading(&mut room, &mut reader, "a second of copies", |seen| {
        packets(seen).count() >= 100
    });
    assert!(packets(&reader.seen).all(|p| p.payload.len() <= 1_500));
    assert!(room.media.status().ingress_drops >= 1);
}

#[test]
fn a_dropped_seat_is_gone_and_a_closed_call_is_closed() {
    let mut room = Room::open(3, 12, ORPHAN);
    let mut reader = TapReader::connect(&room.media.tap_path());
    tap(&mut room, true);
    run_reading(&mut room, &mut reader, "copies", |seen| {
        packets(seen).count() >= 10
    });
    room.send(ToMedia::Drop {
        call: room.call.clone(),
        seat: 3,
    });
    run_reading(&mut room, &mut reader, "gone for seat 3", |seen| {
        seen.iter()
            .any(|f| matches!(f, TapFrame::Gone { seat: 3, .. }))
    });
    room.send(ToMedia::Close {
        call: room.call.clone(),
    });
    run_reading(&mut room, &mut reader, "closed", |seen| {
        seen.iter().any(|f| matches!(f, TapFrame::Closed { .. }))
    });
}

#[test]
fn a_tap_for_a_call_media_does_not_hold_changes_nothing() {
    let mut room = Room::open(2, 12, ORPHAN);
    let mut reader = TapReader::connect(&room.media.tap_path());
    room.send(ToMedia::Tap {
        call: CallId("c-elsewhere".into()),
        on: true,
    });
    room.run_until("a second of talk", Duration::from_secs(5), |r| {
        r.peer(1).heard_from(r.peer(2)) >= 50
    });
    reader.drain();
    assert_eq!(packets(&reader.seen).count(), 0);
    assert_eq!(room.media.status().tapped_calls, 0);
}

#[test]
fn without_a_reader_copies_are_dropped_and_counted_and_forwarding_goes_on() {
    let mut room = Room::open(2, 12, ORPHAN);
    tap(&mut room, true);
    let tapped = Instant::now();
    room.run_until(
        "both hear each other after the tap",
        Duration::from_secs(5),
        |r| r.all_hear_all(tapped, 50),
    );
    let status = room.media.status();
    assert_eq!(status.tap_clients, 0);
    assert!(status.tap_drops >= 100, "{status:?}");
    assert_eq!(status.tap_copies, 0);
}

#[test]
fn a_stalled_reader_never_slows_forwarding() {
    let mut room = Room::open(3, 12, ORPHAN);
    let _stalled = TapReader::stalled(&room.media.tap_path());
    tap(&mut room, true);
    // The loop's worst lag so far, on this machine in this run, before the reader can hold anything:
    // the bound below is this run's, not a fixed figure a loaded machine could pass or fail alone.
    let base = Duration::from_millis(room.media.status().loop_lag_ms);
    // Large packets fill the reader's socket buffer and then media's queue within a few seconds.
    let began = Instant::now();
    let mut next = began;
    while room.media.status().tap_drops == 0 {
        for peer in &mut room.peers {
            peer.pump();
        }
        if Instant::now() >= next {
            next += Duration::from_millis(20);
            for peer in &mut room.peers {
                peer.speak_sized(1_200);
            }
        }
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the stalled reader's queue never filled: {:?}",
            room.media.status()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let full = Instant::now();
    room.run_until(
        "everyone hears everyone with the queue full",
        Duration::from_secs(5),
        |r| r.all_hear_all(full, 50),
    );
    let status = room.media.status();
    // A write that waited on the stalled reader holds the loop for as long as it waits: once for a
    // few hundred milliseconds is enough to show here, against the lag of this same run.
    let lag = Duration::from_millis(status.loop_lag_ms);
    assert!(
        lag <= base.max(QUIET_LAG) + STALL_ALLOWANCE,
        "loop lag {lag:?}, {base:?} before the reader stalled: {status:?}"
    );
    assert_eq!(status.tap_clients, 1);
}

#[test]
fn a_second_reader_is_refused_and_a_new_one_taken_once_the_first_leaves() {
    let mut room = Room::open(2, 12, ORPHAN);
    let mut first = TapReader::connect(&room.media.tap_path());
    run_reading(&mut room, &mut first, "the first reader's hello", |seen| {
        !seen.is_empty()
    });
    let mut second = TapReader::connect(&room.media.tap_path());
    assert!(
        second.closed_within(Duration::from_secs(5)),
        "the second reader was kept"
    );
    assert!(
        second.seen.is_empty(),
        "the refused reader was sent {:?}",
        second.seen
    );
    assert_eq!(room.media.status().tap_refused, 1);
    first.close();
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        let mut next = TapReader::connect(&room.media.tap_path());
        if !next.closed_within(Duration::from_millis(300)) || !next.seen.is_empty() {
            next.drain();
            assert!(matches!(next.seen.first(), Some(TapFrame::Hello { .. })));
            break;
        }
        assert!(Instant::now() < by, "no reader taken after the first left");
    }
}
