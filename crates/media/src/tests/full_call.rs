//! A full call of twelve: all 132 slot streams flow, and a slot stays one continuous stream while seats
//! are taken over again and again, across the 16-bit sequence and 32-bit timestamp wraps.
use std::time::{Duration, Instant};

use protocol::media::MAX_CAP;

use super::harness::{Heard, Peer, PeerOpts, Room, UNITS_PER_PACKET};

const ORPHAN: Duration = Duration::from_secs(300);

/// Options for a client whose first packets cross both wraps: its sequence passes 65535 after 36
/// packets and its timestamp passes `u32::MAX` after 20.
fn near_wraps() -> PeerOpts {
    PeerOpts {
        seq_start: 65_500,
        ts_start: u32::MAX - 20 * UNITS_PER_PACKET as u32 + 1,
        ..PeerOpts::default()
    }
}

/// What the receivers did not hear, over every slot one test checked.
#[derive(Default)]
struct Breaks {
    packets: u64,
    /// Packets missing within one sender's run: the same gap in its number, the sequence and the time.
    lost: u64,
    /// Sequence numbers skipped where a slot changed sender.
    at_changes: u64,
}

/// Checks one slot's packets as one receiver heard them: the sequence goes up by one for each packet
/// sent, and the media time by one packet's worth within a sender and forward at each change of sender.
/// Returns how many changes of sender the slot carried; what it did not hear goes into `breaks`.
///
/// The peers and media speak real UDP on loopback, and a machine starved of CPU loses packets when a
/// socket's buffer fills. A packet lost within a sender leaves a gap the same size in the sequence, the
/// sender's number and the media time, so such a gap is held to that equality, which a renumbering fault
/// breaks. `assert_only_the_network_lost` then decides whether what was lost is the sockets' doing.
fn assert_continuous(receiver: u8, slot: usize, heard: &[Heard], breaks: &mut Breaks) -> usize {
    let mut changes = 0;
    breaks.packets += heard.len() as u64;
    for pair in heard.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let at = format!("receiver {receiver} slot {slot}: {a:?} then {b:?}");
        assert!(b.seq > a.seq, "sequence went back at {at}");
        if b.number > a.number {
            let sent = u64::from(b.number - a.number);
            assert_eq!(
                b.seq - a.seq,
                sent,
                "sequence broken within a sender at {at}"
            );
            assert_eq!(
                b.time - a.time,
                sent * UNITS_PER_PACKET,
                "time broken within a sender at {at}"
            );
            breaks.lost += sent - 1;
        } else {
            assert!(b.number < a.number, "a sender's packet came twice at {at}");
            assert!(
                b.time >= a.time + UNITS_PER_PACKET,
                "time went back at a change of sender: {at}"
            );
            breaks.at_changes += b.seq - a.seq - 1;
            changes += 1;
        }
    }
    changes
}

/// Media dropped nothing itself (its counters say so; a failed UDP receive is media's own, never the
/// network's loss: its socket is unconnected, so Linux reports it no ICMP error), a change of sender
/// left at most one hole over the whole test (a fault at the handover leaves one at every change), and
/// the sockets lost at most one packet in fifty (a stall of a few hundred ms on a loaded machine).
fn assert_only_the_network_lost(room: &Room, breaks: &Breaks) {
    let status = room.media.status();
    assert_eq!(
        (
            status.slot_misses,
            status.ingress_drops,
            status.muted_drops,
            status.panics,
            status.receive_errors
        ),
        (0, 0, 0, 0, 0),
        "media dropped packets itself: {status:?}"
    );
    assert!(
        breaks.at_changes <= 1,
        "changes of sender skipped {} sequence numbers",
        breaks.at_changes
    );
    assert!(
        breaks.lost * 50 <= breaks.packets,
        "the receivers lost {} of {} packets; media: {status:?}",
        breaks.lost,
        breaks.packets
    );
}

