//! The loca's hierarchy through the real stack: a rank mutes, mutes all, evicts and ends; a ban or a kick takes the sound.
use std::time::{Duration, Instant};

use super::kit::{self, STUCK};
use super::sound::WITNESS;
use super::table::Table;
use super::voices::Line;

/// An action of someone else lands at media within this (no rule names a tighter margin).
const LANDS_WITHIN: Duration = Duration::from_secs(1);
/// A ban or kick takes the seat within about 2 s (MEET-5); this bound leaves a loaded runner a second.
const RIGHT_ENDS_WITHIN: Duration = Duration::from_secs(3);

/// When `listener` last heard a packet from `speaker` that it sent, as the speaker's clock tells it.
fn last_sent(line: &Line, listener: usize, speaker: usize, after: Instant) -> Option<Instant> {
    let them = line.peer(speaker)?;
    line.heard_list(listener, speaker, after)
        .iter()
        .map(|h| them.sent_at[h.number as usize])
        .max()
}

/// Runs until `talkers` hear each other well past `act` and checks nobody heard `gone` from then on.
async fn silent_after(
    t: &mut Table,
    act: Instant,
    within: Duration,
    gone: &[usize],
    talkers: &[usize],
) {
    let after = act + within;
    let what = format!("{talkers:?} hear each other past the action on {gone:?}");
    t.until(&what, STUCK, |_, line| {
        line.all_hear_all(talkers, after, WITNESS)
    })
    .await;
    let line = t.voices.line();
    for listener in talkers {
        for speaker in gone {
            assert_eq!(
                line.heard_after(*listener, *speaker, after),
                0,
                "person {listener} still heard person {speaker} {within:?} after the action"
            );
            let last = last_sent(&line, *listener, *speaker, act - Duration::from_secs(2));
            eprintln!(
                "person {listener} last heard person {speaker} {:?} after the action",
                last.map(|at| at.saturating_duration_since(act))
            );
        }
    }
}

