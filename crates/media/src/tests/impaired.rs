//! A bad path between browsers and media: loss, reordering and duplicates both ways. Forwarding goes on,
//! nothing is delivered twice, RTCP still flows, and media's memory stays flat.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::harness::{Impair, Media, PeerOpts, Room};

const ORPHAN: Duration = Duration::from_secs(300);

fn through(impair: Impair) -> PeerOpts {
    PeerOpts {
        impair,
        ..PeerOpts::default()
    }
}

/// Runs `room` for `secs` seconds and checks every pair heard at least `share` of what was sent after
/// the start, each packet at most once, and media's RTCP sender reports reached the room.
fn holds(room: &mut Room, secs: u64, share: f64) {
    // Under loss a seat's DTLS handshake can finish seconds after its browser began sending: str0m drops
    // that audio ("missing SrtpContext") until its handshake retransmits succeed. The window starts once
    // every seat has heard every other, and how long that took is printed.
    let opened = Instant::now();
    room.run_until(
        "every seat hears every other once",
        Duration::from_secs(30),
        |r| r.all_hear_all(opened, 1),
    );
    eprintln!(
        "every pair heard each other {:?} after the seats connected",
        opened.elapsed()
    );
    let start = Instant::now();
    let run = Duration::from_secs(secs);
    room.run_until("the run", run + Duration::from_secs(5), |_| {
        start.elapsed() >= run
    });
    for me in &room.peers {
        let mut seen = HashSet::new();
        for h in &me.heard {
            assert!(
                seen.insert((h.from, h.number)),
                "seat {} heard {h:?} twice",
                me.seat
            );
        }
        me.assert_slots_right();
        for other in room.peers.iter().filter(|o| o.seat != me.seat) {
            let sent = other
                .sent_at
                .iter()
                .filter(|t| **t > start && **t < start + run)
                .count();
            let heard = me.heard_from_after(other, start);
            assert!(
                heard as f64 >= sent as f64 * share,
                "seat {} heard {heard} of {sent} from seat {}",
                me.seat,
                other.seat
            );
        }
    }
    // str0m marks only the packet right after a sender report, so on a lossy path one client can miss
    // every mark in a few seconds; that RTCP from media flows at all is checked across the room.
    let marked: usize = room
        .peers
        .iter()
        .map(|p| p.heard.iter().filter(|h| h.sender_report).count())
        .sum();
    assert!(marked > 0, "no client got a sender report from media");
    let drops: u64 = room.peers.iter().map(|p| p.path_drops()).sum();
    assert!(drops > 0, "the path dropped nothing");
}

#[test]
fn a_path_dropping_5_percent_reordering_and_duplicating_keeps_the_call() {
    let bad = Impair {
        drop: 0.05,
        duplicate: 0.05,
        reorder: 0.05,
    };
    let mut room = Room::open_with(4, ORPHAN, (0..4).map(|_| through(bad)).collect());
    // About 90 % arrives alone (5 % lost each way); parallel tests on two cores cost a little more.
    holds(&mut room, 8, 0.7);
    assert_eq!(room.media.status().seats_connected, 4);
}

#[test]
fn a_path_that_starts_dropping_20_percent_keeps_forwarding() {
    let bad = Impair {
        drop: 0.2,
        ..Impair::default()
    };
    // The seats connect on a clean path and the loss starts after: at this rate a DTLS handshake now
    // and then runs out of resends ("timeout: handshake") and media drops that seat, which is the
    // handshake's limit and not forwarding's. Connecting under loss is the 5 % test's.
    let mut room = Room::open(3, 12, ORPHAN);
    let opened = Instant::now();
    room.run_until(
        "every seat hears every other once",
        Duration::from_secs(30),
        |r| r.all_hear_all(opened, 1),
    );
    for peer in &mut room.peers {
        peer.impair(bad);
    }
    // About 64 % arrives (20 % lost each way).
    holds(&mut room, 8, 0.45);
}

/// A measured run, outside the gate: `cargo test -p loca-media -- --ignored media_memory`.
#[test]
#[ignore = "a 24-second measured run of the media binary"]
fn media_memory_stays_flat_under_loss_and_reordering() {
    let bad = Impair {
        drop: 0.2,
        duplicate: 0.1,
        reorder: 0.2,
    };
    let media = Media::spawn_binary(300);
    let mut room = Room::open_on(media, 4, (0..4).map(|_| through(bad)).collect());
    let start = Instant::now();
    room.run_until("warm", Duration::from_secs(10), |_| {
        start.elapsed() >= Duration::from_secs(4)
    });
    let (_, warm) = room.media.usage();
    room.run_until("long", Duration::from_secs(30), |_| {
        start.elapsed() >= Duration::from_secs(24)
    });
    let (cpu, later) = room.media.usage();
    eprintln!("media RSS {warm} KiB after 4 s, {later} KiB after 24 s; CPU {cpu:?}");
    assert!(
        later <= warm + 2048,
        "media grew from {warm} KiB to {later} KiB in 20 s"
    );
}
