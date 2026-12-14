//! The coworker rules after the attacker's second review (review 4): a
//! prior floor record that outlived its human coworker, the Master's own
//! accepted floor add, names a coworker is told, the birebir's Master call
//! as a write, consent instead of reach for a call, a mentat room, and the
//! typing frames a socket may send. Names are invented per test.
use super::coworker_door::{ends_within, open_dm, read, say, socket, suspend, Socket};
use super::coworker_rules::{
    agents, building, call, call_in, entry, floor, floor_members, invite_names, loca,
    make_coworker, member, on_floor, pass, smaster, switch, Building, Who, MASTER,
};
use super::*;
use serde_json::json;

/// The waiting request `who` answers for `agent`, from its own list.
async fn request_for(base: &str, who: (&str, &str), agent: &Who) -> String {
    let (_, view) = call("GET", format!("{base}/coworker/agents"), who, None).await;
    view["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["agent"]["id"] == agent.id.as_str() && r["can_answer"] == true)
        .unwrap_or_else(|| panic!("a request to answer: {view}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// M1 (suspend). The switch turned on over an agent on a floor beside its
/// human coworker. While the human is suspended the agent counts as the
/// Master's, whom nothing lets onto that floor: the door shuts, though the
/// agent was on the floor at switch-on. Resumed, the human's floor opens it.
#[tokio::test]
async fn m1_a_prior_floor_does_not_outlive_the_human_coworker() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc1", "agent").await;
    let human = member(base, "wren-cc1", "user").await;
    let deputy = smaster(base, "kite-cc1").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, deputy.h(), "Loft cc1").await;
    loca(base, "attic-cc1", Some(&loft)).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(read(base, "attic-cc1", agent.h()).await, 200);
    suspend(base, &human, true).await;
    assert!(read(base, "attic-cc1", agent.h()).await >= 400);
    assert!(say(base, "attic-cc1", agent.h(), "tern-cc1", "in?").await.0 >= 400);
    suspend(base, &human, false).await;
    assert_eq!(read(base, "attic-cc1", agent.h()).await, 200);
}

/// M1 (the revoke/leave event). The human coworker leaves the Building: its
/// agent counts as the Master's, is held on every floor the Master did not
/// put it on (it stays a member: the coverage analysis' D6), and its live
/// socket in the floor's loca ends at once.
#[tokio::test]
async fn m1_a_coworker_leaving_the_building_holds_its_agent_on_its_floors() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc2", "agent").await;
    let human = member(base, "wren-cc2", "user").await;
    let deputy = smaster(base, "kite-cc2").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, deputy.h(), "Loft cc2").await;
    loca(base, "attic-cc2", Some(&loft)).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    assert_eq!(call_in(base, MASTER, "attic-cc2", "tern-cc2").await.0, 201);
    assert_eq!(switch(base, true).await.0, 200);
    let mut ws = socket(&b, "attic-cc2", "tern-cc2", &agent).await;
    let (left, said) = call(
        "POST",
        format!("{base}/membership/leave"),
        human.h(),
        Some(json!({ "confirm": "leave" })),
    )
    .await;
    assert!(left < 300, "{left} {said}");
    assert!(ends_within(&mut ws, 3).await, "the leave ends the socket");
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    assert!(read(base, "attic-cc2", agent.h()).await >= 400);
    // The switch turns off and on again over it, and it is still held.
    assert_eq!(switch(base, false).await.0, 200);
    assert_eq!(read(base, "attic-cc2", agent.h()).await, 200);
    assert_eq!(switch(base, true).await.0, 200);
    assert!(read(base, "attic-cc2", agent.h()).await >= 400);
}

