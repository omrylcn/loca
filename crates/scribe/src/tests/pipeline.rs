//! A call's seats from packets to utterances, on fixtures: cuts in the right places, at any level, through loss,
//! reordering and DTX; another seat's echo never becomes a line; a left-out seat still gates and says nothing.
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use protocol::media::tap::TapPacket;
use protocol::media::CallId;

use super::speech::{packets, Path, Track};
use crate::call::{FrameCounts, Listened, Spoken};
use crate::stream::{Stream, REORDER};

const START_MS: u64 = 1_766_000_000_000;

fn call() -> CallId {
    CallId("c-test".into())
}

/// Feeds every seat's packets in arrival order, on a virtual clock, stepping every 20 ms; returns what
/// was said and the frame counts.
fn run(listened: &mut Listened, seats: Vec<Vec<TapPacket>>) -> (Vec<Spoken>, FrameCounts) {
    let base = Instant::now();
    let at = |ms: u64| base + Duration::from_millis(ms.saturating_sub(START_MS));
    let mut all: Vec<TapPacket> = seats.into_iter().flatten().collect();
    all.sort_by_key(|p| p.at_ms);
    let end = all.last().map_or(START_MS, |p| p.at_ms) + 3_000;
    let mut counts = FrameCounts::default();
    let mut spoken = Vec::new();
    let mut next = all.into_iter().peekable();
    let mut clock = START_MS;
    while clock <= end {
        while let Some(p) = next.next_if(|p| p.at_ms <= clock) {
            let arrived = at(p.at_ms);
            let seat = listened.seat_for(p.seat, p.n, arrived, &mut counts, &mut spoken);
            seat.stream.push(p, arrived);
        }
        let idle = Duration::from_millis(500) + REORDER;
        listened.step(at(clock), idle, &mut counts, &mut spoken);
        clock += 20;
    }
    listened.finish_all(&mut counts, &mut spoken);
    (spoken, counts)
}

fn three_sentences(seed: u64, level_db: f32) -> Track {
    let mut t = Track::new(seed, level_db);
    t.silence(400)
        .sentence(5)
        .silence(1_200)
        .sentence(3)
        .silence(1_500)
        .sentence(6)
        .silence(800);
    t
}

fn seat(spoken: &[Spoken], seat: u8) -> Vec<&Spoken> {
    spoken.iter().filter(|s| s.seat == seat).collect()
}

#[test]
fn each_sentence_is_one_utterance_at_the_time_it_was_said() {
    let track = three_sentences(1, -26.0);
    let mut listened = Listened::new(1, "tr".into(), START_MS);
    let seat1 = packets(&track.pcm, &call(), 1, 7, START_MS, Path::default(), 1);
    let (spoken, _) = run(&mut listened, vec![seat1]);
    assert_eq!(
        spoken.len(),
        3,
        "{:?}",
        spoken
            .iter()
            .map(|s| (s.utterance.from_ms, s.utterance.to_ms))
            .collect::<Vec<_>>()
    );
    for (s, (from, to)) in spoken.iter().zip(&track.spoken) {
        assert_eq!((s.seat, s.n), (1, 7));
        let (got_from, got_to) = (s.utterance.from_ms - START_MS, s.utterance.to_ms - START_MS);
        assert!(
            got_from.abs_diff(*from) <= 80,
            "starts {got_from} for {from}"
        );
        assert!(got_to.abs_diff(*to) <= 120, "ends {got_to} for {to}");
        // 16 kHz, 16-bit: the voiced span plus at most 200 ms before and 140 ms after.
        let span = (got_to - got_from) as usize * 16;
        assert!(s.utterance.pcm.len() >= span && s.utterance.pcm.len() <= span + 340 * 16);
    }
}

#[test]
fn speech_at_minus_62_dbfs_is_cut_as_speech_at_minus_20_is() {
    let cuts = |level: f32| {
        let mut track = three_sentences(2, level);
        // A room's steady noise, 40 dB under the voice, whatever its level.
        track.add_noise(level - 40.0);
        let mut listened = Listened::new(1, "tr".into(), START_MS);
        let seat1 = packets(&track.pcm, &call(), 1, 1, START_MS, Path::default(), 2);
        let (spoken, _) = run(&mut listened, vec![seat1]);
        spoken
            .iter()
            .map(|s| (s.utterance.from_ms, s.utterance.to_ms))
            .collect::<Vec<_>>()
    };
    let loud = cuts(-20.0);
    let quiet = cuts(-62.0);
    assert_eq!(loud.len(), 3);
    assert_eq!(quiet.len(), 3, "quiet speech lost: {quiet:?}");
    for (l, q) in loud.iter().zip(&quiet) {
        assert!(
            l.0.abs_diff(q.0) <= 60 && l.1.abs_diff(q.1) <= 100,
            "{l:?} {q:?}"
        );
    }
}

