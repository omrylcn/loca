//! The meeting mark (PROTO-12): kept only for a person seated in the running meeting writing to an agent brought into it, stored, and closing only that agent's turn.
use super::meeting_agents::{agent_frame, agents_are, connected_agent};
use super::meeting_kit::*;
use super::moderation_kit::{create_room, none_within};
use super::*;

/// `body` posted over REST under `session`; the stored message.
async fn post_as(base: &str, room: &str, session: &str, body: Value) -> Value {
    let response = reqwest::Client::new()
        .post(format!("{base}/rooms/{room}/messages"))
        .header("x-session-token", session)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let v: Value = response.json().await.unwrap_or(Value::Null);
    assert_eq!(status, 201, "post in {room}: {v}");
    v
}

fn asked(to: &str, kind: &str) -> Value {
    serde_json::json!({"sender": "x", "sender_type": kind, "target": to,
        "text": format!("@{to} is 412 merged?"), "meeting": true})
}

#[tokio::test]
async fn only_a_seated_persons_words_to_an_agent_in_the_meeting_keep_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, mut ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (deniz, _deniz_loca) = seated_member(&base, port, "desk", "meet-deniz").await;
    let bot = super::meeting_agents::agent_member(&base, "desk", "desk-bot").await;
    let _bot_ws = super::meeting_agents::listen(port, "desk", &bot).await;
    let bot_id = principal(&base, &bot).await;
    let (_, _other) = connected_agent(&base, port, "desk", "other-bot").await;
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut a, "desk", "page-ayse").await;
    let started = frame(&mut a, "meeting_roster").await["started_at"].clone();
    send(&mut a, agent_frame("desk", &bot_id, true)).await;
    agents_are(&mut a, "desk", &[&bot_id]).await;

    // Kept: a person seated in the meeting, to the agent in it.
    let kept = post_as(&base, "desk", &ayse, asked("desk-bot", "user")).await;
    assert_eq!(kept["meeting"], started, "{kept}");
    // Dropped: someone not seated in the meeting; an agent not brought in;
    // no target; a loca with no meeting running.
    let unseated = post_as(&base, "desk", &deniz, asked("desk-bot", "user")).await;
    assert!(unseated.get("meeting").is_none(), "{unseated}");
    let not_in = post_as(&base, "desk", &ayse, asked("other-bot", "user")).await;
    assert!(not_in.get("meeting").is_none(), "{not_in}");
    let mut untargeted = asked("desk-bot", "user");
    untargeted["target"] = Value::Null;
    let untargeted = post_as(&base, "desk", &ayse, untargeted).await;
    assert!(untargeted.get("meeting").is_none(), "{untargeted}");
    create_room(&base, "plain").await;
    super::moderation_kit::invite(&base, "plain", "meet-ayse").await;
    let elsewhere = post_as(&base, "plain", &ayse, asked("desk-bot", "user")).await;
    assert!(elsewhere.get("meeting").is_none(), "{elsewhere}");
    // Dropped: an agent claiming it.
    let from_agent = post_as(&base, "desk", &bot, asked("meet-ayse", "agent")).await;
    assert!(from_agent.get("meeting").is_none(), "{from_agent}");
    // A WebSocket `send` never carries it.
    super::moderation_kit::send(
        &mut ayse_loca,
        serde_json::json!({"t": "send", "target": "desk-bot", "text": "by socket", "meeting": true}),
    )
    .await;
    let echoed = wait_for(&mut ayse_loca, |v| {
        v["t"] == "msg" && v["message"]["text"] == "by socket"
    })
    .await;
    assert!(echoed["message"].get("meeting").is_none(), "{echoed}");

    // Stored: the loca's history says the same as the live answer.
    let stored = history(&base, "desk").await;
    let find = |id: &Value| stored.iter().find(|m| &m["id"] == id).cloned().unwrap();
    assert_eq!(find(&kept["id"])["meeting"], started);
    assert!(find(&unseated["id"]).get("meeting").is_none());
}

#[tokio::test]
async fn a_question_in_the_meeting_closes_the_asked_agents_turn_and_not_the_leads() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (bot_id, mut bot) = connected_agent(&base, port, "desk", "desk-bot").await;
    let (lead_id, mut lead) = connected_agent(&base, port, "desk", "lead-bot").await;
    let named = reqwest::Client::new()
        .post(format!("{base}/rooms/desk/lead"))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({"lead": "lead-bot"}))
        .send()
        .await
        .unwrap();
    assert_eq!(named.status(), 200);
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut a, "desk", "page-ayse").await;
    for id in [&bot_id, &lead_id] {
        send(&mut a, agent_frame("desk", id, true)).await;
    }
    agents_are(&mut a, "desk", &[&bot_id, &lead_id]).await;

    // The asked agent's turn closes at once, long before its 30 s window
    // (a turn of one message is delivered as `msg`).
    let question = post_as(&base, "desk", &ayse, asked("desk-bot", "user")).await;
    let carries = |v: &Value| {
        (v["t"] == "msg" && v["message"]["id"] == question["id"])
            || (v["t"] == "turn"
                && v["messages"]
                    .as_array()
                    .is_some_and(|list| list.iter().any(|m| m["id"] == question["id"])))
    };
    let delivered = wait_for(&mut bot, carries).await;
    assert!(
        delivered.to_string().contains("\"meeting\":"),
        "{delivered}"
    );
    // The Lead hears the whole loca, the question included, but its own
    // turn keeps its window: the mark is not for it.
    none_within(&mut lead, 3_000, carries).await;
}
