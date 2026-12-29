//! The shared screen: only the sharer room-server named is forwarded, every viewer starts at a key frame, key frames
//! are asked for sparingly, and the sound comes first.
use std::time::{Duration, Instant};

use protocol::media::{FromMedia, ToMedia, MEDIA_PROTO};

use super::harness::{Media, Peer, PeerOpts, Room, TapReader, Transport};

const ORPHAN: Duration = Duration::from_secs(300);
const SOON: Duration = Duration::from_secs(10);

fn page() -> PeerOpts {
    PeerOpts {
        screen: true,
        ..PeerOpts::default()
    }
}

/// A call of `n` peers whose pages take screens.
fn room_of(n: usize) -> Room {
    Room::open_with(12, ORPHAN, (0..n).map(|_| page()).collect())
}

fn name(room: &mut Room, seat: Option<u8>) -> Instant {
    room.send(ToMedia::Screen {
        call: room.call.clone(),
        seat,
    })
}

/// Names `seat` and lets its page send, as it does once the roster names it.
fn share(room: &mut Room, seat: u8) {
    name(room, Some(seat));
    room.peer_mut(seat).share();
}

fn run_for(room: &mut Room, how_long: Duration) {
    let start = Instant::now();
    room.run_until("the time to pass", how_long + SOON, |_| {
        start.elapsed() >= how_long
    });
}

fn frames(room: &Room, viewer: u8, from: u8) -> usize {
    room.peer(viewer).whole_frames(from)
}

/// Runs until every `(viewer, from, frames)` is there, on paths with room for the screen.
///
/// A machine that keeps media or the peers waiting looks like a full path: the round trip grows, or what is
/// queued grows old. Media then holds that viewer's screen for 4 to 6 s, and twice that when it holds it
/// again. The limit has room for both; a hold without such a stall is a fault.
fn until_frames(room: &mut Room, what: &str, wanted: &[(u8, u8, usize)]) {
    let before = room.media.status().screen_holds;
    let (mut last, mut stalled) = (Instant::now(), Duration::ZERO);
    // One that has its frames is not counted again: counting takes longer the more has come.
    let mut left = wanted.to_vec();
    room.run_until(what, SOON * 4, |r| {
        let now = Instant::now();
        stalled = stalled.max(now - last);
        last = now;
        left.retain(|(viewer, from, n)| frames(r, *viewer, *from) < *n);
        left.is_empty()
    });
    let status = room.media.status();
    let stalled = stalled.max(Duration::from_millis(status.loop_lag_ms));
    assert!(
        status.screen_holds == before || stalled >= Duration::from_millis(100),
        "{what}: held on a free path, the longest stall was {stalled:?}: {status:?}"
    );
}

#[test]
fn a_shared_screen_reaches_every_other_seat_as_one_whole_stream() {
    let mut room = room_of(4);
    share(&mut room, 2);
    until_frames(
        &mut room,
        "every viewer has 20 frames",
        &[(1, 2, 20), (3, 2, 20), (4, 2, 20)],
    );
    for viewer in [1, 3, 4] {
        room.peer(viewer).assert_showable();
    }
    assert!(
        room.peer(2).screen.shown.is_empty(),
        "the sharer was sent its own screen"
    );
    let status = room.media.status();
    assert_eq!((status.screens, status.screen_drops), (1, 0), "{status:?}");
}

#[test]
fn a_seat_without_video_lines_keeps_its_sound_and_is_sent_no_screen() {
    let mut room = Room::open_with(12, ORPHAN, vec![page(), PeerOpts::default(), page()]);
    assert!(
        !room.peer(2).has_screen_lines(),
        "an old page got video lines"
    );
    share(&mut room, 1);
    let start = Instant::now();
    until_frames(&mut room, "the viewer has the screen", &[(3, 1, 20)]);
    room.run_until("all have sound", SOON, |r| r.all_hear_all(start, 50));
    assert!(room.peer(2).screen.shown.is_empty());
}

#[test]
fn only_the_named_sharers_video_goes_on() {
    let mut room = room_of(3);
    for seat in 1..=3 {
        room.peer_mut(seat).share();
    }
    run_for(&mut room, Duration::from_millis(500));
    for viewer in 1..=3 {
        assert!(
            room.peer(viewer).screen.shown.is_empty(),
            "seat {viewer} was sent a screen nobody was named for"
        );
    }
    let dropped = room.media.status().screen_drops;
    assert!(dropped > 0, "media does not count what it drops");
    name(&mut room, Some(1));
    until_frames(&mut room, "the named one arrives", &[(2, 1, 10)]);
    for viewer in 1..=3 {
        let others = room.peer(viewer).screen.shown.iter();
        assert!(others.clone().all(|s| s.from == 1), "seat {viewer}");
    }
    name(&mut room, None);
    run_for(&mut room, Duration::from_millis(200));
    let before = room.peer(2).screen.shown.len();
    run_for(&mut room, Duration::from_millis(500));
    assert_eq!(
        room.peer(2).screen.shown.len(),
        before,
        "it went on after room-server ended it"
    );
}

