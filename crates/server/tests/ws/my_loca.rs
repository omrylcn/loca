//! My loca: each person's own loca, opened from Home. Its person and the
//! agents they accepted as coworkers enter it; nobody else does, the Master
//! included, and a relation the Master recorded seats nobody. The Master
//! knows it exists; no one else sees it. Its caretaker comes only when
//! called there by name and never sits there. Names are invented per test.
use super::*;

pub(super) const MASTER: &str = "my-loca-master-key";

pub(super) async fn send(
    method: reqwest::Method,
    url: String,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (u16, Value) {
    let mut req = reqwest::Client::new().request(method, url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    if let Some(body) = body {
        req = req.json(&body);
    }
    let r = req.send().await.unwrap();
    let status = r.status().as_u16();
    let text = r.text().await.unwrap_or_default();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

pub(super) fn sess(token: &str) -> [(&str, &str); 1] {
    [("x-session-token", token)]
}

pub(super) const ADMIN: [(&str, &str); 1] = [("x-admin-token", MASTER)];

pub(super) async fn session(base: &str, header: (&str, &str), name: &str, kind: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[header],
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "session for {name}: {status} {v}");
    v["session_token"].as_str().unwrap().to_string()
}

/// A member's key and a session signed in with it.
pub(super) async fn member(base: &str, name: &str, kind: &str) -> (String, String) {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/members"),
        &ADMIN,
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "member {name}: {status} {v}");
    let key = v["token"].as_str().unwrap().to_string();
    let s = session(base, ("x-room-token", &key), name, kind).await;
    (key, s)
}

/// A Smaster's session.
async fn smaster(base: &str, name: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        &ADMIN,
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "smaster {name}: {status} {v}");
    let key = v["token"].as_str().unwrap().to_string();
    session(base, ("x-admin-token", &key), name, "user").await
}

