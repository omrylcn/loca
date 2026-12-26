//! The coworker rules at the door (review 3): every access by a ruled agent
//! goes through one function computed from current state, so no drift
//! (suspend, resume, a ban, a new coworker, a race) leaves a way in. The
//! attacker review's probes A1-A10, and one live-socket test per event that
//! can change the door's answer, plus the sweep that backs them up. Names
//! are invented per test.
use super::coworker_rules::{
    agents, building, call, call_in, entry, floor, floor_members, invite_names, loca,
    make_coworker, member, on_floor, pass, smaster, switch, Building, Who, MASTER,
};
use super::*;
use serde_json::json;

pub(super) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) async fn read(base: &str, room: &str, who: (&str, &str)) -> u16 {
    call("GET", format!("{base}/rooms/{room}/messages"), who, None)
        .await
        .0
}

pub(super) async fn say(
    base: &str,
    room: &str,
    who: (&str, &str),
    sender: &str,
    text: &str,
) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/rooms/{room}/messages"),
        who,
        Some(json!({ "sender": sender, "sender_type": "agent", "text": text })),
    )
    .await
}

pub(super) async fn open_dm(base: &str, who: (&str, &str), name: &str) -> String {
    let (status, said) = call(
        "POST",
        format!("{base}/birebirs"),
        who,
        Some(json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
    said["birebir"]["room"].as_str().unwrap().to_string()
}

pub(super) async fn suspend(base: &str, who: &Who, on: bool) {
    let (status, said) = call(
        "POST",
        format!("{base}/members/{}/suspension", member_ref(&who.key)),
        MASTER,
        Some(json!({ "suspended": on })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
}

/// The agent's own socket in `room`, signed in by its session; it has seen
/// its history, so the server holds it as live.
pub(super) async fn socket(b: &Building, room: &str, name: &str, agent: &Who) -> Socket {
    let mut ws = connect_ws_protocols(
        format!(
            "ws://127.0.0.1:{}/ws?room={room}&name={name}&type=agent",
            b.port
        ),
        &["loca.v1".into(), format!("loca.session.{}", agent.session)],
    )
    .await;
    wait_for(&mut ws, |v| v["t"] == "history").await;
    ws
}

/// Does the socket end within `secs` seconds?
pub(super) async fn ends_within(ws: &mut Socket, secs: u64) -> bool {
    let deadline = tokio::time::sleep(Duration::from_secs(secs));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return false,
            item = ws.next() => match item {
                None | Some(Err(_)) | Some(Ok(WsMessage::Close(_))) => return true,
                Some(Ok(WsMessage::Text(txt))) => {
                    let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
                    if v["t"] == "kicked" || v["t"] == "evicted" {
                        return true;
                    }
                }
                Some(Ok(_)) => {}
            },
        }
    }
}

/// The Master's request id for `agent`'s waiting entry, from the Master's list.
pub(super) async fn masters_request(base: &str, agent: &Who) -> String {
    let (_, view) = call("GET", format!("{base}/coworker/agents"), MASTER, None).await;
    view["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["agent"]["id"] == agent.id.as_str())
        .unwrap_or_else(|| panic!("a request for the Master: {view}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A1. An agent whose coworker is the Master, put on a floor by a Smaster:
/// the Master is asked, and until it answers the agent neither sits there
/// nor reads the floor's locas.
#[tokio::test]
async fn a1_a_smasters_floor_add_of_a_master_coworker_agent_asks_the_master() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd1", "agent").await;
    let deputy = smaster(base, "kite-cd1").await;
    let loft = floor(base, deputy.h(), "Loft cd1").await;
    loca(base, "attic-cd1", Some(&loft)).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = on_floor(base, deputy.h(), &loft, &agent).await;
    assert_eq!(status, 202, "the Master is asked: {said}");
    assert!(!floor_members(base, &loft).await.contains(&agent.id));
    assert!(read(base, "attic-cd1", agent.h()).await >= 400);
    let id = masters_request(base, &agent).await;
    assert_eq!(entry(base, MASTER, &id, "accept").await.0, 200);
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    assert_eq!(read(base, "attic-cd1", agent.h()).await, 200);
}

/// A2. An agent and a human cannot pair up alone while the rules are on:
/// the human's accept waits for the Master. Once the Master accepts, the
/// old coworker's grants stop counting and its pass seats end, and the new
/// coworker takes no pass seat where it granted nothing.
#[tokio::test]
async fn a2_a_new_coworker_waits_for_the_master_and_the_old_access_ends() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd2", "agent").await;
    let first = member(base, "wren-cd2", "user").await;
    let outsider = member(base, "heron-cd2", "user").await;
    make_coworker(base, &agent, &first).await;
    loca(base, "den-cd2", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    // While on: the first coworker grants the den.
    let (status, said) = call_in(base, MASTER, "den-cd2", "tern-cd2").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, first.h(), &id, "accept").await.0, 200);
    assert_eq!(read(base, "den-cd2", first.h()).await, 200);
    assert_eq!(read(base, "den-cd2", agent.h()).await, 200);

    let (status, asked) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": "heron-cd2" })),
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let request = asked["pending"]["id"].to_string();
    let (status, said) = call(
        "POST",
        format!("{base}/coworker-requests/{request}/accept"),
        outsider.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["state"], "awaiting_master", "{said}");
    // Not yet its coworker: no agents, no pass, no den; its list says the
    // request waits for the Master, so nothing is asked of them again.
    let waiting = agents(base, &outsider).await;
    assert_eq!(waiting["agents"], json!([]));
    assert_eq!(
        waiting["coworker_requests"][0]["state"], "awaiting_master",
        "{waiting}"
    );
    assert!(pass(base, &outsider, &agent, "join", "den-cd2").await.0 >= 400);
    assert_eq!(
        read(base, "den-cd2", agent.h()).await,
        200,
        "nothing changed yet"
    );

    let (status, said) = call(
        "POST",
        format!("{base}/coworker-requests/{request}/accept"),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "the Master approves: {said}");
    assert!(
        read(base, "den-cd2", first.h()).await >= 400,
        "the old pass seat ended"
    );
    assert!(
        read(base, "den-cd2", agent.h()).await >= 400,
        "the old grant no longer counts"
    );
    assert!(pass(base, &outsider, &agent, "join", "den-cd2").await.0 >= 400);
    assert!(read(base, "den-cd2", outsider.h()).await >= 400);
}

/// A3. A reaction in a birebir read-only for the agent is refused.
#[tokio::test]
async fn a3_an_agent_reacts_only_where_it_may_write() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd3", "agent").await;
    let human = member(base, "wren-cd3", "user").await;
    let deputy = smaster(base, "kite-cd3").await;
    make_coworker(base, &agent, &human).await;
    let dm = open_dm(base, deputy.h(), "tern-cd3").await;
    let (status, msg) = call(
        "POST",
        format!("{base}/rooms/{dm}/messages"),
        deputy.h(),
        Some(json!({ "sender": "kite-cd3", "sender_type": "user", "text": "ping" })),
    )
    .await;
    assert!(status < 300, "{status} {msg}");
    let id = msg["id"].as_u64().unwrap();
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/{dm}/messages/{id}/reactions"),
        agent.h(),
        Some(json!({ "emoji": "♥", "active": true })),
    )
    .await;
    assert_eq!(status, 403, "{said}");
    assert_eq!(read(base, &dm, agent.h()).await, 200, "it still reads");
}

/// A4. The writer is the credential's: a session taken with the agent's
/// birebir invite writes no note, and no post, in a birebir read-only for
/// it.
#[tokio::test]
async fn a4_an_invite_session_writes_nothing_in_a_held_birebir() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd4", "agent").await;
    let human = member(base, "wren-cd4", "user").await;
    let deputy = smaster(base, "kite-cd4").await;
    make_coworker(base, &agent, &human).await;
    let dm = open_dm(base, deputy.h(), "tern-cd4").await;
    let invite = lobby_invite(base, &agent.key, &dm).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, session) = call(
        "POST",
        format!("{base}/sessions"),
        ("x-room-token", invite.as_str()),
        Some(json!({ "name": "tern-cd4", "kind": "agent", "loca": dm })),
    )
    .await;
    assert!(status < 300, "{status} {session}");
    let scoped = session["session_token"].as_str().unwrap().to_string();
    let h = ("x-session-token", scoped.as_str());
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/{dm}/notes"),
        h,
        Some(json!({ "key": "plan", "title": "Plan", "body": "held", "by": "tern-cd4" })),
    )
    .await;
    assert_eq!(status, 403, "{said}");
    assert_eq!(say(base, &dm, h, "tern-cd4", "held").await.0, 403);
    // Nor with the invite itself, under another name.
    let bare = say(
        base,
        &dm,
        ("x-room-token", invite.as_str()),
        "tern-cd4-bot",
        "held",
    )
    .await;
    assert!((400..500).contains(&bare.0), "{bare:?}");
}

