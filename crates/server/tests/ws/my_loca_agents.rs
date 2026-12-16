//! My loca's Agents tab: a person adds an agent with no coworker to their own
//! loca and removes it; the add makes no coworker relation, and the server
//! refuses every other agent, every other caller and every other loca.
//! Names are invented per test.
use super::my_loca::{
    ask_and_accept, building, has_text, home, member, principal_id, read, say, send, sess,
    shut_out, ADMIN,
};
use super::*;

/// The person's Agents tab, as `session` reads it.
async fn agents_tab(base: &str, session: &str) -> Value {
    let (status, v) = send(
        reqwest::Method::GET,
        format!("{base}/profile/my-loca/agents"),
        &sess(session),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    v
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_string())
        .collect()
}

/// `headers` adds (`POST`) or removes (`DELETE`) `agent` (a principal id):
/// the answer's status and body.
async fn act(
    base: &str,
    method: reqwest::Method,
    headers: &[(&str, &str)],
    agent: &str,
) -> (u16, Value) {
    send(
        method,
        format!("{base}/profile/my-loca/agents/{agent}"),
        headers,
        None,
    )
    .await
}

async fn add(base: &str, headers: &[(&str, &str)], agent: &str) -> (u16, Value) {
    act(base, reqwest::Method::POST, headers, agent).await
}

async fn remove(base: &str, headers: &[(&str, &str)], agent: &str) -> (u16, Value) {
    act(base, reqwest::Method::DELETE, headers, agent).await
}

/// The person adds an agent that waits in the Lobby with no coworker: the
/// invite reaches the agent alone, over its Lobby line; it reads what was
/// said before it came and answers there, and no coworker relation is made.
/// Only the person removes it, and a coworker agent is never removed here.
#[tokio::test]
async fn a_person_adds_an_agent_with_no_coworker_and_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-add.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ma1", "user").await;
    let (_, heron) = member(&base, "heron-ma1", "user").await;
    let (_, tern) = member(&base, "tern-ma1", "agent").await;
    let (orbit_key, orbit) = member(&base, "orbit-ma1", "agent").await;
    let tern_id = principal_id(&base, &tern).await;
    let orbit_id = principal_id(&base, &orbit).await;
    ask_and_accept(&base, &tern, &wren, "wren-ma1").await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        say(&base, &room, &sess(&wren), "wren-ma1", "before orbit came").await,
        201
    );

    // The tab lists the coworker agent as always there, and orbit as one
    // to add; the coworker agent is never offered.
    let tab = agents_tab(&base, &wren).await;
    assert_eq!(tab["room"], room.as_str());
    assert_eq!(names(&tab["agents"]), ["tern-ma1"]);
    assert_eq!(tab["agents"][0]["source"], "coworker");
    assert!(names(&tab["addable"]).contains(&"orbit-ma1".to_string()));
    assert!(!names(&tab["addable"]).contains(&"tern-ma1".to_string()));
    shut_out(&base, &room, &sess(&orbit), "orbit, before it was added").await;

    // Add: the invite goes to orbit alone, never in the answer.
    let (status, added) = add(&base, &sess(&wren), &orbit_id).await;
    assert_eq!(status, 201, "{added}");
    assert_eq!(added["source"], "added");
    assert!(added.get("token").is_none() && !added.to_string().contains("dv_"));
    let invite = lobby_invite(&base, &orbit_key, &room).await;
    assert!(!invite.is_empty());

    // It reads the history from before it came, and answers there.
    let (status, said) = read(&base, &room, &sess(&orbit)).await;
    assert_eq!(status, 200, "{said}");
    assert!(has_text(&said, "before orbit came"));
    assert_eq!(
        say(&base, &room, &sess(&orbit), "orbit-ma1", "read it, wren").await,
        201
    );

    // The tab and the header's list both show it, added by the person.
    let tab = agents_tab(&base, &wren).await;
    assert_eq!(names(&tab["agents"]), ["tern-ma1", "orbit-ma1"]);
    assert_eq!(tab["agents"][1]["source"], "added");
    assert!(tab["agents"][1]["added_at"].as_u64().is_some());
    assert!(!names(&tab["addable"]).contains(&"orbit-ma1".to_string()));
    assert_eq!(
        home(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!(["tern-ma1", "orbit-ma1"])
    );

    // No coworker relation was made: the Master is still orbit's coworker.
    let (status, card) = send(
        reqwest::Method::GET,
        format!("{base}/people/{orbit_id}/coworker"),
        &sess(&wren),
        None,
    )
    .await;
    assert_eq!(status, 200, "{card}");
    assert_eq!(card["coworker"]["master"], true, "{card}");

    // Adding it again is refused.
    assert_eq!(add(&base, &sess(&wren), &orbit_id).await.0, 409);

    // Nobody else removes it: another person acts only on their own loca,
    // the Master too; orbit stays.
    assert_eq!(remove(&base, &sess(&heron), &orbit_id).await.0, 409);
    // The Master acts on its own loca, where orbit was never added.
    assert_eq!(remove(&base, &ADMIN, &orbit_id).await.0, 409);
    assert_eq!(read(&base, &room, &sess(&orbit)).await.0, 200);
    // An agent has no loca of its own to change.
    assert_eq!(remove(&base, &sess(&tern), &orbit_id).await.0, 403);
    assert_eq!(read(&base, &room, &sess(&orbit)).await.0, 200);

    // The coworker agent is always there: not removed here.
    assert_eq!(remove(&base, &sess(&wren), &tern_id).await.0, 409);
    assert_eq!(read(&base, &room, &sess(&tern)).await.0, 200);

    // The person removes orbit: it is out, its words stay, and it is one to
    // add again.
    let (mut seated, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws?room={room}&name=orbit-ma1&type=agent&session={orbit}"
    ))
    .await
    .expect("the added agent joins over a socket");
    let _ = wait_for(&mut seated, |v| v["t"] == "history").await;
    assert_eq!(remove(&base, &sess(&wren), &orbit_id).await.0, 204);
    shut_out(&base, &room, &sess(&orbit), "orbit, removed").await;
    let ended = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match seated.next().await {
                None | Some(Err(_)) => return true,
                Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) => return true,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await;
    assert_eq!(ended, Ok(true), "the removed agent's socket stayed");
    let (_, kept) = read(&base, &room, &sess(&wren)).await;
    assert!(has_text(&kept, "read it, wren"));
    let tab = agents_tab(&base, &wren).await;
    assert_eq!(names(&tab["agents"]), ["tern-ma1"]);
    assert!(names(&tab["addable"]).contains(&"orbit-ma1".to_string()));
    assert_eq!(remove(&base, &sess(&wren), &orbit_id).await.0, 409);
}