#[test]
fn twelve_seats_fill_all_132_slot_streams() {
    let mut room = Room::open(MAX_CAP, MAX_CAP, ORPHAN);
    let start = Instant::now();
    room.run_until(
        "all 132 slot streams carry 10 packets",
        Duration::from_secs(30),
        |r| r.all_hear_all(start, 10),
    );
    let mut streams = 0;
    let mut breaks = Breaks::default();
    for peer in &room.peers {
        peer.assert_slots_right();
        let slots = peer.by_slot();
        assert_eq!(
            slots.len(),
            usize::from(MAX_CAP) - 1,
            "seat {} hears on every slot",
            peer.seat
        );
        for (slot, heard) in &slots {
            assert_continuous(peer.seat, *slot, heard, &mut breaks);
        }
        streams += slots.len();
    }
    assert_eq!(streams, 132);
    assert_only_the_network_lost(&room, &breaks);
    let status = room.media.status();
    assert_eq!(
        (status.seats, status.seats_connected, status.slot_misses),
        (12, 12, 0)
    );
}

#[test]
fn slots_stay_continuous_while_seats_are_taken_over_across_both_wraps() {
    let peers = (1..=MAX_CAP).map(|_| near_wraps()).collect();
    let mut room = Room::open_with(MAX_CAP, ORPHAN, peers);
    let start = Instant::now();
    room.run_until("everyone hears everyone", Duration::from_secs(30), |r| {
        r.all_hear_all(start, 5)
    });
    let rounds: u8 = 24;
    let taken = |round: u8| round % MAX_CAP + 1;
    for round in 0..rounds {
        let seat = taken(round);
        room.replace(seat, near_wraps());
        let after = Instant::now();
        let what = format!("round {round}: everyone hears the new seat {seat}");
        room.run_until(&what, Duration::from_secs(20), |r| r.all_hear_all(after, 3));
    }
    let mut changes = 0;
    let mut expected = 0;
    let mut breaks = Breaks::default();
    for peer in &room.peers {
        peer.assert_slots_right();
        for (slot, heard) in peer.by_slot() {
            changes += assert_continuous(peer.seat, slot, &heard, &mut breaks);
        }
        let joined = (0..rounds).rev().find(|r| taken(*r) == peer.seat);
        let later = (0..rounds).filter(|r| joined.is_none_or(|j| *r > j));
        expected += later.filter(|r| taken(*r) != peer.seat).count();
    }
    assert_eq!(
        changes, expected,
        "every takeover a seat lived through is one checked change"
    );
    assert!(changes >= 60);
    assert_only_the_network_lost(&room, &breaks);
}

#[test]
fn every_slot_crosses_both_wraps_of_its_own_counters_without_a_break() {
    let mut room = Room::open(3, 3, ORPHAN);
    let start = Instant::now();
    room.run_until(
        "every slot carries 80 packets",
        Duration::from_secs(15),
        |r| r.all_hear_all(start, 80),
    );
    let mut breaks = Breaks::default();
    for peer in &room.peers {
        for (slot, heard) in peer.by_slot() {
            assert_continuous(peer.seat, slot, &heard, &mut breaks);
            let (first, last) = (heard[0], heard[heard.len() - 1]);
            let at = format!("receiver {} slot {slot}: {first:?} .. {last:?}", peer.seat);
            assert!(
                first.seq >> 16 != last.seq >> 16,
                "the sequence never wrapped at {at}"
            );
            assert!(
                first.time >> 32 != last.time >> 32,
                "the timestamp never wrapped at {at}"
            );
        }
    }
    assert_only_the_network_lost(&room, &breaks);
}

#[test]
fn a_new_occupant_starting_past_the_wrap_continues_the_slot() {
    let mut room = Room::open(3, 3, ORPHAN);
    let start = Instant::now();
    room.run_until("all hear all", Duration::from_secs(10), |r| {
        r.all_hear_all(start, 10)
    });
    room.replace(1, near_wraps());
    let after = Instant::now();
    room.run_until(
        "the new seat 1 is heard 60 times",
        Duration::from_secs(10),
        |r| r.all_hear_all(after, 60),
    );
    let mut breaks = Breaks::default();
    for peer in room.peers.iter().filter(|p| p.seat != 1) {
        let slots = peer.by_slot();
        let changes = assert_continuous(peer.seat, 0, &slots[&0], &mut breaks);
        assert_eq!(changes, 1, "seat {} heard one change on slot 0", peer.seat);
    }
    assert_eq!(
        breaks.at_changes, 0,
        "the new occupant continues the slot at +1"
    );
    assert_only_the_network_lost(&room, &breaks);
    let check = |p: &Peer| p.heard.iter().filter(|h| h.from == 1).count();
    assert!(room
        .peers
        .iter()
        .filter(|p| p.seat != 1)
        .all(|p| check(p) > 60));
}