#[test]
fn who_comes_later_sees_a_screen_that_stands_still_at_once() {
    let mut room = room_of(2);
    name(&mut room, Some(1));
    room.peer_mut(1).share_still();
    until_frames(&mut room, "the first viewer has it", &[(2, 1, 1)]);
    run_for(&mut room, Duration::from_millis(1_200));
    let peer = room.admit_with(3, page());
    room.peers.push(peer);
    room.run_until("the late one connected", SOON, |r| r.peer(3).connected);
    // Nothing of a still screen comes unasked: without the ask it would never arrive.
    until_frames(&mut room, "the late one has it", &[(3, 1, 1)]);
    room.peer(3).assert_showable();
}

#[test]
fn a_screen_changing_hands_goes_on_as_one_stream_from_a_key_frame() {
    let mut room = room_of(3);
    share(&mut room, 1);
    until_frames(&mut room, "the first screen", &[(3, 1, 5)]);
    room.peer_mut(1).stop_sharing();
    name(&mut room, None);
    share(&mut room, 2);
    until_frames(&mut room, "the second screen", &[(3, 2, 5)]);
    room.peer(3).assert_showable();
}

#[test]
fn a_dropped_sharers_seat_is_not_the_sharer_for_who_comes_next() {
    let mut room = room_of(3);
    share(&mut room, 1);
    until_frames(&mut room, "the screen", &[(2, 1, 5)]);
    room.replace(1, page());
    room.run_until("the seat's next person connected", SOON, |r| {
        r.peer(1).connected
    });
    assert_eq!(room.media.status().screens, 0);
    let before = room.peer(2).screen.shown.len();
    room.peer_mut(1).share();
    run_for(&mut room, Duration::from_millis(500));
    assert_eq!(room.peer(2).screen.shown.len(), before);
}

#[test]
fn a_sharer_that_reconnects_is_still_the_sharer() {
    let mut room = room_of(2);
    share(&mut room, 1);
    until_frames(&mut room, "the screen", &[(2, 1, 5)]);
    // Media lost the connection and room-server admits the same seat again, with no drop between.
    room.peers.retain(|p| p.seat != 1);
    let mut again = room.admit_with(1, page());
    again.share();
    room.peers.push(again);
    let before = frames(&room, 2, 1);
    until_frames(&mut room, "the screen again", &[(2, 1, before + 10)]);
}

#[test]
fn viewers_asking_for_key_frames_reach_the_sharer_sparingly() {
    let mut room = room_of(3);
    share(&mut room, 1);
    until_frames(&mut room, "the screen", &[(2, 1, 5), (3, 1, 5)]);
    let start = Instant::now();
    let before = room.peer(1).screen.key_asks.len();
    for _ in 0..70 {
        room.peer_mut(2).ask_for_key();
        room.peer_mut(3).ask_for_key();
        run_for(&mut room, Duration::from_millis(50));
    }
    let asked = room.peer(1).screen.key_asks.len() - before;
    // One in three seconds, by the time this run really took, and the one that was waiting.
    let most = start.elapsed().as_secs() as usize / 3 + 2;
    assert!(
        (1..=most).contains(&asked),
        "{asked} key frames asked of the sharer, at most {most} due"
    );
}

#[test]
fn a_muted_sharers_screen_goes_on_and_its_sound_does_not() {
    let mut room = room_of(2);
    share(&mut room, 1);
    room.send(ToMedia::Muted {
        call: room.call.clone(),
        seat: 1,
        muted: true,
    });
    run_for(&mut room, Duration::from_millis(200));
    let (muted, seen) = (Instant::now(), frames(&room, 2, 1));
    until_frames(&mut room, "the screen goes on", &[(2, 1, seen + 10)]);
    let me = room.peer(2);
    assert_eq!(me.heard_from_after(room.peer(1), muted), 0);
}

#[test]
fn a_tapped_calls_screen_never_reaches_the_transcriber() {
    let mut room = room_of(2);
    let mut reader = TapReader::connect(&room.media.tap_path());
    room.send(ToMedia::Tap {
        call: room.call.clone(),
        on: true,
    });
    share(&mut room, 1);
    until_frames(&mut room, "the screen", &[(2, 1, 10)]);
    reader.drain();
    let packets = reader.seen.iter().filter_map(|f| match f {
        protocol::media::tap::TapFrame::Packet(p) => Some(p),
        _ => None,
    });
    let spoken = packets.filter(|p| p.payload.starts_with(b"LM")).count();
    let all = reader
        .seen
        .iter()
        .filter(|f| matches!(f, protocol::media::tap::TapFrame::Packet(_)))
        .count();
    assert!(spoken > 10, "nothing was tapped");
    assert_eq!(all, spoken, "something other than sound was tapped");
}