/// A5. Without REQUIRE_SESSIONS a writer could name itself in the body: the
/// switch does not turn on there.
#[tokio::test]
async fn a5_the_switch_needs_require_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT_NO_SESSIONS,
        &[
            (
                "DB_PATH",
                dir.path().join("x.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_INVITE", "1".to_string()),
        ],
    )
    .await;
    let (status, said) = call(
        "PUT",
        format!("http://127.0.0.1:{port}/building/settings"),
        ("x-admin-token", ROOT_NO_SESSIONS),
        Some(json!({ "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 409, "{said}");
    assert!(
        said.as_str()
            .unwrap_or_default()
            .contains("REQUIRE_SESSIONS"),
        "{said}"
    );
}

const ROOT_NO_SESSIONS: &str = "cw-door-no-sessions";

/// A6. "Take out" of a floor loca would change nothing (the agent enters by
/// its floor): it is refused with a reason, and the agent is still in.
#[tokio::test]
async fn a6_take_out_of_a_floor_loca_is_refused_with_a_reason() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd6", "agent").await;
    let human = member(base, "wren-cd6", "user").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, MASTER, "Loft cd6").await;
    for who in [&human, &agent] {
        assert_eq!(on_floor(base, MASTER, &loft, who).await.0, 200);
    }
    loca(base, "attic-cd6", Some(&loft)).await;
    assert_eq!(call_in(base, MASTER, "attic-cd6", "tern-cd6").await.0, 201);
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = pass(base, &human, &agent, "leave", "attic-cd6").await;
    assert_eq!(status, 409, "{said}");
    assert!(
        said.as_str().unwrap_or_default().contains("floor"),
        "{said}"
    );
    assert_eq!(read(base, "attic-cd6", agent.h()).await, 200);
}

/// A request stands while the agent that asks is suspended: its human is
/// told so (409, not that there is none), anyone else learns nothing, and
/// once the agent is back the same request is answered.
#[tokio::test]
async fn a_request_outlives_its_agents_suspension() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd20", "agent").await;
    let human = member(base, "wren-cd20", "user").await;
    let other = member(base, "heron-cd20", "user").await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, asked) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": "wren-cd20" })),
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let id = asked["pending"]["id"].to_string();
    assert_eq!(
        agents(base, &human).await["coworker_requests"][0]["state"],
        "pending"
    );
    suspend(base, &agent, true).await;
    for verb in ["accept", "decline"] {
        let url = format!("{base}/coworker-requests/{id}/{verb}");
        let (status, said) = call("POST", url.clone(), human.h(), None).await;
        assert_eq!(status, 409, "{said}");
        assert_eq!(
            said,
            "@tern-cd20 is suspended: no coworker is set for it until it is back"
        );
        assert_eq!(call("POST", url, other.h(), None).await.0, 404);
    }
    suspend(base, &agent, false).await;
    let (status, said) = call(
        "POST",
        format!("{base}/coworker-requests/{id}/decline"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["state"], "declined", "{said}");
}

