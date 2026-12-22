//! Scribe as room-server and media see it: said lines with seat, occupant and time; a left-out seat never at the
//! endpoint; back-pressure, a busy, failing or missing endpoint and a lost tap as gaps; stop and a lost
//! room-server dropping what waits.
use std::time::{Duration, Instant};

use protocol::media::tap::{TapFrame, TapPacket};
use protocol::media::CallId;
use protocol::scribe::{FromScribe, GapWhy, SttState, ToScribe};

use super::bench::{gaps, said, Scribe};
use super::fake_stt::{FakeStt, Reply};
use super::speech::{packets, Path, Track};
use crate::engine::now_ms;

fn call() -> CallId {
    CallId("c-7f3a".into())
}

/// `sentences` sentences of one seat, 1.2 s apart, as packets that started `ago_ms` before now.
fn speech(seed: u64, sentences: usize, seat: u8, n: u32, start_ms: u64) -> (Vec<TapPacket>, Track) {
    let mut t = Track::new(seed, -24.0);
    t.silence(300);
    for _ in 0..sentences {
        t.sentence(4).silence(1_200);
    }
    (
        packets(&t.pcm, &call(), seat, n, start_ms, Path::default(), seed),
        t,
    )
}

fn wait_up(rs: &mut super::bench::RoomServer) {
    rs.until("the engine up", Duration::from_secs(5), |seen| {
        seen.iter().any(|f| {
            matches!(
                f,
                FromScribe::Stt {
                    state: SttState::Up
                }
            )
        })
    });
}

#[test]
fn a_seat_s_sentences_come_back_as_said_with_seat_occupant_and_time() {
    let stt = FakeStt::start(|i, _| Reply::text(&format!("cümle {i}")));
    let scribe = Scribe::start(&stt.url, Some("anahtar-parca-1"));
    let (mut rs, hello) = scribe.room_server();
    assert!(
        matches!(&hello, FromScribe::Hello { calls, engine, .. } if calls.is_empty() && engine == "balbal")
    );
    wait_up(&mut rs);
    rs.listen(&call(), &[], &["Ali", "Deniz", "🙂 smile", "backend"]);
    let mut media = scribe.media();
    let start = now_ms() - 20_000;
    let (one, track) = speech(1, 2, 1, 41, start);
    let (two, _) = speech(2, 1, 2, 7, start);
    media.play(&one, Duration::ZERO);
    media.play(&two, Duration::ZERO);
    rs.until("three lines", Duration::from_secs(10), |seen| {
        said(seen).len() == 3
    });
    let lines = said(&rs.seen);
    let mut by_seat: Vec<(u8, u32)> = lines.iter().map(|l| (l.0, l.1)).collect();
    by_seat.sort();
    assert_eq!(by_seat, [(1, 41), (1, 41), (2, 7)]);
    let mut seat1: Vec<(u64, u64)> = lines
        .iter()
        .filter(|l| l.0 == 1)
        .map(|l| (l.2, l.3))
        .collect();
    seat1.sort();
    for ((from, to), (t_from, t_to)) in seat1.iter().zip(&track.spoken) {
        assert!((from - start).abs_diff(*t_from) <= 80, "{from} vs {t_from}");
        assert!((to - start).abs_diff(*t_to) <= 120, "{to} vs {t_to}");
    }
    assert!(lines.iter().all(|l| l.4.starts_with("cümle ")));
    let seen = stt.seen();
    assert_eq!(seen.len(), 3);
    for s in &seen {
        assert_eq!(
            (
                s.model.as_str(),
                s.language.as_str(),
                s.deadline_ms.as_str()
            ),
            ("balbal", "tr", "3000")
        );
        assert_eq!(
            s.hotwords,
            ["Ali", "Deniz", "backend"],
            "a name voxserve refuses is left out"
        );
        assert_eq!(s.rate, 16_000);
        assert!(s.samples > 16_000, "{}", s.samples);
        assert_eq!(s.authorization.as_deref(), Some("Bearer anahtar-parca-1"));
    }
    let status = scribe.status();
    assert_eq!((status.said, status.utterances, status.calls), (3, 3, 1));
}