/// L1. The Master accepts a Smaster's floor add of an agent whose
/// coworker is the Master: the membership is the Master's, so the switch
/// turns on again over it after it went off.
#[tokio::test]
async fn l1_the_masters_accepted_floor_add_counts_as_the_masters() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc3", "agent").await;
    let deputy = smaster(base, "kite-cc3").await;
    let loft = floor(base, deputy.h(), "Loft cc3").await;
    loca(base, "attic-cc3", Some(&loft)).await;
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 202);
    let id = request_for(base, MASTER, &agent).await;
    assert_eq!(entry(base, MASTER, &id, "accept").await.0, 200);
    assert_eq!(read(base, "attic-cc3", agent.h()).await, 200);
    assert_eq!(switch(base, false).await.0, 200);
    let (again, said) = switch(base, true).await;
    assert_eq!(again, 200, "no conflict over the Master's own add: {said}");
}

/// L2. A coworker is told the name of a seat only where it may enter or
/// where it (or the Master) let its agent in. A seat its agent held before
/// the switch, in a Ground loca the coworker is not in, shows unnamed, with
/// a handle to take the agent out by.
#[tokio::test]
async fn l2_a_coworker_is_not_told_a_ground_loca_it_may_not_enter() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc4", "agent").await;
    let human = member(base, "wren-cc4", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-cc4", None).await;
    assert_eq!(call_in(base, MASTER, "den-cc4", "tern-cc4").await.0, 201);
    assert_eq!(switch(base, true).await.0, 200);
    let view = agents(base, &human).await;
    let seat = &view["agents"][0]["seats"][0];
    assert_eq!(seat["hidden"], true, "{view}");
    assert!(seat["loca"].is_null() && seat["seat"].is_string(), "{view}");
    assert!(!view.to_string().contains("den-cc4"), "{view}");
}

/// L3. `POST /birebirs/:room/master` is a write: an agent the rules hold
/// in a birebir neither calls the Master in nor opens its history. In one
/// with its coworker it may.
#[tokio::test]
async fn l3_a_held_agent_does_not_call_the_master_into_its_birebir() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc5", "agent").await;
    let human = member(base, "wren-cc5", "user").await;
    let other = member(base, "heron-cc5", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-cc5", None).await;
    assert_eq!(call_in(base, MASTER, "den-cc5", "tern-cc5").await.0, 201);
    assert_eq!(call_in(base, MASTER, "den-cc5", "heron-cc5").await.0, 201);
    assert_eq!(call_in(base, MASTER, "den-cc5", "wren-cc5").await.0, 201);
    let held = open_dm(base, other.h(), "tern-cc5").await;
    let own = open_dm(base, human.h(), "tern-cc5").await;
    assert_eq!(switch(base, true).await.0, 200);
    let master = |room: &str, action: &str| {
        call(
            "POST",
            format!("{base}/birebirs/{room}/master"),
            agent.h(),
            Some(json!({ "action": action })),
        )
    };
    assert_eq!(master(&held, "call").await.0, 403);
    assert_eq!(master(&held, "history").await.0, 403);
    let (_, view) = call("GET", format!("{base}/birebirs"), other.h(), None).await;
    assert!(!view.to_string().contains("\"master_in\":true"), "{view}");
    assert_eq!(master(&own, "call").await.0, 200);
}

/// L4. The rule is the coworker's consent, not its reach. A Smaster
/// coworker is in every Ground loca by rank, yet another rank's call of its
/// agent files a request; its own call lets the agent in.
#[tokio::test]
async fn l4_a_call_by_another_rank_asks_a_smaster_coworker() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc6", "agent").await;
    let mine = smaster(base, "kite-cc6").await;
    let other = smaster(base, "lark-cc6").await;
    make_coworker(base, &agent, &mine).await;
    loca(base, "den-cc6", None).await;
    loca(base, "nook-cc6", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call_in(base, other.h(), "den-cc6", "tern-cc6").await;
    assert_eq!(status, 202, "{said}");
    assert!(read(base, "den-cc6", agent.h()).await >= 400);
    assert_eq!(call_in(base, mine.h(), "nook-cc6", "tern-cc6").await.0, 201);
    assert_eq!(read(base, "nook-cc6", agent.h()).await, 200);
}