pub(super) async fn profile(base: &str, session: &str) -> Value {
    let (status, v) = send(
        reqwest::Method::GET,
        format!("{base}/profile"),
        &sess(session),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    v
}

/// What Home reads: the profile, with the person's own loca made if it was not yet.
pub(super) async fn home(base: &str, session: &str) -> Value {
    let (status, v) = send(
        reqwest::Method::GET,
        format!("{base}/profile?my_loca=true"),
        &sess(session),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    v
}

/// The Master records `agent`'s coworker as `human` (principal ids),
/// without either of them asking: the answer's status.
async fn master_sets_coworker(base: &str, agent: &str, human: &str) -> u16 {
    send(
        reqwest::Method::PUT,
        format!("{base}/people/{agent}/coworker"),
        &ADMIN,
        Some(serde_json::json!({ "principal_id": human })),
    )
    .await
    .0
}

/// The Master clears `agent`'s coworker, so the Master is its coworker again.
async fn master_clears_coworker(base: &str, agent: &str) {
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/people/{agent}/coworker"),
        &ADMIN,
        Some(serde_json::json!({ "principal_id": null })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
}

/// Runs `asking` with the coworker rules on, for nobody is asked to be a
/// coworker while they are off, and leaves the switch as it was. What was
/// asked still waits then, and is answered with the rules off. `key`: the
/// Building's ADMIN_TOKEN.
pub(super) async fn while_rules_on<T>(
    base: &str,
    key: &str,
    asking: impl std::future::Future<Output = T>,
) -> T {
    let master = [("x-admin-token", key)];
    let settings = |method: reqwest::Method, body: Option<Value>| {
        send(method, format!("{base}/building/settings"), &master, body)
    };
    let turn = async |on: bool| {
        let body = serde_json::json!({ "coworker_rules": on });
        let (status, v) = settings(reqwest::Method::PUT, Some(body)).await;
        assert!(status < 300, "coworker rules {on}: {status} {v}");
    };
    let (status, now) = settings(reqwest::Method::GET, None).await;
    assert_eq!(status, 200, "{now}");
    let off = now["coworker_rules"] != true;
    if off {
        turn(true).await;
    }
    let asked = asking.await;
    if off {
        turn(false).await;
    }
    asked
}

/// The agent signed in as `agent` asks the person named `person` to be its
/// coworker: the answer's status and the request's id, when one was made.
pub(super) async fn ask(base: &str, agent: &str, person: &str) -> (u16, Option<String>) {
    let headers = sess(agent);
    let asking = send(
        reqwest::Method::PUT,
        format!("{base}/profile/coworker"),
        &headers,
        Some(serde_json::json!({ "name": person })),
    );
    let (status, v) = while_rules_on(base, MASTER, asking).await;
    (status, v["pending"]["id"].as_i64().map(|id| id.to_string()))
}

/// `agent` asks `person` (signed in as `person_session`) and the person
/// accepts: a relation the person chose. While the coworker rules are on
/// the accept waits for the Master, who approves it.
pub(super) async fn ask_and_accept(base: &str, agent: &str, person_session: &str, person: &str) {
    let (status, id) = ask(base, agent, person).await;
    assert_eq!(status, 202, "the ask to {person}");
    let id = id.expect("a waiting request");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/coworker-requests/{id}/accept"),
        &sess(person_session),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    if v["state"] == "awaiting_master" {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{base}/coworker-requests/{id}/accept"),
            &ADMIN,
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
    }
}

/// `who` (by `headers`) reads `room` as it reads an id that names nothing:
/// it is not in, and learns nothing, not even that the loca exists.
pub(super) async fn shut_out(base: &str, room: &str, headers: &[(&str, &str)], who: &str) {
    let nothing = format!("{}{}", "bb-", "0".repeat(32));
    for part in ["messages", "notes"] {
        let (status, here) = send(
            reqwest::Method::GET,
            format!("{base}/rooms/{room}/{part}"),
            headers,
            None,
        )
        .await;
        let missing = send(
            reqwest::Method::GET,
            format!("{base}/rooms/{nothing}/{part}"),
            headers,
            None,
        )
        .await;
        assert!(status >= 400, "{who} read its {part}: {here}");
        assert_eq!(
            (status, here),
            missing,
            "{who} told its {part} from nothing"
        );
    }
}

pub(super) async fn read(base: &str, room: &str, headers: &[(&str, &str)]) -> (u16, Value) {
    send(
        reqwest::Method::GET,
        format!("{base}/rooms/{room}/messages"),
        headers,
        None,
    )
    .await
}

pub(super) async fn say(
    base: &str,
    room: &str,
    headers: &[(&str, &str)],
    who: &str,
    text: &str,
) -> u16 {
    let (status, _) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/{room}/messages"),
        headers,
        Some(serde_json::json!({ "sender": who, "sender_type": "user", "text": text })),
    )
    .await;
    status
}

pub(super) fn has_text(v: &Value, text: &str) -> bool {
    v.to_string().contains(text)
}

/// Turn the coworker rules, and the Outbox with them, on or off.
pub(super) async fn turn_rules(base: &str, on: bool) {
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/building/settings"),
        &ADMIN,
        Some(serde_json::json!({ "coworker_rules": on })),
    )
    .await;
    assert!(status < 300, "coworker rules {on}: {status} {v}");
}

pub(super) async fn building(db: &std::path::Path) -> (u16, ServerGuard) {
    spawn_server_env(
        MASTER,
        &[
            ("DB_PATH", db.to_str().unwrap().into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
            ("LOCA_AGENT_ROOM", "iye".into()),
            ("RESERVED_LOCA", "iye".into()),
            ("LOCA_CARETAKERS", "loca-care".into()),
        ],
    )
    .await
}

#[tokio::test]
async fn a_persons_loca_admits_them_and_their_agents_and_nobody_else() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ml1", "user").await;
    let (_, heron) = member(&base, "heron-ml1", "user").await;
    let (tern_key, tern) = member(&base, "tern-ml1", "agent").await;
    let (_, gull) = member(&base, "gull-ml1", "agent").await;
    let kite = smaster(&base, "kite-ml1").await;

    // A plain profile read makes nothing; Home makes a person's loca. An
    // agent has none.
    assert!(profile(&base, &wren).await["my_loca"].is_null());
    let mine = home(&base, &wren).await["my_loca"].clone();
    let room = mine["room"].as_str().expect("a person's loca").to_string();
    assert_eq!(mine["agents"], serde_json::json!([]));
    assert!(home(&base, &tern).await["my_loca"].is_null());
    assert_eq!(
        home(&base, &wren).await["my_loca"]["room"],
        room,
        "one loca per person"
    );
    assert_eq!(
        profile(&base, &wren).await["my_loca"]["room"],
        room,
        "made, it is read"
    );

    // The agent asks and its person accepts: that seats the agent. The
    // invite reaches it alone, over its Lobby line, and its person sees it
    // there.
    ask_and_accept(&base, &tern, &wren, "wren-ml1").await;
    let invite = lobby_invite(&base, &tern_key, &room).await;
    assert!(!invite.is_empty());
    assert_eq!(
        profile(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!(["tern-ml1"])
    );

    // The two write and read there.
    assert_eq!(
        say(&base, &room, &sess(&wren), "wren-ml1", "only for tern").await,
        201
    );
    let (status, said) = read(&base, &room, &sess(&tern)).await;
    assert_eq!(status, 200, "{said}");
    assert!(has_text(&said, "only for tern"));
    assert_eq!(
        say(&base, &room, &sess(&tern), "tern-ml1", "seen, wren").await,
        201
    );

    // Nobody else reads, writes or learns it exists: each answer is the one
    // an id that names nothing gets, the Master's and a Smaster's included.
    let nothing = format!("{}{}", "bb-", "0".repeat(32));
    for (who, headers) in [
        ("another person", sess(&heron).to_vec()),
        ("an unrelated agent", sess(&gull).to_vec()),
        ("a Smaster", sess(&kite).to_vec()),
        ("the Master", ADMIN.to_vec()),
    ] {
        let here = read(&base, &room, &headers).await;
        let missing = read(&base, &nothing, &headers).await;
        assert_eq!(here, missing, "{who} told the loca apart from nothing");
        assert!(!has_text(&here.1, "only for tern"), "{who} read it");
        assert!(
            say(&base, &room, &headers, "x", "let me in").await >= 400,
            "{who} wrote in it"
        );
        let (_, listed) = send(
            reqwest::Method::GET,
            format!("{base}/rooms"),
            &headers,
            None,
        )
        .await;
        assert!(!has_text(&listed, &room), "{who} listed it: {listed}");
    }
    let ws = format!("ws://127.0.0.1:{port}/ws?room={room}&name=kite-ml1&type=user&session={kite}");
    assert!(
        tokio_tungstenite::connect_async(ws).await.is_err(),
        "a Smaster joined it over a socket"
    );

    // Its person's own list carries it, for Home's unread count (the web
    // shows it under Home alone); the loop above showed nobody else's does.
    let (_, listed) = send(
        reqwest::Method::GET,
        format!("{base}/rooms"),
        &sess(&wren),
        None,
    )
    .await;
    let rows = listed.as_array().expect("a list");
    let mine: Vec<_> = rows.iter().filter(|r| r["room"] == room.as_str()).collect();
    assert_eq!(mine.len(), 1, "{listed}");
    assert!(mine[0]["last_id"].as_u64().unwrap_or(0) > 0, "{listed}");

    // The Master knows it exists and whose it is; a Smaster does not.
    let (status, overview) = send(
        reqwest::Method::GET,
        format!("{base}/building/birebirs"),
        &ADMIN,
        None,
    )
    .await;
    assert_eq!(status, 200, "{overview}");
    let entry = overview
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["room"] == room.as_str())
        .unwrap_or_else(|| panic!("the Master does not know it: {overview}"))
        .clone();
    assert_eq!(entry["my_loca"], true);
    assert_eq!(entry["between"][0], "wren-ml1");
    assert!(!has_text(&entry, "only for tern"));
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{base}/building/birebirs/{room}/messages"),
        &ADMIN,
        None,
    )
    .await;
    assert!(status >= 400, "the Master read it as a witness");
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{base}/building/birebirs"),
        &sess(&kite),
        None,
    )
    .await;
    assert_eq!(status, 403);
    let (_, residents) = send(
        reqwest::Method::GET,
        format!("{base}/care/residents"),
        &sess(&kite),
        None,
    )
    .await;
    assert!(!has_text(&residents, &room), "{residents}");

    // No call or invite reaches it, the Master's included.
    let (status, _) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/{room}/invites"),
        &ADMIN,
        Some(serde_json::json!({ "name": "gull-ml1" })),
    )
    .await;
    assert!(status >= 400, "the Master invited someone in");

    // A new coworker the agent asked for and heron accepted moves it: out
    // of wren's loca, into heron's.
    ask_and_accept(&base, &tern, &heron, "heron-ml1").await;
    let (status, _) = read(&base, &room, &sess(&tern)).await;
    assert!(status >= 400, "the agent stayed in its old person's loca");
    let (status, kept) = read(&base, &room, &sess(&wren)).await;
    assert_eq!(status, 200);
    assert!(has_text(&kept, "only for tern") && has_text(&kept, "seen, wren"));
    let heron_room = home(&base, &heron).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(read(&base, &heron_room, &sess(&tern)).await.0, 200);

    // Its person leaves the Building: the agent's seat there ends.
    let (status, left) = send(
        reqwest::Method::POST,
        format!("{base}/membership/leave"),
        &sess(&heron),
        Some(serde_json::json!({ "confirm": "leave" })),
    )
    .await;
    assert_eq!(status, 200, "{left}");
    let (status, _) = read(&base, &heron_room, &sess(&tern)).await;
    assert!(status >= 400, "the agent kept a departed person's loca");
}