/// A7. While its coworker is suspended the agent is the Master's: a
/// Smaster's floor add asks the Master. Resumed, nothing was added, and the
/// switch turns on again with no conflict.
#[tokio::test]
async fn a7_a_suspended_coworker_leaves_no_agent_on_a_floor_after_the_resume() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd7", "agent").await;
    let human = member(base, "wren-cd7", "user").await;
    let deputy = smaster(base, "kite-cd7").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, deputy.h(), "Loft cd7").await;
    loca(base, "attic-cd7", Some(&loft)).await;
    assert_eq!(switch(base, true).await.0, 200);
    suspend(base, &human, true).await;
    let (status, said) = on_floor(base, deputy.h(), &loft, &agent).await;
    assert_eq!(status, 202, "the Master is asked: {said}");
    suspend(base, &human, false).await;
    assert!(!floor_members(base, &loft).await.contains(&agent.id));
    assert!(read(base, "attic-cd7", agent.h()).await >= 400);
    assert_eq!(switch(base, false).await.0, 200);
    assert_eq!(switch(base, true).await.0, 200, "no conflict was left");
}

/// A8. A floor add racing the coworker's removal never leaves the agent on
/// the floor without its coworker.
#[tokio::test]
async fn a8_a_floor_add_racing_the_coworkers_removal_leaves_no_conflict() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd8", "agent").await;
    let human = member(base, "wren-cd8", "user").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, MASTER, "Loft cd8").await;
    assert_eq!(switch(base, true).await.0, 200);
    let mut broken = 0;
    for _ in 0..60 {
        assert_eq!(on_floor(base, MASTER, &loft, &human).await.0, 200);
        let add = on_floor(base, MASTER, &loft, &agent);
        let remove = call(
            "DELETE",
            format!("{base}/groups/{loft}/members/{}", human.id),
            MASTER,
            None,
        );
        tokio::join!(add, remove);
        let members = floor_members(base, &loft).await;
        if members.contains(&agent.id) && !members.contains(&human.id) {
            broken += 1;
        }
        let _ = call(
            "DELETE",
            format!("{base}/groups/{loft}/members/{}", agent.id),
            MASTER,
            None,
        )
        .await;
    }
    assert_eq!(
        broken, 0,
        "an agent was left on a floor without its coworker"
    );
}

