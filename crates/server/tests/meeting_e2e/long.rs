//! The long end-to-end Meeting tests: twelve people, sixteen meetings and the seventeenth, a page that never answers, thirty timed joins.
use std::time::{Duration, Instant};

use super::kit::{self, STUCK};
use super::sound::WITNESS;
use super::table::Table;

#[tokio::test]
async fn twelve_people_hear_all_132_streams_and_the_thirteenth_finds_it_full() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("hall").await;
    let mut people = vec![t.master().await];
    for i in 2..=13 {
        people.push(t.member(&format!("hall-{i}")).await);
    }
    let thirteenth = people.pop().expect("thirteen");
    for p in &people {
        t.seated(*p).await;
    }
    let all_seated = Instant::now();
    t.until("132 streams flow", Duration::from_secs(60), |_, line| {
        line.all_hear_all(&people, all_seated, WITNESS)
    })
    .await;
    eprintln!(
        "twelve seated to 132 streams flowing: {:?}",
        all_seated.elapsed()
    );
    {
        let line = t.voices.line();
        let mut streams = 0;
        for listener in &people {
            line.peer(*listener)
                .expect("connected")
                .assert_slots_right();
            streams += people
                .iter()
                .filter(|s| {
                    *s != listener && line.heard_after(*listener, **s, all_seated) >= WITNESS
                })
                .count();
        }
        assert_eq!(streams, 132);
    }
    assert_eq!(t.refused(thirteenth).await, "full");
    let status = t.media().status();
    assert_eq!(
        (status.seats, status.seats_connected),
        (12, 12),
        "{status:?}"
    );
}

#[tokio::test]
async fn sixteen_meetings_run_and_the_seventeenth_start_is_refused_unavailable() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("loca-1").await;
    let base = t.base();
    for k in 2..=17 {
        kit::meeting_loca(&base, &format!("loca-{k}")).await;
    }
    let mut pairs = Vec::new();
    for k in 1..=16 {
        let room = format!("loca-{k}");
        let a = t.member_of(&format!("m{k}-a"), &room).await;
        let b = t.member_of(&format!("m{k}-b"), &room).await;
        t.seated(a).await;
        t.seated(b).await;
        pairs.push([a, b]);
    }
    let from = Instant::now();
    t.until(
        "sixteen meetings talk",
        Duration::from_secs(60),
        |_, line| {
            pairs
                .iter()
                .all(|pair| line.all_hear_all(pair, from, WITNESS))
        },
    )
    .await;
    let late = t.member_of("m17", "loca-17").await;
    assert_eq!(t.refused(late).await, "unavailable");
    let status = t.media().status();
    assert_eq!(
        (status.calls, status.seats_connected),
        (16, 32),
        "{status:?}"
    );
    let after = Instant::now();
    t.until("the sixteen go on", STUCK, |_, line| {
        pairs
            .iter()
            .all(|pair| line.all_hear_all(pair, after, WITNESS))
    })
    .await;
}

#[tokio::test]
async fn a_page_that_never_answers_ends_lost_after_the_bounded_tries_and_nobody_else_is_disturbed()
{
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    for p in [boss, ayse] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ayse], WITNESS).await;
    t.people[can].answers = false;
    let from = Instant::now();
    t.seated(can).await;
    let left = t
        .next_within(can, "lost", Duration::from_secs(240), |v| {
            v["t"] == "meeting_left"
        })
        .await;
    assert_eq!(left["reason"], "lost", "{left}");
    eprintln!(
        "never answered: {} offers, out as lost after {:?}",
        t.people[can].count("meeting_offer"),
        from.elapsed()
    );
    let roster = t
        .next(boss, "the roster without can", |v| {
            v["t"] == "meeting_roster" && v["people"].as_array().is_some_and(|l| l.len() == 2)
        })
        .await;
    assert!(roster["people"]
        .as_array()
        .expect("people")
        .iter()
        .all(|p| p["state"] == "connected"));
    let line = t.voices.line();
    for (listener, speaker) in [(boss, ayse), (ayse, boss)] {
        let heard = line.heard_list(listener, speaker, from);
        let gap = heard
            .windows(2)
            .map(|w| w[1].at.saturating_duration_since(w[0].at))
            .max()
            .expect("heard all along");
        assert!(
            gap < Duration::from_secs(1),
            "the others' sound stopped for {gap:?}"
        );
    }
}

/// p50 and max of a list of durations, in ms.
fn spread(mut d: Vec<Duration>) -> (f64, f64) {
    d.sort();
    let ms = |x: Duration| x.as_secs_f64() * 1000.0;
    (ms(d[d.len() / 2]), ms(*d.last().expect("measured")))
}

#[tokio::test]
async fn time_to_first_sound_over_thirty_joins() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    for p in [boss, ayse] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ayse], WITNESS).await;
    let mut joiners = Vec::new();
    for i in 1..=10 {
        joiners.push(t.member(&format!("joiner-{i}")).await);
    }
    let room = t.room.clone();
    // Phases: join to seat, seat to offer, offer to answer, answer to ICE, ICE to DTLS, DTLS to first sound.
    let mut phases: Vec<Vec<Duration>> = vec![Vec::new(); 7];
    for _round in 0..3 {
        for j in &joiners {
            let j = *j;
            t.seated(j).await;
            let sent = t.people[j].join_sent.expect("sent");
            let mut first = None;
            t.until("the first sound from another seat", STUCK, |_, line| {
                first = [boss, ayse]
                    .iter()
                    .filter_map(|s| line.heard_list(j, *s, sent).first().map(|h| h.at))
                    .min();
                first.is_some()
            })
            .await;
            {
                let p = &t.people[j];
                let line = t.voices.line();
                let peer = line.peer(j).expect("connected");
                let marks = [
                    sent,
                    p.joined_at.expect("joined"),
                    p.offer_at.expect("offered"),
                    p.answer_at.expect("answered"),
                    peer.ice_connected_at.expect("ICE"),
                    peer.connected_at.expect("DTLS"),
                    first.expect("heard"),
                ];
                for (i, w) in marks.windows(2).enumerate() {
                    phases[i].push(w[1].saturating_duration_since(w[0]));
                }
                phases[6].push(marks[6] - sent);
            }
            t.send(j, serde_json::json!({"t": "meeting_leave", "room": room}))
                .await;
            t.next(j, "left", |v| v["t"] == "meeting_left").await;
        }
    }
    let names = [
        "join -> meeting_joined",
        "meeting_joined -> meeting_offer",
        "offer -> answer sent (client)",
        "answer -> ICE connected",
        "ICE -> DTLS connected",
        "DTLS -> first RTP heard",
        "join -> first RTP heard (total)",
    ];
    for (name, phase) in names.iter().zip(phases) {
        assert_eq!(phase.len(), 30);
        let (p50, max) = spread(phase);
        eprintln!("time to first sound, {name}: p50 {p50:.1} ms, max {max:.1} ms");
    }
}