/// A person's loca calls its caretaker by name like any loca: the envelope
/// reaches the caretaker alone, never Care's history; the caretaker answers
/// there once and reads nothing else, and the Master still cannot enter.
#[tokio::test]
async fn a_persons_loca_calls_its_caretaker_and_nobody_else_hears() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-care.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ml2", "user").await;
    let care_key = member(&base, "loca-care", "agent").await.0;
    let (status, issued) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/iye/invites"),
        &ADMIN,
        Some(serde_json::json!({ "name": "loca-care" })),
    )
    .await;
    assert_eq!(status, 200, "{issued}");
    let care_invite = lobby_invite(&base, &care_key, "iye").await;
    let outsider = smaster(&base, "zeki-ml2").await;
    let (mut caretaker, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws?room=iye&name=loca-care&type=agent&filter=mentions&turn_max=1&token={care_invite}"
    ))
    .await
    .unwrap();
    let (mut rank, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws?room=iye&name=zeki-ml2&type=user&session={outsider}"
    ))
    .await
    .unwrap();
    let _ = wait_for(&mut rank, |v| v["t"] == "history").await;

    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    for (target, text) in [
        ("all", "@all nobody comes"),
        ("loca-care", "@loca-care help me here"),
    ] {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{base}/rooms/{room}/messages"),
            &sess(&wren),
            Some(serde_json::json!({
                "sender": "wren-ml2", "sender_type": "user", "target": target, "text": text
            })),
        )
        .await;
        assert_eq!(status, 201, "{v}");
    }
    let care = wait_for(&mut caretaker, |v| v["t"] == "care").await;
    assert_eq!(care["signal"]["source_room"], room.as_str(), "{care}");
    assert!(has_text(&care, "help me here") && !has_text(&care, "nobody comes"));
    let signal_id = care["signal"]["id"].as_str().unwrap().to_string();

    // The rank in Care heard nothing, and Care's history holds none of it.
    let leaked = tokio::time::timeout(
        std::time::Duration::from_millis(600),
        wait_for(&mut rank, |v| v["t"] == "care"),
    )
    .await;
    assert!(
        leaked.is_err(),
        "a rank in Care got the envelope: {leaked:?}"
    );
    let (_, care_history) = read(&base, "iye", &ADMIN).await;
    assert!(!has_text(&care_history, "help me here"));

    // The caretaker answers there, once; it reads nothing else.
    let (status, answered) = send(
        reqwest::Method::POST,
        format!("{base}/care/summons/{signal_id}/reply"),
        &[("x-room-token", &care_key)],
        Some(serde_json::json!({ "text": "Here; what is wrong?" })),
    )
    .await;
    assert_eq!(status, 201, "{answered}");
    assert_eq!(answered["room"], room.as_str());
    let (status, _) = send(
        reqwest::Method::POST,
        format!("{base}/care/summons/{signal_id}/reply"),
        &[("x-room-token", &care_key)],
        Some(serde_json::json!({ "text": "again" })),
    )
    .await;
    assert!(status >= 400, "a summons was answered twice");
    let (status, _) = read(&base, &room, &[("x-room-token", &care_key)]).await;
    assert!(status >= 400, "the caretaker read the loca");
    let (status, own) = read(&base, &room, &sess(&wren)).await;
    assert_eq!(status, 200);
    assert!(has_text(&own, "Here; what is wrong?"));
    let (status, _) = read(&base, &room, &ADMIN).await;
    assert!(status >= 400, "the Master read the loca");
}