#[test]
fn a_left_out_seat_never_reaches_the_endpoint() {
    let stt = FakeStt::start(|_, _| Reply::text("metin"));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[2], &[]);
    let mut media = scribe.media();
    let start = now_ms() - 20_000;
    let (one, _) = speech(3, 2, 1, 1, start);
    let (two, _) = speech(4, 3, 2, 1, start);
    media.play(&two, Duration::ZERO);
    media.play(&one, Duration::ZERO);
    rs.until("seat 1's two lines", Duration::from_secs(10), |seen| {
        said(seen).len() == 2
    });
    rs.soak(Duration::from_millis(1_500));
    assert!(said(&rs.seen).iter().all(|l| l.0 == 1));
    assert!(gaps(&rs.seen).iter().all(|g| g.0 != Some(2)));
    assert_eq!(stt.seen().len(), 2, "only seat 1's utterances were sent");
    assert!(stt.seen().iter().all(|s| s.authorization.is_none()));
}

/// Review 2a: a `listen` scribe cannot apply (here, 51 names) may have carried a seat to leave
/// out; the call stops instead of going on with the old `out`, and nothing more reaches the
/// endpoint until a valid `listen`.
#[test]
fn a_listen_that_cannot_be_applied_stops_its_call() {
    let stt = FakeStt::start(|_, _| Reply::text("metin"));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &[]);
    scribe.wait_status("listening", Duration::from_secs(5), |s| s.calls == 1);
    let names: Vec<String> = (0..51).map(|i| format!("ad{i}")).collect();
    rs.send(&ToScribe::Listen {
        call: call(),
        ask: 1,
        out: vec![2],
        hotwords: names,
        lang: None,
    });
    scribe.wait_status("the call stopped", Duration::from_secs(5), |s| s.calls == 0);
    let mut media = scribe.media();
    let (two, _) = speech(7, 2, 2, 1, now_ms() - 20_000);
    media.play(&two, Duration::ZERO);
    rs.soak(Duration::from_millis(2_000));
    assert!(stt.seen().is_empty(), "nothing of seat 2 was sent");
    assert!(said(&rs.seen).is_empty());
}

#[test]
fn a_seat_left_out_while_it_waits_is_never_sent() {
    // One slow request holds both workers' turn so the rest wait in the queue.
    let stt = FakeStt::start(|_, _| Reply::text("metin").after(Duration::from_millis(800)));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &[]);
    let mut media = scribe.media();
    let start = now_ms() - 30_000;
    let (one, _) = speech(5, 2, 1, 1, start);
    let (two, _) = speech(6, 4, 2, 1, start);
    media.play(&one, Duration::ZERO);
    media.play(&two, Duration::ZERO);
    scribe.wait_status("all six cut", Duration::from_secs(10), |s| {
        s.utterances == 6
    });
    rs.listen(&call(), &[2], &[]);
    rs.soak(Duration::from_secs(3));
    let sent = stt.seen().len();
    assert!(
        sent <= 4,
        "{sent} sent: at most the two in flight then and seat 1's"
    );
    assert!(said(&rs.seen).len() <= 4);
    assert!(scribe.status().dropped >= 2);
}

