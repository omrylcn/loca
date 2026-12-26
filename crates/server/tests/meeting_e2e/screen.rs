//! A shared screen through the whole stack: shown whole to everyone, also to who joins later, one at a time, and across restarts.
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::kit::{self, MediaProcess, STUCK};
use super::sound::WITNESS;
use super::table::Table;

/// Frames that show a screen moves: a second and more of one.
const MOVING: usize = 20;

/// A person's page that takes a shared screen, as every page of this build.
async fn page(t: &mut Table, name: Option<&str>) -> usize {
    let me = match name {
        Some(name) => t.member(name).await,
        None => t.master().await,
    };
    t.people[me].screen = true;
    me
}

async fn press(t: &mut Table, me: usize, on: bool) {
    let room = t.room.clone();
    let frame = json!({"t": "meeting_screen", "room": room, "on": on});
    t.send(me, frame).await;
}

/// `me` hears whose screen it is (a principal, or none).
async fn named(t: &mut Table, me: usize, who: Option<usize>) {
    let who = who.map(|p| t.people[p].principal.clone());
    let same = |v: &Value| v["t"] == "meeting_roster" && v["screen"].as_str() == who.as_deref();
    t.next(me, "the roster's word on the screen", same).await;
}

/// The page puts its picture on the line, as it does once the roster names it.
fn capture(t: &Table, me: usize) {
    let mut line = t.voices.line();
    line.voices.get_mut(&me).expect("connected").peer.share();
}

fn stop_capture(t: &Table, me: usize) {
    let mut line = t.voices.line();
    line.voices
        .get_mut(&me)
        .expect("connected")
        .peer
        .stop_sharing();
}

/// Whole frames of `sharer`'s screen on `viewer`'s line.
async fn moving(t: &mut Table, viewer: usize, sharer: usize) {
    let frames = move |line: &super::voices::Line| {
        let seat = line.peer(sharer).map_or(0, |p| p.seat);
        line.peer(viewer).map_or(0, |p| p.whole_frames(seat))
    };
    let before = frames(&t.voices.line());
    t.until("the screen moves", STUCK, |_, line| {
        frames(line) >= before + MOVING
    })
    .await;
    let line = t.voices.line();
    line.peer(viewer).expect("connected").assert_showable();
}

fn shown(t: &Table, me: usize) -> usize {
    let line = t.voices.line();
    line.peer(me).map_or(0, |p| p.screen.shown.len())
}

#[tokio::test]
async fn a_screen_reaches_everyone_and_a_later_page_one_at_a_time_until_a_rank_stops_it() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = page(&mut t, None).await;
    let ada = page(&mut t, Some("meet-ada")).await;
    // A page of an older build: no video line, and the same sound as everyone.
    let old = t.member("meet-kerem").await;
    for p in [boss, ada, old] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ada, old], WITNESS).await;

    // A page that sends a picture nobody named shows it to nobody.
    capture(&t, boss);
    t.run_for(Duration::from_secs(1)).await;
    assert_eq!(shown(&t, ada), 0, "a screen the server did not name");
    stop_capture(&t, boss);

    press(&mut t, ada, true).await;
    named(&mut t, boss, Some(ada)).await;
    named(&mut t, ada, Some(ada)).await;
    capture(&t, ada);
    moving(&mut t, boss, ada).await;

    // Someone else who presses is refused, and the screen goes on.
    press(&mut t, boss, true).await;
    let refused = |v: &Value| v["t"] == "meeting_error" && v["for"] == "meeting_screen";
    let error = t.next(boss, "a refusal", refused).await;
    assert_eq!(error["code"], "sharing", "{error}");

    // Whoever comes later is told and shown at once, over the sound of everyone.
    let lale = page(&mut t, Some("meet-lale")).await;
    t.seated(lale).await;
    named(&mut t, lale, Some(ada)).await;
    moving(&mut t, lale, ada).await;
    moving(&mut t, boss, ada).await;
    t.all_hear_all(&[boss, ada, old, lale], WITNESS).await;

    let principal = t.people[ada].principal.clone();
    let stop = json!({"t": "meeting_screen_stop", "room": "desk", "principal": principal});
    t.send(boss, stop).await;
    let told = |v: &Value| v["t"] == "meeting_screen_stopped";
    let by = t.next(ada, "who stopped it", told).await;
    assert_eq!(by["by"], "Master", "{by}");
    named(&mut t, lale, None).await;
    // Media lets nothing more of it through, although the page goes on sending.
    t.run_for(Duration::from_millis(500)).await;
    let last = shown(&t, lale);
    t.run_for(Duration::from_secs(1)).await;
    assert_eq!(shown(&t, lale), last, "a stopped screen goes on");
    let status = t.media().status();
    assert_eq!((status.seats, status.seats_connected), (4, 4), "{status:?}");
}

#[tokio::test]
async fn a_screen_goes_on_over_a_media_restart_and_waits_for_its_page_after_a_server_restart() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = page(&mut t, None).await;
    let ada = page(&mut t, Some("meet-ada")).await;
    for p in [boss, ada] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ada], WITNESS).await;
    press(&mut t, ada, true).await;
    named(&mut t, boss, Some(ada)).await;
    capture(&t, ada);
    moving(&mut t, boss, ada).await;

    // Media dies: new connections, and the book's sharer named again by itself.
    let port = t.media().port;
    let marks: Vec<usize> = [boss, ada]
        .map(|p| t.people[p].count("meeting_offer"))
        .into();
    t.media.take().expect("media runs").kill();
    t.media = Some(MediaProcess::start_on(t.dir.path(), port));
    t.until("both offered and connected again", STUCK, |t, line| {
        [boss, ada].iter().zip(&marks).all(|(p, mark)| {
            t.people[*p].count("meeting_offer") > *mark
                && line.peer(*p).is_some_and(|peer| peer.connected)
        })
    })
    .await;
    capture(&t, ada);
    moving(&mut t, boss, ada).await;

    // room-server dies: it cannot know whose screen it was, so nobody's goes on until the page asks.
    t.restart_server().await;
    for p in [boss, ada] {
        t.until("the old channel closed", STUCK, |t, _| {
            !t.people[p].online()
        })
        .await;
        t.reopen_audio(p).await;
        t.until_media_linked().await;
        t.seated(p).await;
    }
    named(&mut t, boss, None).await;
    let began = Instant::now();
    t.run_for(Duration::from_millis(500)).await;
    {
        let line = t.voices.line();
        let after = line.peer(boss).expect("connected").screen.shown.iter();
        let late = after.filter(|s| s.at > began + Duration::from_millis(300));
        assert_eq!(late.count(), 0, "a screen of a server that is gone");
    }
    press(&mut t, ada, true).await;
    named(&mut t, boss, Some(ada)).await;
    moving(&mut t, boss, ada).await;
    // Its page goes: the screen ends with the seat.
    t.send(ada, json!({"t": "meeting_leave", "room": "desk"}))
        .await;
    named(&mut t, boss, None).await;
}