/// The share of what `from` said in the window that `me` heard.
fn heard_share(me: &Peer, from: &Peer, start: Instant, end: Instant) -> f64 {
    let sent = from
        .sent_at
        .iter()
        .filter(|t| **t > start && **t < end)
        .count();
    let heard = me
        .heard
        .iter()
        .filter(|h| h.from == from.seat)
        .filter(|h| {
            let at = from.sent_at[h.number as usize];
            at > start && at < end
        })
        .count();
    heard as f64 / sent.max(1) as f64
}

/// What room-server was told of `seat`'s picture standing still for its path, in order.
fn pauses(room: &Room, seat: u8) -> Vec<bool> {
    let told = room.frames.iter().filter_map(|frame| match frame {
        FromMedia::ScreenPaused {
            seat: of, paused, ..
        } if *of == seat => Some(*paused),
        _ => None,
    });
    told.collect()
}

#[test]
fn a_viewer_whose_line_is_too_narrow_for_the_screen_keeps_the_sound() {
    let mut room = room_of(4);
    // Under half of what the screen takes, three voices easily; its queue holds a third of a second.
    room.peer_mut(4)
        .narrow(130_000.0, Duration::from_millis(330));
    share(&mut room, 1);
    let shared = Instant::now();
    room.run_until("the lane is held", SOON, |r| pauses(r, 4) == [true]);
    let held = Instant::now();
    run_for(&mut room, Duration::from_secs(12));
    let end = Instant::now() - Duration::from_secs(1);
    let me = room.peer(4);
    let lost = me.line.as_ref().map(|l| l.lost);
    assert!(lost > Some(50), "the line was never full: {lost:?}");
    let status = room.media.status();
    for from in 1..=3 {
        let share = heard_share(me, room.peer(from), held, end);
        assert!(
            share > 0.9,
            "seat 4 heard {:.0} % of seat {from}; {status:?}",
            share * 100.0
        );
    }
    // Held again after every trial, and told each time.
    let told = pauses(&room, 4);
    assert!(told.len() >= 3, "{told:?}");
    assert!(told.windows(2).all(|two| two[0] != two[1]), "{told:?}");
    // Everyone else has all of both, and is told of no pause.
    let sent = room.peer(1).screens_sent();
    for viewer in [2, 3] {
        room.peer(viewer).assert_showable();
        let share = heard_share(room.peer(viewer), room.peer(1), shared, end);
        assert!(share > 0.98, "seat {viewer} heard {share}");
        let seen = frames(&room, viewer, 1);
        assert!(seen * 10 >= sent * 9, "seat {viewer}: {seen} of {sent}");
        assert!(pauses(&room, viewer).is_empty());
    }
}

#[test]
fn a_room_server_that_comes_back_hears_how_every_picture_stands() {
    let mut room = room_of(3);
    room.peer_mut(3)
        .narrow(130_000.0, Duration::from_millis(330));
    share(&mut room, 1);
    room.run_until("the lane is held", SOON, |r| pauses(r, 3) == [true]);
    // One from before screens is told nothing of them: it would take the word for a broken frame.
    for proto in [MEDIA_PROTO - 1, MEDIA_PROTO] {
        room.control.close();
        let by = Instant::now() + SOON;
        room.control = loop {
            let mut next = room.media.connect(proto);
            if next.next(by).is_some() {
                break next;
            }
        };
        room.frames.clear();
        if proto == MEDIA_PROTO {
            room.run_until("how they stand", SOON, |r| {
                pauses(r, 2) == [false] && !pauses(r, 3).is_empty()
            });
        } else {
            run_for(&mut room, Duration::from_secs(1));
            assert!([1, 2, 3].iter().all(|s| pauses(&room, *s).is_empty()));
        }
    }
}

#[test]
fn a_key_frame_lets_the_sound_through() {
    let mut room = room_of(4);
    share(&mut room, 1);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        // A key frame twice a second: many times what a screen makes.
        room.peer_mut(1).share();
        run_for(&mut room, Duration::from_millis(500));
    }
    let me = room.peer(4);
    let spoken = me.heard.iter().map(|h| (h.at, None));
    let shown = me.screen.shown.iter().map(|s| (s.at, Some(s.key)));
    let mut came: Vec<(Instant, Option<bool>)> = spoken.chain(shown).collect();
    came.sort_by_key(|(at, _)| *at);
    // Rows of the screen's packets with no sound between them. A key frame has 90; at the lane's pace the
    // three voices speak a dozen times while it goes, whatever the machine's own speed.
    let keys = me.screen.shown.iter().filter(|s| s.key).count();
    let rows = came
        .split(|(_, screen)| screen.is_none())
        .filter(|row| row.len() >= 60)
        .count();
    assert!(keys >= 6, "too few key frames came: {keys}");
    assert!(
        rows * 2 < keys,
        "{rows} of {keys} key frames went out ahead of the sound"
    );
}