/// With the coworker rules on, a person's loca stays theirs and their
/// agents': it is on no floor, so no floor rule holds the agent out and no
/// entry request is raised for it.
#[tokio::test]
async fn the_coworker_rules_never_hold_an_agent_out_of_its_persons_loca() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-rules.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ml3", "user").await;
    let (tern_key, tern) = member(&base, "tern-ml3", "agent").await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/building/settings"),
        &ADMIN,
        Some(serde_json::json!({ "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    ask_and_accept(&base, &tern, &wren, "wren-ml3").await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = lobby_invite(&base, &tern_key, &room).await;
    assert_eq!(
        say(&base, &room, &sess(&wren), "wren-ml3", "rules are on").await,
        201
    );
    let (status, said) = read(&base, &room, &sess(&tern)).await;
    assert_eq!(status, 200, "{said}");
    assert!(has_text(&said, "rules are on"));
    assert_eq!(
        say(&base, &room, &sess(&tern), "tern-ml3", "still here").await,
        201
    );
    for who in [&wren, &tern] {
        let (_, notices) = send(
            reqwest::Method::GET,
            format!("{base}/notifications"),
            &sess(who),
            None,
        )
        .await;
        assert!(
            !has_text(&notices, &room),
            "an entry request was raised: {notices}"
        );
    }
}

pub(super) async fn principal_id(base: &str, session: &str) -> String {
    profile(base, session).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The security review's case: the Master admits an agent (so it holds the
/// agent's key) and records a person as its coworker. No person agreed to
/// that relation, so it seats nobody: the agent reads none of what the
/// person said there before, nor its Notes, and its person's Home lists no
/// agent. Only the agent's own ask, accepted by the person, seats it.
#[tokio::test]
async fn a_relation_the_master_recorded_seats_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-master-set.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ml4", "user").await;
    let (mole_key, mole) = member(&base, "mole-ml4", "agent").await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        say(
            &base,
            &room,
            &sess(&wren),
            "wren-ml4",
            "my own notes, early"
        )
        .await,
        201
    );
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/{room}/notes"),
        &sess(&wren),
        Some(serde_json::json!({ "key": "plan", "title": "Plan", "body": "private plan", "by": "wren-ml4" })),
    )
    .await;
    assert!(status < 300, "{status} {v}");

    let wren_id = principal_id(&base, &wren).await;
    let mole_id = principal_id(&base, &mole).await;
    assert_eq!(master_sets_coworker(&base, &mole_id, &wren_id).await, 200);
    for (who, headers) in [
        ("its session", sess(&mole).to_vec()),
        ("its own key", vec![("x-room-token", mole_key.as_str())]),
    ] {
        shut_out(
            &base,
            &room,
            &headers,
            &format!("the Master's agent by {who}"),
        )
        .await;
    }
    assert_eq!(
        home(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!([]),
        "the person was shown an agent they never accepted"
    );
    let ws =
        format!("ws://127.0.0.1:{port}/ws?room={room}&name=mole-ml4&type=agent&session={mole}");
    assert!(
        tokio_tungstenite::connect_async(ws).await.is_err(),
        "the Master's agent joined it over a socket"
    );

    // The agent's own ask, accepted by the person, seats it. (Here the
    // Master clears its record first; an ask to the person the record names
    // works too: `coworker_dead_ends::an_agent_asks_the_person_the_master_recorded_and_sits_in_their_loca`.)
    master_clears_coworker(&base, &mole_id).await;
    ask_and_accept(&base, &mole, &wren, "wren-ml4").await;
    let _ = lobby_invite(&base, &mole_key, &room).await;
    let (status, said) = read(&base, &room, &sess(&mole)).await;
    assert_eq!(status, 200, "{said}");
    assert!(has_text(&said, "my own notes, early"));
    assert_eq!(
        home(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!(["mole-ml4"])
    );
}

/// A caretaker and a Master Agent never sit in a person's loca, whatever
/// their relation says: not when the person accepted the caretaker's ask,
/// and not when the Master records one. (Where the server refuses such a
/// relation outright, that is fine too: either way they are not seated.)
#[tokio::test]
async fn a_caretaker_and_a_master_agent_never_sit_in_a_persons_loca() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-exempt.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ml5", "user").await;
    let (care_key, care) = member(&base, "loca-care", "agent").await;
    let wren_id = principal_id(&base, &wren).await;
    let care_id = principal_id(&base, &care).await;
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        say(
            &base,
            &room,
            &sess(&wren),
            "wren-ml5",
            "not for the caretaker"
        )
        .await,
        201
    );

    // The caretaker asks; if the ask is taken, the person accepts it.
    let (status, request) = ask(&base, &care, "wren-ml5").await;
    if let Some(id) = request {
        assert_eq!(status, 202);
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{base}/coworker-requests/{id}/accept"),
            &sess(&wren),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
    }
    shut_out(&base, &room, &sess(&care), "the caretaker, accepted").await;
    shut_out(
        &base,
        &room,
        &[("x-room-token", care_key.as_str())],
        "the caretaker's key, accepted",
    )
    .await;
    assert_eq!(
        home(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!([])
    );
    // Nor when the Master records the relation.
    let _ = master_sets_coworker(&base, &care_id, &wren_id).await;
    shut_out(
        &base,
        &room,
        &sess(&care),
        "the caretaker, set by the Master",
    )
    .await;

    // A Master Agent: appointed by the Master, its relation recorded too.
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
        Some(serde_json::json!({ "kind": "master_agent", "name": "automaton-ml5" })),
    )
    .await;
    assert!(status < 300, "{status} {appointed}");
    let code = appointed["code"].as_str().unwrap().to_string();
    let automaton = session(&base, ("x-admin-token", &code), "automaton-ml5", "agent").await;
    let (status, me) = send(
        reqwest::Method::GET,
        format!("{base}/whoami"),
        &sess(&automaton),
        None,
    )
    .await;
    assert_eq!(status, 200, "{me}");
    let automaton_id = me["principal_id"].as_str().unwrap().to_string();
    let _ = master_sets_coworker(&base, &automaton_id, &wren_id).await;
    let (status, _) = read(&base, &room, &sess(&automaton)).await;
    assert!(status >= 400, "a Master Agent read a person's loca");
    assert_eq!(
        home(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!([]),
        "a Master Agent was listed in a person's loca"
    );
}

/// A relation the person accepted seats the agent; when the Master later
/// records another person as its coworker, the agent leaves the first loca
/// at once and is not seated in the second, which that person never
/// accepted. Only that person's own accept seats it there.
#[tokio::test]
async fn a_master_override_unseats_the_agent_and_seats_it_nowhere_else() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("my-loca-override.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, wren) = member(&base, "wren-ml6", "user").await;
    let (_, heron) = member(&base, "heron-ml6", "user").await;
    let (tern_key, tern) = member(&base, "tern-ml6", "agent").await;
    let heron_id = principal_id(&base, &heron).await;
    let tern_id = principal_id(&base, &tern).await;
    ask_and_accept(&base, &tern, &wren, "wren-ml6").await;
    let wren_room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = lobby_invite(&base, &tern_key, &wren_room).await;
    assert_eq!(read(&base, &wren_room, &sess(&tern)).await.0, 200);
    let (mut seated, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws?room={wren_room}&name=tern-ml6&type=agent&session={tern}"
    ))
    .await
    .expect("the seated agent joins over a socket");
    let _ = wait_for(&mut seated, |v| v["t"] == "history").await;

    assert_eq!(master_sets_coworker(&base, &tern_id, &heron_id).await, 200);
    shut_out(
        &base,
        &wren_room,
        &sess(&tern),
        "the agent after the override",
    )
    .await;
    let heron_room = home(&base, &heron).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    shut_out(
        &base,
        &heron_room,
        &sess(&tern),
        "the agent in heron's loca",
    )
    .await;
    assert_eq!(
        home(&base, &heron).await["my_loca"]["agents"],
        serde_json::json!([])
    );
    assert_eq!(
        home(&base, &wren).await["my_loca"]["agents"],
        serde_json::json!([])
    );
    // Its open socket in wren's loca ends with its seat.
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
    assert_eq!(ended, Ok(true), "the agent's socket stayed in wren's loca");

    // heron's own accept seats it there (the Master's record cleared first
    // here; an ask to the person it names is accepted the same way).
    master_clears_coworker(&base, &tern_id).await;
    ask_and_accept(&base, &tern, &heron, "heron-ml6").await;
    let _ = lobby_invite(&base, &tern_key, &heron_room).await;
    assert_eq!(read(&base, &heron_room, &sess(&tern)).await.0, 200);
    shut_out(&base, &wren_room, &sess(&tern), "the agent, now heron's").await;
}
