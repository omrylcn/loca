//! Care hears who came. A person admitted to the Building and a Smaster who
//! has signed in (by a name of their own) each leave one line there, said
//! once. A refused use of a code says nothing. The lines are passive: no
//! agent's model takes a turn for them, not even Care's Lead or Live.

use super::*;

const MASTER: &str = "MASTER";

async fn care_server(dir: &tempfile::TempDir) -> (u16, ServerGuard, String, String) {
    let db = dir.path().join("arrivals.db").to_string_lossy().to_string();
    let (port, guard) = spawn_server_env(
        MASTER,
        &[
            ("LOCA_AGENT_ROOM", "iye".into()),
            ("RESERVED_LOCA", "iye".into()),
            ("LOCA_CARETAKERS", "loca-care".into()),
            ("DB_PATH", db.clone()),
        ],
    )
    .await;
    (port, guard, format!("http://127.0.0.1:{port}"), db)
}

/// The server's own lines in Care, oldest first.
async fn care_lines(client: &reqwest::Client, base: &str) -> Vec<String> {
    let history: Vec<Value> = client
        .get(format!("{base}/rooms/iye/messages"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    history
        .iter()
        .filter(|m| m["sender"] == "loca")
        .map(|m| m["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Mint a Smaster code (`name` empty: without a name).
async fn smaster_code(client: &reqwest::Client, base: &str, name: &str) -> String {
    let minted: Value = client
        .post(format!("{base}/keys"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "kind": "smaster", "name": name }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    minted["code"].as_str().unwrap().to_string()
}

async fn sign_in(client: &reqwest::Client, base: &str, key: &str) -> reqwest::StatusCode {
    client
        .post(format!("{base}/sessions"))
        .header("x-admin-token", key)
        .json(&serde_json::json!({ "name": "ignored" }))
        .send()
        .await
        .unwrap()
        .status()
}

async fn rename(client: &reqwest::Client, base: &str, key: &str, name: &str) {
    let renamed = client
        .put(format!("{base}/profile"))
        .header("x-admin-token", key)
        .json(&serde_json::json!({ "display_name": name }))
        .send()
        .await
        .unwrap();
    assert!(renamed.status().is_success(), "{}", renamed.status());
}

const DEPUTY: &str =
    "`deputy` (Smaster) came in for the first time — given the rank by the Master.";

#[tokio::test]
async fn a_smaster_is_announced_once_by_the_name_people_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (_port, _guard, base, _) = care_server(&dir).await;
    let client = reqwest::Client::new();

    // A named code: the first sign-in is the arrival; the second, and a
    // rename afterwards, say nothing.
    let deputy = smaster_code(&client, &base, "deputy").await;
    assert!(care_lines(&client, &base).await.is_empty());
    assert_eq!(sign_in(&client, &base, &deputy).await, 201);
    assert_eq!(sign_in(&client, &base, &deputy).await, 201);
    rename(&client, &base, &deputy, "deputy2").await;
    assert_eq!(care_lines(&client, &base).await, [DEPUTY]);

    // A code without a name is a free key: it makes nobody and says
    // nothing until its holder comes in with their e-mail and a username of
    // their own; that is the arrival, said once, and a rename says nothing.
    let unnamed = smaster_code(&client, &base, "").await;
    assert_eq!(care_lines(&client, &base).await.len(), 1);
    let claimed = client
        .post(format!("{base}/sessions"))
        .header("x-room-token", &unnamed)
        .json(&serde_json::json!({
            "name": "door", "kind": "user", "email": "ayse@example.test", "username": "ayse"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(claimed.status().as_u16(), 201);
    assert_eq!(sign_in(&client, &base, &unnamed).await, 201);
    rename(&client, &base, &unnamed, "ayse2").await;
    assert_eq!(
        care_lines(&client, &base).await,
        [
            DEPUTY,
            "`ayse` (Smaster) came in for the first time — given the rank by the Master.",
        ]
    );
}

#[tokio::test]
async fn a_refused_use_of_a_code_is_no_arrival() {
    let dir = tempfile::tempdir().unwrap();
    let (_port, _guard, base, db) = care_server(&dir).await;
    let client = reqwest::Client::new();
    let deputy = smaster_code(&client, &base, "deputy").await;

    // Doors the code does not open: a membership claim, a member's door.
    let claim = client
        .post(format!("{base}/membership/claim"))
        .header("x-room-token", &deputy)
        .send()
        .await
        .unwrap();
    assert!(!claim.status().is_success(), "{}", claim.status());
    let health = client
        .post(format!("{base}/runtime/health"))
        .header("x-room-token", &deputy)
        .json(&serde_json::json!({ "wake": "IDLE", "ack": "IDLE" }))
        .send()
        .await
        .unwrap();
    assert!(!health.status().is_success(), "{}", health.status());
    // A session that could not be recorded.
    let sql = rusqlite::Connection::open(&db).unwrap();
    sql.execute_batch(
        "CREATE TRIGGER reject_session BEFORE INSERT ON principal_sessions
         BEGIN SELECT RAISE(FAIL, 'injected session failure'); END;",
    )
    .unwrap();
    assert_eq!(sign_in(&client, &base, &deputy).await, 503);
    assert!(care_lines(&client, &base).await.is_empty());

    // The next real sign-in is the arrival.
    sql.execute_batch("DROP TRIGGER reject_session").unwrap();
    assert_eq!(sign_in(&client, &base, &deputy).await, 201);
    assert_eq!(care_lines(&client, &base).await, [DEPUTY]);
}

#[tokio::test]
async fn a_revoked_key_or_a_removed_smaster_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_port, _guard, base, db) = care_server(&dir).await;
    let client = reqwest::Client::new();
    let ledger = || async {
        client
            .get(format!("{base}/keys"))
            .header("x-admin-token", MASTER)
            .send()
            .await
            .unwrap()
            .json::<Vec<Value>>()
            .await
            .unwrap()
    };
    let smid_of = |ledger: &[Value], name: &str| {
        ledger
            .iter()
            .find(|k| k["kind"] == "smaster" && k["for_name"] == name)
            .map(|k| k["id"].as_str().unwrap().to_string())
            .unwrap()
    };

    // Removed: an unused code revoked takes its rank with it.
    let gone = smaster_code(&client, &base, "gone").await;
    let smid = smid_of(&ledger().await, "gone");
    let revoked = client
        .delete(format!("{base}/keys/{smid}"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap();
    assert!(revoked.status().is_success(), "{}", revoked.status());
    assert_eq!(sign_in(&client, &base, &gone).await, 401);

    // Revoked: the person has a second key; their first code ends.
    let deputy = smaster_code(&client, &base, "deputy").await;
    let smasters: Vec<Value> = client
        .get(format!("{base}/smasters"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let principal = smasters.iter().find(|s| s["name"] == "deputy").unwrap()["principal_id"]
        .as_str()
        .unwrap()
        .to_string();
    let given: Value = client
        .post(format!("{base}/people/{principal}/keys"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "revoke_others": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let second = given["secret"].as_str().unwrap().to_string();
    let smid = smid_of(&ledger().await, "deputy");
    let revoked = client
        .delete(format!("{base}/keys/{smid}"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap();
    assert!(revoked.status().is_success(), "{}", revoked.status());
    assert_eq!(sign_in(&client, &base, &deputy).await, 401);

    // Nothing was said, and nothing written in Care.
    assert!(care_lines(&client, &base).await.is_empty());
    let written: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM messages WHERE room = 'iye'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(written, 0);

    // Their live key is how they come in.
    assert_eq!(sign_in(&client, &base, &second).await, 201);
    assert_eq!(care_lines(&client, &base).await, [DEPUTY]);
}

/// The caretaker as Care's Lead, then Care in Live: each hears an ordinary
/// line that names nobody, and neither takes a turn for an arrival.
#[tokio::test]
async fn arrivals_wake_neither_care_s_lead_nor_live() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard, base, _) = care_server(&dir).await;
    let client = reqwest::Client::new();
    let care_invite = invite_for(&base, MASTER, "iye", "loca-care").await;
    let care_session = session_with(
        &base,
        ("x-room-token", care_invite.as_str()),
        "loca-care",
        Some("iye"),
    )
    .await;
    let url = format!(
        "ws://127.0.0.1:{port}/ws?room=iye&name=loca-care&type=agent\
         &filter=mentions&turn_max=1&session={care_session}"
    );
    let (mut care_ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    wait_for_member(
        &client,
        &base,
        "iye",
        "loca-care",
        Some(("x-session-token", care_session.as_str())),
    )
    .await;
    let say = |text: &'static str| {
        let client = client.clone();
        let base = base.clone();
        async move {
            let posted = client
                .post(format!("{base}/rooms/iye/messages"))
                .header("x-admin-token", MASTER)
                .json(&serde_json::json!({
                    "sender": "operator", "sender_type": "user", "text": text
                }))
                .send()
                .await
                .unwrap();
            assert!(posted.status().is_success(), "{}", posted.status());
        }
    };
    let next_turn_text = |v: &Value| {
        v["message"]["text"]
            .as_str()
            .or_else(|| v["messages"][0]["text"].as_str())
            .unwrap_or_default()
            .to_string()
    };

    // Care's Lead: the naming line addresses it, then arrivals, then a
    // line that names nobody, which the Lead hears.
    let lead = client
        .post(format!("{base}/rooms/iye/lead"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "lead": "loca-care" }))
        .send()
        .await
        .unwrap();
    assert!(lead.status().is_success(), "{}", lead.status());
    wait_for(&mut care_ws, |v| {
        v["t"] == "msg"
            && v["message"]["text"]
                .as_str()
                .unwrap_or("")
                .contains("@lead")
    })
    .await;
    admit(&base, MASTER, "ada", "user").await;
    let deputy = smaster_code(&client, &base, "deputy").await;
    assert_eq!(sign_in(&client, &base, &deputy).await, 201);
    say("the lead's overview").await;
    let first = wait_for(&mut care_ws, |v| v["t"] == "msg" || v["t"] == "turn").await;
    assert_eq!(next_turn_text(&first), "the lead's overview", "{first}");

    // Live, without the title: the same.
    let cleared = client
        .post(format!("{base}/rooms/iye/lead"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "lead": null }))
        .send()
        .await
        .unwrap();
    assert!(cleared.status().is_success(), "{}", cleared.status());
    let live = client
        .put(format!("{base}/rooms/iye/settings"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "live": true }))
        .send()
        .await
        .unwrap();
    assert!(live.status().is_success(), "{}", live.status());
    admit(&base, MASTER, "bea", "user").await;
    let second = smaster_code(&client, &base, "second").await;
    assert_eq!(sign_in(&client, &base, &second).await, 201);
    say("live chatter").await;
    let first = wait_for(&mut care_ws, |v| {
        (v["t"] == "msg" || v["t"] == "turn") && !next_turn_text(v).contains("set @lead none")
    })
    .await;
    assert_eq!(next_turn_text(&first), "live chatter", "{first}");

    let lines = care_lines(&client, &base).await;
    for arrived in [
        "`ada` (user) joined",
        "`deputy` (Smaster)",
        "`bea` (user)",
        "`second` (Smaster)",
    ] {
        assert!(
            lines.iter().any(|l| l.starts_with(arrived)),
            "{arrived}: {lines:?}"
        );
    }
}