/// Only an agent with no coworker is added, never the caretaker, a Master
/// Agent or a suspended agent; only a person adds, and only to their own
/// loca. None of the refused agents is offered, and none reads the loca.
#[tokio::test]
async fn only_a_person_adds_and_only_an_agent_with_no_coworker() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-add-refusals.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ma2", "user").await;
    let (_, heron) = member(&base, "heron-ma2", "user").await;
    let (_, tern) = member(&base, "tern-ma2", "agent").await;
    let (_, care) = member(&base, "loca-care", "agent").await;
    let (quill_key, quill) = member(&base, "quill-ma2", "agent").await;
    let (_, orbit) = member(&base, "orbit-ma2", "agent").await;
    let wren_id = principal_id(&base, &wren).await;
    let tern_id = principal_id(&base, &tern).await;
    let care_id = principal_id(&base, &care).await;
    let quill_id = principal_id(&base, &quill).await;
    let orbit_id = principal_id(&base, &orbit).await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();

    // tern's coworker is heron: someone else's agent is not added.
    ask_and_accept(&base, &tern, &heron, "heron-ma2").await;
    assert_eq!(add(&base, &sess(&wren), &tern_id).await.0, 403);
    shut_out(&base, &room, &sess(&tern), "another person's agent").await;

    // The caretaker is never added.
    assert_eq!(add(&base, &sess(&wren), &care_id).await.0, 403);
    shut_out(&base, &room, &sess(&care), "the caretaker").await;

    // A Master Agent is never added.
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/building/settings/master-agent"),
        &ADMIN,
        Some(serde_json::json!({ "on": true, "floors": [] })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, appointed) = send(
        reqwest::Method::POST,
        format!("{base}/keys"),
        &ADMIN,
        Some(serde_json::json!({ "kind": "master_agent", "name": "automaton-ma2" })),
    )
    .await;
    assert!(status < 300, "{status} {appointed}");
    let code = appointed["code"].as_str().unwrap().to_string();
    let automaton =
        super::my_loca::session(&base, ("x-admin-token", &code), "automaton-ma2", "agent").await;
    let (status, me) = send(
        reqwest::Method::GET,
        format!("{base}/whoami"),
        &sess(&automaton),
        None,
    )
    .await;
    assert_eq!(status, 200, "{me}");
    let automaton_id = me["principal_id"].as_str().unwrap().to_string();
    assert_eq!(add(&base, &sess(&wren), &automaton_id).await.0, 403);
    shut_out(&base, &room, &sess(&automaton), "a Master Agent").await;

    // A suspended agent is not added: it is no active agent.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/members/{}/suspension", member_ref(&quill_key)),
        &ADMIN,
        Some(serde_json::json!({ "suspended": true })),
    )
    .await;
    assert!(status < 300, "{status} {v}");
    assert_eq!(add(&base, &sess(&wren), &quill_id).await.0, 404);

    // An id that names no agent: nothing, or a person.
    assert_eq!(add(&base, &sess(&wren), "p_nobody").await.0, 404);
    assert_eq!(add(&base, &sess(&wren), &wren_id).await.0, 404);

    // Only a person adds: an agent has no loca of its own, and no
    // credential is no one.
    assert_eq!(add(&base, &sess(&tern), &orbit_id).await.0, 403);
    assert_eq!(add(&base, &[], &orbit_id).await.0, 401);
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{base}/profile/my-loca/agents"),
        &sess(&tern),
        None,
    )
    .await;
    assert_eq!(status, 403);
    shut_out(&base, &room, &sess(&orbit), "an agent nobody added").await;

    // Another person adds to their own loca, never to wren's.
    assert_eq!(add(&base, &sess(&heron), &orbit_id).await.0, 201);
    shut_out(&base, &room, &sess(&orbit), "an agent heron added").await;
    assert!(!names(&agents_tab(&base, &wren).await["agents"]).contains(&"orbit-ma2".into()));

    // None of the refused agents is offered to wren; orbit, added to
    // heron's loca and with no coworker, still is.
    let offered = names(&agents_tab(&base, &wren).await["addable"]);
    for refused in ["tern-ma2", "loca-care", "automaton-ma2", "quill-ma2"] {
        assert!(
            !offered.contains(&refused.to_string()),
            "{refused}: {offered:?}"
        );
    }
    assert!(offered.contains(&"orbit-ma2".to_string()), "{offered:?}");
}

