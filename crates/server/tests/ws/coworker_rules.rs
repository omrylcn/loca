//! The coworker rules over HTTP on the real binary: the Master's switch,
//! entry requests for a Ground loca and a floor, the Master's answer in the
//! coworker's place, the coworker pass, a full loca, and what turning the
//! switch off ends. Names are invented per test.
use super::*;
use serde_json::json;

pub(super) const ROOT: &str = "cw-rules-root";
pub(super) const MASTER: (&str, &str) = ("x-admin-token", ROOT);

pub(super) struct Building {
    pub(super) base: String,
    pub(super) port: u16,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

impl Building {
    /// The server's database, for a test that changes it behind the server.
    pub(super) fn db(&self) -> std::path::PathBuf {
        self._dir.path().join("rules.db")
    }
}

pub(super) async fn building(extra: &[(&str, String)]) -> Building {
    let dir = tempfile::tempdir().unwrap();
    let mut env = vec![
        (
            "DB_PATH",
            dir.path().join("rules.db").to_string_lossy().into_owned(),
        ),
        ("REQUIRE_SESSIONS", "1".to_string()),
        ("REQUIRE_INVITE", "1".to_string()),
    ];
    env.extend(extra.iter().cloned());
    let (port, guard) = spawn_server_env(ROOT, &env).await;
    Building {
        base: format!("http://127.0.0.1:{port}"),
        port,
        _guard: guard,
        _dir: dir,
    }
}

pub(super) async fn call(
    method: &str,
    url: String,
    header: (&str, &str),
    body: Option<Value>,
) -> (u16, Value) {
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = reqwest::Client::new()
        .request(method, url)
        .header(header.0, header.1);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

pub(super) struct Who {
    pub(super) session: String,
    pub(super) id: String,
    pub(super) key: String,
}

impl Who {
    pub(super) fn h(&self) -> (&str, &str) {
        ("x-session-token", self.session.as_str())
    }
}

pub(super) async fn sign_in(
    base: &str,
    header: (&str, &str),
    name: &str,
    kind: &str,
) -> (String, String) {
    let (status, session) = call(
        "POST",
        format!("{base}/sessions"),
        header,
        Some(json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "session for {name}: {status} {session}");
    let session = session["session_token"].as_str().unwrap().to_string();
    let (_, profile) = call(
        "GET",
        format!("{base}/profile"),
        ("x-session-token", &session),
        None,
    )
    .await;
    let id = profile["principal"]["id"].as_str().unwrap().to_string();
    (session, id)
}

pub(super) async fn member(base: &str, name: &str, kind: &str) -> Who {
    let (status, admitted) = call(
        "POST",
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": name, "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "{admitted}");
    let key = admitted["token"].as_str().unwrap().to_string();
    let user = if kind == "agent" { "agent" } else { "user" };
    let (session, id) = sign_in(base, ("x-room-token", &key), name, user).await;
    Who { session, id, key }
}

pub(super) async fn smaster(base: &str, name: &str) -> Who {
    let (status, minted) = call(
        "POST",
        format!("{base}/smasters"),
        MASTER,
        Some(json!({ "name": name })),
    )
    .await;
    assert_eq!(status, 201, "{minted}");
    let key = minted["token"].as_str().unwrap().to_string();
    let (session, id) = sign_in(base, ("x-admin-token", &key), name, "user").await;
    Who { session, id, key }
}

pub(super) async fn make_coworker(base: &str, agent: &Who, human: &Who) {
    let (status, body) = call(
        "PUT",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        Some(json!({ "principal_id": human.id })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
}

pub(super) async fn switch(base: &str, on: bool) -> (u16, Value) {
    call(
        "PUT",
        format!("{base}/building/settings"),
        MASTER,
        Some(json!({ "coworker_rules": on })),
    )
    .await
}

pub(super) async fn loca(base: &str, name: &str, group: Option<&str>) {
    let mut body = json!({ "name": name });
    if let Some(group) = group {
        body["group"] = group.into();
    }
    let (status, made) = call("POST", format!("{base}/rooms"), MASTER, Some(body)).await;
    assert_eq!(status, 201, "{made}");
}

pub(super) async fn call_in(base: &str, who: (&str, &str), room: &str, name: &str) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/rooms/{room}/call"),
        who,
        Some(json!({ "name": name })),
    )
    .await
}

pub(super) async fn agents(base: &str, who: &Who) -> Value {
    let (status, view) = call("GET", format!("{base}/coworker/agents"), who.h(), None).await;
    assert_eq!(status, 200, "{view}");
    view
}

pub(super) async fn titles(base: &str, who: (&str, &str)) -> Vec<String> {
    let of = |n: &Value| n["title"].as_str().unwrap_or_default().to_string();
    notices(base, who).await.iter().map(of).collect()
}

async fn notices(base: &str, who: (&str, &str)) -> Vec<Value> {
    let (status, page) = call("GET", format!("{base}/notifications"), who, None).await;
    assert_eq!(status, 200, "{page}");
    page["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The body of the first notice whose title starts so.
async fn body(base: &str, who: (&str, &str), title: &str) -> String {
    let told = notices(base, who).await;
    let one = told
        .iter()
        .find(|n| n["title"].as_str().is_some_and(|t| t.starts_with(title)));
    one.unwrap_or_else(|| panic!("no {title}: {told:?}"))["body"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

pub(super) async fn entry(base: &str, who: (&str, &str), id: &str, verb: &str) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/coworker/entry-requests/{id}/{verb}"),
        who,
        None,
    )
    .await
}

fn seat_in<'a>(view: &'a Value, agent: &str, room: &str) -> Option<&'a Value> {
    view["agents"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == agent)?["seats"]
        .as_array()?
        .iter()
        .find(|s| s["loca"] == room)
}

#[tokio::test]
async fn only_the_master_turns_the_switch_and_everyone_concerned_is_told() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr1", "agent").await;
    let human = member(base, "wren-cr1", "user").await;
    let deputy = smaster(base, "kite-cr1").await;
    make_coworker(base, &agent, &human).await;

    let (status, view) = call("GET", format!("{base}/building/settings"), MASTER, None).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["coworker_rules"], false, "off by default");
    assert_eq!(
        view["editable"],
        json!(["name", "new_loca_seats", "file_limit_mb", "coworker_rules"])
    );
    let (_, seen) = call("GET", format!("{base}/building/settings"), deputy.h(), None).await;
    assert_eq!(seen["editable"], json!([]), "{seen}");

    let (status, said) = call(
        "PUT",
        format!("{base}/building/settings"),
        deputy.h(),
        Some(json!({ "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 403, "{said}");
    let (status, said) = call(
        "PUT",
        format!("{base}/building/settings"),
        MASTER,
        Some(json!({ "coworker_rules": "yes" })),
    )
    .await;
    assert_eq!(status, 400, "{said}");

    let (status, said) = switch(base, true).await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["changed"], true, "{said}");
    let (_, said) = switch(base, true).await;
    assert_eq!(said["changed"], false, "the same value changes nothing");
    let (_, view) = call("GET", format!("{base}/building/settings"), MASTER, None).await;
    assert_eq!(view["coworker_rules"], true);
    // The name and the switch travel together, or alone.
    let (status, said) = call(
        "PUT",
        format!("{base}/building/settings"),
        MASTER,
        Some(json!({ "name": "Gull House", "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["name"], "Gull House");

    // The coworker and the Master are told; a person with no agent is not.
    assert!(titles(base, human.h())
        .await
        .contains(&"Coworker rules are on".to_string()));
    assert!(titles(base, MASTER)
        .await
        .contains(&"Coworker rules are on".to_string()));
    assert!(!titles(base, deputy.h())
        .await
        .contains(&"Coworker rules are on".to_string()));
    // Said as whom they work with, never as whose the agents are.
    let on = body(base, human.h(), "Coworker rules are on").await;
    assert!(on.starts_with("The agents you work with now enter"), "{on}");
    switch(base, false).await;
    assert!(titles(base, human.h())
        .await
        .contains(&"Coworker rules are off".to_string()));

    // An agent reads no coworker list; a person reads their own.
    let (status, _) = call("GET", format!("{base}/coworker/agents"), agent.h(), None).await;
    assert_eq!(status, 403);
    let view = agents(base, &human).await;
    assert_eq!(view["rules_on"], false);
    assert_eq!(view["agents"][0]["id"], agent.id.as_str(), "{view}");

    // A memory-only Building keeps no switch.
    let (port, _memory) = spawn_server_env("cw-rules-memory", &[]).await;
    let (status, said) = call(
        "PUT",
        format!("http://127.0.0.1:{port}/building/settings"),
        ("x-admin-token", "cw-rules-memory"),
        Some(json!({ "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 409, "{said}");
}

#[tokio::test]
async fn a_ground_loca_call_waits_for_the_coworker_who_then_sits_beside_its_agent() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr2", "agent").await;
    let human = member(base, "wren-cr2", "user").await;
    let stranger = member(base, "heron-cr2", "user").await;
    let deputy = smaster(base, "kite-cr2").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "atelier-cr2", None).await;
    loca(base, "studio-cr2", None).await;

    // Off: today's call, nothing asked.
    let (status, said) = call_in(base, deputy.h(), "studio-cr2", "tern-cr2").await;
    assert_eq!(status, 201, "{said}");

    switch(base, true).await;
    // Turning on removes nobody; the seat shows it needs attention, unnamed
    // to a coworker that neither enters that loca nor let its agent in
    // (review 4, L2).
    let view = agents(base, &human).await;
    let seat = &view["agents"][0]["seats"][0];
    assert_eq!(seat["needs_attention"], true, "{view}");
    assert_eq!(seat["hidden"], true, "{view}");
    assert!(!view.to_string().contains("studio-cr2"), "{view}");

    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{}/lobby/ws", b.port),
        &["loca.v1".into(), format!("loca.membership.{}", human.key)],
    )
    .await;
    wait_for(&mut lobby, |v| v["t"] == "lobby_ready").await;

    // A person is never asked for.
    let (status, _) = call_in(base, deputy.h(), "atelier-cr2", "heron-cr2").await;
    assert_eq!(status, 201);
    let (status, said) = call_in(base, deputy.h(), "atelier-cr2", "tern-cr2").await;
    assert_eq!(status, 202, "{said}");
    assert_eq!(said["pending"], "coworker");
    let id = said["request"].as_str().unwrap().to_string();
    wait_for(&mut lobby, |v| v["t"] == "coworker_changed").await;
    let asked = body(base, human.h(), "@kite-cr2 asks to bring @tern-cr2 into").await;
    assert!(
        asked.starts_with("You are @tern-cr2's coworker, and"),
        "{asked}"
    );
    // A second call finds the same request.
    let (status, again) = call_in(base, deputy.h(), "atelier-cr2", "tern-cr2").await;
    assert_eq!(
        (status, again["request"].as_str()),
        (202, Some(id.as_str()))
    );

    let view = agents(base, &human).await;
    let request = &view["requests"][0];
    assert_eq!(request["kind"], "loca", "{view}");
    assert_eq!(request["target"]["id"], "atelier-cr2");
    assert_eq!(request["asked_by"]["id"], deputy.id.as_str());
    assert_eq!(request["can_answer"], true);
    assert!(request["expires_at"].as_u64() > request["asked_at"].as_u64());
    assert!(titles(base, human.h())
        .await
        .iter()
        .any(|t| t.contains("@tern-cr2")));
    // The asker sees it and cannot answer it; a stranger and the Master
    // (not asked yet) find nothing.
    let asked = agents(base, &deputy).await;
    assert_eq!(asked["requests"][0]["can_answer"], false, "{asked}");
    assert_eq!(entry(base, deputy.h(), &id, "accept").await.0, 404);
    assert_eq!(entry(base, stranger.h(), &id, "accept").await.0, 404);
    assert_eq!(entry(base, MASTER, &id, "accept").await.0, 404);
    assert_eq!(entry(base, stranger.h(), &id, "ask-master").await.0, 404);
    assert_eq!(entry(base, human.h(), "nothing", "accept").await.0, 404);

    let (status, said) = entry(base, human.h(), &id, "accept").await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(
        entry(base, human.h(), &id, "accept").await.0,
        404,
        "answered once"
    );
    let view = agents(base, &human).await;
    let seat = seat_in(&view, &agent.id, "atelier-cr2").expect("the agent sits");
    assert_eq!(seat["needs_attention"], false, "{view}");
    assert!(titles(base, deputy.h())
        .await
        .iter()
        .any(|t| t == "@tern-cr2 may enter atelier-cr2"));
    // The coworker's pass seat is theirs to use: the door opens.
    let (status, _) = call(
        "GET",
        format!("{base}/rooms/atelier-cr2/messages"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "the coworker enters by the pass");

    // The pass opens only what this coworker let the agent into: not the
    // seat it held before the switch (review 3, decision 2), which is not
    // even named to it (review 4, L2); the coworker still takes it out of
    // that one, by its handle.
    let (status, said) = call(
        "POST",
        format!("{base}/coworker/agents/{}/join", agent.id),
        human.h(),
        Some(json!({ "loca": "studio-cr2" })),
    )
    .await;
    assert_eq!(status, 404, "{said}");
    let (status, _) = call(
        "POST",
        format!("{base}/coworker/agents/{}/join", agent.id),
        stranger.h(),
        Some(json!({ "loca": "studio-cr2" })),
    )
    .await;
    assert_eq!(status, 404, "only its coworker");
    let view = agents(base, &human).await;
    let handle = view["agents"][0]["seats"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|seat| seat["seat"].as_str())
        .unwrap_or_else(|| panic!("the unnamed seat's handle: {view}"))
        .to_string();
    let (status, _) = call(
        "POST",
        format!("{base}/coworker/agents/{}/leave", agent.id),
        human.h(),
        Some(json!({ "seat": handle })),
    )
    .await;
    assert_eq!(status, 204);
    let view = agents(base, &human).await;
    assert_eq!(
        view["agents"][0]["seats"].as_array().unwrap().len(),
        1,
        "{view}"
    );

    // Off: the pass seats end; the agent's seats from calls stay.
    switch(base, false).await;
    let (status, _) = call(
        "GET",
        format!("{base}/rooms/atelier-cr2/messages"),
        human.h(),
        None,
    )
    .await;
    assert!(
        matches!(status, 401 | 403 | 404),
        "the pass seat ended: {status}"
    );
    // The agent's seat from the call stays; the coworker, who no longer
    // enters that loca, is shown it unnamed.
    assert!(invite_names(base, "atelier-cr2")
        .await
        .contains(&"tern-cr2".to_string()));
    let view = agents(base, &human).await;
    assert!(seat_in(&view, &agent.id, "atelier-cr2").is_none(), "{view}");
    assert_eq!(view["agents"][0]["seats"][0]["hidden"], true, "{view}");
    assert_eq!(view["requests"], json!([]));
}

#[tokio::test]
async fn a_floor_add_waits_and_the_master_answers_only_when_asked() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr3", "agent").await;
    let human = member(base, "wren-cr3", "user").await;
    let deputy = smaster(base, "kite-cr3").await;
    make_coworker(base, &agent, &human).await;
    // A Smaster founds the floor and adds to it: the Master is asked only
    // when someone asks it to answer (a request the Master itself asked
    // for never goes back to the Master: see cr9).
    let (status, floor) = call(
        "POST",
        format!("{base}/groups"),
        deputy.h(),
        Some(json!({ "name": "Loft cr3" })),
    )
    .await;
    assert_eq!(status, 201, "{floor}");
    let floor = floor["id"].as_str().unwrap().to_string();
    let members = |view: &Value| -> Vec<String> {
        view["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["principal_id"].as_str().unwrap().to_string())
            .collect()
    };
    let by = deputy.session.clone();
    let add = |who: String| {
        let url = format!("{base}/groups/{floor}/members/{who}");
        let by = by.clone();
        async move { call("PUT", url, ("x-session-token", by.as_str()), None).await }
    };
    switch(base, true).await;

    // Declined: neither joins.
    let (status, said) = add(agent.id.clone()).await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(agents(base, &human).await["requests"][0]["kind"], "floor");
    assert_eq!(entry(base, human.h(), &id, "decline").await.0, 200);
    let (_, view) = call("GET", format!("{base}/groups/{floor}"), MASTER, None).await;
    let on = members(&view);
    assert!(
        !on.contains(&agent.id) && !on.contains(&human.id),
        "neither: {view}"
    );

    // Asked again, the coworker asks the Master to answer; it then may.
    let (_, said) = add(agent.id.clone()).await;
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(
        entry(base, MASTER, &id, "accept").await.0,
        404,
        "not asked yet"
    );
    let (status, said) = entry(base, human.h(), &id, "ask-master").await;
    assert_eq!(status, 200, "{said}");
    let view = agents(base, &human).await;
    assert_eq!(view["requests"][0]["master_asked"], true, "{view}");
    let (status, said) = entry(base, MASTER, &id, "accept").await;
    assert_eq!(status, 200, "{said}");
    let (_, view) = call("GET", format!("{base}/groups/{floor}"), MASTER, None).await;
    let on = members(&view);
    assert!(
        on.contains(&agent.id) && on.contains(&human.id),
        "both: {view}"
    );
    assert!(titles(base, human.h())
        .await
        .iter()
        .any(|t| t == "@tern-cr3 may enter Loft cr3"));

    // A person added to a floor is never a request.
    let other = member(base, "heron-cr3", "user").await;
    assert_eq!(add(other.id.clone()).await.0, 200);
}

#[tokio::test]
async fn a_master_coworker_agent_is_asked_for_and_a_full_loca_keeps_the_request() {
    let b = building(&[("LOCA_CAPACITY", "2".to_string())]).await;
    let base = b.base.as_str();
    // No accepted human: the Master is this agent's coworker.
    let lone = member(base, "tern-cr4", "agent").await;
    let paired = member(base, "dove-cr4", "agent").await;
    let human = member(base, "wren-cr4", "user").await;
    member(base, "heron-cr4", "user").await;
    let deputy = smaster(base, "kite-cr4").await;
    make_coworker(base, &paired, &human).await;
    let (_, floor) = call(
        "POST",
        format!("{base}/groups"),
        MASTER,
        Some(json!({ "name": "Deck cr4" })),
    )
    .await;
    let floor = floor["id"].as_str().unwrap().to_string();
    for who in [&lone.id, &deputy.id] {
        let (status, said) = call(
            "PUT",
            format!("{base}/groups/{floor}/members/{who}"),
            MASTER,
            None,
        )
        .await;
        assert_eq!(status, 200, "{said}");
    }
    loca(base, "deck-cr4", Some(&floor)).await;
    loca(base, "booth-cr4", None).await;
    switch(base, true).await;

    // The Master's own agent on a floor: a rank's call asks the Master...
    let (status, said) = call_in(base, deputy.h(), "deck-cr4", "tern-cr4").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, master_view) = call("GET", format!("{base}/coworker/agents"), MASTER, None).await;
    assert_eq!(status, 200, "{master_view}");
    let request = master_view["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id.as_str())
        .cloned()
        .expect("the Master sees it");
    assert_eq!(request["kind"], "master_coworker_call");
    assert_eq!(request["can_answer"], true);
    assert_eq!(entry(base, deputy.h(), &id, "ask-master").await.0, 409);
    assert_eq!(entry(base, MASTER, &id, "accept").await.0, 200);
    // ...and the Master calling it asks nobody.
    let (status, _) = call_in(base, MASTER, "deck-cr4", "tern-cr4").await;
    assert_eq!(status, 200, "already seated by the accept");

    // A full Ground loca: the accept is refused and the request waits.
    let (status, seated) = call_in(base, deputy.h(), "booth-cr4", "heron-cr4").await;
    assert_eq!(status, 201, "{seated}");
    let filler_seat = seated["invite_id"].as_str().unwrap().to_string();
    let (status, said) = call_in(base, deputy.h(), "booth-cr4", "dove-cr4").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, said) = entry(base, human.h(), &id, "accept").await;
    assert_eq!(status, 409, "two seats needed, one free: {said}");
    assert_eq!(agents(base, &human).await["requests"][0]["id"], id.as_str());
    // A seat frees: the same request is accepted.
    let (status, said) = call(
        "DELETE",
        format!("{base}/rooms/booth-cr4/invites/{filler_seat}"),
        MASTER,
        None,
    )
    .await;
    assert!(status < 300, "{status} {said}");
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);

    // Turning off drops what waits, and both sides hear it.
    let (status, said) = call_in(base, deputy.h(), "deck-cr4", "dove-cr4").await;
    assert_eq!(
        status, 403,
        "off the floor, the call itself refuses: {said}"
    );
    let (_, said) = call(
        "PUT",
        format!("{base}/groups/{floor}/members/{}", paired.id),
        MASTER,
        None,
    )
    .await;
    let id = said["request"].as_str().unwrap().to_string();
    switch(base, false).await;
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 404);
    assert!(titles(base, human.h())
        .await
        .iter()
        .any(|t| t.starts_with("An entry request ended")));
}

pub(super) async fn invite_names(base: &str, room: &str) -> Vec<String> {
    let (status, list) = call("GET", format!("{base}/rooms/{room}/invites"), MASTER, None).await;
    assert_eq!(status, 200, "{list}");
    list.as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|i| i["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

pub(super) async fn pass(
    base: &str,
    who: &Who,
    agent: &Who,
    verb: &str,
    room: &str,
) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/coworker/agents/{}/{verb}", agent.id),
        who.h(),
        Some(json!({ "loca": room })),
    )
    .await
}

/// Review 1, finding 1: a birebir is an invite of the agent's, but never a
/// loca the coworker sees, joins or takes it out of.
#[tokio::test]
async fn a_birebir_is_never_a_coworker_seat() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr5", "agent").await;
    let human = member(base, "wren-cr5", "user").await;
    let deputy = smaster(base, "kite-cr5").await;
    make_coworker(base, &agent, &human).await;
    let (status, opened) = call(
        "POST",
        format!("{base}/birebirs"),
        deputy.h(),
        Some(json!({ "name": "tern-cr5" })),
    )
    .await;
    assert!(status < 300, "{status} {opened}");
    let dm = opened["birebir"]["room"].as_str().unwrap().to_string();
    switch(base, true).await;

    let view = agents(base, &human).await;
    assert!(seat_in(&view, &agent.id, &dm).is_none(), "{view}");
    assert_eq!(view["agents"][0]["seats"], json!([]), "{view}");
    assert_eq!(pass(base, &human, &agent, "join", &dm).await.0, 404);
    assert_eq!(pass(base, &human, &agent, "leave", &dm).await.0, 404);
    // The agent's birebir seat is untouched.
    let (status, said) = call(
        "GET",
        format!("{base}/rooms/{dm}/messages"),
        agent.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "the agent still holds its birebir: {said}");
}

/// Review 1, finding 2: a pass seat re-issued keeps being the pass's, so the
/// switch going off still ends it.
#[tokio::test]
async fn a_reissued_pass_seat_still_ends_when_the_switch_goes_off() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr6", "agent").await;
    let human = member(base, "wren-cr6", "user").await;
    let deputy = smaster(base, "kite-cr6").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "atelier-cr6", None).await;
    switch(base, true).await;
    let (status, said) = call_in(base, deputy.h(), "atelier-cr6", "tern-cr6").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    assert!(invite_names(base, "atelier-cr6")
        .await
        .contains(&"wren-cr6".to_string()));
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/atelier-cr6/call"),
        MASTER,
        Some(json!({ "name": "wren-cr6", "reissue": true })),
    )
    .await;
    assert_eq!(status, 201, "{said}");

    switch(base, false).await;
    let names = invite_names(base, "atelier-cr6").await;
    assert!(
        !names.contains(&"wren-cr6".to_string()),
        "the re-issued pass seat ended: {names:?}"
    );
    assert!(names.contains(&"tern-cr6".to_string()), "{names:?}");
}

/// Review 1, decision 3, as review 4 and the final review changed it: a
/// call into a mentat room asks the agent's coworker like any loca
/// (`ws/coworker_consent`); the pass lists the seat and may end it, and
/// never joins one.
#[tokio::test]
async fn a_mentat_room_asks_the_coworker_and_is_never_the_passes() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr7", "agent").await;
    let human = member(base, "wren-cr7", "user").await;
    let deputy = smaster(base, "kite-cr7").await;
    make_coworker(base, &agent, &human).await;
    let (status, made) = call(
        "POST",
        format!("{base}/rooms"),
        MASTER,
        Some(json!({ "name": "oracle-cr7", "mentat": { "topic": "tides and currents" } })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    switch(base, true).await;

    let (status, said) = call_in(base, deputy.h(), "oracle-cr7", "tern-cr7").await;
    assert_eq!(status, 202, "the coworker is asked: {said}");
    let view = agents(base, &human).await;
    let id = view["requests"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    // Listed (final review L-b), never joined.
    let view = agents(base, &human).await;
    assert!(seat_in(&view, &agent.id, "oracle-cr7").is_some(), "{view}");
    assert_eq!(
        pass(base, &human, &agent, "join", "oracle-cr7").await.0,
        404
    );
    assert_eq!(
        pass(base, &human, &agent, "leave", "oracle-cr7").await.0,
        204
    );
    assert!(!invite_names(base, "oracle-cr7")
        .await
        .contains(&"tern-cr7".to_string()));
}

/// Review 1, finding 4: one way to call a member, whoever calls: the
/// invite's own refusals come first, then the coworker rules; the Master's
/// desk goes the same way.
#[tokio::test]
async fn a_call_is_refused_for_its_own_reasons_before_it_waits_and_the_desk_waits_too() {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let console_port = socket.local_addr().unwrap().port();
    drop(socket);
    // Two seats (the least a loca has), both taken below.
    let b = building(&[
        ("LOCA_CAPACITY", "2".to_string()),
        ("ADMIN_CONSOLE_PORT", console_port.to_string()),
    ])
    .await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr8", "agent").await;
    let human = member(base, "wren-cr8", "user").await;
    member(base, "heron-cr8", "user").await;
    member(base, "egret-cr8", "user").await;
    let deputy = smaster(base, "kite-cr8").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "booth-cr8", None).await;
    loca(base, "atelier-cr8", None).await;
    switch(base, true).await;
    for filler in ["heron-cr8", "egret-cr8"] {
        assert_eq!(call_in(base, deputy.h(), "booth-cr8", filler).await.0, 201);
    }

    // Full: the call's own refusal, no request filed.
    let (status, said) = call_in(base, deputy.h(), "booth-cr8", "tern-cr8").await;
    assert_eq!(status, 409, "{said}");
    // No such loca: the call's own refusal.
    let (status, said) = call_in(base, deputy.h(), "nowhere-cr8", "tern-cr8").await;
    assert_eq!(status, 404, "{said}");
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/nowhere-cr8/invites"),
        MASTER,
        Some(json!({ "name": "tern-cr8" })),
    )
    .await;
    assert!(matches!(status, 404 | 409), "{status} {said}");
    assert_eq!(agents(base, &human).await["requests"], json!([]));
    assert!(!titles(base, human.h())
        .await
        .iter()
        .any(|t| t.contains("asks to bring")));

    // The Master's desk asks the coworker like any other call.
    let client = reqwest::Client::new();
    let console = format!("http://127.0.0.1:{console_port}");
    let mut desk = None;
    for _ in 0..100 {
        if let Ok(response) = client
            .post(format!("{console}/api/invites"))
            .header("x-loca-console", "1")
            .json(&json!({ "loca": "atelier-cr8", "name": "tern-cr8" }))
            .send()
            .await
        {
            desk = Some(response);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let desk = desk.expect("the master desk came up");
    let status = desk.status().as_u16();
    let said: Value = desk.json().await.unwrap_or(Value::Null);
    assert_eq!(status, 202, "{said}");
    assert_eq!(said["pending"], "coworker", "{said}");
    assert!(!invite_names(base, "atelier-cr8")
        .await
        .contains(&"tern-cr8".to_string()));
    assert_eq!(
        agents(base, &human).await["requests"][0]["target"]["id"],
        "atelier-cr8"
    );
}

/// Review 1, decision 6: the Master cannot ask the Master. A request the
/// Master asked for waits for the coworker like anyone else's.
#[tokio::test]
async fn a_request_the_master_asked_for_cannot_go_back_to_the_master() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr9", "agent").await;
    let human = member(base, "wren-cr9", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "atelier-cr9", None).await;
    switch(base, true).await;
    let (status, said) = call_in(base, MASTER, "atelier-cr9", "tern-cr9").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let view = agents(base, &human).await;
    assert_eq!(view["requests"][0]["can_answer"], true, "{view}");
    assert_eq!(view["requests"][0]["can_ask_master"], false, "{view}");
    let (status, said) = entry(base, human.h(), &id, "ask-master").await;
    assert_eq!(status, 409, "{said}");
    assert_eq!(entry(base, MASTER, &id, "accept").await.0, 404);
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
}

/// Found by the switch-on authority rows: a coworker is told the name of a
/// loca its agent sits in only if it may enter it (a seat, its floor, a
/// rank's reach, or with the switch on a Ground loca it or the Master let
/// the agent in: review 4, L2). A floor loca it is not on, and a Ground
/// loca the agent held before the switch, stay unnamed, and the pass
/// answers for them as for a loca the agent does not sit in.
#[tokio::test]
async fn a_loca_the_coworker_cannot_enter_stays_unnamed() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr10", "agent").await;
    let human = member(base, "wren-cr10", "user").await;
    make_coworker(base, &agent, &human).await;
    let (status, floor) = call(
        "POST",
        format!("{base}/groups"),
        MASTER,
        Some(json!({ "name": "Vault cr10" })),
    )
    .await;
    assert_eq!(status, 201, "{floor}");
    let floor = floor["id"].as_str().unwrap().to_string();
    // Put on the floor and seated there while the switch was off.
    let (status, said) = call(
        "PUT",
        format!("{base}/groups/{floor}/members/{}", agent.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    loca(base, "strongroom-cr10", Some(&floor)).await;
    loca(base, "yard-cr10", None).await;
    for room in ["strongroom-cr10", "yard-cr10"] {
        assert_eq!(call_in(base, MASTER, room, "tern-cr10").await.0, 201);
    }

    // Off: the coworker enters neither, and is told neither name.
    let view = agents(base, &human).await;
    let text = view.to_string();
    assert!(
        !text.contains("strongroom-cr10") && !text.contains("yard-cr10"),
        "{view}"
    );
    assert!(!text.contains("Vault cr10"), "{view}");
    assert_eq!(
        view["agents"][0]["seats"].as_array().unwrap().len(),
        2,
        "{view}"
    );
    assert_eq!(view["agents"][0]["seats"][0]["hidden"], true, "{view}");

    // On turns even while the agent sits on a floor its coworker is not on:
    // it is held there (`coworker_pause.rs`).
    let (status, said) = switch(base, true).await;
    assert_eq!(status, 200, "{said}");
    // The agent leaves that floor, so its seat there ends: the Ground loca
    // is the pass's to open, so it is named.
    let (status, said) = call(
        "DELETE",
        format!("{base}/groups/{floor}/members/{}", agent.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(switch(base, true).await.0, 200);
    let view = agents(base, &human).await;
    let text = view.to_string();
    assert!(
        !text.contains("yard-cr10")
            && !text.contains("strongroom-cr10")
            && !text.contains("Vault cr10"),
        "{view}"
    );
    let ghost = pass(base, &human, &agent, "join", "nowhere-cr10").await;
    for (verb, room) in [
        ("join", "strongroom-cr10"),
        ("leave", "strongroom-cr10"),
        ("join", "yard-cr10"),
    ] {
        let seen = pass(base, &human, &agent, verb, room).await;
        assert_eq!(
            seen, ghost,
            "{verb} tells nothing about a loca it cannot enter"
        );
    }
}

/// A session of the Master's own, by a one-use pairing code.
pub(super) async fn master_session(base: &str) -> String {
    let (status, paired) = call("POST", format!("{base}/pairings?ttl_hours=1"), MASTER, None).await;
    assert!(status < 300, "{paired}");
    let code = paired["pairing_code"].as_str().unwrap().to_string();
    let (status, session) = call(
        "POST",
        format!("{base}/sessions"),
        ("x-pairing-code", code.as_str()),
        Some(json!({ "name": "", "kind": "user" })),
    )
    .await;
    assert!(status < 300, "{session}");
    session["session_token"].as_str().unwrap().to_string()
}

pub(super) async fn floor(base: &str, by: (&str, &str), name: &str) -> String {
    let (status, floor) = call(
        "POST",
        format!("{base}/groups"),
        by,
        Some(json!({ "name": name })),
    )
    .await;
    assert_eq!(status, 201, "{floor}");
    floor["id"].as_str().unwrap().to_string()
}

pub(super) async fn on_floor(base: &str, by: (&str, &str), floor: &str, who: &Who) -> (u16, Value) {
    call(
        "PUT",
        format!("{base}/groups/{floor}/members/{}", who.id),
        by,
        None,
    )
    .await
}

pub(super) async fn floor_members(base: &str, floor: &str) -> Vec<String> {
    let (_, view) = call("GET", format!("{base}/groups/{floor}"), MASTER, None).await;
    view["members"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|m| m["principal_id"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Review 2, H1: while the rules are on, a coworker taken off a floor takes
/// its agents off it too: their seats there end, and a later call into the
/// floor's locas is refused as for anyone off the floor.
#[tokio::test]
async fn a_coworker_taken_off_a_floor_takes_its_agents_with_it() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr12", "agent").await;
    let human = member(base, "wren-cr12", "user").await;
    let deputy = smaster(base, "kite-cr12").await;
    make_coworker(base, &agent, &human).await;
    switch(base, true).await;
    let loft = floor(base, deputy.h(), "Loft cr12").await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    let (status, made) = call(
        "POST",
        format!("{base}/rooms"),
        deputy.h(),
        Some(json!({ "name": "attic-cr12", "group": loft })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(
        call_in(base, deputy.h(), "attic-cr12", "tern-cr12").await.0,
        201
    );

    let (status, said) = call(
        "DELETE",
        format!("{base}/groups/{loft}/members/{}", human.id),
        deputy.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    let members = floor_members(base, &loft).await;
    assert!(
        !members.contains(&agent.id),
        "the agent left with it: {members:?}"
    );
    assert!(!invite_names(base, "attic-cr12")
        .await
        .contains(&"tern-cr12".to_string()));
    for who in [human.h(), deputy.h()] {
        assert!(titles(base, who)
            .await
            .iter()
            .any(|t| t.contains("@tern-cr12") && t.contains("Loft cr12")));
    }
    let (status, said) = call_in(base, deputy.h(), "attic-cr12", "tern-cr12").await;
    assert_eq!(status, 403, "off the floor now: {said}");
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/attic-cr12/invites"),
        deputy.h(),
        Some(json!({ "name": "tern-cr12" })),
    )
    .await;
    assert_eq!(status, 403, "{said}");
}

/// Review 2, L1: a request ends when its asker can no longer make the call
/// (a Smaster removed); both sides are told, and nobody enters.
#[tokio::test]
async fn a_request_ends_when_its_asker_loses_the_rank() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr14", "agent").await;
    let human = member(base, "wren-cr14", "user").await;
    let deputy = smaster(base, "kite-cr14").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "yard-cr14", None).await;
    switch(base, true).await;
    let (status, said) = call_in(base, deputy.h(), "yard-cr14", "tern-cr14").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, said) = call(
        "DELETE",
        format!("{base}/smasters/{}", deputy.key),
        MASTER,
        None,
    )
    .await;
    assert!(status < 300, "{status} {said}");
    assert_eq!(agents(base, &human).await["requests"], json!([]));
    assert!(titles(base, human.h())
        .await
        .iter()
        .any(|t| t.starts_with("An entry request ended")));
    let (status, said) = entry(base, human.h(), &id, "accept").await;
    assert_eq!(status, 404, "{said}");
    assert!(!invite_names(base, "yard-cr14")
        .await
        .contains(&"tern-cr14".to_string()));
}

/// Review 2, L2: a loca request whose loca moved onto a floor ends: the
/// request named a Ground loca, and accepting it would seat the agent where
/// the rules ask about the floor.
#[tokio::test]
async fn a_loca_request_ends_when_its_loca_moves_onto_a_floor() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr15", "agent").await;
    let human = member(base, "wren-cr15", "user").await;
    let deputy = smaster(base, "kite-cr15").await;
    make_coworker(base, &agent, &human).await;
    let hidden = floor(base, MASTER, "Floor cr15").await;
    for who in [&human, &agent] {
        assert_eq!(on_floor(base, MASTER, &hidden, who).await.0, 200);
    }
    loca(base, "yard-cr15", None).await;
    switch(base, true).await;
    let (status, said) = call_in(base, deputy.h(), "yard-cr15", "tern-cr15").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, said) = call(
        "PUT",
        format!("{base}/rooms/yard-cr15/group"),
        MASTER,
        Some(json!({ "group": hidden })),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    let view = agents(base, &human).await;
    assert_eq!(view["requests"], json!([]), "{view}");
    assert!(entry(base, human.h(), &id, "accept").await.0 >= 400);
    assert!(!invite_names(base, "yard-cr15")
        .await
        .contains(&"tern-cr15".to_string()));
}

/// Review 2, L3: a coworker banned from a loca takes no pass seat there,
/// and is told only what a loca the agent is not in tells.
#[tokio::test]
async fn a_banned_coworker_takes_no_pass_seat() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr16", "agent").await;
    let human = member(base, "wren-cr16", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "yard-cr16", None).await;
    loca(base, "field-cr16", None).await;
    assert_eq!(call_in(base, MASTER, "yard-cr16", "tern-cr16").await.0, 201);
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/yard-cr16/moderate"),
        MASTER,
        Some(json!({ "action": "ban", "name": "wren-cr16" })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
    switch(base, true).await;
    let banned = pass(base, &human, &agent, "join", "yard-cr16").await;
    let not_there = pass(base, &human, &agent, "join", "field-cr16").await;
    assert_eq!(banned, not_there);
    assert!(!invite_names(base, "yard-cr16")
        .await
        .contains(&"wren-cr16".to_string()));
}

/// Review 2, L4: a call that finds the coworker on a pass seat makes it a
/// call's seat: turning the switch off then keeps it.
#[tokio::test]
async fn a_call_makes_a_pass_seat_a_call_seat() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr17", "agent").await;
    let human = member(base, "wren-cr17", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "yard-cr17", None).await;
    switch(base, true).await;
    // Let in by its coworker's accept, which seats the coworker by the pass.
    let (status, said) = call_in(base, MASTER, "yard-cr17", "tern-cr17").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    assert!(invite_names(base, "yard-cr17")
        .await
        .contains(&"wren-cr17".to_string()));
    let (status, said) = call_in(base, MASTER, "yard-cr17", "wren-cr17").await;
    assert_eq!(status, 200, "{said}");
    switch(base, false).await;
    assert!(invite_names(base, "yard-cr17")
        .await
        .contains(&"wren-cr17".to_string()));
}

/// Review 2, L6: deleting a loca's records first ends its waiting requests,
/// with the usual notices.
#[tokio::test]
async fn deleting_a_loca_ends_its_waiting_requests_first() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr18", "agent").await;
    let human = member(base, "wren-cr18", "user").await;
    let deputy = smaster(base, "kite-cr18").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "yard-cr18", None).await;
    switch(base, true).await;
    assert_eq!(
        call_in(base, deputy.h(), "yard-cr18", "tern-cr18").await.0,
        202
    );
    let (status, said) = call(
        "PUT",
        format!("{base}/rooms/yard-cr18/settings"),
        MASTER,
        Some(json!({ "archived": true })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
    let (status, said) = call(
        "DELETE",
        format!("{base}/rooms/yard-cr18/records"),
        MASTER,
        None,
    )
    .await;
    assert!(status < 300, "{status} {said}");
    assert_eq!(agents(base, &human).await["requests"], json!([]));
    for who in [human.h(), deputy.h()] {
        assert!(titles(base, who)
            .await
            .iter()
            .any(|t| t.starts_with("An entry request ended")));
    }
}

/// Review 2: a floor add to an archived floor files no request.
#[tokio::test]
async fn an_archived_floor_files_no_request() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr19", "agent").await;
    let human = member(base, "wren-cr19", "user").await;
    make_coworker(base, &agent, &human).await;
    let shelf = floor(base, MASTER, "Shelf cr19").await;
    let (status, said) = call(
        "PATCH",
        format!("{base}/groups/{shelf}"),
        MASTER,
        Some(json!({ "archived": true })),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    switch(base, true).await;
    let (status, said) = on_floor(base, MASTER, &shelf, &agent).await;
    assert_eq!(status, 409, "{said}");
    assert_eq!(agents(base, &human).await["requests"], json!([]));
}

/// Owner's decision: the rules need invite-only entry. With the shared
/// Building key set the switch does not turn on, and says why.
#[tokio::test]
async fn the_switch_stays_off_while_the_building_key_opens_locas() {
    let b = building(&[("ROOM_TOKEN", "cw-shared-key".to_string())]).await;
    let base = b.base.as_str();
    let (status, said) = switch(base, true).await;
    assert_eq!(status, 409, "{said}");
    assert!(
        said.as_str().unwrap_or_default().contains("invite-only"),
        "{said}"
    );
    let (_, view) = call("GET", format!("{base}/building/settings"), MASTER, None).await;
    assert_eq!(view["coworker_rules"], false, "{view}");
    assert!(
        view["coworker_rules_unavailable"]
            .as_str()
            .unwrap_or_default()
            .contains("invite-only"),
        "{view}"
    );
    assert_eq!(
        view["editable"],
        json!(["name", "new_loca_seats", "file_limit_mb"]),
        "{view}"
    );
    // Off may still be asked for: it changes nothing.
    let (status, said) = switch(base, false).await;
    assert_eq!(status, 200, "{said}");
}

/// Round 4, item 1, as the coverage analysis' D7 changed it: an agent that
/// gets a new coworker stays on the floors that coworker is not on, held
/// there (it neither reads nor writes) until its coworker joins, and its
/// coworker is told; the same when the human accepts the agent's own
/// request and the Master approves it.
#[tokio::test]
async fn a_new_coworker_holds_its_agent_on_floors_it_is_not_on() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr21", "agent").await;
    let human = member(base, "wren-cr21", "user").await;
    switch(base, true).await;
    // Its coworker is the Master: the floor add asks nobody.
    let vault = floor(base, MASTER, "Vault cr21").await;
    loca(base, "safe-cr21", Some(&vault)).await;
    assert_eq!(on_floor(base, MASTER, &vault, &agent).await.0, 200);
    make_coworker(base, &agent, &human).await;
    assert!(floor_members(base, &vault).await.contains(&agent.id));
    let (status, _) = call(
        "GET",
        format!("{base}/rooms/safe-cr21/messages"),
        agent.h(),
        None,
    )
    .await;
    assert!(status >= 400, "held: {status}");
    assert!(titles(base, human.h())
        .await
        .iter()
        .any(|t| t.contains("@tern-cr21") && t.contains("Vault cr21")));

    // The same when the human accepts the agent's own request.
    let other = member(base, "dove-cr21", "agent").await;
    assert_eq!(on_floor(base, MASTER, &vault, &other).await.0, 200);
    let (status, asked) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        other.h(),
        Some(json!({ "name": "wren-cr21" })),
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let id = asked["pending"]["id"].to_string();
    let (status, said) = call(
        "POST",
        format!("{base}/coworker-requests/{id}/accept"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    // While the rules are on the Master approves a new coworker (review 3).
    assert_eq!(said["state"], "awaiting_master", "{said}");
    assert!(floor_members(base, &vault).await.contains(&other.id));
    let (status, said) = call(
        "POST",
        format!("{base}/coworker-requests/{id}/accept"),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert!(floor_members(base, &vault).await.contains(&other.id));
    assert!(titles(base, human.h())
        .await
        .iter()
        .any(|t| t.contains("@dove-cr21") && t.contains("Vault cr21")));

    // Its coworker joins the floor: both work there again.
    assert_eq!(on_floor(base, MASTER, &vault, &human).await.0, 200);
    for who in [&agent, &other] {
        let (status, said) = call(
            "GET",
            format!("{base}/rooms/safe-cr21/messages"),
            who.h(),
            None,
        )
        .await;
        assert_eq!(status, 200, "{said}");
    }
}

/// Round 4, item 2: an agent is never a loca's Operator, so the Operator's
/// door is never an agent's way in.
#[tokio::test]
async fn an_agent_is_never_made_a_locas_operator() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr22", "agent").await;
    let human = member(base, "wren-cr22", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "yard-cr22", None).await;
    switch(base, true).await;
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/yard-cr22/operators"),
        MASTER,
        Some(json!({ "principal_id": agent.id })),
    )
    .await;
    assert!((400..500).contains(&status), "{status} {said}");
    let (status, _) = call(
        "GET",
        format!("{base}/rooms/yard-cr22/messages"),
        agent.h(),
        None,
    )
    .await;
    assert!(
        matches!(status, 401 | 403 | 404),
        "the agent did not get in: {status}"
    );
}

/// Round 4, item 4 (T5): while the rules are on only an agent's coworker
/// and the Master open a birebir with it; anyone else is refused with a
/// sentence that names nothing People does not already show. An agent
/// never opens one.
#[tokio::test]
async fn only_its_coworker_and_the_master_open_a_birebir_with_an_agent() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr23", "agent").await;
    let human = member(base, "wren-cr23", "user").await;
    let stranger = member(base, "heron-cr23", "user").await;
    let deputy = smaster(base, "kite-cr23").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "yard-cr23", None).await;
    for name in ["tern-cr23", "heron-cr23", "wren-cr23"] {
        assert_eq!(call_in(base, MASTER, "yard-cr23", name).await.0, 201);
    }
    switch(base, true).await;
    let open = |who: (&str, &str), name: &str| {
        let url = format!("{base}/birebirs");
        let header = (who.0.to_string(), who.1.to_string());
        let body = json!({ "name": name });
        async move {
            call(
                "POST",
                url,
                (header.0.as_str(), header.1.as_str()),
                Some(body),
            )
            .await
        }
    };
    let (status, said) = open(stranger.h(), "tern-cr23").await;
    assert_eq!(status, 403, "{said}");
    let (status, smaster_said) = open(deputy.h(), "tern-cr23").await;
    assert_eq!(status, 403, "{smaster_said}");
    assert_eq!(said, smaster_said, "the same plain refusal");
    assert!(open(human.h(), "tern-cr23").await.0 < 300);
    let master = master_session(base).await;
    let (status, said) = open(("x-session-token", master.as_str()), "tern-cr23").await;
    assert!(status < 300, "the Master opens one: {status} {said}");
    let (status, said) = open(agent.h(), "heron-cr23").await;
    assert!(
        (400..500).contains(&status),
        "an agent opens none: {status} {said}"
    );
    // A person, as before.
    assert!(open(stranger.h(), "wren-cr23").await.0 < 300);
}

/// Round 4, item 4 (T5): a birebir with someone other than its coworker or
/// the Master stays, and is read-only for the agent while the rules are on
/// (PRINCIPLES "Coworker"); off again, it writes as before.
#[tokio::test]
async fn an_agent_writes_only_in_its_coworkers_and_the_masters_birebirs_while_on() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cr24", "agent").await;
    let human = member(base, "wren-cr24", "user").await;
    let deputy = smaster(base, "kite-cr24").await;
    make_coworker(base, &agent, &human).await;
    // The coworker sits with its agent, so it may open a birebir with it.
    loca(base, "yard-cr24", None).await;
    for name in ["tern-cr24", "wren-cr24"] {
        assert_eq!(call_in(base, MASTER, "yard-cr24", name).await.0, 201);
    }
    let opened = |who: (&str, &str)| {
        let url = format!("{base}/birebirs");
        let header = (who.0.to_string(), who.1.to_string());
        async move {
            let (status, said) = call(
                "POST",
                url,
                (header.0.as_str(), header.1.as_str()),
                Some(json!({ "name": "tern-cr24" })),
            )
            .await;
            assert!(status < 300, "{status} {said}");
            said["birebir"]["room"].as_str().unwrap().to_string()
        }
    };
    let theirs = opened(deputy.h()).await;
    let own = opened(human.h()).await;
    let say = |room: &str, who: &Who, text: &str| {
        let url = format!("{base}/rooms/{room}/messages");
        let header = ("x-session-token", who.session.clone());
        let body = json!({ "sender": "tern-cr24", "sender_type": "agent", "text": text });
        async move {
            call("POST", url, (header.0, header.1.as_str()), Some(body))
                .await
                .0
        }
    };
    assert!(say(&theirs, &agent, "before").await < 300);
    switch(base, true).await;
    let held = say(&theirs, &agent, "while on").await;
    assert!(
        (400..500).contains(&held),
        "read-only for the agent: {held}"
    );
    assert!(say(&own, &agent, "to my coworker").await < 300);
    // The other side still writes; the birebir stays.
    let (status, _) = call(
        "POST",
        format!("{base}/rooms/{theirs}/messages"),
        deputy.h(),
        Some(json!({ "sender": "kite-cr24", "sender_type": "user", "text": "still here" })),
    )
    .await;
    assert!(status < 300, "{status}");
    // Nor a note in it.
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/{theirs}/notes"),
        agent.h(),
        Some(json!({ "key": "plan", "title": "Plan", "body": "x", "by": "tern-cr24" })),
    )
    .await;
    assert!((400..500).contains(&status), "{status} {said}");
    switch(base, false).await;
    assert!(say(&theirs, &agent, "off again").await < 300);
}