#[tokio::test]
async fn a_rank_mutes_mutes_all_evicts_and_ends_through_the_real_stack_and_one_line_stays() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    let deniz = t.member("meet-deniz").await;
    let all = [boss, ayse, can, deniz];
    t.seated(boss).await;
    // The meeting began before this: from here on it lasts at least as long as the test waits.
    let started = Instant::now();
    for p in [ayse, can, deniz] {
        t.seated(p).await;
    }
    t.all_hear_all(&all, WITNESS).await;
    let room = t.room.clone();
    let principal = |t: &Table, p: usize| t.people[p].principal.clone();

    // Someone without a rank evicts nobody.
    let target = principal(&t, can);
    t.send(
        ayse,
        serde_json::json!({"t": "meeting_evict", "room": room, "principal": target}),
    )
    .await;
    let refused = t
        .next(ayse, "the refusal", |v| v["t"] == "meeting_error")
        .await;
    assert_eq!(refused["code"], "forbidden");

    // The Master mutes one person: media drops that seat; the person is told and may unmute.
    let target = principal(&t, ayse);
    let act = Instant::now();
    t.send(
        boss,
        serde_json::json!({"t": "meeting_mute_person", "room": room, "principal": target}),
    )
    .await;
    let told = t
        .next(ayse, "who muted me", |v| v["t"] == "meeting_muted_by")
        .await;
    assert!(
        told["by"].as_str().is_some_and(|by| !by.is_empty()),
        "{told}"
    );
    silent_after(&mut t, act, LANDS_WITHIN, &[ayse], &[boss, can, deniz]).await;
    let unmuted = t.mute(ayse, false).await;
    t.until("ayse is heard after unmuting", STUCK, |_, line| {
        [boss, can, deniz]
            .iter()
            .all(|l| line.heard_after(*l, ayse, unmuted) >= WITNESS)
    })
    .await;

    // Mute all: everyone but the Master.
    let act = Instant::now();
    t.send(
        boss,
        serde_json::json!({"t": "meeting_mute_all", "room": room}),
    )
    .await;
    let after = act + LANDS_WITHIN;
    t.until("the Master is heard past the mute all", STUCK, |_, line| {
        [ayse, can, deniz]
            .iter()
            .all(|l| line.heard_after(*l, boss, after) >= WITNESS)
    })
    .await;
    {
        let line = t.voices.line();
        for listener in all {
            for speaker in [ayse, can, deniz] {
                if listener != speaker {
                    assert_eq!(
                        line.heard_after(listener, speaker, after),
                        0,
                        "person {listener} heard person {speaker} after mute all"
                    );
                }
            }
        }
    }
    for p in [ayse, can, deniz] {
        t.mute(p, false).await;
    }
    t.all_hear_all(&all, WITNESS).await;

    // Evict: the seat's sound stops both ways at media, and the person cannot come back.
    t.people[can].keeps_connection = true;
    let target = principal(&t, can);
    let act = Instant::now();
    t.send(
        boss,
        serde_json::json!({"t": "meeting_evict", "room": room, "principal": target}),
    )
    .await;
    let left = t
        .next(can, "the eviction", |v| v["t"] == "meeting_left")
        .await;
    assert_eq!(left["reason"], "evicted", "{left}");
    assert!(left["by"].is_string(), "{left}");
    silent_after(&mut t, act, LANDS_WITHIN, &[can], &[boss, ayse, deniz]).await;
    {
        let line = t.voices.line();
        for speaker in [boss, ayse, deniz] {
            assert_eq!(
                line.heard_after(can, speaker, act + LANDS_WITHIN),
                0,
                "the evicted seat still heard person {speaker}"
            );
        }
    }
    t.voices.remove(can);
    t.people[can].keeps_connection = false;
    assert_eq!(t.refused(can).await, "forbidden");

    // The Master ends it for everyone, past the 30 s a line needs.
    let line_needs = started + Duration::from_secs(31);
    t.run_for(line_needs.saturating_duration_since(Instant::now()))
        .await;
    t.all_hear_all(&[boss, ayse, deniz], WITNESS).await;
    t.send(boss, serde_json::json!({"t": "meeting_end", "room": room}))
        .await;
    for p in [boss, ayse, deniz] {
        let left = t.next(p, "the end", |v| v["t"] == "meeting_left").await;
        assert_eq!(left["reason"], "ended", "{left}");
    }
    t.until("media closed the call", STUCK, |t, _| {
        t.media().status().calls == 0
    })
    .await;
    let base = t.base();
    assert_eq!(
        kit::meeting_lines(&base, &room).await,
        ["Meeting · 4 people · 1 min"]
    );
}

#[tokio::test]
async fn a_ban_or_a_kick_in_the_loca_takes_the_persons_sound_within_about_two_seconds() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    let deniz = t.member("meet-deniz").await;
    let mut talkers = vec![boss, ayse, can, deniz];
    for p in &talkers {
        t.seated(*p).await;
    }
    t.all_hear_all(&talkers, WITNESS).await;
    let (base, room) = (t.base(), t.room.clone());
    for (who, action) in [(ayse, "ban"), (can, "kick")] {
        talkers.retain(|p| *p != who);
        t.people[who].keeps_connection = true;
        let act = Instant::now();
        kit::moderate(&base, &room, action, &t.people[who].name.clone()).await;
        let left = t
            .next(who, "the seat taken", |v| v["t"] == "meeting_left")
            .await;
        assert_eq!(left["reason"], "eligibility_changed", "{left}");
        eprintln!("{action}: meeting_left after {:?}", act.elapsed());
        silent_after(&mut t, act, RIGHT_ENDS_WITHIN, &[who], &talkers).await;
        let line = t.voices.line();
        for speaker in &talkers {
            assert_eq!(
                line.heard_after(who, *speaker, act + RIGHT_ENDS_WITHIN),
                0,
                "after the {action} the person still heard person {speaker}"
            );
        }
    }
}