#[test]
fn loss_and_reordering_keep_every_sentence_and_fec_rebuilds_single_losses() {
    let track = three_sentences(3, -26.0);
    let mut listened = Listened::new(1, "tr".into(), START_MS);
    let path = Path {
        loss: 0.05,
        reorder: 0.05,
    };
    let seat1 = packets(&track.pcm, &call(), 1, 1, START_MS, path, 3);
    let (spoken, _) = run(&mut listened, vec![seat1]);
    assert_eq!(spoken.len(), 3);
    let counts = listened.stream_counts();
    assert!(counts.fec >= 3, "{counts:?}");
    assert_eq!(
        counts.late, 0,
        "a packet reordered by one was played late: {counts:?}"
    );
}

#[test]
fn another_seats_echo_is_no_utterance_and_back_channels_are_kept() {
    let mut a = Track::new(4, -20.0);
    a.silence(300);
    for _ in 0..7 {
        a.sentence(6).silence(900);
    }
    let mut b = Track::new(5, -24.0);
    // 21 back-channels, three in each of A's sentences.
    for &(from, to) in &a.spoken.clone() {
        let third = (to - from) / 3;
        for k in 0..3 {
            b.until(from + k * third + 150).backchannel();
        }
    }
    b.add_echo(&a.pcm, -30.0, 120);
    assert_eq!(b.spoken.len(), 21);
    let echo_only: Vec<(u64, u64)> = a.spoken.clone();
    let mut listened = Listened::new(1, "tr".into(), START_MS);
    let seat_a = packets(&a.pcm, &call(), 1, 1, START_MS, Path::default(), 4);
    let seat_b = packets(&b.pcm, &call(), 2, 1, START_MS, Path::default(), 5);
    let (spoken, counts) = run(&mut listened, vec![seat_a, seat_b]);
    let on_b = seat(&spoken, 2);
    let overlaps = |u: &Spoken, (from, to): (u64, u64)| {
        let (f, t) = (u.utterance.from_ms - START_MS, u.utterance.to_ms - START_MS);
        f < to && from < t
    };
    let spurious: Vec<(u64, u64)> = on_b
        .iter()
        .filter(|u| !b.spoken.iter().any(|bc| overlaps(u, *bc)))
        .map(|u| (u.utterance.from_ms - START_MS, u.utterance.to_ms - START_MS))
        .collect();
    assert!(
        spurious.is_empty(),
        "echo became lines on seat 2: {spurious:?}"
    );
    let kept = b
        .spoken
        .iter()
        .filter(|bc| on_b.iter().any(|u| overlaps(u, **bc)))
        .count();
    assert!(kept >= 18, "only {kept} of 21 back-channels kept");
    assert!(counts.echo > 0);
    assert_eq!(seat(&spoken, 1).len(), echo_only.len());
}

#[test]
fn a_left_out_seat_says_nothing_and_still_gates_its_echo_on_others() {
    let mut loud = Track::new(6, -18.0);
    loud.silence(300)
        .sentence(5)
        .silence(800)
        .sentence(4)
        .silence(800);
    let mut echo = Track::new(7, -24.0);
    echo.add_echo(&loud.pcm, -28.0, 150);
    let mut listened = Listened::new(1, "tr".into(), START_MS);
    listened.leave_out(BTreeSet::from([1]));
    let seat_loud = packets(&loud.pcm, &call(), 1, 1, START_MS, Path::default(), 6);
    let seat_echo = packets(&echo.pcm, &call(), 2, 1, START_MS, Path::default(), 7);
    let (spoken, _) = run(&mut listened, vec![seat_loud, seat_echo]);
    assert!(
        seat(&spoken, 1).is_empty(),
        "a left-out seat made an utterance"
    );
    assert!(
        seat(&spoken, 2).is_empty(),
        "the left-out seat's echo became seat 2's line"
    );
    assert!(listened
        .seats
        .get(&1)
        .is_none_or(|s| s.cutter.held_samples() == 0));
}

#[test]
fn a_new_occupant_of_a_seat_starts_a_new_stream_and_ends_the_last_ones_words() {
    let mut first = Track::new(8, -24.0);
    first.silence(200).sentence(4);
    let mut second = Track::new(9, -24.0);
    second.silence(200).sentence(4).silence(800);
    let first_len = (first.pcm.len() / 48) as u64;
    let mut listened = Listened::new(1, "tr".into(), START_MS);
    let a = packets(&first.pcm, &call(), 3, 1, START_MS, Path::default(), 8);
    let b = packets(
        &second.pcm,
        &call(),
        3,
        2,
        START_MS + first_len + 40,
        Path::default(),
        9,
    );
    let (spoken, _) = run(&mut listened, vec![a, b]);
    let ns: Vec<u32> = spoken.iter().map(|s| s.n).collect();
    assert_eq!(ns, [1, 2]);
}