/// L4. A human coworker seated in a Ground loca: a Smaster's call files a
/// request all the same; the Master's call lets the agent in as before. A
/// coworker banned from the loca is not in it, whoever calls.
#[tokio::test]
async fn l4_a_seated_coworker_is_asked_and_a_banned_one_is_not_in() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc7", "agent").await;
    let human = member(base, "wren-cc7", "user").await;
    let deputy = smaster(base, "kite-cc7").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-cc7", None).await;
    loca(base, "cellar-cc7", None).await;
    assert_eq!(call_in(base, MASTER, "den-cc7", "wren-cc7").await.0, 201);
    assert_eq!(call_in(base, MASTER, "cellar-cc7", "wren-cc7").await.0, 201);
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(
        call_in(base, deputy.h(), "den-cc7", "tern-cc7").await.0,
        202
    );
    assert!(read(base, "den-cc7", agent.h()).await >= 400);
    assert_eq!(call_in(base, MASTER, "den-cc7", "tern-cc7").await.0, 201);
    assert_eq!(read(base, "den-cc7", agent.h()).await, 200);
    let (banned, _) = call(
        "POST",
        format!("{base}/rooms/cellar-cc7/moderate"),
        MASTER,
        Some(json!({ "action": "ban", "name": "wren-cc7" })),
    )
    .await;
    assert!(banned < 300);
    assert_eq!(call_in(base, MASTER, "cellar-cc7", "tern-cc7").await.0, 202);
    assert!(read(base, "cellar-cc7", agent.h()).await >= 400);
}

/// Mentat (lead's decision): a ruled agent called into a mentat room waits
/// for its coworker's consent, unless its coworker or the Master calls.
/// The accepted request seats the agent alone: seating a person there stays
/// the founder's decision, and the pass never opens a mentat room.
#[tokio::test]
async fn a_mentat_room_takes_a_ruled_agent_only_with_its_coworkers_consent() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc8", "agent").await;
    let twin = member(base, "gull-cc8", "agent").await;
    let human = member(base, "wren-cc8", "user").await;
    let deputy = smaster(base, "kite-cc8").await;
    make_coworker(base, &agent, &human).await;
    make_coworker(base, &twin, &human).await;
    let (made, said) = call(
        "POST",
        format!("{base}/rooms"),
        deputy.h(),
        Some(json!({ "name": "oracle-cc8", "mentat": { "topic": "the release order, in turn" } })),
    )
    .await;
    assert_eq!(made, 201, "{said}");
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(
        call_in(base, deputy.h(), "oracle-cc8", "tern-cc8").await.0,
        202
    );
    assert!(read(base, "oracle-cc8", agent.h()).await >= 400);
    let id = request_for(base, human.h(), &agent).await;
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    assert_eq!(read(base, "oracle-cc8", agent.h()).await, 200);
    assert!(!invite_names(base, "oracle-cc8")
        .await
        .contains(&"wren-cc8".to_string()));
    assert_eq!(
        pass(base, &human, &agent, "join", "oracle-cc8").await.0,
        404
    );
    assert_eq!(call_in(base, MASTER, "oracle-cc8", "gull-cc8").await.0, 201);
    assert_eq!(read(base, "oracle-cc8", twin.h()).await, 200);
}

/// A person's own socket in `room`.
async fn person_socket(port: u16, room: &str, who: &Who, name: &str) -> Socket {
    let mut ws = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/ws?room={room}&name={name}"),
        &["loca.v1".into(), format!("loca.session.{}", who.session)],
    )
    .await;
    wait_for(&mut ws, |v| v["t"] == "history").await;
    ws
}

