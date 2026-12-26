//! Restarts through the real stack: room-server restarting under a running meeting, media restarting, media gone for good.
use std::time::{Duration, Instant};

use loca_media::test_support::Transport;

use super::kit::{self, MediaProcess, STUCK};
use super::sound::WITNESS;
use super::table::Table;
use super::voices::Line;

/// The longest silence between two packets a listener may hear from a speaker that never stopped: one
/// packet is due every 20 ms, so this is a stall, not jitter.
const NO_GAP_OVER: Duration = Duration::from_secs(1);

/// The longest wait between two packets `listener` heard from `speaker` since `from`, and how many of the
/// speaker's packets in that run never came.
fn gap_and_losses(line: &Line, listener: usize, speaker: usize, from: Instant) -> (Duration, u32) {
    let heard = line.heard_list(listener, speaker, from);
    let gap = heard
        .windows(2)
        .map(|w| w[1].at.saturating_duration_since(w[0].at))
        .max()
        .unwrap_or(Duration::MAX);
    let numbers: std::collections::BTreeSet<u32> = heard.iter().map(|h| h.number).collect();
    let span = match (numbers.first(), numbers.last()) {
        (Some(first), Some(last)) => last - first + 1,
        _ => 0,
    };
    (gap, span - numbers.len() as u32)
}

/// The page sees Meeting again: in its `ready`, or in `meeting_available` once room-server reached media.
async fn until_available(t: &mut Table, me: usize, ready: &serde_json::Value) {
    if ready["features"]
        == serde_json::json!([
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ])
    {
        return;
    }
    let back = t
        .next(me, "meeting_available", |v| v["t"] == "meeting_available")
        .await;
    assert_eq!(back["available"], true, "{back}");
}