fn packet(seq: u64, payload: Vec<u8>) -> TapPacket {
    TapPacket {
        call: call(),
        seat: 1,
        n: 1,
        seq,
        ts: 960 * seq as u32,
        at_ms: START_MS + 20 * seq,
        payload,
    }
}

/// Opus packets of a steady tone: SILK at 16 kHz, FEC on, so every packet carries the one before.
fn tone_packets(count: usize) -> Vec<Vec<u8>> {
    let mut t = Track::new(10, -20.0);
    t.sentence(30);
    packets(&t.pcm, &call(), 1, 1, START_MS, Path::default(), 10)
        .into_iter()
        .take(count)
        .map(|p| p.payload)
        .collect()
}

#[test]
fn one_loss_is_rebuilt_from_fec_a_burst_is_concealed_then_silenced() {
    let payloads = tone_packets(60);
    let base = Instant::now();
    let mut stream = Stream::new(1, base);
    let mut frames = Vec::new();
    for (k, payload) in payloads.into_iter().enumerate() {
        let seq = k as u64 + 1;
        // Lost: 5 alone, 10–12 together, 20–29 together.
        if seq == 5 || (10..=12).contains(&seq) || (20..=29).contains(&seq) {
            continue;
        }
        let now = base + Duration::from_millis(20 * seq);
        stream.push(packet(seq, payload), now);
        stream.drain(Some(now + REORDER), &mut frames);
    }
    stream.finish(&mut frames);
    let c = stream.counts;
    assert_eq!(
        c.fec, 3,
        "one per loss that a next packet could rebuild: {c:?}"
    );
    assert_eq!(c.concealed, 2 + 5, "{c:?}");
    assert_eq!(c.silenced, 4, "{c:?}");
    assert_eq!(frames.len(), 60, "every 20 ms has a frame");
    let times: Vec<u64> = frames.iter().map(|f| f.at_ms).collect();
    assert!(times.windows(2).all(|w| w[1] == w[0] + 20), "{times:?}");
}

#[test]
fn a_packet_waits_60_ms_for_an_earlier_one_and_one_later_than_that_is_late() {
    let payloads = tone_packets(6);
    let base = Instant::now();
    let mut stream = Stream::new(1, base);
    let mut frames = Vec::new();
    let t = |ms: u64| base + Duration::from_millis(ms);
    stream.push(packet(1, payloads[0].clone()), t(0));
    stream.drain(Some(t(60)), &mut frames);
    assert_eq!(frames.len(), 1);
    stream.push(packet(3, payloads[2].clone()), t(70));
    stream.drain(Some(t(80)), &mut frames);
    assert_eq!(frames.len(), 1, "packet 3 waits for 2");
    stream.push(packet(2, payloads[1].clone()), t(100));
    stream.drain(Some(t(101)), &mut frames);
    assert_eq!(frames.len(), 3, "2 came in time; 2 and 3 play");
    stream.push(packet(5, payloads[4].clone()), t(120));
    stream.drain(Some(t(181)), &mut frames);
    assert_eq!(frames.len(), 5, "4 given up after 60 ms, rebuilt from 5");
    stream.push(packet(4, payloads[3].clone()), t(190));
    stream.drain(Some(t(200)), &mut frames);
    assert_eq!(stream.counts.late, 1);
    assert_eq!(stream.counts.fec, 1);
}

#[test]
fn a_dtx_pause_is_silence_marked_made_up_and_keeps_the_time() {
    let payloads = tone_packets(20);
    let base = Instant::now();
    let mut stream = Stream::new(1, base);
    let mut frames = Vec::new();
    for (k, payload) in payloads.into_iter().enumerate() {
        // Packets 1–10, then a 300 ms DTX pause (no packet, no sequence number), then 11–20.
        let k = k as u64;
        let ts_frames = if k < 10 { k } else { k + 15 };
        let p = TapPacket {
            call: call(),
            seat: 1,
            n: 1,
            seq: k + 1,
            ts: 960 * ts_frames as u32,
            at_ms: START_MS + 20 * ts_frames,
            payload,
        };
        stream.push(p, base + Duration::from_millis(20 * ts_frames));
        stream.drain(
            Some(base + Duration::from_millis(20 * ts_frames + 60)),
            &mut frames,
        );
    }
    stream.finish(&mut frames);
    assert_eq!(frames.len(), 35);
    assert_eq!(frames.iter().filter(|f| f.synthetic).count(), 15);
    assert_eq!(frames[10].at_ms, START_MS + 200);
    assert_eq!(frames[25].at_ms, START_MS + 500);
    assert_eq!(stream.counts.concealed + stream.counts.fec, 0);
}