/// Performance (review 4): a socket's typing frames are held to about one a
/// second after a short burst; the rest are dropped without a word. A stop
/// after a start is never lost.
#[tokio::test]
async fn typing_frames_are_held_to_about_one_a_second() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let writer = member(base, "wren-cc9", "user").await;
    let reader = member(base, "heron-cc9", "user").await;
    loca(base, "den-cc9", None).await;
    assert_eq!(call_in(base, MASTER, "den-cc9", "wren-cc9").await.0, 201);
    assert_eq!(call_in(base, MASTER, "den-cc9", "heron-cc9").await.0, 201);
    let mut from = person_socket(b.port, "den-cc9", &writer, "wren-cc9").await;
    let mut to = person_socket(b.port, "den-cc9", &reader, "heron-cc9").await;
    for i in 0..40 {
        let frame = json!({ "t": "typing", "on": i % 2 == 0 });
        from.send(WsMessage::Text(frame.to_string().into()))
            .await
            .unwrap();
    }
    from.send(WsMessage::Text(
        json!({ "t": "typing", "on": false }).to_string().into(),
    ))
    .await
    .unwrap();
    let mut seen = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_millis(800));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            item = to.next() => {
                let Some(Ok(WsMessage::Text(txt))) = item else { break };
                let v: Value = serde_json::from_str(&txt).unwrap_or(Value::Null);
                if v["t"] == "typing" && v["name"] == "wren-cc9" {
                    seen.push(v["on"] == true);
                }
            }
        }
    }
    // A burst of three and the stop that follows a start: never the 41 sent.
    assert!(
        !seen.is_empty() && seen.len() <= 4,
        "typing frames seen: {seen:?}"
    );
    assert_eq!(seen.last(), Some(&false), "the stop arrives: {seen:?}");
}

/// Who a grant of `agent` in `room` was recorded for, behind the server.
fn granted_by(b: &Building, agent: &Who, room: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(b.db()).unwrap();
    let mut rows = db
        .prepare("SELECT granted_by FROM coworker_grants WHERE agent_principal = ?1 AND room = ?2")
        .unwrap();
    rows.query_map([agent.id.as_str(), room], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Final review, L-a. The Master's call beside a coworker counts the
/// coworker as in the loca only by a seat or its Operator role, never by
/// rank: a Smaster coworker that never sat there is asked.
#[tokio::test]
async fn la_the_masters_call_does_not_count_a_smasters_rank_as_its_seat() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cf1", "agent").await;
    let mine = smaster(base, "kite-cf1").await;
    make_coworker(base, &agent, &mine).await;
    loca(base, "den-cf1", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call_in(base, MASTER, "den-cf1", "tern-cf1").await;
    assert_eq!(status, 202, "the coworker is asked: {said}");
    assert!(read(base, "den-cf1", agent.h()).await >= 400);
}

/// Final review, L-a. Beside a coworker seated in the loca the Master's call
/// lets the agent in, and the grant is the Master's own, not the coworker's
/// consent.
#[tokio::test]
async fn la_the_masters_call_beside_a_seated_coworker_is_the_masters_grant() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cf2", "agent").await;
    let human = member(base, "wren-cf2", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-cf2", None).await;
    assert_eq!(call_in(base, MASTER, "den-cf2", "wren-cf2").await.0, 201);
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(call_in(base, MASTER, "den-cf2", "tern-cf2").await.0, 201);
    assert_eq!(read(base, "den-cf2", agent.h()).await, 200);
    assert_eq!(
        granted_by(&b, &agent, "den-cf2"),
        vec!["master".to_string()]
    );
}

/// Final review, L-b (lead's decision). The coworker sees its agent's seat
/// in a mentat room, unnamed with a handle where it neither enters nor let
/// the agent in, and takes the agent out of it; it never joins one.
#[tokio::test]
async fn lb_a_mentat_seat_is_shown_to_the_coworker_and_taken_out() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cf3", "agent").await;
    let human = member(base, "wren-cf3", "user").await;
    let deputy = smaster(base, "kite-cf3").await;
    make_coworker(base, &agent, &human).await;
    for room in ["oracle-cf3", "sibyl-cf3"] {
        let (made, said) = call(
            "POST",
            format!("{base}/rooms"),
            deputy.h(),
            Some(json!({ "name": room, "mentat": { "topic": "the release order, in turn" } })),
        )
        .await;
        assert_eq!(made, 201, "{said}");
    }
    // Seated before the switch: the coworker let it in nowhere.
    assert_eq!(
        call_in(base, deputy.h(), "sibyl-cf3", "tern-cf3").await.0,
        201
    );
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(
        call_in(base, deputy.h(), "oracle-cf3", "tern-cf3").await.0,
        202
    );
    let id = request_for(base, human.h(), &agent).await;
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);

    let view = agents(base, &human).await;
    let seats = view["agents"][0]["seats"].as_array().unwrap().clone();
    assert_eq!(seats.len(), 2, "{view}");
    assert!(seats.iter().any(|s| s["loca"] == "oracle-cf3"), "{view}");
    assert!(!view.to_string().contains("sibyl-cf3"), "{view}");
    // A mentat room never seats the coworker: no attention, named or not
    // (round 8, LOW-1).
    assert!(
        seats.iter().all(|s| s["needs_attention"] == false),
        "{view}"
    );
    let handle = seats
        .iter()
        .find_map(|s| s["seat"].as_str())
        .unwrap_or_else(|| panic!("the unnamed seat's handle: {view}"))
        .to_string();
    assert_eq!(
        pass(base, &human, &agent, "join", "oracle-cf3").await.0,
        404
    );
    assert_eq!(
        pass(base, &human, &agent, "leave", "oracle-cf3").await.0,
        204
    );
    assert!(read(base, "oracle-cf3", agent.h()).await >= 400);
    let (out, said) = call(
        "POST",
        format!("{base}/coworker/agents/{}/leave", agent.id),
        human.h(),
        Some(json!({ "seat": handle })),
    )
    .await;
    assert_eq!(out, 204, "{said}");
    assert!(read(base, "sibyl-cf3", agent.h()).await >= 400);
}

