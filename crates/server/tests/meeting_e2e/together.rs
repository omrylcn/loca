//! A Birebir call beside a running meeting on the same server and audio channel: both run, and each makes its people busy for the other.
use std::time::{Duration, Instant};

use super::kit;
use super::sound::WITNESS;
use super::table::Table;

#[tokio::test]
async fn a_birebir_call_runs_beside_a_meeting_and_each_makes_its_people_busy_for_the_other() {
    let _turn = kit::exclusive().await;
    let mut t = Table::open("desk").await;
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    let can = t.member("meet-can").await;
    let eda = t.member("meet-eda").await;
    let fikret = t.member("meet-fikret").await;
    let gul = t.member("meet-gul").await;
    let meeting = [boss, ayse, can];
    for p in meeting {
        t.seated(p).await;
    }
    t.all_hear_all(&meeting, WITNESS).await;
    let base = t.base();
    let call_room = kit::birebir(&base, &t.people[eda].session.clone(), "meet-fikret").await;
    let gul_ayse = kit::birebir(&base, &t.people[gul].session.clone(), "meet-ayse").await;
    let from = Instant::now();

    // Ring, accept, the signalling both ways, connected.
    t.send(eda, serde_json::json!({"t": "invite", "room": call_room}))
        .await;
    let ringing = t.next(eda, "ringing", |v| v["t"] == "ringing").await;
    let id = ringing["call_id"].as_str().expect("call id").to_string();
    assert_eq!(
        t.next(fikret, "ringing", |v| v["t"] == "ringing").await["call_id"],
        id.as_str()
    );
    t.send(fikret, serde_json::json!({"t": "accept", "call_id": id}))
        .await;
    assert_eq!(
        t.next(eda, "accepted", |v| v["t"] == "accepted").await["initiator"],
        true
    );
    t.next(fikret, "accepted", |v| v["t"] == "accepted").await;
    let sdp = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    t.send(
        eda,
        serde_json::json!({"t": "offer", "call_id": id, "sdp": sdp}),
    )
    .await;
    assert_eq!(
        t.next(fikret, "offer", |v| v["t"] == "offer").await["sdp"],
        sdp
    );
    t.send(
        fikret,
        serde_json::json!({"t": "answer", "call_id": id, "sdp": sdp}),
    )
    .await;
    assert_eq!(
        t.next(eda, "answer", |v| v["t"] == "answer").await["sdp"],
        sdp
    );
    t.send(
        eda,
        serde_json::json!({"t": "ice", "call_id": id, "candidate": null}),
    )
    .await;
    assert!(t.next(fikret, "ice", |v| v["t"] == "ice").await["candidate"].is_null());
    for p in [eda, fikret] {
        t.send(p, serde_json::json!({"t": "connected", "call_id": id}))
            .await;
    }

    // Engaged both ways: someone in the answered call cannot join the meeting (`busy`), and an invite by or
    // to someone seated in the meeting answers `in_meeting`.
    assert_eq!(t.refused(eda).await, "busy");
    t.send(gul, serde_json::json!({"t": "invite", "room": gul_ayse}))
        .await;
    assert_eq!(
        t.next(gul, "in_meeting", |v| v["t"] == "error").await["code"],
        "in_meeting"
    );
    t.send(ayse, serde_json::json!({"t": "invite", "room": gul_ayse}))
        .await;
    assert_eq!(
        t.next(ayse, "in_meeting", |v| v["t"] == "error").await["code"],
        "in_meeting"
    );

    // The call talks a moment and ends with its one line.
    t.run_for(Duration::from_secs(2)).await;
    t.send(eda, serde_json::json!({"t": "end", "call_id": id}))
        .await;
    for p in [eda, fikret] {
        assert_eq!(
            t.next(p, "ended", |v| v["t"] == "ended").await["reason"],
            "ended"
        );
    }
    let eda_session = t.people[eda].session.clone();
    let lines: Vec<String> = kit::history_as(&base, &call_room, ("x-session-token", &eda_session))
        .await
        .into_iter()
        .filter(|m| m["kind"] == "call")
        .filter_map(|m| m["text"].as_str().map(str::to_string))
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(protocol::audio::is_talked_call_text(&lines[0]), "{lines:?}");

    // The meeting never noticed; the person whose call ended may join it now.
    {
        let line = t.voices.line();
        for listener in meeting {
            for speaker in meeting {
                if listener == speaker {
                    continue;
                }
                let heard = line.heard_list(listener, speaker, from);
                let gap = heard
                    .windows(2)
                    .map(|w| w[1].at.saturating_duration_since(w[0].at))
                    .max()
                    .expect("heard all along");
                assert!(
                    gap < Duration::from_secs(1),
                    "the meeting's sound stopped for {gap:?}"
                );
            }
        }
    }
    t.seated(eda).await;
    t.all_hear_all(&[boss, ayse, can, eda], WITNESS).await;
}
