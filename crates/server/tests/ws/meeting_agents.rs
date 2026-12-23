//! Agents in a Meeting (MEET-8): who brings one in, which agent may come, how many, and when one leaves; the real server, its audio channel and a fake media process.
use super::meeting_kit::*;
use super::moderation_kit::{create_room, moderate, none_within};
use super::*;

/// An agent's own long turn window: only a turn the server closes at once
/// arrives within a test's wait.
pub(super) const AGENT_TURNS: &str =
    "filter=mentions&turn_max=4&turn_idle_ms=30000&turn_max_wait_ms=60000";

/// An agent of the Building invited into `room`; its session.
pub(super) async fn agent_member(base: &str, room: &str, name: &str) -> String {
    let admitted: Value = super::moderation_kit::post(
        base,
        "/members",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name, "kind": "agent"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let key = admitted["token"].as_str().unwrap();
    let session: Value = super::moderation_kit::post(
        base,
        "/sessions",
        ("x-room-token", key),
        serde_json::json!({"name": name, "kind": "agent"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    // An agent's invite is never in the answer: it is called on its Lobby
    // line, and its own key's session sits down.
    let invited = super::moderation_kit::post(
        base,
        &format!("/rooms/{room}/invites"),
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name}),
    )
    .await;
    assert!(invited.status().is_success(), "invite {name} into {room}");
    session["session_token"].as_str().unwrap().to_string()
}

/// The agent's listener connection to `room`, as a kit opens it.
pub(super) async fn listen(port: u16, room: &str, session: &str) -> Socket {
    let mut ws = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/ws?room={room}&{AGENT_TURNS}"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    wait_for(&mut ws, |v| v["t"] == "memory").await;
    ws
}

/// An agent seated in `room` and connected to it: its principal and socket.
pub(super) async fn connected_agent(
    base: &str,
    port: u16,
    room: &str,
    name: &str,
) -> (String, Socket) {
    let session = agent_member(base, room, name).await;
    let ws = listen(port, room, &session).await;
    (principal(base, &session).await, ws)
}

pub(super) fn agent_frame(room: &str, agent: &str, seated: bool) -> Value {
    serde_json::json!({"t": "meeting_agent", "room": room, "agent": agent, "seated": seated})
}

/// The next roster of `room` whose agents are exactly `agents`, in order.
pub(super) async fn agents_are(ws: &mut Socket, room: &str, agents: &[&str]) -> Value {
    frame_where(ws, |v| {
        v["t"] == "meeting_roster"
            && v["room"] == room
            && v["agents"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a["principal_id"].as_str().unwrap())
                .eq(agents.iter().copied())
    })
    .await
}

#[tokio::test]
async fn only_a_seated_person_brings_in_a_connected_agent_of_the_loca_and_at_most_three() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    create_room(&base, "plain").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (deniz, _deniz_loca) = seated_member(&base, port, "desk", "meet-deniz").await;
    let deniz_id = principal(&base, &deniz).await;
    let mut bots = Vec::new();
    for n in 1..=4 {
        bots.push(connected_agent(&base, port, "desk", &format!("desk-bot-{n}")).await);
    }
    let ids: Vec<&str> = bots.iter().map(|(id, _)| id.as_str()).collect();
    // Seated in the loca but not connected; connected, but to another loca.
    let quiet = agent_member(&base, "desk", "quiet-bot").await;
    let quiet_id = principal(&base, &quiet).await;
    let (far_id, _far) = connected_agent(&base, port, "plain", "far-bot").await;

    let (mut a, _) = audio(port, &ayse).await;
    let (mut d, _) = audio(port, &deniz).await;
    join(&mut a, "desk", "page-ayse").await;

    // Someone not seated in the meeting brings in nobody.
    send(&mut d, agent_frame("desk", ids[0], true)).await;
    let error = frame(&mut d, "meeting_error").await;
    assert_eq!(
        (&error["code"], &error["for"]),
        (&"not_seated".into(), &"meeting_agent".into())
    );

    // A seated person brings in a connected agent of the loca: the roster
    // names it and who brought it, the summary counts it.
    send(&mut a, agent_frame("desk", ids[0], true)).await;
    let roster = agents_are(&mut a, "desk", &ids[..1]).await;
    assert_eq!(
        roster["agents"][0],
        serde_json::json!({"principal_id": ids[0], "name": "desk-bot-1", "added_by": "meet-ayse"})
    );
    assert_eq!(
        roster["people"].as_array().unwrap().len(),
        1,
        "no seat for it"
    );
    frame_where(&mut d, |v| {
        v["t"] == "meetings" && v["rooms"][0]["agents"] == 1
    })
    .await;

    // Not connected, not in this loca, or a person: forbidden.
    for who in [
        quiet_id.as_str(),
        far_id.as_str(),
        deniz_id.as_str(),
        "pr_nobody",
    ] {
        assert_eq!(
            refused(&mut a, agent_frame("desk", who, true)).await,
            "forbidden",
            "{who}"
        );
    }
    // One act per person and agent every 3 s.
    assert_eq!(
        refused(&mut a, agent_frame("desk", ids[0], false)).await,
        "rate"
    );

    // At most three.
    send(&mut a, agent_frame("desk", ids[1], true)).await;
    agents_are(&mut a, "desk", &ids[..2]).await;
    send(&mut a, agent_frame("desk", ids[2], true)).await;
    agents_are(&mut a, "desk", &ids[..3]).await;
    assert_eq!(
        refused(&mut a, agent_frame("desk", ids[3], true)).await,
        "full"
    );

    // Anyone seated may take one out; the agent stays seated in the loca.
    join(&mut d, "desk", "page-deniz").await;
    send(&mut d, agent_frame("desk", ids[1], false)).await;
    agents_are(&mut a, "desk", &[ids[0], ids[2]]).await;
    send(&mut d, agent_frame("desk", ids[3], true)).await;
    let roster = agents_are(&mut a, "desk", &[ids[0], ids[2], ids[3]]).await;
    assert_eq!(roster["agents"][2]["added_by"], "meet-deniz");
}

#[tokio::test]
async fn an_agent_muted_in_the_loca_leaves_at_the_sweep_and_a_listener_restart_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let one = agent_member(&base, "desk", "desk-bot-1").await;
    let two = agent_member(&base, "desk", "desk-bot-2").await;
    let (one_id, two_id) = (principal(&base, &one).await, principal(&base, &two).await);
    let _one_ws = listen(port, "desk", &one).await;
    let two_ws = listen(port, "desk", &two).await;
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut a, "desk", "page-ayse").await;
    send(&mut a, agent_frame("desk", &one_id, true)).await;
    agents_are(&mut a, "desk", &[&one_id]).await;
    send(&mut a, agent_frame("desk", &two_id, true)).await;
    agents_are(&mut a, "desk", &[&one_id, &two_id]).await;

    // The listener restarts: its connection closes and comes back within
    // the minute; the agent stays through several sweeps.
    drop(two_ws);
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let _two_again = listen(port, "desk", &two).await;
    none_within(&mut a, 3_000, |v| {
        v["t"] == "meeting_roster" && v["agents"].as_array().is_some_and(|list| list.len() < 2)
    })
    .await;

    // A moderation mute in the loca takes it out at the next sweep.
    moderate(&base, "desk", "mute", "desk-bot-1").await;
    agents_are(&mut a, "desk", &[&two_id]).await;
}

#[tokio::test]
async fn an_agent_banned_in_the_loca_leaves_the_meeting_at_once_and_its_mark_goes() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (bot_id, _bot_ws) = connected_agent(&base, port, "desk", "desk-bot").await;
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut a, "desk", "page-ayse").await;
    send(&mut a, agent_frame("desk", &bot_id, true)).await;
    agents_are(&mut a, "desk", &[&bot_id]).await;

    // A ban takes the name out of the loca's member list at once; the
    // meeting still knows the agent by it, and lets it go at the next
    // sweep, not after the minute an absent listener is given.
    moderate(&base, "desk", "ban", "desk-bot").await;
    tokio::time::timeout(
        Duration::from_millis(3_000),
        agents_are(&mut a, "desk", &[]),
    )
    .await
    .expect("a banned agent leaves the meeting within the next sweep");

    let posted: Value = reqwest::Client::new()
        .post(format!("{base}/rooms/desk/messages"))
        .header("x-session-token", &ayse)
        .json(
            &serde_json::json!({"sender": "x", "sender_type": "user", "target": "desk-bot",
            "text": "@desk-bot are you there?", "meeting": true}),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(posted.get("meeting").is_none(), "{posted}");
}