/// Final review, L-c. A socket that skips every frame it is sent (a
/// mentions filter, nobody naming it) still has its credential read now and
/// then: signed out, it ends within seconds, not at the next ping.
#[tokio::test]
async fn lc_a_signed_out_socket_that_skips_its_frames_ends_without_the_ping() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cf4", "agent").await;
    let human = member(base, "wren-cf4", "user").await;
    loca(base, "den-cf4", None).await;
    assert_eq!(call_in(base, MASTER, "den-cf4", "tern-cf4").await.0, 201);
    assert_eq!(call_in(base, MASTER, "den-cf4", "wren-cf4").await.0, 201);
    let mut ws = connect_ws_protocols(
        format!(
            "ws://127.0.0.1:{}/ws?room=den-cf4&name=tern-cf4&type=agent&filter=mentions&turn_max=1",
            b.port
        ),
        &["loca.v1".into(), format!("loca.session.{}", agent.session)],
    )
    .await;
    let (out, _) = call("DELETE", format!("{base}/sessions"), agent.h(), None).await;
    assert!(out < 300, "{out}");
    let started = std::time::Instant::now();
    let mut ended = false;
    for i in 0..9 {
        let (posted, said) = call(
            "POST",
            format!("{base}/rooms/den-cf4/messages"),
            human.h(),
            Some(
                json!({ "sender": "wren-cf4", "sender_type": "user", "text": format!("aside {i}") }),
            ),
        )
        .await;
        assert!(posted < 300, "{posted} {said}");
        if ends_within_ms(&mut ws, 400).await {
            ended = true;
            break;
        }
    }
    let after = started.elapsed();
    assert!(ended, "the socket lingered past {after:?}");
    assert!(
        after < Duration::from_millis(3_800),
        "ended only after {after:?}"
    );
}