/// MEET-9: scribe confirms a seat left out only once nothing of it can reach the endpoint from then on:
/// its utterances waiting in the queue are dropped, the answers of those already at the endpoint are
/// dropped when they come, and nothing of it is sent after the confirmation.
#[test]
fn a_seat_is_confirmed_left_out_only_with_its_waiting_and_answering_utterances_dropped() {
    // Slow answers: two utterances at the endpoint, the rest waiting in the queue.
    let stt = FakeStt::start(|_, _| Reply::text("metin").after(Duration::from_secs(3)));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    assert_eq!(
        rs.listen_confirmed(&call(), 1, &[]),
        FromScribe::Listening {
            call: call(),
            ask: 1,
            out: vec![]
        }
    );
    let mut media = scribe.media();
    let (two, _) = speech(6, 4, 2, 1, now_ms() - 30_000);
    media.play(&two, Duration::ZERO);
    scribe.wait_status(
        "two at the endpoint, two waiting",
        Duration::from_secs(10),
        |s| s.in_flight == 2 && s.queued == 2,
    );
    let waits = Instant::now() + Duration::from_secs(2);
    while stt.seen().len() < 2 {
        assert!(Instant::now() < waits, "the two never reached the endpoint");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        rs.listen_confirmed(&call(), 2, &[2]),
        FromScribe::Listening {
            call: call(),
            ask: 2,
            out: vec![2]
        }
    );
    let confirmed_at = rs.seen.len();
    let reached = stt.seen().len();
    assert_eq!(reached, 2, "only what was at the endpoint before");
    // The two at the endpoint answer within 3 s; seat 2 speaks again meanwhile.
    let (more, _) = speech(7, 1, 2, 1, now_ms() - 5_000);
    media.play(&more, Duration::ZERO);
    rs.soak(Duration::from_secs(4));
    assert_eq!(
        stt.seen().len(),
        reached,
        "nothing of a seat confirmed left out reaches the endpoint"
    );
    assert!(
        said(&rs.seen[confirmed_at..]).is_empty() && gaps(&rs.seen[confirmed_at..]).is_empty(),
        "nothing of it comes back: {:?}",
        &rs.seen[confirmed_at..]
    );
    let status = scribe.status();
    assert_eq!((status.queued, status.in_flight), (0, 0));
    assert!(status.dropped >= 4, "{status:?}");
    // A stop is confirmed as stopped.
    rs.send(&ToScribe::Stop {
        call: call(),
        ask: 3,
    });
    assert_eq!(
        rs.confirmation(3),
        FromScribe::Stopped {
            call: call(),
            ask: 3
        }
    );
}

#[test]
fn a_full_queue_turns_the_oldest_into_a_busy_gap_and_two_run_at_most() {
    let stt = FakeStt::start(|_, _| Reply::text("metin").after(Duration::from_millis(1_500)));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &[]);
    let mut media = scribe.media();
    let start = now_ms() - 60_000;
    for seat in 1..=6u8 {
        let (p, _) = speech(10 + u64::from(seat), 2, seat, 1, start);
        media.play(&p, Duration::ZERO);
    }
    scribe.wait_status("twelve cut", Duration::from_secs(10), |s| {
        s.utterances == 12
    });
    rs.until(
        "every utterance a line or a gap",
        Duration::from_secs(20),
        |seen| said(seen).len() + gaps(seen).len() == 12,
    );
    // Two at the endpoint, at most 8 or 10 s of audio waiting, the oldest of the rest turned away.
    let busy = gaps(&rs.seen)
        .iter()
        .filter(|g| g.1 == GapWhy::Busy)
        .count();
    assert!(busy >= 2, "{busy} busy gaps");
    assert!(said(&rs.seen).len() >= 3, "{:?}", said(&rs.seen));
    assert!(stt.most_at_once() <= 2, "{} at once", stt.most_at_once());
    assert!(rs.seen.iter().any(|f| matches!(
        f,
        FromScribe::Stt {
            state: SttState::Busy
        }
    )));
}