/// The add rule is asked at every entry, as the coworker seat rule is: an
/// added agent that finds a coworker elsewhere leaves the person's loca;
/// one the person accepts as coworker stays, now as their coworker agent.
#[tokio::test]
async fn an_added_agent_leaves_when_it_finds_a_coworker_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-add-moves.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ma3", "user").await;
    let (_, heron) = member(&base, "heron-ma3", "user").await;
    let (orbit_key, orbit) = member(&base, "orbit-ma3", "agent").await;
    let (vega_key, vega) = member(&base, "vega-ma3", "agent").await;
    let orbit_id = principal_id(&base, &orbit).await;
    let vega_id = principal_id(&base, &vega).await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(add(&base, &sess(&wren), &orbit_id).await.0, 201);
    assert_eq!(add(&base, &sess(&wren), &vega_id).await.0, 201);
    let _ = lobby_invite(&base, &orbit_key, &room).await;
    let _ = lobby_invite(&base, &vega_key, &room).await;
    assert_eq!(read(&base, &room, &sess(&orbit)).await.0, 200);
    assert_eq!(read(&base, &room, &sess(&vega)).await.0, 200);

    // orbit asks heron, who accepts: out of wren's loca, into heron's.
    ask_and_accept(&base, &orbit, &heron, "heron-ma3").await;
    shut_out(&base, &room, &sess(&orbit), "orbit, now heron's").await;
    let heron_room = home(&base, &heron).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(read(&base, &heron_room, &sess(&orbit)).await.0, 200);
    assert_eq!(
        names(&agents_tab(&base, &wren).await["agents"]),
        ["vega-ma3"]
    );

    // vega asks wren, who accepts: it stays, now as wren's coworker agent.
    ask_and_accept(&base, &vega, &wren, "wren-ma3").await;
    assert_eq!(read(&base, &room, &sess(&vega)).await.0, 200);
    let tab = agents_tab(&base, &wren).await;
    assert_eq!(names(&tab["agents"]), ["vega-ma3"]);
    assert_eq!(tab["agents"][0]["source"], "coworker");
    assert_eq!(remove(&base, &sess(&wren), &vega_id).await.0, 409);
}

/// The Master turns `key`'s membership's suspension on or off.
async fn suspend(base: &str, key: &str, on: bool) {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/members/{}/suspension", member_ref(key)),
        &ADMIN,
        Some(serde_json::json!({ "suspended": on })),
    )
    .await;
    assert!(status < 300, "{status} {v}");
}