#[tokio::test]
async fn a_room_server_restart_keeps_every_connection_flowing_and_one_line_comes_at_the_real_end() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    let deniz = t.member("meet-deniz").await;
    t.seated(boss).await;
    // The meeting began before this: from here on it lasts at least as long as the test waits.
    let started = Instant::now();
    for p in [ayse, can, deniz] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ayse, can, deniz], WITNESS).await;
    let room = t.room.clone();
    t.mute(ayse, true).await;
    t.people[can].hand = true;
    t.send(
        can,
        serde_json::json!({"t": "meeting_hand", "room": room, "raised": true}),
    )
    .await;
    let target = t.people[deniz].principal.clone();
    t.send(
        boss,
        serde_json::json!({"t": "meeting_evict", "room": room, "principal": target}),
    )
    .await;
    assert_eq!(
        t.next(deniz, "evicted", |v| v["t"] == "meeting_left").await["reason"],
        "evicted"
    );
    let staying = [boss, ayse, can];
    let roster_before = t
        .next(boss, "the roster before", |v| {
            v["t"] == "meeting_roster"
                && v["people"].as_array().is_some_and(|l| {
                    l.len() == 3
                        && l.iter()
                            .any(|p| p["hand_at"].is_u64() && p["muted"] == false)
                        && l.iter().any(|p| p["muted"] == true)
                })
        })
        .await;
    let offers: Vec<usize> = staying
        .iter()
        .map(|p| t.people[*p].count("meeting_offer"))
        .collect();
    let seats: Vec<Option<u8>> = staying.iter().map(|p| t.people[*p].seat).collect();
    t.run_for(Duration::from_secs(1)).await;

    // room-server dies and comes back on the same database and socket; media and the sound go on.
    let down = Instant::now();
    t.restart_server().await;
    let up = Instant::now();
    for p in staying {
        t.until("the old channel closed", STUCK, |t, _| {
            !t.people[p].online()
        })
        .await;
        let (ready, new_session) = t.reopen_audio(p).await;
        eprintln!(
            "{} returns with a new session: {new_session}",
            t.people[p].name
        );
        until_available(&mut t, p, &ready).await;
        let seat = t.people[p].seat;
        t.join(p).await;
        let joined = t
            .next(p, "the seat back", |v| {
                v["t"] == "meeting_joined" || v["t"] == "meeting_error"
            })
            .await;
        assert_eq!(joined["t"], "meeting_joined", "{joined}");
        assert_eq!(joined["seat"].as_u64().map(|s| s as u8), seat, "{joined}");
    }
    let rejoined = Instant::now();
    let roster_after = t
        .next(boss, "the roster after", |v| {
            v["t"] == "meeting_roster"
                && v["people"]
                    .as_array()
                    .is_some_and(|l| l.len() == 3 && l.iter().all(|p| p["state"] == "connected"))
        })
        .await;
    let shape = |r: &serde_json::Value| -> Vec<(String, u64, bool, bool)> {
        r["people"]
            .as_array()
            .expect("people")
            .iter()
            .map(|p| {
                (
                    p["principal_id"].as_str().expect("id").to_string(),
                    p["seat"].as_u64().expect("seat"),
                    p["muted"].as_bool().expect("muted"),
                    p["hand_at"].is_u64(),
                )
            })
            .collect()
    };
    assert_eq!(shape(&roster_after), shape(&roster_before));
    assert_eq!(roster_after["started_at"], roster_before["started_at"]);
    t.run_for(Duration::from_secs(2)).await;
    for (i, p) in staying.iter().enumerate() {
        assert_eq!(
            t.people[*p].count("meeting_offer"),
            offers[i],
            "{}: no new offer",
            t.people[*p].name
        );
        assert_eq!(t.people[*p].seat, seats[i]);
    }
    {
        let line = t.voices.line();
        let from = down - Duration::from_secs(1);
        for (listener, speaker) in [(boss, can), (can, boss), (ayse, boss), (ayse, can)] {
            let (gap, lost) = gap_and_losses(&line, listener, speaker, from);
            eprintln!(
                "server restart ({:?} down, {:?} to rejoin): person {listener} from person {speaker}: \
                 longest gap {gap:?}, {lost} lost",
                up - down,
                rejoined - down
            );
            assert!(gap < NO_GAP_OVER, "the sound stopped for {gap:?}");
            assert_eq!(
                line.peer(listener)
                    .expect("connected")
                    .connected_at
                    .map(|at| at < down),
                Some(true),
                "the same connection as before the restart"
            );
        }
        for listener in [boss, can] {
            assert_eq!(line.heard_after(listener, ayse, down), 0, "the mute holds");
        }
    }
    t.reopen_audio(deniz).await;
    assert_eq!(t.refused(deniz).await, "forbidden", "the eviction holds");

    // The real end: everyone leaves past the 30 s a line needs.
    t.run_for((started + Duration::from_secs(31)).saturating_duration_since(Instant::now()))
        .await;
    for p in staying {
        t.send(p, serde_json::json!({"t": "meeting_leave", "room": room}))
            .await;
        t.next(p, "left", |v| v["t"] == "meeting_left").await;
    }
    t.until("media closed the call", STUCK, |t, _| {
        t.media().status().calls == 0
    })
    .await;
    let base = t.base();
    // The peak taken back after a restart is the seats held then (docs/dev/features/meeting.md, Traps).
    assert_eq!(
        kit::meeting_lines(&base, &room).await,
        ["Meeting · 3 people · 1 min"]
    );
}