/// A9. A floor add racing the switch turning on never leaves the rules on
/// with the agent working on a floor without its coworker: on the floor,
/// it is held there (the switch no longer waits, owner 2026-12-14).
#[tokio::test]
async fn a9_a_floor_add_racing_the_switch_leaves_no_conflict() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd9", "agent").await;
    let human = member(base, "wren-cd9", "user").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, MASTER, "Loft cd9").await;
    loca(base, "attic-cd9", Some(&loft)).await;
    let mut broken = 0;
    for _ in 0..60 {
        let add = on_floor(base, MASTER, &loft, &agent);
        let on = switch(base, true);
        tokio::join!(add, on);
        let (_, settings) = call("GET", format!("{base}/building/settings"), MASTER, None).await;
        if settings["coworker_rules"] == true
            && floor_members(base, &loft).await.contains(&agent.id)
            && read(base, "attic-cd9", agent.h()).await == 200
        {
            broken += 1;
        }
        let _ = switch(base, false).await;
        let _ = call(
            "DELETE",
            format!("{base}/groups/{loft}/members/{}", agent.id),
            MASTER,
            None,
        )
        .await;
    }
    assert_eq!(broken, 0, "the rules were on with a conflict");
}

/// A10. A coworker banned from a loca does not take its agent out (that is
/// the Operator's to decide); it is told that loca unnamed, cannot join it,
/// and takes its agent out by the seat's handle.
#[tokio::test]
async fn a10_a_banned_coworker_sees_the_loca_unnamed_and_takes_out_by_handle() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cd10", "agent").await;
    let human = member(base, "wren-cd10", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-cd10", None).await;
    for name in ["tern-cd10", "wren-cd10"] {
        assert_eq!(call_in(base, MASTER, "den-cd10", name).await.0, 201);
    }
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/den-cd10/moderate"),
        MASTER,
        Some(json!({ "action": "ban", "name": "wren-cd10" })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
    assert_eq!(
        read(base, "den-cd10", agent.h()).await,
        200,
        "the agent stays"
    );
    let view = agents(base, &human).await;
    assert!(!view.to_string().contains("den-cd10"), "{view}");
    let seat = &view["agents"][0]["seats"][0];
    assert_eq!(seat["hidden"], true, "{view}");
    let handle = seat["seat"].as_str().unwrap().to_string();
    assert!(pass(base, &human, &agent, "join", "den-cd10").await.0 >= 400);
    let (status, said) = call(
        "POST",
        format!("{base}/coworker/agents/{}/leave", agent.id),
        human.h(),
        Some(json!({ "seat": handle })),
    )
    .await;
    assert_eq!(status, 204, "{said}");
    assert!(read(base, "den-cd10", agent.h()).await >= 400);
}

/// The agent in a Ground loca by a grant of its coworker (it accepted the
/// Master's call; a Master's call beside it is the Master's own grant, which
/// outlives a coworker change: `ws/coworker_consent::r8_…`), with its socket
/// open. Returns the building, the agent,
/// its coworker and the socket.
async fn granted_socket(tag: &str) -> (Building, Who, Who, Socket) {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, &format!("tern-{tag}"), "agent").await;
    let human = member(base, &format!("wren-{tag}"), "user").await;
    make_coworker(base, &agent, &human).await;
    let room = format!("den-{tag}");
    loca(base, &room, None).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call_in(base, MASTER, &room, &format!("tern-{tag}")).await;
    assert_eq!(status, 202, "the coworker is asked: {said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    let ws = socket(&b, &room, &format!("tern-{tag}"), &agent).await;
    (b, agent, human, ws)
}

/// Event: a coworker change (the Master's). The old grant stops counting:
/// the agent's live socket there ends.
#[tokio::test]
async fn a_coworker_change_ends_the_agents_socket_where_the_old_grant_was() {
    let (b, agent, _human, mut ws) = granted_socket("ce1").await;
    let other = member(&b.base, "heron-ce1", "user").await;
    make_coworker(&b.base, &agent, &other).await;
    assert!(ends_within(&mut ws, 3).await);
}

/// Event: suspend. The suspended coworker no longer counts: the agent is the
/// Master's, the Master granted nothing there, and its socket ends.
#[tokio::test]
async fn a_suspended_coworker_ends_the_agents_socket() {
    let (b, _agent, human, mut ws) = granted_socket("ce2").await;
    suspend(&b.base, &human, true).await;
    assert!(ends_within(&mut ws, 3).await);
}

/// Event: resume. An agent the Master put on a floor while its coworker was
/// suspended loses that floor's locas when the coworker, not on the floor,
/// comes back.
#[tokio::test]
async fn a_resumed_coworker_off_the_floor_ends_the_agents_socket() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-ce3", "agent").await;
    let human = member(base, "wren-ce3", "user").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, MASTER, "Loft ce3").await;
    loca(base, "attic-ce3", Some(&loft)).await;
    assert_eq!(switch(base, true).await.0, 200);
    suspend(base, &human, true).await;
    assert_eq!(
        on_floor(base, MASTER, &loft, &agent).await.0,
        200,
        "the Master's own add"
    );
    let mut ws = socket(&b, "attic-ce3", "tern-ce3", &agent).await;
    suspend(base, &human, false).await;
    assert!(ends_within(&mut ws, 3).await);
}