#[test]
fn a_viewer_on_a_narrow_tcp_line_hears_the_sound_beside_the_screen() {
    let tcp = PeerOpts {
        transport: Transport::Tcp,
        ..page()
    };
    let mut room = Room::open_with(12, ORPHAN, vec![page(), page(), tcp]);
    // Under half of what the screen takes. Nothing is lost on it: what does not fit waits.
    room.peer_mut(3).narrow(130_000.0, Duration::ZERO);
    share(&mut room, 1);
    let start = Instant::now();
    room.run_until("the lane is held", Duration::from_secs(20), |r| {
        pauses(r, 3) == [true]
    });
    run_for(&mut room, Duration::from_secs(2));
    let (me, speaker) = (room.peer(3), room.peer(2));
    // How much of the screen went ahead of each word: what stood in its way, whatever the machine's own speed.
    let ahead = me.heard.iter().filter(|h| h.from == speaker.seat).map(|h| {
        let sent = speaker.sent_at[h.number as usize];
        let before = me.screen.shown.iter();
        let before = before.filter(|s| s.at > sent && s.at <= h.at).count();
        (before, sent > start)
    });
    let ahead: Vec<usize> = ahead.filter(|(_, late)| *late).map(|(n, _)| n).collect();
    let most = ahead.iter().max().expect("a word heard");
    assert!(ahead.len() > 50, "too little heard: {}", ahead.len());
    assert!(
        *most < 100,
        "{most} packets of the screen went ahead of a word; {:?}",
        room.media.status()
    );
}

#[test]
fn a_screen_is_sent_and_watched_over_ice_tcp() {
    let tcp = PeerOpts {
        transport: Transport::Tcp,
        ..page()
    };
    let other = PeerOpts {
        transport: Transport::Tcp,
        ..page()
    };
    let mut room = Room::open_with(12, ORPHAN, vec![tcp, other, page()]);
    share(&mut room, 1);
    until_frames(&mut room, "both viewers have it", &[(2, 1, 20), (3, 1, 20)]);
    room.peer(2).assert_showable();
    room.peer(3).assert_showable();
}

/// A measured run, outside the gate; needs the release binary (`cargo build --release -p loca-media`).
#[test]
#[ignore = "a measured load run of about a minute; run in release"]
fn what_a_screen_costs_a_meeting_of_twelve() {
    println!("screen | media CPU | to viewers Mbit/s | frames whole | sound heard | sound p99 ms");
    for sharing in [false, true] {
        let media = Media::spawn_binary(300);
        let mut room = Room::open_on(media, 12, (0..12).map(|_| page()).collect());
        if sharing {
            share(&mut room, 1);
        }
        run_for(&mut room, Duration::from_secs(2));
        let ((cpu0, _), start) = (room.media.usage(), Instant::now());
        run_for(&mut room, Duration::from_secs(20));
        let ((cpu1, rss), end) = (room.media.usage(), Instant::now());
        let secs = (end - start).as_secs_f64();
        let (mut shown, mut heard, mut waits) = (0, Vec::new(), Vec::new());
        for me in room.peers.iter().filter(|p| p.seat != 1) {
            shown += me.screen.shown.iter().filter(|s| s.at > start).count();
            for from in room.peers.iter().filter(|p| p.seat != me.seat) {
                heard.push(heard_share(
                    me,
                    from,
                    start,
                    end - Duration::from_millis(200),
                ));
            }
            waits.extend(me.heard.iter().filter(|h| h.at > start).map(|h| {
                h.at.saturating_duration_since(room.peer(h.from).sent_at[h.number as usize])
            }));
        }
        waits.sort_unstable();
        let whole: Vec<usize> = (2..=12).map(|v| frames(&room, v, 1)).collect();
        println!(
            "{sharing} | {:.0} % | {:.1} | {}..{} | {:.2} % | {:.1} (RSS {:.1} MB)",
            (cpu1 - cpu0).as_secs_f64() / secs * 100.0,
            shown as f64 * 1_100.0 * 8.0 / 1e6 / secs,
            whole.iter().min().unwrap_or(&0),
            whole.iter().max().unwrap_or(&0),
            heard.iter().sum::<f64>() / heard.len() as f64 * 100.0,
            waits[waits.len() * 99 / 100].as_secs_f64() * 1000.0,
            rss as f64 / 1024.0
        );
    }
}
