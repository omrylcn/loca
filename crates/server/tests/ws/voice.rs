//! A message said by voice while calling an agent (docs/protocol.md "Spoken"):
//! who may mark one, where it is kept, and the turn it closes.
use super::*;

const MASTER: &str = "voice-master-key";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn json(request: reqwest::RequestBuilder) -> (u16, Value) {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn member(base: &str, name: &str, kind: &str) -> String {
    let (status, v) = json(
        reqwest::Client::new()
            .post(format!("{base}/members"))
            .header("x-admin-token", MASTER)
            .json(&serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    v["token"].as_str().unwrap().to_string()
}

async fn session(base: &str, header: (&str, &str), name: &str, kind: &str) -> String {
    let (status, v) = json(
        reqwest::Client::new()
            .post(format!("{base}/sessions"))
            .header(header.0, header.1)
            .json(&serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "{v}");
    v["session_token"].as_str().unwrap().to_string()
}

async fn master_session(base: &str) -> String {
    let (_, pairing) = json(
        reqwest::Client::new()
            .post(format!("{base}/pairings?ttl_hours=1"))
            .header("x-admin-token", MASTER),
    )
    .await;
    let code = pairing["pairing_code"].as_str().unwrap();
    session(base, ("x-pairing-code", code), "", "user").await
}

async fn open_birebir(base: &str, session: &str, with: &str) -> String {
    let (status, v) = json(
        reqwest::Client::new()
            .post(format!("{base}/birebirs"))
            .header("x-session-token", session)
            .json(&serde_json::json!({ "name": with })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    v["birebir"]["room"].as_str().unwrap().to_string()
}

/// Post `text` as the session's own words, `voice` as the body says it.
async fn post(base: &str, room: &str, session: &str, body: Value) -> Value {
    let (status, v) = json(
        reqwest::Client::new()
            .post(format!("{base}/rooms/{room}/messages"))
            .header("x-session-token", session)
            .json(&body),
    )
    .await;
    assert_eq!(status, 201, "post in {room}: {v}");
    v
}

fn spoken(text: &str) -> Value {
    serde_json::json!({ "sender": "x", "sender_type": "user", "text": text, "voice": true })
}

/// The stored copy of the message with `text`, as history returns it.
async fn stored(base: &str, room: &str, session: &str, text: &str) -> Value {
    let (status, v) = json(
        reqwest::Client::new()
            .get(format!("{base}/rooms/{room}/messages"))
            .header("x-session-token", session),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let list = v.as_array().or_else(|| v["messages"].as_array()).unwrap();
    list.iter()
        .find(|m| m["text"] == text)
        .unwrap_or_else(|| panic!("{text:?} not in {room}: {v}"))
        .clone()
}

#[tokio::test]
async fn only_a_persons_own_words_to_the_agent_of_their_birebir_keep_the_spoken_mark() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("voice.db");
    let env = [
        ("DB_PATH", db.to_str().unwrap().to_string()),
        ("REQUIRE_SESSIONS", "1".to_string()),
    ];
    let (port, guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let bot_key = member(&base, "voice-bot", "agent").await;
    member(&base, "nell", "user").await;
    let master = master_session(&base).await;
    let with_agent = open_birebir(&base, &master, "voice-bot").await;
    let with_person = open_birebir(&base, &master, "nell").await;
    create_test_room(port, MASTER, "voice-table").await;

    // A person to the agent of their Birebir: kept, live and stored.
    let kept = post(&base, &with_agent, &master, spoken("what is left")).await;
    assert_eq!(kept["voice"], true, "{kept}");
    let typed = post(
        &base,
        &with_agent,
        &master,
        serde_json::json!({ "sender": "x", "sender_type": "user", "text": "typed" }),
    )
    .await;
    assert!(typed.get("voice").is_none(), "false is left out: {typed}");

    // Anywhere else, or from the agent, the mark is dropped.
    let between_people = post(&base, &with_person, &master, spoken("to a person")).await;
    assert!(between_people.get("voice").is_none(), "{between_people}");
    let at_a_table = post(&base, "voice-table", &master, spoken("to a table")).await;
    assert!(at_a_table.get("voice").is_none(), "{at_a_table}");
    let bot = session(&base, ("x-room-token", &bot_key), "voice-bot", "agent").await;
    let from_agent = post(&base, &with_agent, &bot, spoken("an agent claims it")).await;
    assert!(from_agent.get("voice").is_none(), "{from_agent}");

    // A retried operation answers with the mark it was stored with.
    let mut first = spoken("said once");
    first["op_id"] = "voice-op-1".into();
    let original = post(&base, &with_agent, &master, first.clone()).await;
    assert_eq!(original["voice"], true);

    // After a restart the stored words still say they were spoken; the
    // same operation sent again is the original, mark included.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(
        stored(&base, &with_agent, &master, "what is left").await["voice"],
        true
    );
    assert!(stored(&base, &with_agent, &master, "typed")
        .await
        .get("voice")
        .is_none());
    assert!(stored(&base, &with_person, &master, "to a person")
        .await
        .get("voice")
        .is_none());
    let again = post(&base, &with_agent, &master, first).await;
    assert_eq!(again["id"], original["id"], "the same operation");
    assert_eq!(again["voice"], true, "{again}");
}

#[tokio::test]
async fn a_spoken_word_closes_the_agents_turn_at_once_with_the_typed_words_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("voice-turn.db");
    let (port, _guard) =
        spawn_server_env(MASTER, &[("DB_PATH", db.to_str().unwrap().to_string())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let bot_key = member(&base, "turn-bot", "agent").await;
    let master = master_session(&base).await;
    let room = open_birebir(&base, &master, "turn-bot").await;
    let bot = session(&base, ("x-room-token", &bot_key), "turn-bot", "agent").await;
    // A quiet window far longer than the wait below: only a complete turn
    // can arrive in time.
    let mut ws: Socket = connect_ws_protocols(
        format!(
            "ws://127.0.0.1:{port}/ws?room={room}&name=turn-bot&type=agent\
             &filter=mentions&turn_max=4&turn_idle_ms=30000&turn_max_wait_ms=60000"
        ),
        &["loca.v1".to_string(), format!("loca.session.{bot}")],
    )
    .await;
    wait_for(&mut ws, |frame| frame["t"] == "memory").await;

    let typed = serde_json::json!({ "sender": "x", "sender_type": "user", "text": "first, typed" });
    post(&base, &room, &master, typed).await;
    post(&base, &room, &master, spoken("then said")).await;
    let turn = wait_for(&mut ws, |frame| frame["t"] == "turn").await;
    let texts: Vec<&str> = turn["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["text"].as_str())
        .collect();
    assert_eq!(texts, ["first, typed", "then said"]);
    assert_eq!(turn["messages"][1]["voice"], true);
}

/// `more` (docs/protocol.md "More"): only the agent of a Birebir with a
/// person may say another message follows; it is stored like the words.
#[tokio::test]
async fn only_the_agent_of_a_birebir_with_a_person_keeps_more() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("more.db");
    let env = [
        ("DB_PATH", db.to_str().unwrap().to_string()),
        ("REQUIRE_SESSIONS", "1".to_string()),
    ];
    let (port, guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let bot_key = member(&base, "more-bot", "agent").await;
    let master = master_session(&base).await;
    let with_agent = open_birebir(&base, &master, "more-bot").await;
    create_test_room(port, MASTER, "more-table").await;
    let bot = session(&base, ("x-room-token", &bot_key), "more-bot", "agent").await;
    let more = |text: &str, kind: &str| serde_json::json!({ "sender": "x", "sender_type": kind, "text": text, "more": true });

    let kept = post(
        &base,
        &with_agent,
        &bot,
        more("I'll run the tests first.", "agent"),
    )
    .await;
    assert_eq!(kept["more"], true, "{kept}");
    let answer = post(
        &base,
        &with_agent,
        &bot,
        serde_json::json!({ "sender": "x", "sender_type": "agent", "text": "All pass." }),
    )
    .await;
    assert!(answer.get("more").is_none(), "false is left out: {answer}");

    // The person's side, or a table, drops it.
    let from_person = post(&base, &with_agent, &master, more("mine", "user")).await;
    assert!(from_person.get("more").is_none(), "{from_person}");
    // The agent itself, anywhere but a Birebir with a person, drops it too
    // (there is no Birebir between two agents): at a table.
    let (status, invite) = json(
        reqwest::Client::new()
            .post(format!("{base}/rooms/more-table/invites"))
            .header("x-admin-token", MASTER)
            .json(&serde_json::json!({ "name": "more-bot", "kind": "agent" })),
    )
    .await;
    assert!(status < 300, "{invite}");
    let seated = session(
        &base,
        ("x-room-token", invite["token"].as_str().unwrap()),
        "more-bot",
        "agent",
    )
    .await;
    let at_a_table = post(&base, "more-table", &seated, more("at a table", "agent")).await;
    assert!(at_a_table.get("more").is_none(), "{at_a_table}");

    // Stored: REST and history after a restart say the same as the live 201.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (_port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{_port}");
    assert_eq!(
        stored(&base, &with_agent, &master, "I'll run the tests first.").await["more"],
        true
    );
    assert!(stored(&base, &with_agent, &master, "All pass.")
        .await
        .get("more")
        .is_none());
    // The `since` page the kit's "replying" check reads says the same.
    let (status, page) = json(
        reqwest::Client::new()
            .get(format!(
                "{base}/rooms/{with_agent}/messages?since=0&limit=50"
            ))
            .header("x-session-token", &master),
    )
    .await;
    assert_eq!(status, 200, "{page}");
    let list = page
        .as_array()
        .or_else(|| page["messages"].as_array())
        .unwrap();
    let before_tools = list
        .iter()
        .find(|m| m["text"] == "I'll run the tests first.")
        .expect("in the page");
    assert_eq!(before_tools["more"], true, "{page}");
}