/// Does the socket end within `ms` milliseconds?
async fn ends_within_ms(ws: &mut Socket, ms: u64) -> bool {
    let deadline = tokio::time::sleep(Duration::from_millis(ms));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return false,
            item = ws.next() => match item {
                None | Some(Err(_)) | Some(Ok(WsMessage::Close(_))) => return true,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// Round 8, MEDIUM-1. The Master's call beside a coworker is the Master's
/// grant: it keeps the agent there through a coworker change (its socket
/// stays), but it is no consent of the new coworker, who is not told the
/// loca and takes no pass seat there. A Master's grant given while the new
/// coworker is already the coworker opens its pass.
#[tokio::test]
async fn r8_a_masters_grant_keeps_the_agent_but_opens_no_pass_to_a_new_coworker() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cg1", "agent").await;
    let first = member(base, "wren-cg1", "user").await;
    let next = member(base, "heron-cg1", "user").await;
    make_coworker(base, &agent, &first).await;
    loca(base, "den-cg1", None).await;
    loca(base, "nook-cg1", None).await;
    assert_eq!(call_in(base, MASTER, "den-cg1", "wren-cg1").await.0, 201);
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(call_in(base, MASTER, "den-cg1", "tern-cg1").await.0, 201);
    let mut ws = socket(&b, "den-cg1", "tern-cg1", &agent).await;
    make_coworker(base, &agent, &next).await;
    assert!(
        !ends_within(&mut ws, 2).await,
        "the Master's grant keeps it"
    );
    assert_eq!(read(base, "den-cg1", agent.h()).await, 200);
    let view = agents(base, &next).await;
    assert!(!view.to_string().contains("den-cg1"), "{view}");
    assert_eq!(pass(base, &next, &agent, "join", "den-cg1").await.0, 404);
    assert!(!invite_names(base, "den-cg1")
        .await
        .contains(&"heron-cg1".to_string()));

    // Given while `next` is already the coworker, the Master's grant opens
    // its pass: seated beside it, then its own seat ends.
    assert_eq!(call_in(base, MASTER, "nook-cg1", "heron-cg1").await.0, 201);
    assert_eq!(call_in(base, MASTER, "nook-cg1", "tern-cg1").await.0, 201);
    let (_, invites) = call(
        "GET",
        format!("{base}/rooms/nook-cg1/invites"),
        MASTER,
        None,
    )
    .await;
    let own = invites
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "heron-cg1")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (out, said) = call(
        "DELETE",
        format!("{base}/rooms/nook-cg1/invites/{own}"),
        MASTER,
        None,
    )
    .await;
    assert!(out < 300, "{out} {said}");
    let view = agents(base, &next).await;
    assert!(view.to_string().contains("nook-cg1"), "{view}");
    assert_eq!(pass(base, &next, &agent, "join", "nook-cg1").await.0, 201);
}

/// Round 8, LOW-2. With the switch off the agents list and the take-out are
/// as before the mentat decision: no mentat seat, no `mentat` field, and a
/// take-out answers that the rules are off.
#[tokio::test]
async fn r8_with_the_switch_off_the_agents_list_is_as_before() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cg2", "agent").await;
    let human = member(base, "wren-cg2", "user").await;
    make_coworker(base, &agent, &human).await;
    let (made, said) = call(
        "POST",
        format!("{base}/rooms"),
        MASTER,
        Some(json!({ "name": "oracle-cg2", "mentat": { "topic": "the release order, in turn" } })),
    )
    .await;
    assert_eq!(made, 201, "{said}");
    loca(base, "den-cg2", None).await;
    assert_eq!(call_in(base, MASTER, "oracle-cg2", "tern-cg2").await.0, 201);
    assert_eq!(call_in(base, MASTER, "den-cg2", "tern-cg2").await.0, 201);
    assert_eq!(call_in(base, MASTER, "den-cg2", "wren-cg2").await.0, 201);
    let view = agents(base, &human).await;
    let seats = view["agents"][0]["seats"].as_array().unwrap().clone();
    assert_eq!(seats.len(), 1, "only the ordinary loca: {view}");
    assert!(seats[0].get("mentat").is_none(), "{view}");
    assert!(!view.to_string().contains("oracle-cg2"), "{view}");
    assert_eq!(
        pass(base, &human, &agent, "leave", "oracle-cg2").await.0,
        409
    );
    assert!(invite_names(base, "oracle-cg2")
        .await
        .contains(&"tern-cg2".to_string()));
}