/// Event: the coworker taken off a floor (the cascade takes the agent off).
#[tokio::test]
async fn a_coworker_taken_off_a_floor_ends_the_agents_socket_there() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-ce4", "agent").await;
    let human = member(base, "wren-ce4", "user").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, MASTER, "Loft ce4").await;
    for who in [&human, &agent] {
        assert_eq!(on_floor(base, MASTER, &loft, who).await.0, 200);
    }
    loca(base, "attic-ce4", Some(&loft)).await;
    assert_eq!(switch(base, true).await.0, 200);
    let mut ws = socket(&b, "attic-ce4", "tern-ce4", &agent).await;
    let (status, _) = call(
        "DELETE",
        format!("{base}/groups/{loft}/members/{}", human.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(ends_within(&mut ws, 3).await);
}

/// Event: a grant ends (the coworker takes the agent out).
#[tokio::test]
async fn a_take_out_ends_the_agents_socket() {
    let (b, agent, human, mut ws) = granted_socket("ce5").await;
    assert_eq!(
        pass(&b.base, &human, &agent, "leave", "den-ce5").await.0,
        204
    );
    assert!(ends_within(&mut ws, 3).await);
}

/// Event: a ban. On the agent it ends its socket (the ordinary door); on its
/// coworker it does not (the Operator decides about the agent).
#[tokio::test]
async fn a_ban_ends_the_banned_agents_socket_and_not_for_its_coworkers_ban() {
    let (b, _agent, _human, mut ws) = granted_socket("ce6").await;
    let ban = |name: &str| {
        let url = format!("{}/rooms/den-ce6/moderate", b.base);
        let body = json!({ "action": "ban", "name": name });
        async move { call("POST", url, MASTER, Some(body)).await.0 }
    };
    assert!(ban("wren-ce6").await < 300);
    assert!(
        !ends_within(&mut ws, 2).await,
        "the coworker's ban keeps the agent"
    );
    assert!(ban("tern-ce6").await < 300);
    assert!(ends_within(&mut ws, 3).await);
    // Unbanned, it opens its socket again: the grant still counts.
    let (status, _) = call(
        "POST",
        format!("{}/rooms/den-ce6/moderate", b.base),
        MASTER,
        Some(json!({ "action": "unban", "name": "tern-ce6" })),
    )
    .await;
    assert!(status < 300);
}

/// Event: a loca move onto a floor the agent is not on ends its socket.
#[tokio::test]
async fn a_loca_moved_onto_another_floor_ends_the_agents_socket() {
    let (b, _agent, _human, mut ws) = granted_socket("ce7").await;
    let loft = floor(&b.base, MASTER, "Loft ce7").await;
    let (status, said) = call(
        "PUT",
        format!("{}/rooms/den-ce7/group", b.base),
        MASTER,
        Some(json!({ "group": loft })),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert!(ends_within(&mut ws, 3).await);
}

/// Events that cannot narrow the door: the switch turning on (a seat from
/// before is prior) and off, and a floor add. None ends a socket.
#[tokio::test]
async fn the_switch_and_a_floor_add_end_no_socket_they_do_not_refuse() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-ce8", "agent").await;
    let human = member(base, "wren-ce8", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-ce8", None).await;
    assert_eq!(call_in(base, MASTER, "den-ce8", "tern-ce8").await.0, 201);
    let mut ws = socket(&b, "den-ce8", "tern-ce8", &agent).await;
    assert_eq!(switch(base, true).await.0, 200);
    let loft = floor(base, MASTER, "Loft ce8").await;
    assert_eq!(on_floor(base, MASTER, &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, MASTER, &loft, &agent).await.0, 200);
    assert_eq!(switch(base, false).await.0, 200);
    assert!(!ends_within(&mut ws, 2).await);
    assert_eq!(read(base, "den-ce8", agent.h()).await, 200);
}

/// The backstop: a change the server is not told of (here the coworker
/// rewritten in the database behind it) is caught by the sweep, which ends
/// the refused socket within one round.
#[tokio::test]
async fn the_sweep_ends_a_refused_socket_no_event_reported() {
    let (b, agent, _human, mut ws) = granted_socket("ce9").await;
    let other = member(&b.base, "heron-ce9", "user").await;
    rusqlite::Connection::open(b.db())
        .unwrap()
        .execute(
            "UPDATE coworkers SET human_principal = ?1 WHERE agent_principal = ?2 AND state = 'accepted'",
            [&other.id, &agent.id],
        )
        .unwrap();
    assert!(ends_within(&mut ws, 20).await, "the sweep closed it");
    let _ = invite_names(&b.base, "den-ce9").await;
}
