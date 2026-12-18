//! A database written by the v0.29.4 server (the release before the e-mail
//! anchor), served by this build's real binary. The fixture was made by
//! driving that server through its API (`tests/fixtures/upgrade-v0.29.4/
//! README.md`): a Master, a Smaster, a member person, an agent, their
//! sessions, and a Smaster key generated with no name, which v0.29.4 made a
//! placeholder Smaster for. Opening it changes no row it had; its keys and
//! ranks' sessions keep working; a kit's exchange (no `email`, no `by_hand`) signs
//! in as before; and the placeholder is an account, never a free key.

use std::collections::{BTreeMap, HashMap};

use rusqlite::types::Value as Sql;
use serde_json::json;

use super::*;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/upgrade-v0.29.4"
);

/// The generator's synthetic ADMIN_TOKEN; the Master's principal id is
/// derived from it.
const ROOT: &str = "fixture-v0294-root";

/// Between the cells of a row as text (no value holds it).
const SEP: &str = "\u{1f}";

/// Every row of every table, as text, by table.
fn rows(db: &std::path::Path) -> BTreeMap<String, Vec<String>> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    tables
        .into_iter()
        .map(|table| {
            let mut statement = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
            let names: Vec<String> = statement.column_names().map(str::to_string).collect();
            let mut all: Vec<String> = statement
                .query_map([], |row| {
                    let mut cells = Vec::new();
                    for (i, name) in names.iter().enumerate() {
                        let cell = match row.get::<_, Sql>(i)? {
                            Sql::Null => "null".to_string(),
                            Sql::Integer(n) => n.to_string(),
                            Sql::Real(x) => x.to_string(),
                            Sql::Text(t) => format!("{t:?}"),
                            Sql::Blob(b) => format!("blob:{}", b.len()),
                        };
                        cells.push(format!("{name}={cell}"));
                    }
                    Ok(cells.join(SEP))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            all.sort();
            (table, all)
        })
        .collect()
}

/// A row as it was, read again with only the columns it had: a migration
/// that adds a column leaves the row as it was.
fn same_columns(old: &str, new: &str) -> bool {
    let cells: HashMap<&str, &str> = new
        .split(SEP)
        .filter_map(|cell| cell.split_once('='))
        .collect();
    old.split(SEP)
        .filter_map(|cell| cell.split_once('='))
        .all(|(name, value)| cells.get(name) == Some(&value))
}

/// The principal id v0.29.4 gave `name`.
fn id_of(rows: &BTreeMap<String, Vec<String>>, name: &str) -> String {
    rows["principals"]
        .iter()
        .find(|row| {
            row.split(SEP)
                .any(|cell| cell == format!("display_name={name:?}"))
        })
        .unwrap_or_else(|| panic!("no principal {name}"))
        .split(SEP)
        .find_map(|cell| cell.strip_prefix("id="))
        .unwrap()
        .trim_matches('"')
        .to_string()
}

async fn exchange(base: &str, header: (&str, &str), body: Value) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("{base}/sessions"))
        .header(header.0, header.1)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn profile(base: &str, session: &str) -> Value {
    let response = reqwest::Client::new()
        .get(format!("{base}/profile"))
        .header("x-session-token", session)
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status().as_u16(),
        200,
        "a v0.29.4 session must still open its profile"
    );
    response.json().await.unwrap()
}

