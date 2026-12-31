//! Building settings on the real binary: the ranks read what the Building
//! runs on, under each environment variable's name with the value in force;
//! only the Master names the Building; the name survives a restart; a
//! memory-only Building refuses to pretend it kept one; `/health` names the
//! Building's public address only when the operator set one.
use serde_json::json;

use super::*;

const ROOT: &str = "bsettings-fixture-root";

async fn boot(db: Option<&str>) -> (u16, ServerGuard) {
    let mut env = vec![
        ("REQUIRE_INVITE", "1".to_string()),
        ("REQUIRE_SESSIONS", "1".to_string()),
        ("LOCA_CAPACITY", "5".to_string()),
        ("LOCA_CAPACITY_MAX", "12".to_string()),
        ("RATE_LIMIT", "20".to_string()),
        ("RATE_WINDOW_SECS", "40".to_string()),
        ("NOTIFICATION_RATE_LIMIT", "9".to_string()),
        ("PUBLIC_SERVER_URL", "https://loca.example.test".to_string()),
    ];
    if let Some(db) = db {
        env.push(("DB_PATH", db.to_string()));
    }
    spawn_server_env(ROOT, &env).await
}

async fn send(
    base: &str,
    method: &str,
    header: Option<(&str, &str)>,
    body: Option<Value>,
) -> (reqwest::StatusCode, Value) {
    let mut request = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}/building/settings"));
    if let Some((name, value)) = header {
        request = request.header(name, value);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn smaster_session(base: &str) -> String {
    let client = reqwest::Client::new();
    let smaster: Value = client
        .post(format!("{base}/smasters"))
        .header("x-admin-token", ROOT)
        .json(&json!({ "name": "deputy" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(format!("{base}/sessions"))
        .header("x-admin-token", smaster["token"].as_str().unwrap())
        .json(&json!({ "name": "deputy", "kind": "user" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    session["session_token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn ranks_read_the_environment_and_only_the_master_names_the_building() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("loca.db");
    let db = db.to_str().unwrap();
    let master = ("x-admin-token", ROOT);
    let (port, guard) = boot(Some(db)).await;
    let base = format!("http://127.0.0.1:{port}");

    // The Master reads every value in force, under its variable's name.
    let (status, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["name"], Value::Null);
    assert_eq!(
        view["editable"],
        json!(["name", "new_loca_seats", "file_limit_mb", "coworker_rules"])
    );
    assert_eq!(view["persistent"], true);
    assert_eq!(view["version"], env!("CARGO_PKG_VERSION"));
    let env = &view["environment"];
    assert_eq!(env["PUBLIC_SERVER_URL"], "https://loca.example.test");
    assert_eq!(env["REQUIRE_INVITE"], true);
    assert_eq!(env["REQUIRE_SESSIONS"], true);
    assert_eq!(env["LOCA_CAPACITY"], 5);
    assert_eq!(env["LOCA_CAPACITY_MAX"], 12);
    assert_eq!(env["RATE_LIMIT"], 20);
    assert_eq!(env["RATE_WINDOW_SECS"], 40);
    assert_eq!(env["NOTIFICATION_RATE_LIMIT"], 9);
    assert_eq!(env["LOCA_CARETAKERS"], json!(["loca-care"]));
    assert_eq!(env["LOCA_AGENT_ROOM"], "iye");
    assert_eq!(view["backup"]["download"], false);
    assert_eq!(view["backup"]["doc"], "docs/backup-restore.md");
    // No secret rides along: neither the root key nor the database path.
    let text = view.to_string();
    assert!(!text.contains(ROOT));
    assert!(!text.contains(db));

    // Nobody without Building rank reads it.
    let (status, _) = send(&base, "GET", None, None).await;
    assert!(matches!(status.as_u16(), 401 | 403), "{status}");

    // The Master names the Building: runs of spaces become one.
    let (status, saved) = send(
        &base,
        "PUT",
        Some(master),
        Some(json!({ "name": "  Omnelo   Tower " })),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["name"], "Omnelo Tower");

    // A Smaster reads the same view, with nothing to change, and is refused
    // the change.
    let deputy = smaster_session(&base).await;
    let as_deputy = ("x-session-token", deputy.as_str());
    let (status, view) = send(&base, "GET", Some(as_deputy), None).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["name"], "Omnelo Tower");
    assert_eq!(view["editable"], json!([]));
    let (status, _) = send(
        &base,
        "PUT",
        Some(as_deputy),
        Some(json!({ "name": "Deputy's" })),
    )
    .await;
    assert_eq!(status, 403);

    // Refused on its merits: only the name is set here, and as text.
    for body in [
        json!({ "name": "line\nbreak" }),
        json!({ "name": "a\u{202E}b" }),
        json!({ "name": "x".repeat(65) }),
        json!({ "name": 7 }),
        json!({ "LOCA_CAPACITY": 9 }),
        json!({}),
        json!("Omnelo"),
    ] {
        let (status, answer) = send(&base, "PUT", Some(master), Some(body.clone())).await;
        assert_eq!(status, 400, "{body}: {answer}");
    }
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["name"], "Omnelo Tower");
    assert_eq!(view["environment"]["LOCA_CAPACITY"], 5);

    // The name is kept across a restart.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = boot(Some(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["name"], "Omnelo Tower");

    // Null (or an empty string) clears it.
    let (status, saved) = send(&base, "PUT", Some(master), Some(json!({ "name": null }))).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["name"], Value::Null);
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["name"], Value::Null);
}

#[tokio::test]
async fn the_master_sets_the_seats_of_a_new_loca_and_those_that_exist_keep_theirs() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("loca.db");
    let db = db.to_str().unwrap();
    let master = ("x-admin-token", ROOT);
    let (port, guard) = boot(Some(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let seats = |base: String, room: &'static str| async move {
        let said: Value = reqwest::Client::new()
            .get(format!("{base}/rooms/{room}/settings"))
            .header("x-admin-token", ROOT)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        // A loca without a number of its own has the environment's.
        said["seats"].as_u64().unwrap_or(5)
    };
    let health = |base: String| async move {
        let said = reqwest::get(format!("{base}/health")).await.unwrap();
        said.json::<Value>().await.unwrap()
    };
    create_test_room(port, ROOT, "before").await;
    assert_eq!(health(base.clone()).await["new_loca_seats"], 5);

    // LOCA_CAPACITY is 5 here and LOCA_CAPACITY_MAX 12.
    for (refused, why) in [
        (json!(1), "2 to 12"),
        (json!(13), "2 to 12"),
        (json!(-3), "whole number"),
        (json!("nine"), "whole number"),
        (json!(6.5), "whole number"),
    ] {
        let body = json!({ "new_loca_seats": refused });
        let (status, answer) = send(&base, "PUT", Some(master), Some(body)).await;
        assert_eq!(status, 400, "{refused}: {answer}");
        assert!(answer.as_str().unwrap().contains(why), "{answer}");
    }
    let (status, saved) = send(
        &base,
        "PUT",
        Some(master),
        Some(json!({ "new_loca_seats": 9 })),
    )
    .await;
    assert_eq!(
        (status.as_u16(), saved),
        (200, json!({ "new_loca_seats": 9 }))
    );
    create_test_room(port, ROOT, "after").await;
    assert_eq!(
        seats(base.clone(), "before").await,
        5,
        "it keeps its number"
    );
    assert_eq!(seats(base.clone(), "after").await, 9);

    // A refused field changes none of the others.
    let both = json!({ "new_loca_seats": 4, "name": "x".repeat(65) });
    let (status, _) = send(&base, "PUT", Some(master), Some(both)).await;
    assert_eq!(status, 400);
    // A Smaster reads the number and is refused the change.
    let deputy = smaster_session(&base).await;
    let as_deputy = ("x-session-token", deputy.as_str());
    let four = Some(json!({ "new_loca_seats": 4 }));
    let (status, _) = send(&base, "PUT", Some(as_deputy), four).await;
    assert_eq!(status, 403);
    let (_, view) = send(&base, "GET", Some(as_deputy), None).await;
    assert_eq!(view["new_loca_seats"], 9);
    assert_eq!(view["new_loca_seats_range"], json!([2, 12]));
    assert_eq!(
        view["environment"]["LOCA_CAPACITY"], 5,
        "the variable's own"
    );

    // It wins over the variable after a restart too, and is cleared by null.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = boot(Some(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(health(base.clone()).await["new_loca_seats"], 9);
    assert_eq!(health(base.clone()).await["loca_capacity"], 5);
    let (status, saved) = send(
        &base,
        "PUT",
        Some(master),
        Some(json!({ "new_loca_seats": null })),
    )
    .await;
    assert_eq!(
        (status.as_u16(), saved),
        (200, json!({ "new_loca_seats": 5 }))
    );
    create_test_room(port, ROOT, "later").await;
    assert_eq!(seats(base.clone(), "later").await, 5);
    assert_eq!(
        seats(base, "after").await,
        9,
        "opened with nine, it has nine"
    );
}

#[tokio::test]
async fn the_master_sets_how_large_a_file_may_be() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("loca.db").to_string_lossy().into_owned();
    let (port, guard) = boot(Some(&db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = ("x-admin-token", ROOT);
    let set = |base: String, mb: Value| async move {
        let body = Some(json!({ "file_limit_mb": mb }));
        send(&base, "PUT", Some(master), body).await
    };
    let deputy = smaster_session(&base).await;
    let as_deputy = ("x-session-token", deputy.as_str());
    let upload = |base: String, bytes: usize| async move {
        reqwest::Client::new()
            .post(format!("{base}/rooms/files/attachments"))
            .header(as_deputy.0, as_deputy.1)
            .header("content-type", "text/plain")
            .header("x-filename", "a.txt")
            .body(vec![b'a'; bytes])
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    create_test_room(port, ROOT, "files").await;
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["file_limit_mb"], 10, "the server's own number");
    assert_eq!(view["file_limit_mb_range"], json!([1, 200]));
    assert_eq!(
        view["environment"]["ATTACHMENT_ROOM_MAX_BYTES"],
        200 * 1024 * 1024
    );
    let two = 2 * 1024 * 1024;
    assert_eq!(upload(base.clone(), two + 1).await, 201);

    for (refused, why) in [
        (json!(0), "1 to 200"),
        (json!(201), "1 to 200"),
        (json!("big"), "whole number"),
    ] {
        let (status, answer) = set(base.clone(), refused).await;
        assert_eq!(status, 400, "{answer}");
        assert!(answer.as_str().unwrap().contains(why), "{answer}");
    }
    let body = Some(json!({ "file_limit_mb": 3 }));
    assert_eq!(send(&base, "PUT", Some(as_deputy), body).await.0, 403);

    // It holds at once, for the next file, with no restart.
    let (status, saved) = set(base.clone(), json!(2)).await;
    assert_eq!(
        (status.as_u16(), saved),
        (200, json!({ "file_limit_mb": 2 }))
    );
    assert_eq!(upload(base.clone(), two).await, 201);
    assert_eq!(upload(base.clone(), two + 1).await, 413);
    assert_eq!(upload(base.clone(), two + 64 * 1024).await, 413);
    let (_, _) = set(base.clone(), json!(12)).await;
    assert_eq!(upload(base.clone(), 11 * 1024 * 1024).await, 201);

    // And after a restart, until null goes back to the server's own number.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = boot(Some(&db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["file_limit_mb"], 12);
    let (_, saved) = set(base, Value::Null).await;
    assert_eq!(saved, json!({ "file_limit_mb": 10 }));
}

#[tokio::test]
async fn a_memory_only_building_does_not_pretend_to_keep_a_name() {
    let (port, _guard) = boot(None).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = ("x-admin-token", ROOT);
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["persistent"], false);
    let (status, answer) = send(
        &base,
        "PUT",
        Some(master),
        Some(json!({ "name": "Omnelo" })),
    )
    .await;
    assert_eq!(status, 409, "{answer}");
    let seats = Some(json!({ "new_loca_seats": 9 }));
    let (status, answer) = send(&base, "PUT", Some(master), seats).await;
    assert_eq!(status, 409, "{answer}");
    let (_, view) = send(&base, "GET", Some(master), None).await;
    assert_eq!(view["name"], Value::Null);
}

#[tokio::test]
async fn health_names_the_public_address_only_when_it_is_set() {
    let health = |port: u16| async move {
        reqwest::get(format!("http://127.0.0.1:{port}/health"))
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[(
            "PUBLIC_SERVER_URL",
            "  https://hq.example.test  ".to_string(),
        )],
    )
    .await;
    assert_eq!(
        health(port).await["public_server"],
        "https://hq.example.test"
    );

    for unset in [None, Some("   ")] {
        let env: Vec<(&str, String)> = unset
            .map(|value| ("PUBLIC_SERVER_URL", value.to_string()))
            .into_iter()
            .collect();
        let (port, _guard) = spawn_server_env(ROOT, &env).await;
        let answer = health(port).await;
        assert_eq!(answer["ok"], true);
        assert!(answer.get("public_server").is_none(), "{answer}");
    }
}
