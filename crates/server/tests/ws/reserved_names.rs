//! The words no door gives out as a new name, in any letter case: `all`, an
//! address that calls everyone at the table, and `loca`, the name the server
//! speaks under (its Board lines and notices). A member an older server
//! admitted under one of them keeps it.
use super::membership::spawn_with_master_desk;
use super::rank_restrictions::socket_door_with;
use super::*;

const LOCA_RULE: &str = "\"loca\" is the name the server speaks under, not a person's name";
const ALL_RULE: &str = "\"all\" is an address that calls everyone, not a name";
const SERVER_NAMES: &[&str] = &["loca", "Loca", "LOCA"];

/// A request's status and body.
async fn answer(request: reqwest::RequestBuilder) -> (u16, String) {
    let response = request.send().await.unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

/// Every door that takes a new name refuses `loca` in any letter case: the
/// admission doors and a session named by its body with their own sentence,
/// and every other door with exactly the answer it gives `all`. Nothing is
/// left behind.
#[tokio::test]
async fn every_door_refuses_the_server_name() {
    let dir = tempfile::tempdir().unwrap();
    let (base, console, _guard) = spawn_with_master_desk(&[
        (
            "DB_PATH",
            dir.path().join("server-name.db").to_string_lossy().into(),
        ),
        // A building key: a session taken with it is named by its body.
        ("ROOM_TOKEN", "building-key".into()),
    ])
    .await;
    let client = reqwest::Client::new();
    let created = answer(
        client
            .post(format!("{base}/rooms"))
            .header("x-admin-token", "MASTER")
            .json(&serde_json::json!({ "name": "parlor" })),
    )
    .await;
    assert!(created.0 < 300, "{created:?}");
    let smaster: Value = client
        .post(format!("{base}/smasters"))
        .header("x-admin-token", "MASTER")
        .json(&serde_json::json!({ "name": "deputy" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let deputy = session_with(
        &base,
        ("x-admin-token", smaster["token"].as_str().unwrap()),
        "deputy",
        None,
    )
    .await;

    // Each door, as it answers `name`.
    let doors = |name: &str| {
        let body = serde_json::json!({ "name": name, "kind": "agent" });
        vec![
            (
                "POST /join-requests",
                client.post(format!("{base}/join-requests")).json(&body),
            ),
            (
                "POST /members",
                client
                    .post(format!("{base}/members"))
                    .header("x-admin-token", "MASTER")
                    .json(&body),
            ),
            (
                "master desk",
                client
                    .post(format!("{console}/api/members"))
                    .header("x-loca-console", "1")
                    .json(&body),
            ),
            (
                "POST /sessions (building key)",
                client
                    .post(format!("{base}/sessions"))
                    .header("x-room-token", "building-key")
                    .json(&body),
            ),
            (
                "POST /smasters",
                client
                    .post(format!("{base}/smasters"))
                    .header("x-admin-token", "MASTER")
                    .json(&serde_json::json!({ "name": name })),
            ),
            (
                "PUT /profile",
                client
                    .put(format!("{base}/profile"))
                    .header("x-session-token", &deputy)
                    .json(&serde_json::json!({ "display_name": name })),
            ),
            (
                "POST /rooms/parlor/invites",
                client
                    .post(format!("{base}/rooms/parlor/invites"))
                    .header("x-admin-token", "MASTER")
                    .json(&serde_json::json!({ "name": name })),
            ),
        ]
    };
    let mut as_all = Vec::new();
    for (door, request) in doors("all") {
        as_all.push((door, answer(request).await));
    }
    // Every door and casing is tried before judging, so a failure names
    // every door that answered otherwise, not only the first.
    let mut otherwise = Vec::new();
    for name in SERVER_NAMES {
        for ((door, request), (_, all_answer)) in doors(name).into_iter().zip(&as_all) {
            let got = answer(request).await;
            let want = if all_answer.1 == ALL_RULE {
                (all_answer.0, LOCA_RULE.to_string())
            } else {
                all_answer.clone()
            };
            if got != want || got.0 < 400 {
                otherwise.push(format!("{door} {name:?} -> {got:?}, want {want:?}"));
            }
        }
    }
    assert!(otherwise.is_empty(), "{otherwise:#?}");
    // The admission doors and the session door give `all` its own sentence.
    let worded: Vec<&str> = as_all
        .iter()
        .filter(|(_, answer)| answer == &(400, ALL_RULE.to_string()))
        .map(|(door, _)| *door)
        .collect();
    assert_eq!(
        worded,
        [
            "POST /join-requests",
            "POST /members",
            "master desk",
            "POST /sessions (building key)"
        ],
        "{as_all:#?}"
    );

    let members: Vec<Value> = client
        .get(format!("{base}/members"))
        .header("x-admin-token", "MASTER")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        members.iter().all(|m| !m["name"]
            .as_str()
            .unwrap_or("")
            .eq_ignore_ascii_case("loca")),
        "the server's name left a membership behind: {members:?}"
    );
    let requests: Value = client
        .get(format!("{base}/join-requests"))
        .header("x-admin-token", "MASTER")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !requests.to_string().to_lowercase().contains("\"loca\""),
        "the server's name left a join request behind: {requests}"
    );
}

/// The refusal is for a name being admitted now. A member an older server
/// stored as `word` keeps working: it signs in, the admitting doors find it
/// again instead of refusing, it is invited, speaks, and is revoked.
async fn a_member_stored_as_keeps_working(word: &str) {
    let seed = format!("{word}-seed");
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("legacy-name.db");
    let env = [
        ("DB_PATH", db.to_string_lossy().to_string()),
        ("REQUIRE_INVITE", "1".to_string()),
    ];
    let client = reqwest::Client::new();
    let membership = {
        let (port, guard) = spawn_server_env("MASTER", &env).await;
        create_test_room(port, "MASTER", "parlor").await;
        let base = format!("http://127.0.0.1:{port}");
        let admitted: Value = client
            .post(format!("{base}/members"))
            .header("x-admin-token", "MASTER")
            .json(&serde_json::json!({ "name": seed, "kind": "agent" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        drop(guard);
        wait_for_server_shutdown(port).await;
        admitted["token"].as_str().unwrap().to_string()
    };
    // Model the rows an older server wrote when it admitted `word`.
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE members SET name = ?1 WHERE name = ?2",
            [word, seed.as_str()],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE principals SET display_name = ?1 WHERE display_name = ?2",
            [word, seed.as_str()],
        )
        .unwrap();
    drop(connection);

    let (base, console, _guard) = spawn_with_master_desk(&env).await;
    let whoami: Value = client
        .get(format!("{base}/whoami"))
        .header("x-room-token", &membership)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(whoami["name"], word, "{whoami}");
    // Both admitting doors find the stored member rather than refusing it.
    let again = client
        .post(format!("{base}/members"))
        .header("x-admin-token", "MASTER")
        .json(&serde_json::json!({ "name": word, "kind": "agent" }))
        .send()
        .await
        .unwrap();
    assert!(
        again.status().is_success(),
        "re-admitting a member stored as {word}: {}",
        again.status()
    );
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["name"], word, "{again}");
    // The same member, named by its id: a stored key is never handed out.
    assert_eq!(again["already"], true, "{again}");
    assert_eq!(
        again["id"],
        member_ref(&membership).as_str(),
        "a second member: {again}"
    );
    assert!(again.get("token").is_none(), "{again}");
    let desk = client
        .post(format!("{console}/api/members"))
        .header("x-loca-console", "1")
        .json(&serde_json::json!({ "name": word, "kind": "agent" }))
        .send()
        .await
        .unwrap();
    assert!(
        desk.status().is_success(),
        "the master desk refused a member stored as {word}: {}",
        desk.status()
    );
    let members: Vec<Value> = client
        .get(format!("{base}/members"))
        .header("x-admin-token", "MASTER")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        members.iter().filter(|m| m["name"] == word).count(),
        1,
        "{members:?}"
    );

    keep_member_key(&base, word, &membership);
    let invite = invite_for(&base, "MASTER", "parlor", word).await;
    let session = session_with(&base, ("x-room-token", &invite), word, None).await;
    let posted = client
        .post(format!("{base}/rooms/parlor/messages"))
        .header("x-session-token", &session)
        .json(&serde_json::json!({ "sender": word, "sender_type": "agent", "text": "still here" }))
        .send()
        .await
        .unwrap();
    assert!(posted.status().is_success(), "{}", posted.status());
    // Without a session the invite itself proves the name, so the reserved
    // word is this member's to send under.
    let keyed = client
        .post(format!("{base}/rooms/parlor/messages"))
        .header("x-room-token", &invite)
        .json(&serde_json::json!({ "sender": word, "sender_type": "agent", "text": "by invite" }))
        .send()
        .await
        .unwrap();
    assert!(keyed.status().is_success(), "{}", keyed.status());
    let history: Vec<Value> = client
        .get(format!("{base}/rooms/parlor/messages"))
        .header("x-session-token", &session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        history
            .iter()
            .any(|m| m["sender"] == word && m["text"] == "still here"),
        "{history:?}"
    );
    let id = members.iter().find(|m| m["name"] == word).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let revoked = client
        .delete(format!("{base}/members/{id}"))
        .header("x-admin-token", "MASTER")
        .send()
        .await
        .unwrap();
    assert!(revoked.status().is_success(), "{}", revoked.status());
}

#[tokio::test]
async fn a_member_named_all_before_the_refusal_keeps_working() {
    a_member_stored_as_keeps_working("all").await;
}

#[tokio::test]
async fn a_member_named_loca_before_the_refusal_keeps_working() {
    a_member_stored_as_keeps_working("loca").await;
}

/// A Smaster an older server named `loca` still signs in and speaks under
/// it, may rename away from it, and then cannot take it back.
#[tokio::test]
async fn a_smaster_named_loca_renames_away_but_not_back() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("legacy-smaster.db");
    let env = [("DB_PATH", db.to_string_lossy().to_string())];
    let client = reqwest::Client::new();
    let key = {
        let (port, guard) = spawn_server_env("MASTER", &env).await;
        create_test_room(port, "MASTER", "parlor").await;
        let base = format!("http://127.0.0.1:{port}");
        let made: Value = client
            .post(format!("{base}/smasters"))
            .header("x-admin-token", "MASTER")
            .json(&serde_json::json!({ "name": "loca-seed" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        drop(guard);
        wait_for_server_shutdown(port).await;
        made["token"].as_str().unwrap().to_string()
    };
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE smasters SET name = 'loca' WHERE name = 'loca-seed'",
            [],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE principals SET display_name = 'loca' WHERE display_name = 'loca-seed'",
            [],
        )
        .unwrap();
    drop(connection);

    let (port, _guard) = spawn_server_env("MASTER", &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let session = session_with(&base, ("x-admin-token", &key), "loca", None).await;
    let whoami: Value = client
        .get(format!("{base}/whoami"))
        .header("x-session-token", &session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(whoami["name"], "loca", "{whoami}");
    let posted = answer(
        client
            .post(format!("{base}/rooms/parlor/messages"))
            .header("x-session-token", &session)
            .json(&serde_json::json!({ "sender": "loca", "sender_type": "user", "text": "hello" })),
    )
    .await;
    assert_eq!(posted.0, 201, "{posted:?}");

    let rename = |name: &str| {
        client
            .put(format!("{base}/profile"))
            .header("x-session-token", &session)
            .json(&serde_json::json!({ "display_name": name }))
    };
    let away = answer(rename("lokman")).await;
    assert_eq!(away.0, 200, "{away:?}");
    let back = answer(rename("loca")).await;
    let as_all = answer(rename("all")).await;
    assert_eq!(back.0, 400, "{back:?}");
    assert_eq!(back, as_all);
}

/// A session named by its body (here the building key's) refuses only the
/// reserved words. Any other name a person typed at the web sign-in, with a
/// space or a letter outside ASCII, still gets a session, as it did before
/// `loca` was reserved: the page shows no 400, so refusing it would lock
/// people out.
#[tokio::test]
async fn a_free_session_name_refuses_only_the_reserved_words() {
    let (port, _guard) = spawn_server_env("MASTER", &[("ROOM_TOKEN", "building-key".into())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let take = |name: &'static str| {
        client
            .post(format!("{base}/sessions"))
            .header("x-room-token", "building-key")
            .json(&serde_json::json!({ "name": name, "kind": "user" }))
    };
    assert_eq!(answer(take("Loca")).await, (400, LOCA_RULE.to_string()));
    assert_eq!(answer(take("ALL")).await, (400, ALL_RULE.to_string()));
    for name in ["Jane Doe", "\u{00d6}mer"] {
        let (status, body) = answer(take(name)).await;
        assert_eq!(status, 201, "{name:?}: {body}");
    }
}

/// Where sessions are not required the body or the `?name=` names a
/// session-less sender. A reserved word is nobody's name there either: the
/// post and the seat are refused, while any other name goes through.
#[tokio::test]
async fn a_session_less_sender_or_seat_may_not_wear_a_reserved_word() {
    let (port, _guard) = spawn_server_env("MASTER", &[("ROOM_TOKEN", "building-key".into())]).await;
    create_test_room(port, "MASTER", "parlor").await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let say = |sender: &'static str| {
        client
            .post(format!("{base}/rooms/parlor/messages"))
            .header("x-room-token", "building-key")
            .json(&serde_json::json!({ "sender": sender, "sender_type": "agent", "text": "hi" }))
    };
    assert_eq!(answer(say("LOCA")).await, (400, LOCA_RULE.to_string()));
    assert_eq!(answer(say("loca")).await, (400, LOCA_RULE.to_string()));
    assert_eq!(answer(say("All")).await, (400, ALL_RULE.to_string()));
    assert_eq!(answer(say("guest")).await.0, 201);
    let key = ["loca.room.building-key".to_string()];
    for name in ["loca", "Loca", "all"] {
        assert_eq!(
            socket_door_with(port, &format!("room=parlor&name={name}&type=agent"), &key).await,
            400,
            "seat as {name}"
        );
    }
    assert_eq!(
        socket_door_with(port, "room=parlor&name=guest&type=agent", &key).await,
        101
    );
}