#[tokio::test]
async fn a_media_restart_resets_every_seat_and_everyone_hears_again_one_over_ice_tcp() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    t.people[can].transport = Transport::Tcp;
    let all = [boss, ayse, can];
    for p in all {
        t.seated(p).await;
    }
    t.all_hear_all(&all, WITNESS).await;
    t.mute(ayse, true).await;
    let marks: Vec<usize> = all.iter().map(|p| t.people[*p].frames.len()).collect();
    let port = t.media().port;

    t.media.take().expect("media runs").kill();
    for p in all {
        let went = t
            .next(p, "meeting_available false", |v| {
                v["t"] == "meeting_available"
            })
            .await;
        assert_eq!(went["available"], false);
    }
    t.media = Some(MediaProcess::start_on(t.dir.path(), port));
    let came_back = Instant::now();
    t.until(
        "every page reset, offered and connected again",
        STUCK,
        |t, line| {
            all.iter().zip(&marks).all(|(p, mark)| {
                let since = &t.people[*p].frames[*mark..];
                let index = |pred: &dyn Fn(&serde_json::Value) -> bool| {
                    since.iter().position(|(_, v)| pred(v))
                };
                let gone = index(&|v| v["t"] == "meeting_available" && v["available"] == false);
                let back = index(&|v| v["t"] == "meeting_available" && v["available"] == true);
                let reset = index(&|v| v["t"] == "meeting_reset");
                let offer = index(&|v| v["t"] == "meeting_offer");
                gone < back
                    && gone.is_some()
                    && reset.is_some()
                    && reset < offer
                    && line
                        .peer(*p)
                        .is_some_and(|peer| peer.connected_at.is_some_and(|at| at > came_back))
            })
        },
    )
    .await;
    let after = Instant::now();
    t.until("everyone hears the two talking", STUCK, |_, line| {
        line.all_hear_all(&[boss, can], after, WITNESS)
            && line.heard_after(ayse, boss, after) >= WITNESS
            && line.heard_after(ayse, can, after) >= WITNESS
    })
    .await;
    {
        let line = t.voices.line();
        for listener in [boss, can] {
            assert_eq!(
                line.heard_after(listener, ayse, came_back),
                0,
                "the mute holds"
            );
        }
    }
    let unmuted = t.mute(ayse, false).await;
    t.until("ayse is heard again", STUCK, |_, line| {
        line.heard_after(boss, ayse, unmuted) >= WITNESS
            && line.heard_after(can, ayse, unmuted) >= WITNESS
    })
    .await;
    let (base, room) = (t.base(), t.room.clone());
    assert!(
        kit::meeting_lines(&base, &room).await.is_empty(),
        "a restart is not an end"
    );
}

#[tokio::test]
async fn media_gone_for_good_makes_joins_unavailable_and_ends_the_meeting_once() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    for p in [boss, ayse] {
        t.seated(p).await;
    }
    t.all_hear_all(&[boss, ayse], WITNESS).await;

    let gone = Instant::now();
    t.media.take().expect("media runs").kill();
    for p in [boss, ayse, can] {
        let went = t
            .next(p, "meeting_available false", |v| {
                v["t"] == "meeting_available"
            })
            .await;
        assert_eq!(went["available"], false);
    }
    assert_eq!(t.refused(can).await, "unavailable");
    t.close_audio(can);
    let ready = t.open_audio(can).await;
    assert_eq!(ready["features"], serde_json::json!([]));
    for p in [boss, ayse] {
        let left = t
            .next_within(p, "the end", Duration::from_secs(60), |v| {
                v["t"] == "meeting_left"
            })
            .await;
        assert_eq!(
            (left["reason"].as_str(), left.get("by")),
            (Some("ended"), None)
        );
    }
    assert!(
        gone.elapsed() >= Duration::from_secs(29),
        "{:?}",
        gone.elapsed()
    );
    let (base, room) = (t.base(), t.room.clone());
    assert_eq!(
        kit::meeting_lines(&base, &room).await,
        ["Meeting · 2 people · 1 min"]
    );
}

#[tokio::test]
async fn both_processes_restarting_at_once_seat_the_returning_pages_afresh_and_they_hear_again() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let all = [boss, ayse];
    for p in all {
        t.seated(p).await;
    }
    t.all_hear_all(&all, WITNESS).await;
    let offers: Vec<usize> = all
        .iter()
        .map(|p| t.people[*p].count("meeting_offer"))
        .collect();
    let port = t.media().port;

    t.server = None;
    t.media.take().expect("media runs").kill();
    t.media = Some(MediaProcess::start_on(t.dir.path(), port));
    t.restart_server().await;
    t.until_media_linked().await;
    for p in all {
        t.until("the old channel closed", STUCK, |t, _| {
            !t.people[p].online()
        })
        .await;
        let (ready, _) = t.reopen_audio(p).await;
        until_available(&mut t, p, &ready).await;
        let room = t.room.clone();
        t.seat(p, &room).await;
        let joined = t.seated(p).await;
        assert!(joined >= 1);
    }
    t.until("both offered anew and connected", STUCK, |t, line| {
        all.iter().zip(&offers).all(|(p, before)| {
            t.people[*p].count("meeting_offer") > *before
                && line.peer(*p).is_some_and(|peer| peer.connected)
        })
    })
    .await;
    t.all_hear_all(&all, WITNESS).await;
}