#[tokio::test]
async fn a_building_made_by_v0_29_4_keeps_every_row_key_and_session_and_its_nameless_key_stays_an_account(
) {
    let keys: HashMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(format!("{FIXTURE}/keys.json")).unwrap())
            .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("loca.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(&std::fs::read_to_string(format!("{FIXTURE}/v0.29.4.sql")).unwrap())
            .unwrap();
        // The two edits, so that the test does not depend on the day it
        // runs: the sessions were taken for hours, so their expiry is moved
        // 30 days from now; and the Smaster codes are issued now, because a
        // code nobody used ends 7 days after it was issued
        // (`Hub::expire_unused_smasters`) and the fixture's day is fixed.
        // Nothing else is touched.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let later = now + 30 * 24 * 60 * 60 * 1000;
        conn.execute("UPDATE smasters SET issued_at = ?1", [now])
            .unwrap();
        conn.execute("UPDATE principal_sessions SET expires_at = ?1", [later])
            .unwrap();
        conn.execute("UPDATE admin_sessions SET expires_at = ?1", [later])
            .unwrap();
    }
    let before = rows(&db);
    let env = [
        ("DB_PATH", db.to_string_lossy().into_owned()),
        ("REQUIRE_SESSIONS", "1".to_string()),
        ("REQUIRE_INVITE", "1".to_string()),
    ];

    // Opened and closed: every row v0.29.4 wrote is still there as it was.
    let (_, server) = spawn_server_env(ROOT, &env).await;
    drop(server);
    let after = rows(&db);
    for (table, old) in &before {
        let new = after
            .get(table)
            .unwrap_or_else(|| panic!("table {table} is gone"));
        for row in old {
            assert!(
                new.iter().any(|now| same_columns(row, now)),
                "{table}: a v0.29.4 row changed or went: {row}"
            );
        }
    }
    assert!(
        after["free_keys"].is_empty(),
        "no key becomes a free key on upgrade"
    );

    let (port, _server) = spawn_server_env(ROOT, &env).await;
    let base = format!("http://127.0.0.1:{port}");

    // The sessions v0.29.4 kept across a restart (the ranks' browser
    // sessions) keep working, as the same people. A member's session lived
    // in memory in v0.29.4 as it does now; their key signs in again below.
    let master = profile(&base, &keys["master_session"]).await;
    assert_eq!(master["building_role"], "master");
    let deputy = profile(&base, &keys["session:fx-deputy"]).await;
    assert_eq!(deputy["principal"]["display_name"], "fx-deputy");
    assert_eq!(deputy["building_role"], "smaster");
    let ada_id = id_of(&before, "fx-ada");

    // A kit's exchange (no e-mail, no `by_hand`) signs every key in as before.
    for (key, name, kind, id) in [
        (
            "smaster:fx-deputy",
            "fx-deputy",
            "user",
            id_of(&before, "fx-deputy"),
        ),
        ("member:fx-ada", "fx-ada", "user", ada_id),
    ] {
        let (status, session) = exchange(
            &base,
            ("x-room-token", &keys[key]),
            json!({ "name": name, "kind": kind }),
        )
        .await;
        assert_eq!(status, 201, "{key}: {session}");
        let now = profile(&base, session["session_token"].as_str().unwrap()).await;
        assert_eq!(
            now["principal"]["id"],
            id.as_str(),
            "{key} is the same person"
        );
    }
    let (status, bot) = exchange(
        &base,
        ("x-room-token", &keys["member:fx-bot"]),
        json!({ "name": "fx-bot", "kind": "agent" }),
    )
    .await;
    assert_eq!(status, 201, "the agent's key: {bot}");

    // The nameless key v0.29.4 made a placeholder for is that account's key,
    // never a free key: it signs in as the placeholder Smaster it was.
    let placeholder = &keys["placeholder"];
    let (status, spare) = exchange(
        &base,
        ("x-room-token", &keys["smaster:unnamed"]),
        json!({ "name": placeholder, "kind": "user" }),
    )
    .await;
    assert_eq!(status, 201, "the placeholder's key: {spare}");
    let spare = profile(&base, spare["session_token"].as_str().unwrap()).await;
    assert_eq!(spare["building_role"], "smaster");
    assert_eq!(
        spare["principal"]["id"],
        id_of(&before, placeholder).as_str()
    );
    // By hand it is a person's key like any other: asked for an e-mail, not
    // told it is new here.
    let (status, asked) = exchange(
        &base,
        ("x-room-token", &keys["smaster:unnamed"]),
        json!({ "name": placeholder, "kind": "user", "by_hand": true }),
    )
    .await;
    assert_eq!(status, 409, "{asked}");
    assert_eq!(asked["door"], "email_needed");
    assert!(
        asked["message"]
            .as_str()
            .unwrap()
            .starts_with("Type your e-mail with your key"),
        "{asked}"
    );
}

/// The copies of deleted locas on an upgraded Building: the v0.29.4
/// database gains the empty table at open, and the Master's first delete
/// keeps its copy and lists it.
#[tokio::test]
async fn a_building_made_by_v0_29_4_keeps_a_copy_of_the_first_loca_it_deletes() {
    let keys: HashMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(format!("{FIXTURE}/keys.json")).unwrap())
            .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("loca.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(&std::fs::read_to_string(format!("{FIXTURE}/v0.29.4.sql")).unwrap())
            .unwrap();
        let later = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
            + 30 * 24 * 60 * 60 * 1000;
        conn.execute("UPDATE principal_sessions SET expires_at = ?1", [later])
            .unwrap();
        conn.execute("UPDATE admin_sessions SET expires_at = ?1", [later])
            .unwrap();
        let had: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'deleted_loca_copies'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(had, 0, "v0.29.4 had no such table");
    }
    let env = [
        ("DB_PATH", db.to_string_lossy().into_owned()),
        ("REQUIRE_SESSIONS", "1".to_string()),
        ("REQUIRE_INVITE", "1".to_string()),
    ];
    let (port, _server) = spawn_server_env(ROOT, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let master = |request: reqwest::RequestBuilder| {
        request.header("x-session-token", keys["master_session"].as_str())
    };
    let status = |r: reqwest::Response| r.status().as_u16();
    assert_eq!(
        status(
            master(client.post(format!("{base}/rooms")))
                .json(&json!({ "name": "product-team" }))
                .send()
                .await
                .unwrap()
        ),
        201
    );
    assert!(
        master(client.put(format!("{base}/rooms/product-team/settings")))
            .json(&json!({ "archived": true }))
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );
    let deleted: Value = master(client.delete(format!("{base}/rooms/product-team/records")))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let path = deleted["copy"]["path"]
        .as_str()
        .expect("a copy")
        .to_string();
    assert!(std::path::Path::new(&path).exists());
    let list: Value = master(client.get(format!("{base}/building/deleted-locas")))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["copies"][0]["path"], path.as_str(), "{list}");
}