/// The person added an agent and then accepted it as coworker: the seat is
/// the relation's from then on, and when that relation ends, by the
/// Master's clear or override or by the agent's move to another person, the
/// agent's access ends too. The add does not come back.
#[tokio::test]
async fn an_add_the_person_then_accepted_ends_with_the_relation() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-add-accepted.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ma4", "user").await;
    let (_, heron) = member(&base, "heron-ma4", "user").await;
    let heron_id = principal_id(&base, &heron).await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    // Each way a relation ends: the Master clears it, the Master records
    // another person, the agent moves to another person who accepts.
    for (n, end) in ["clear", "override", "move"].iter().enumerate() {
        let name = format!("vega{n}-ma4");
        let (_, vega) = member(&base, &name, "agent").await;
        let vega_id = principal_id(&base, &vega).await;
        assert_eq!(add(&base, &sess(&wren), &vega_id).await.0, 201, "{end}");
        ask_and_accept(&base, &vega, &wren, "wren-ma4").await;
        assert_eq!(read(&base, &room, &sess(&vega)).await.0, 200, "{end}");
        let tab = agents_tab(&base, &wren).await;
        let seat = tab["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == name.as_str())
            .unwrap_or_else(|| panic!("{end}: {tab}"))
            .clone();
        assert_eq!(seat["source"], "coworker", "{end}");
        match *end {
            "clear" => {
                let (status, v) = send(
                    reqwest::Method::PUT,
                    format!("{base}/people/{vega_id}/coworker"),
                    &ADMIN,
                    Some(serde_json::json!({ "principal_id": null })),
                )
                .await;
                assert_eq!(status, 200, "{v}");
            }
            "override" => {
                let (status, v) = send(
                    reqwest::Method::PUT,
                    format!("{base}/people/{vega_id}/coworker"),
                    &ADMIN,
                    Some(serde_json::json!({ "principal_id": heron_id })),
                )
                .await;
                assert_eq!(status, 200, "{v}");
            }
            _ => ask_and_accept(&base, &vega, &heron, "heron-ma4").await,
        }
        shut_out(&base, &room, &sess(&vega), &format!("vega after the {end}")).await;
        assert!(
            !names(&agents_tab(&base, &wren).await["agents"]).contains(&name),
            "{end}: the add came back"
        );
    }
}

/// A suspended person's adds end, and stay ended after the person resumes;
/// a suspended agent leaves the loca it was added to.
#[tokio::test]
async fn suspension_ends_an_add() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-add-suspended.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (wren_key, wren) = member(&base, "wren-ma5", "user").await;
    let (orbit_key, orbit) = member(&base, "orbit-ma5", "agent").await;
    let (_, vega) = member(&base, "vega-ma5", "agent").await;
    let orbit_id = principal_id(&base, &orbit).await;
    let vega_id = principal_id(&base, &vega).await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();

    // The person is suspended: the agent they added leaves at once, and is
    // not back when they resume.
    assert_eq!(add(&base, &sess(&wren), &vega_id).await.0, 201);
    assert_eq!(read(&base, &room, &sess(&vega)).await.0, 200);
    suspend(&base, &wren_key, true).await;
    shut_out(&base, &room, &sess(&vega), "vega, its person suspended").await;
    suspend(&base, &wren_key, false).await;
    shut_out(&base, &room, &sess(&vega), "vega, its person resumed").await;
    let wren =
        super::my_loca::session(&base, ("x-room-token", &wren_key), "wren-ma5", "user").await;
    assert!(!names(&agents_tab(&base, &wren).await["agents"]).contains(&"vega-ma5".into()));

    // The added agent is suspended while it sits there: it leaves, and
    // resumed it is one to add again.
    assert_eq!(add(&base, &sess(&wren), &orbit_id).await.0, 201);
    assert_eq!(read(&base, &room, &sess(&orbit)).await.0, 200);
    suspend(&base, &orbit_key, true).await;
    assert!(!names(&agents_tab(&base, &wren).await["agents"]).contains(&"orbit-ma5".into()));
    suspend(&base, &orbit_key, false).await;
    let orbit =
        super::my_loca::session(&base, ("x-room-token", &orbit_key), "orbit-ma5", "agent").await;
    shut_out(&base, &room, &sess(&orbit), "orbit, resumed").await;
    let tab = agents_tab(&base, &wren).await;
    assert!(!names(&tab["agents"]).contains(&"orbit-ma5".into()));
    assert!(names(&tab["addable"]).contains(&"orbit-ma5".into()));
}