#[test]
fn a_429_is_tried_once_more_when_its_retry_after_fits_and_is_a_gap_when_not() {
    let stt = FakeStt::start(|i, _| match i {
        0 => Reply::status(429, r#"{"error":{"code":"busy"}}"#).header("Retry-After", "1"),
        1 => Reply::text("ikinci denemede"),
        _ => Reply::status(429, r#"{"error":{"code":"busy"}}"#).header("Retry-After", "9"),
    });
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &[]);
    let mut media = scribe.media();
    let (p, _) = speech(20, 1, 1, 1, now_ms() - 10_000);
    media.play(&p, Duration::ZERO);
    rs.until(
        "the line after one retry",
        Duration::from_secs(10),
        |seen| said(seen).len() == 1,
    );
    assert_eq!(stt.seen().len(), 2);
    // A new occupant of the seat: a stream of its own, numbered from the start again.
    let (p, _) = speech(21, 1, 1, 2, now_ms() - 5_000);
    media.play(&p, Duration::ZERO);
    rs.until("a busy gap", Duration::from_secs(10), |seen| {
        !gaps(seen).is_empty()
    });
    assert_eq!(gaps(&rs.seen), [(Some(1), GapWhy::Busy)]);
    assert_eq!(
        stt.seen().len(),
        3,
        "a retry-after past the deadline is not waited for"
    );
}

#[test]
fn a_failing_endpoint_is_a_down_gap_and_the_state_follows_its_health() {
    let stt = FakeStt::start(|_, _| Reply::status(500, r#"{"error":{"code":"adapter_error"}}"#));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &[]);
    let mut media = scribe.media();
    let (p, _) = speech(30, 1, 1, 1, now_ms() - 10_000);
    media.play(&p, Duration::ZERO);
    rs.until("a down gap", Duration::from_secs(10), |seen| {
        gaps(seen) == [(Some(1), GapWhy::Down)]
    });
    rs.until("state down", Duration::from_secs(2), |seen| {
        seen.iter().any(|f| {
            matches!(
                f,
                FromScribe::Stt {
                    state: SttState::Down
                }
            )
        })
    });
    assert!(said(&rs.seen).is_empty());
}

#[test]
fn an_unreachable_endpoint_is_down_and_every_utterance_a_gap() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
    let url = format!("http://{}", closed.local_addr().expect("address"));
    drop(closed);
    let scribe = Scribe::start(&url, None);
    let (mut rs, _) = scribe.room_server();
    rs.until("state down", Duration::from_secs(5), |seen| {
        seen.iter().any(|f| {
            matches!(
                f,
                FromScribe::Stt {
                    state: SttState::Down
                }
            )
        })
    });
    rs.listen(&call(), &[], &[]);
    let mut media = scribe.media();
    let (p, _) = speech(31, 2, 1, 1, now_ms() - 10_000);
    media.play(&p, Duration::ZERO);
    rs.until("two down gaps", Duration::from_secs(10), |seen| {
        gaps(seen).len() == 2
    });
    assert!(gaps(&rs.seen).iter().all(|g| g.1 == GapWhy::Down));
}

#[test]
fn speech_no_and_empty_text_make_no_line_and_a_refused_name_list_is_sent_again_without_it() {
    let stt = FakeStt::start(|i, seen| match i {
        0 => Reply::status(200, r#"{"text":"uydurma","speech":"no"}"#),
        1 => Reply::status(200, r#"{"text":"   "}"#),
        _ if !seen.hotwords.is_empty() => Reply::status(
            400,
            r#"{"error":{"code":"invalid_hotwords","message":"a name holds a character"}}"#,
        ),
        _ => Reply::text("isimsiz"),
    });
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &["Ali"]);
    let mut media = scribe.media();
    let (p, _) = speech(40, 4, 1, 1, now_ms() - 20_000);
    media.play(&p, Duration::ZERO);
    rs.until("two lines", Duration::from_secs(15), |seen| {
        said(seen).len() == 2
    });
    let seen = stt.seen();
    // Two plain; then one or two refused (two run at once) and each sent again without names.
    assert!((5..=6).contains(&seen.len()), "{} requests", seen.len());
    assert!(
        seen.last().is_some_and(|s| s.hotwords.is_empty()),
        "the call's names are dropped once refused"
    );
    assert_eq!(scribe.status().empty, 2);
    assert!(gaps(&rs.seen).is_empty());
}

#[test]
fn stop_drops_what_waits_and_what_comes_back_after_it() {
    let stt = FakeStt::start(|_, _| Reply::text("geç").after(Duration::from_millis(700)));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    rs.listen(&call(), &[], &[]);
    let mut media = scribe.media();
    let (p, _) = speech(50, 4, 1, 1, now_ms() - 20_000);
    media.play(&p, Duration::ZERO);
    scribe.wait_status("four cut", Duration::from_secs(10), |s| s.utterances == 4);
    rs.send(&ToScribe::Stop {
        call: call(),
        ask: 2,
    });
    rs.soak(Duration::from_secs(2));
    assert!(said(&rs.seen).is_empty(), "{:?}", rs.seen);
    assert!(gaps(&rs.seen).is_empty());
    assert!(stt.seen().len() <= 2);
    let status = scribe.status();
    assert_eq!((status.calls, status.queued), (0, 0));
}

#[test]
fn packets_of_a_call_not_listened_to_are_dropped() {
    let stt = FakeStt::start(|_, _| Reply::text("metin"));
    let scribe = Scribe::start(&stt.url, None);
    let (_rs, _) = scribe.room_server();
    let mut media = scribe.media();
    let (p, _) = speech(60, 1, 1, 1, now_ms() - 10_000);
    media.play(&p, Duration::ZERO);
    scribe.wait_status("packets counted", Duration::from_secs(5), |s| {
        s.unlistened_packets as usize == p.len()
    });
    assert_eq!(scribe.status().utterances, 0);
    assert!(stt.seen().is_empty());
}

#[test]
fn a_lost_tap_is_a_media_gap_once_it_comes_back() {
    let stt = FakeStt::start(|_, _| Reply::text("metin"));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    let media = scribe.media();
    rs.listen(&call(), &[], &[]);
    scribe.wait_status("tap up", Duration::from_secs(5), |s| s.tap && s.calls == 1);
    media.close();
    scribe.wait_status("tap down", Duration::from_secs(5), |s| !s.tap);
    std::thread::sleep(Duration::from_millis(1_200));
    let mut media = scribe.media();
    rs.until("a media gap", Duration::from_secs(5), |seen| {
        gaps(seen) == [(None, GapWhy::Media)]
    });
    let gap = rs
        .seen
        .iter()
        .find_map(|f| match f {
            FromScribe::Gap { from_ms, to_ms, .. } => Some(to_ms - from_ms),
            _ => None,
        })
        .expect("gap");
    assert!(gap >= 1_000, "{gap} ms");
    media.send(&TapFrame::Closed { call: call() });
}

#[test]
fn a_lost_room_server_drops_every_call_and_a_second_one_is_refused() {
    let stt = FakeStt::start(|_, _| Reply::text("metin"));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    rs.listen(&call(), &[], &[]);
    scribe.wait_status("listening", Duration::from_secs(5), |s| s.calls == 1);
    let mut second = super::bench::RoomServer::connect_raw(&scribe.dir.join("ctl.sock"));
    second.send(&ToScribe::Hello {
        proto: 1,
        server_boot: 9,
    });
    assert!(
        second.ended_within(Duration::from_secs(5)),
        "a second room-server was kept"
    );
    rs.close();
    scribe.wait_status("calls dropped", Duration::from_secs(5), |s| {
        s.calls == 0 && !s.controller
    });
    let (_again, hello) = scribe.room_server();
    assert!(matches!(hello, FromScribe::Hello { calls, .. } if calls.is_empty()));
}

#[test]
fn the_state_follows_the_endpoint_s_health() {
    let stt = FakeStt::start(|_, _| Reply::text("metin"));
    let scribe = Scribe::start(&stt.url, None);
    let (mut rs, _) = scribe.room_server();
    wait_up(&mut rs);
    stt.set_models_ok(false);
    rs.until("down", Duration::from_secs(3), |seen| {
        matches!(
            seen.last(),
            Some(FromScribe::Stt {
                state: SttState::Down
            })
        )
    });
    stt.set_models_ok(true);
    rs.until("up again", Duration::from_secs(3), |seen| {
        matches!(
            seen.last(),
            Some(FromScribe::Stt {
                state: SttState::Up
            })
        )
    });
}
