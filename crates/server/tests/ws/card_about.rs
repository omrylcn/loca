//! A card's About on the real binary: one checked line that the card's own
//! writers set (the agent, its accepted coworker, the Master; a human for
//! themselves), carried wherever the card is (a roster seat, `GET /profile`,
//! the Building lists, a direct message's other side), and kept across an
//! upgrade of an older database and a restart.
use serde_json::json;

use super::*;

const ROOT: &str = "card-about-root";
const ROOM: &str = "about-table";

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn boot(db: &std::path::Path, root: &str) -> (String, u16, ServerGuard) {
    let (port, guard) = spawn_server_env(
        root,
        &[
            ("DB_PATH", db.to_string_lossy().to_string()),
            ("REQUIRE_INVITE", "1".into()),
        ],
    )
    .await;
    (format!("http://127.0.0.1:{port}"), port, guard)
}

/// One call: the status and the answer (JSON when it is JSON, else its text).
async fn send(
    base: &str,
    method: &str,
    path: &str,
    header: (&str, &str),
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .header(header.0, header.1);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// A call with a key (`x-admin-token`, as every credential is read there).
async fn with_key(
    base: &str,
    method: &str,
    path: &str,
    key: &str,
    body: Option<Value>,
) -> (u16, Value) {
    send(base, method, path, ("x-admin-token", key), body).await
}

async fn member_key(base: &str, root: &str, name: &str, kind: &str) -> String {
    let (status, made) = with_key(
        base,
        "POST",
        "/members",
        root,
        Some(json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!((200..300).contains(&status), "{made}");
    made["token"].as_str().unwrap().to_string()
}

async fn smaster_key(base: &str, name: &str) -> String {
    let (status, made) = with_key(
        base,
        "POST",
        "/smasters",
        ROOT,
        Some(json!({ "name": name })),
    )
    .await;
    assert!((200..300).contains(&status), "{made}");
    made["token"].as_str().unwrap().to_string()
}

async fn principal(base: &str, key: &str) -> Value {
    let (status, view) = with_key(base, "GET", "/profile", key, None).await;
    assert_eq!(status, 200, "{view}");
    view["principal"].clone()
}

async fn id_of(base: &str, key: &str) -> String {
    principal(base, key).await["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn notices(base: &str, key: &str) -> Vec<Value> {
    let (_, view) = with_key(base, "GET", "/notifications", key, None).await;
    view["notifications"].as_array().unwrap().clone()
}

async fn put_card_of(base: &str, writer: &str, target: &str, body: Value) -> (u16, Value) {
    with_key(
        base,
        "PUT",
        &format!("/profiles/{target}/card"),
        writer,
        Some(body),
    )
    .await
}

async fn put_own(base: &str, key: &str, body: Value) -> (u16, Value) {
    with_key(base, "PUT", "/profile/card", key, Some(body)).await
}

/// The row of a Building list that names `name` under `key`.
fn row<'a>(list: &'a Value, key: &str, name: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|row| row[key] == name)
        .unwrap_or_else(|| panic!("{name} in {list}"))
}

#[tokio::test]
async fn about_is_one_checked_line_that_only_the_cards_writers_set() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _port, _guard) = boot(&dir.path().join("about.db"), ROOT).await;
    let base = base.as_str();
    let ada = member_key(base, ROOT, "ab-ada", "user").await;
    let cy = member_key(base, ROOT, "ab-cy", "user").await;
    let bot = member_key(base, ROOT, "ab-bot", "agent").await;
    let deputy = smaster_key(base, "ab-deputy").await;
    let (ada_id, cy_id, bot_id) = (
        id_of(base, &ada).await,
        id_of(base, &cy).await,
        id_of(base, &bot).await,
    );
    let (status, text) = with_key(
        base,
        "PUT",
        &format!("/people/{bot_id}/coworker"),
        ROOT,
        Some(json!({ "principal_id": ada_id })),
    )
    .await;
    assert_eq!(status, 200, "{text}");

    // The agent writes its own: the line it keeps is one line, trimmed.
    let (status, saved) = put_own(
        base,
        &bot,
        json!({ "about": "  Runs the release gate.\nReports what broke.  " }),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["about"], "Runs the release gate. Reports what broke.");
    // 140 characters (280 bytes) pass; 141 are refused with the reason, and
    // the whole body changes nothing.
    let longest = "ç".repeat(140);
    let (status, saved) = put_own(base, &bot, json!({ "about": longest })).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["about"], longest);
    for bad in [
        json!({ "about": "x".repeat(141), "icon": "owl" }),
        json!({ "about": "bell\u{7}" }),
        json!({ "about": "\u{202E}desrever" }),
        json!({ "about": "Writes docs.\u{E0041}\u{E0042}" }),
        json!({ "about": "zero\u{200B}width" }),
        json!({ "about": ["a list"] }),
    ] {
        let (status, text) = put_own(base, &bot, bad.clone()).await;
        assert_eq!(status, 400, "{bad}: {text}");
    }
    let (_, text) = put_own(base, &bot, json!({ "about": "y".repeat(141) })).await;
    assert!(
        text.as_str().unwrap().contains("at most 140 characters"),
        "{text}"
    );
    let card = principal(base, &bot).await;
    assert_eq!(card["about"], longest, "{card}");
    assert!(card.get("icon").is_none(), "{card}");

    // Its coworker writes it, checked the same way; the agent is told.
    let told = notices(base, &bot).await.len();
    let (status, saved) = put_card_of(
        base,
        &ada,
        &bot_id,
        json!({ "about": "Keeps docs/ in step with the code." }),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["about"], "Keeps docs/ in step with the code.");
    let after = notices(base, &bot).await;
    assert_eq!(after.len(), told + 1);
    let body = after
        .iter()
        .find(|n| n["title"] == "Your card was changed")
        .unwrap_or_else(|| panic!("{after:?}"))["body"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(body.contains("(About)"), "{body}");
    // The coworker reads it back where it edits.
    let (_, seen) = with_key(base, "GET", &format!("/profiles/{bot_id}/card"), &ada, None).await;
    assert_eq!(seen["can_edit"], true);
    assert_eq!(seen["card"]["about"], "Keeps docs/ in step with the code.");

    // The Master writes it too; the coworker is told as well as the agent.
    let ada_told = notices(base, &ada).await.len();
    let (status, saved) = put_card_of(
        base,
        ROOT,
        &bot_id,
        json!({ "about": "Answers build questions." }),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(notices(base, &ada).await.len(), ada_told + 1);

    // Nobody else: a stranger, a Smaster; and a human's About is theirs alone.
    for writer in [&cy, &deputy] {
        let (status, text) =
            put_card_of(base, writer, &bot_id, json!({ "about": "Taken over." })).await;
        assert_eq!(status, 403, "{text}");
    }
    for (writer, target) in [(ROOT, &cy_id), (&ada, &cy_id), (&bot, &ada_id)] {
        let (status, text) =
            put_card_of(base, writer, target, json!({ "about": "Not yours." })).await;
        assert_eq!(status, 403, "{text}");
    }
    assert_eq!(
        principal(base, &bot).await["about"],
        "Answers build questions."
    );
    assert!(principal(base, &cy).await.get("about").is_none());

    // A person writes their own: who they are.
    let (status, saved) = put_own(base, &cy, json!({ "about": "Writes the release notes." })).await;
    assert_eq!(status, 200, "{saved}");

    // The Building lists carry it beside the other card fields.
    let (_, profiles) = with_key(base, "GET", "/profiles", ROOT, None).await;
    assert_eq!(
        row(&profiles, "id", &bot_id)["about"],
        "Answers build questions."
    );
    let (_, members) = with_key(base, "GET", "/members", ROOT, None).await;
    assert_eq!(
        row(&members, "name", "ab-cy")["about"],
        "Writes the release notes."
    );
    let (_, residents) = with_key(base, "GET", "/residents", ROOT, None).await;
    assert_eq!(
        row(&residents, "name", "ab-bot")["about"],
        "Answers build questions."
    );
    let (_, who) = with_key(base, "GET", "/whoami", &cy, None).await;
    assert_eq!(who["about"], "Writes the release notes.", "{who}");

    // Cleared by an empty value (or null): gone from the card and the lists.
    let (status, saved) = put_card_of(base, &ada, &bot_id, json!({ "about": "" })).await;
    assert_eq!(status, 200, "{saved}");
    assert!(saved.get("about").is_none(), "{saved}");
    let (status, _) = put_own(base, &cy, json!({ "about": null })).await;
    assert_eq!(status, 200);
    let (_, profiles) = with_key(base, "GET", "/profiles", ROOT, None).await;
    assert!(row(&profiles, "id", &bot_id).get("about").is_none());
    assert!(row(&profiles, "id", &cy_id).get("about").is_none());
}

async fn session(base: &str, key: &str, name: &str, kind: &str) -> String {
    let (status, made) = send(
        base,
        "POST",
        "/sessions",
        ("x-room-token", key),
        Some(json!({ "name": name, "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    made["session_token"].as_str().unwrap().to_string()
}

async fn ws(port: u16, session: &str, query: &str) -> Ws {
    connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/ws?room={ROOM}&{query}"),
        &["loca.v1".to_string(), format!("loca.session.{session}")],
    )
    .await
}

#[tokio::test]
async fn a_seat_and_a_direct_message_carry_the_about_and_follow_it_live() {
    let dir = tempfile::tempdir().unwrap();
    let (base, port, _guard) = boot(&dir.path().join("seats.db"), ROOT).await;
    let base = base.as_str();
    create_test_room(port, ROOT, ROOM).await;
    let mut keys = Vec::new();
    for (name, kind) in [
        ("seat-ada", "user"),
        ("seat-cy", "user"),
        ("seat-bot", "agent"),
    ] {
        let key = member_key(base, ROOT, name, kind).await;
        let (status, text) = with_key(
            base,
            "POST",
            &format!("/rooms/{ROOM}/invites"),
            ROOT,
            Some(json!({ "name": name })),
        )
        .await;
        assert!((200..300).contains(&status), "{text}");
        keys.push((name, kind, key));
    }
    let ada = session(base, &keys[0].2, "seat-ada", "user").await;
    let cy = session(base, &keys[1].2, "seat-cy", "user").await;
    let bot = session(base, &keys[2].2, "seat-bot", "agent").await;
    let mut ada_ws = ws(port, &ada, "name=seat-ada").await;
    wait_for(&mut ada_ws, |v| v["t"] == "history").await;
    let bot_ws = ws(port, &bot, "name=seat-bot&filter=mentions&turn_max=1").await;
    wait_for_member(
        &reqwest::Client::new(),
        base,
        ROOM,
        "seat-bot",
        Some(("x-admin-token", ROOT)),
    )
    .await;

    // The agent writes its About; the open roster gets the seat with it.
    let (status, saved) = send(
        base,
        "PUT",
        "/profile/card",
        ("x-session-token", &bot),
        Some(json!({ "about": "Runs the release gate." })),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    let frame = wait_for(&mut ada_ws, |v| {
        v["t"] == "members"
            && v["members"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["name"] == "seat-bot" && m["about"] == "Runs the release gate.")
    })
    .await;
    let seat = frame["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "seat-bot")
        .unwrap();
    assert!(seat["principal_id"]
        .as_str()
        .is_some_and(|id| id.starts_with("pr_")));
    // The roster's REST read (what `connect.sh members` prints) carries it too.
    let (_, roster) = send(
        base,
        "GET",
        &format!("/rooms/{ROOM}/members"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(
        row(&roster, "name", "seat-bot")["about"],
        "Runs the release gate."
    );

    // A direct message describes the other side with its About.
    let (status, _) = send(
        base,
        "PUT",
        "/profile/card",
        ("x-session-token", &cy),
        Some(json!({ "about": "Writes the release notes." })),
    )
    .await;
    assert_eq!(status, 200);
    let (_, candidates) = send(
        base,
        "GET",
        "/birebirs/candidates",
        ("x-session-token", &ada),
        None,
    )
    .await;
    assert_eq!(
        row(&candidates, "name", "seat-cy")["about"],
        "Writes the release notes.",
        "{candidates}"
    );
    let (status, opened) = send(
        base,
        "POST",
        "/birebirs",
        ("x-session-token", &ada),
        Some(json!({ "name": "seat-cy" })),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    let (_, mine) = send(base, "GET", "/birebirs", ("x-session-token", &ada), None).await;
    assert_eq!(mine[0]["peer_about"], "Writes the release notes.", "{mine}");
    drop(bot_ws);
}

/// A database a v0.29.4 server wrote, whose `principals` rows have the card
/// columns of that day and no `about`: opening it adds the column (NULL for
/// every row), changes no card that was there, and an About set afterwards
/// survives a restart.
#[tokio::test]
async fn an_older_database_gains_the_about_column_and_keeps_every_card() {
    const FIXTURE_ROOT: &str = "fixture-v0294-root";
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("old.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(include_str!("../fixtures/upgrade-v0.29.4/v0.29.4.sql"))
            .unwrap();
        // A card that was there before the upgrade.
        conn.execute(
            "UPDATE principals SET full_name = 'Fixture Bot', icon = 'owl' WHERE display_name = 'fx-bot'",
            [],
        )
        .unwrap();
        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(principals)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(!columns.contains(&"about".to_string()), "{columns:?}");
    }
    let (base, port, guard) = boot(&db, FIXTURE_ROOT).await;
    let columns: Vec<String> = rusqlite::Connection::open(&db)
        .unwrap()
        .prepare("PRAGMA table_info(principals)")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(columns.contains(&"about".to_string()), "{columns:?}");
    let (status, profiles) = with_key(&base, "GET", "/profiles", FIXTURE_ROOT, None).await;
    assert_eq!(status, 200, "{profiles}");
    for profile in profiles.as_array().unwrap() {
        assert!(profile.get("about").is_none(), "{profile}");
    }
    let fx_bot = row(&profiles, "display_name", "fx-bot").clone();
    assert_eq!(fx_bot["full_name"], "Fixture Bot");
    assert_eq!(fx_bot["icon"], "owl");
    let bot_id = fx_bot["id"].as_str().unwrap().to_string();
    let (status, saved) = put_card_of(
        &base,
        FIXTURE_ROOT,
        &bot_id,
        json!({ "about": "Was here before About." }),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["full_name"], "Fixture Bot");

    drop(guard);
    wait_for_server_shutdown(port).await;
    let (base, _port, _guard) = boot(&db, FIXTURE_ROOT).await;
    let (_, profiles) = with_key(&base, "GET", "/profiles", FIXTURE_ROOT, None).await;
    let fx_bot = row(&profiles, "display_name", "fx-bot");
    assert_eq!(fx_bot["about"], "Was here before About.");
    assert_eq!(fx_bot["full_name"], "Fixture Bot");
}
