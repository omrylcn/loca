//! Sound through the whole stack: who hears whom on which slot, and a self-mute that media applies.
use std::time::{Duration, Instant};

use loca_media::test_support::Transport;
use protocol::media::slot_of;

use super::kit::{self, STUCK};
use super::table::Table;

/// Packets that show a stream flows: half a second of speech.
pub const WITNESS: usize = 25;
/// A mute or a drop is in force at media within this (the rule's own margin).
pub const STOP_WITHIN: Duration = Duration::from_millis(100);

#[tokio::test]
async fn three_people_hear_each_other_on_the_slots_their_seats_map_to_one_over_ice_tcp() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    t.people[can].transport = Transport::Tcp;
    let ready = &t.people[boss].frames[0].1;
    assert_eq!(ready["t"], "ready");
    assert_eq!(ready["features"], serde_json::json!(["meeting"]));
    let people = [boss, ayse, can];
    for p in people {
        t.seated(p).await;
    }
    t.all_hear_all(&people, WITNESS).await;
    let principals: Vec<String> = people
        .iter()
        .map(|p| t.people[*p].principal.clone())
        .collect();
    let roster = t
        .next(boss, "a roster of three connected", |v| {
            v["t"] == "meeting_roster"
                && v["people"]
                    .as_array()
                    .is_some_and(|l| l.len() == 3 && l.iter().all(|p| p["state"] == "connected"))
        })
        .await;
    let seat_of = |principal: &str| -> u8 {
        roster["people"]
            .as_array()
            .expect("people")
            .iter()
            .find(|p| p["principal_id"] == principal)
            .and_then(|p| p["seat"].as_u64())
            .expect("seated in the roster") as u8
    };
    let seats: Vec<u8> = principals.iter().map(|p| seat_of(p)).collect();
    for (p, seat) in people.iter().zip(&seats) {
        assert_eq!(
            t.people[*p].seat,
            Some(*seat),
            "meeting_joined and the roster agree"
        );
    }
    let line = t.voices.line();
    for (listener, listener_seat) in people.iter().zip(&seats) {
        let heard = line.peer(*listener).expect("connected");
        heard.assert_slots_right();
        for (speaker, speaker_seat) in people.iter().zip(&seats) {
            if speaker == listener {
                continue;
            }
            let slot = slot_of(*speaker_seat, *listener_seat).expect("a slot");
            let on_slot = heard
                .heard
                .iter()
                .filter(|h| h.from == *speaker_seat)
                .map(|h| h.slot)
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(
                on_slot,
                [slot].into(),
                "seat {listener_seat} hears seat {speaker_seat} on slot {slot} only"
            );
        }
    }
    drop(line);
    let status = t.media().status();
    assert_eq!((status.seats, status.seats_connected), (3, 3), "{status:?}");
    assert!(status.tcp_connections >= 1, "{status:?}");
}

#[tokio::test]
async fn a_self_mute_silences_the_seat_at_media_and_speech_after_a_long_mute_continues_its_slot() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let a = t.master().await;
    let b = t.member("meet-ayse").await;
    let c = t.member("meet-can").await;
    for p in [a, b, c] {
        t.seated(p).await;
    }
    t.all_hear_all(&[a, b, c], WITNESS).await;

    // The page goes on sending while muted; media forwards none of it.
    let muted = t.mute(a, true).await;
    let settled = muted + Duration::from_secs(1);
    t.until(
        "b and c hear each other for a second after the mute",
        STUCK,
        |_, line| {
            line.heard_after(b, c, settled) >= WITNESS && line.heard_after(c, b, settled) >= WITNESS
        },
    )
    .await;
    {
        let line = t.voices.line();
        for listener in [b, c] {
            let last = line
                .heard_list(listener, a, muted - Duration::from_secs(1))
                .iter()
                .map(|h| line.peer(a).expect("a").sent_at[h.number as usize])
                .max()
                .expect("heard before the mute");
            eprintln!(
                "self mute: the last packet person {listener} heard was sent {:?} after the mute",
                last.saturating_duration_since(muted)
            );
            assert_eq!(
                line.heard_after(listener, a, muted + STOP_WITHIN),
                0,
                "person {listener} heard the muted seat"
            );
        }
    }

    // A long mute, simulated: what a page sends in minutes, sent at once.
    let drops_before = t.media().status().muted_drops;
    let by = Instant::now() + STUCK;
    while t.media().status().muted_drops < drops_before + 3_000 {
        {
            let mut line = t.voices.line();
            let voice = line.voices.get_mut(&a).expect("a's connection");
            for _ in 0..50 {
                voice.peer.speak();
            }
        }
        t.poll().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(Instant::now() < by, "{:?}", t.media().status());
    }
    // The burst may still be queued at media, which would forward what it
    // reads after the unmute: wait until it drops no more than a page's own
    // pace sends (a backlog drains by thousands a second).
    loop {
        let before = t.media().status().muted_drops;
        t.poll().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        if t.media().status().muted_drops - before < 25 {
            break;
        }
        assert!(Instant::now() < by, "{:?}", t.media().status());
    }
    // Taken before the unmute is sent: media may act on it before `mute` returns, so the instant after
    // the send can fall after packets media already forwarded again.
    let unmuting = Instant::now();
    let unmuted = t.mute(a, false).await;
    t.until("b and c hear a again", STUCK, |_, line| {
        line.heard_after(b, a, unmuted) >= WITNESS && line.heard_after(c, a, unmuted) >= WITNESS
    })
    .await;
    let line = t.voices.line();
    let speaker = line.peer(a).expect("a");
    for listener in [b, c] {
        let me = line.peer(listener).expect("listener");
        let slot = slot_of(speaker.seat, me.seat).expect("slot");
        let heard = &me.by_slot()[&slot];
        let sent = |n: u32| speaker.sent_at[n as usize];
        // The last packet media forwarded before the unmute: those already on their way when the mute
        // reached it count too.
        let before = heard
            .iter()
            .rfind(|h| sent(h.number) < unmuting)
            .expect("heard before the mute");
        assert!(sent(before.number) < muted + STOP_WITHIN);
        let after = heard
            .iter()
            .find(|h| sent(h.number) > unmuting)
            .expect("heard after the unmute");
        assert_eq!(
            after.seq,
            before.seq + 1,
            "person {listener}: the slot continues at +1 across the mute"
        );
    }
}

#[tokio::test]
async fn a_page_muted_before_it_answers_is_never_heard_until_it_unmutes() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let a = t.master().await;
    let b = t.member("meet-ayse").await;
    let c = t.member("meet-can").await;
    for p in [a, b] {
        t.seated(p).await;
    }
    t.all_hear_all(&[a, b], WITNESS).await;
    t.people[c].muted = true;
    let joined = Instant::now();
    t.seated(c).await;
    t.until(
        "the muted page hears both and they each other",
        STUCK,
        |_, line| {
            line.heard_after(c, a, joined) >= WITNESS
                && line.heard_after(c, b, joined) >= WITNESS
                && line.all_hear_all(&[a, b], joined, WITNESS)
                && line.peer(c).is_some_and(|p| p.sent_at.len() > WITNESS)
        },
    )
    .await;
    {
        let line = t.voices.line();
        for listener in [a, b] {
            assert_eq!(
                line.heard_after(listener, c, joined),
                0,
                "the muted page was heard"
            );
        }
    }
    let unmuted = t.mute(c, false).await;
    t.until("c is heard once it unmutes", STUCK, |_, line| {
        line.heard_after(a, c, unmuted) >= WITNESS && line.heard_after(b, c, unmuted) >= WITNESS
    })
    .await;
}
