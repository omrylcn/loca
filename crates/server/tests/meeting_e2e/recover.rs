//! A page's own losses through the real stack: a dropped audio channel, a resync, a second device, a connection dead on the network.
use std::time::{Duration, Instant};

use super::kit::{self, STUCK};
use super::sound::WITNESS;
use super::table::Table;

/// Three people seated and hearing each other.
async fn three() -> (Table, [usize; 3]) {
    let mut t = Table::open("desk").await;
    let people = [
        t.master().await,
        t.member("meet-ayse").await,
        t.member("meet-can").await,
    ];
    for p in people {
        t.seated(p).await;
    }
    t.all_hear_all(&people, WITNESS).await;
    (t, people)
}

#[tokio::test]
async fn a_dropped_audio_channel_takes_its_seat_back_and_the_sound_never_stops() {
    let _turn = kit::exclusive().await;
    let (mut t, [boss, ayse, can]) = three().await;
    let offers = t.people[ayse].count("meeting_offer");
    let seat = t.people[ayse].seat;
    let dropped = Instant::now();
    t.close_audio(ayse);
    t.next(boss, "ayse away", |v| {
        v["t"] == "meeting_roster"
            && v["people"]
                .as_array()
                .is_some_and(|l| l.iter().any(|p| p["state"] == "away"))
    })
    .await;
    t.open_audio(ayse).await;
    assert_eq!(t.seated(ayse).await, seat.expect("seated"));
    t.next(boss, "ayse back", |v| {
        v["t"] == "meeting_roster"
            && v["people"]
                .as_array()
                .is_some_and(|l| l.iter().all(|p| p["state"] == "connected"))
    })
    .await;
    t.run_for(Duration::from_secs(1)).await;
    assert_eq!(
        t.people[ayse].count("meeting_offer"),
        offers,
        "no new offer"
    );
    let line = t.voices.line();
    for (listener, speaker) in [(boss, ayse), (ayse, boss), (can, ayse), (ayse, can)] {
        let heard = line.heard_list(listener, speaker, dropped);
        let gap = heard
            .windows(2)
            .map(|w| w[1].at.saturating_duration_since(w[0].at))
            .max()
            .expect("heard all along");
        assert!(
            gap < Duration::from_secs(1),
            "the sound stopped for {gap:?}"
        );
    }
}

#[tokio::test]
async fn a_resync_builds_a_new_connection_on_the_same_seat_and_is_heard_again() {
    let _turn = kit::exclusive().await;
    let (mut t, [boss, ayse, can]) = three().await;
    let seat = t.people[ayse].seat;
    let offers = t.people[ayse].count("meeting_offer");
    let room = t.room.clone();
    let asked = Instant::now();
    t.send(
        ayse,
        serde_json::json!({"t": "meeting_resync", "room": room}),
    )
    .await;
    t.until("a new connection for ayse", STUCK, |t, line| {
        t.people[ayse].count("meeting_offer") == offers + 1
            && line
                .peer(ayse)
                .is_some_and(|p| p.connected_at.is_some_and(|at| at > asked))
    })
    .await;
    assert_eq!(t.people[ayse].seat, seat);
    t.all_hear_all(&[boss, ayse, can], WITNESS).await;
}

#[tokio::test]
async fn a_second_device_that_takes_the_seat_over_is_heard_and_the_first_one_is_cut_at_media() {
    let _turn = kit::exclusive().await;
    let (mut t, [boss, ayse, can]) = three().await;
    let phone = t.another_page(ayse).await;
    assert_eq!(t.refused(phone).await, "elsewhere");
    t.people[ayse].keeps_connection = true;
    let seat = t.people[ayse].seat;
    let room = t.room.clone();
    let conn = t.people[phone].conn.clone();
    let taken = Instant::now();
    t.send(
        phone,
        serde_json::json!({"t": "meeting_join", "room": room, "conn": conn, "replace": true}),
    )
    .await;
    let joined = t
        .next(phone, "the seat", |v| v["t"] == "meeting_joined")
        .await;
    assert_eq!(joined["seat"].as_u64().map(|s| s as u8), seat);
    let left = t.next(ayse, "replaced", |v| v["t"] == "meeting_left").await;
    assert_eq!(left["reason"], "replaced");
    let after = taken + Duration::from_secs(1);
    t.until("the phone hears and is heard", STUCK, |_, line| {
        line.all_hear_all(&[boss, phone, can], after, WITNESS)
    })
    .await;
    let line = t.voices.line();
    for other in [boss, can] {
        assert_eq!(
            line.heard_after(ayse, other, after),
            0,
            "the first page still hears"
        );
    }
}

#[tokio::test]
async fn a_connection_that_dies_on_the_network_is_admitted_again_and_heard_again() {
    let _turn = kit::exclusive().await;
    let (mut t, [boss, ayse, can]) = three().await;
    let offers = t.people[ayse].count("meeting_offer");
    let died = Instant::now();
    let dead = t.voices.remove(ayse).expect("ayse's connection");
    drop(dead);
    t.until(
        "media lost it and ayse is offered again",
        Duration::from_secs(60),
        |t, _| t.people[ayse].count("meeting_offer") > offers,
    )
    .await;
    eprintln!(
        "a dead connection is offered again after {:?}",
        died.elapsed()
    );
    t.all_hear_all(&[boss, ayse, can], WITNESS).await;
    eprintln!("and heard again after {:?}", died.elapsed());
}

#[tokio::test]
async fn a_meeting_that_ended_is_followed_at_once_by_a_new_one_in_the_same_loca() {
    let _turn = kit::exclusive().await;
    let (mut t, [boss, ayse, can]) = three().await;
    let room = t.room.clone();
    for p in [boss, ayse, can] {
        t.send(p, serde_json::json!({"t": "meeting_leave", "room": room}))
            .await;
        t.next(p, "left", |v| v["t"] == "meeting_left").await;
    }
    for p in [ayse, boss] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ayse], WITNESS).await;
    t.until("media holds only the new call", STUCK, |t, _| {
        let status = t.media().status();
        (status.calls, status.seats_connected) == (1, 2)
    })
    .await;
}
