//! A direct message's Notes (PRINCIPLES "Birebir", "Loca extensions"): its
//! one extension, always on. Its two people, an agent among them, create,
//! edit and delete any of its notes alike and see each other's change live;
//! everyone else is answered as for a conversation that does not exist; the
//! notes are read-only exactly when the conversation is.
use super::moderation_kit::*;
use super::*;
use reqwest::Method;

/// One request with one credential header (or none): status and body.
async fn ask(
    base: &str,
    method: Method,
    path: &str,
    auth: Option<(&str, &str)>,
    body: Option<Value>,
) -> (u16, String) {
    let mut request = reqwest::Client::new().request(method, format!("{base}{path}"));
    if let Some((name, value)) = auth {
        request = request.header(name, value);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

/// `ask` as `session`, expecting `want`: the body as JSON (or a string).
async fn ask_as(
    base: &str,
    session: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    want: u16,
) -> Value {
    let (status, text) = ask(
        base,
        method.clone(),
        path,
        Some(("x-session-token", session)),
        body,
    )
    .await;
    assert_eq!(status, want, "{method} {path}: {text}");
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// An agent of the Building, by the session taken with its own key.
async fn agent(base: &str, name: &str) -> String {
    agent_with_key(base, name).await.1
}

/// An agent of the Building: its membership key and the session taken with it.
async fn agent_with_key(base: &str, name: &str) -> (String, String) {
    let admitted: Value = post(
        base,
        "/members",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name, "kind": "agent"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let key = admitted["token"].as_str().unwrap().to_string();
    let session: Value = post(
        base,
        "/sessions",
        ("x-room-token", key.as_str()),
        serde_json::json!({"name": name, "kind": "agent"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    (key, session["session_token"].as_str().unwrap().into())
}

/// The direct message `opener` opens with `peer`: its room id.
async fn open_dm(base: &str, opener: &str, peer: &str) -> String {
    let opened = post(
        base,
        "/birebirs",
        ("x-session-token", opener),
        serde_json::json!({"name": peer}),
    )
    .await;
    assert_eq!(opened.status(), 201);
    let opened: Value = opened.json().await.unwrap();
    opened["birebir"]["room"].as_str().unwrap().to_string()
}

/// Every Notes route of `room` (and search, which carries notes), as
/// (method, path, body).
fn note_routes(room: &str) -> Vec<(Method, String, Option<Value>)> {
    vec![
        (Method::GET, format!("/rooms/{room}/notes"), None),
        (Method::GET, format!("/rooms/{room}/notes/plan"), None),
        (
            Method::GET,
            format!("/rooms/{room}/notes/plan/history"),
            None,
        ),
        (Method::GET, format!("/rooms/{room}/search?q=second"), None),
        (
            Method::POST,
            format!("/rooms/{room}/notes"),
            Some(serde_json::json!({"key": "intruder", "body": "mine now", "by": "x"})),
        ),
        (
            Method::PUT,
            format!("/rooms/{room}/notes/plan"),
            Some(serde_json::json!({"body": "taken", "by": "x"})),
        ),
        (Method::DELETE, format!("/rooms/{room}/notes/plan"), None),
    ]
}

/// The keys and bodies of `room`'s notes as `session` reads them.
async fn notes_of(base: &str, room: &str, session: &str) -> Vec<(String, String)> {
    let list = ask_as(
        base,
        session,
        Method::GET,
        &format!("/rooms/{room}/notes"),
        None,
        200,
    )
    .await;
    list.as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["key"].as_str().unwrap().to_string(),
                n["body"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_direct_messages_notes_are_its_two_peoples_and_nobody_elses() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "workbench").await;
    let quelt = member(&base, "quelt").await;
    let (brisko_key, brisko) = agent_with_key(&base, "brisko").await;
    let tarven = member(&base, "tarven").await;
    let care = agent(&base, "loca-care").await;
    // All three sit at one table, so quelt may open a conversation with brisko.
    let mut table = Vec::new();
    for name in ["quelt", "brisko", "tarven"] {
        // An agent's invite reaches only its own Lobby (AUTH-19).
        let davet = if name == "brisko" {
            invite_agent(&base, "workbench", name, &brisko_key).await
        } else {
            invite(&base, "workbench", name).await
        };
        table.push(take_session(&base, ("x-room-token", &davet), name).await);
    }
    let tarven_table = table.pop().unwrap();
    let quelt_table = table.remove(0);
    let (_vimble_key, vimble) = super::rank_restrictions::smaster_with_key(&base, "vimble").await;
    let master = master(&base).await;
    let dm = open_dm(&base, &quelt.session, "brisko").await;
    let notes = format!("/rooms/{dm}/notes");

    // Nothing yet: an empty list for both, not an error.
    for session in [&quelt.session, &brisko] {
        assert!(notes_of(&base, &dm, session).await.is_empty());
    }
    let mut quelt_ws = seat(port, &dm, &quelt.session).await;
    let mut brisko_ws = seat(port, &dm, &brisko).await;

    // quelt writes a note; asking to keep it to himself names no writer.
    let plan = ask_as(
        &base,
        &quelt.session,
        Method::POST,
        &notes,
        Some(serde_json::json!({
            "key": "plan", "title": "Plan", "body": "first draft", "by": "x",
            "can_write": ["quelt"]
        })),
        201,
    )
    .await;
    assert_eq!(plan["updated_by"], "quelt");
    assert_eq!(plan["can_write"], serde_json::json!([]));
    let heard = next(&mut brisko_ws, |v| v["t"] == "note").await;
    assert_eq!(heard["note"]["key"], "plan");
    assert_eq!(heard["note"]["body"], "first draft");

    // brisko, the agent, edits quelt's note and writes its own.
    let edited = ask_as(
        &base,
        &brisko,
        Method::PUT,
        &format!("{notes}/plan"),
        Some(serde_json::json!({"body": "second draft", "by": "x", "can_write": ["brisko"]})),
        200,
    )
    .await;
    assert_eq!(edited["updated_by"], "brisko");
    assert_eq!(edited["can_write"], serde_json::json!([]));
    // quelt's socket heard its own note first; brisko's edit follows it.
    let heard = next(&mut quelt_ws, |v| {
        v["t"] == "note" && v["note"]["body"] == "second draft"
    })
    .await;
    assert_eq!(heard["note"]["updated_by"], "brisko");
    ask_as(
        &base,
        &brisko,
        Method::POST,
        &notes,
        Some(serde_json::json!({"key": "agenda", "body": "from brisko", "by": "x"})),
        201,
    )
    .await;
    // quelt edits brisko's.
    ask_as(
        &base,
        &quelt.session,
        Method::PUT,
        &format!("{notes}/agenda"),
        Some(serde_json::json!({"body": "agreed", "by": "x"})),
        200,
    )
    .await;
    for session in [&quelt.session, &brisko] {
        assert_eq!(
            notes_of(&base, &dm, session).await,
            [
                ("agenda".to_string(), "agreed".to_string()),
                ("plan".to_string(), "second draft".to_string())
            ]
        );
        let history = ask_as(
            &base,
            session,
            Method::GET,
            &format!("{notes}/plan/history"),
            None,
            200,
        )
        .await;
        assert_eq!(history[0]["body"], "first draft");
        assert_eq!(history[0]["updated_by"], "quelt");
        let found = ask_as(
            &base,
            session,
            Method::GET,
            &format!("/rooms/{dm}/search?q=second"),
            None,
            200,
        )
        .await;
        assert_eq!(found["notes"][0]["key"], "plan", "{found}");
    }

    // Everyone else gets, for every note route, the bytes a conversation
    // that does not exist answers.
    let ghost = format!("bb-{}", "0".repeat(dm.len() - 3));
    let refused = |state: &'static str| {
        let (base, dm, ghost) = (base.clone(), dm.clone(), ghost.clone());
        let callers = [
            (
                "a third member at their table",
                Some(tarven.session.clone()),
            ),
            (
                "the third member's table session",
                Some(tarven_table.clone()),
            ),
            ("a Smaster", Some(vimble.clone())),
            ("the Master", Some(master.clone())),
            ("loca-care", Some(care.clone())),
            (
                "quelt, in a session for workbench",
                Some(quelt_table.clone()),
            ),
            ("nobody", None),
        ];
        async move {
            for (who, session) in &callers {
                let auth = session.as_deref().map(|s| ("x-session-token", s));
                for ((method, path, body), (_, nothing, _)) in
                    note_routes(&dm).into_iter().zip(note_routes(&ghost))
                {
                    let answer = ask(&base, method.clone(), &path, auth, body.clone()).await;
                    let none = ask(&base, method.clone(), &nothing, auth, body).await;
                    assert_eq!(answer, none, "{who} ({state}): {method} {path}");
                }
            }
        }
    };
    refused("the Master not called in").await;

    // Called in, the Master reads the conversation's messages through the
    // witness route only; the notes stay the two's.
    let called = post(
        &base,
        &format!("/birebirs/{dm}/master"),
        ("x-session-token", &quelt.session),
        serde_json::json!({"action": "call"}),
    )
    .await;
    assert_eq!(called.status(), 200);
    let (witness, _) = ask(
        &base,
        Method::GET,
        &format!("/building/birebirs/{dm}/messages"),
        Some(("x-session-token", master.as_str())),
        None,
    )
    .await;
    assert_eq!(witness, 200, "the Master is called in");
    refused("the Master called in").await;
    assert_eq!(
        notes_of(&base, &dm, &quelt.session).await,
        [
            ("agenda".to_string(), "agreed".to_string()),
            ("plan".to_string(), "second draft".to_string())
        ],
        "nothing the others sent changed a note"
    );

    // Either deletes the other's note; both see the list empty.
    ask_as(
        &base,
        &quelt.session,
        Method::DELETE,
        &format!("{notes}/agenda"),
        None,
        204,
    )
    .await;
    // Other control frames (the Master called in) come on the same socket.
    next(&mut brisko_ws, |v| {
        v["t"] == "control" && v["cmd"] == "note-deleted:agenda"
    })
    .await;
    ask_as(
        &base,
        &brisko,
        Method::DELETE,
        &format!("{notes}/plan"),
        None,
        204,
    )
    .await;
    for session in [&quelt.session, &brisko] {
        assert!(notes_of(&base, &dm, session).await.is_empty());
    }
    // A direct message has no Journal: its notes leave no line there.
    ask_as(
        &base,
        &quelt.session,
        Method::GET,
        &format!("/rooms/{dm}/journal"),
        None,
        403,
    )
    .await;
}

/// The notes are read-only exactly when the conversation is: closed by the
/// Master (writable again once reopened), sealed, or with the other side
/// gone from the Building. They stay readable while the conversation is.
#[tokio::test]
async fn a_direct_messages_notes_follow_its_read_only_state() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "kiln").await;
    let orsa = member(&base, "orsa").await;
    let dennet = member(&base, "dennet").await;
    let _falko = member(&base, "falko").await;
    for name in ["orsa", "dennet", "falko"] {
        invite(&base, "kiln", name).await;
    }
    let master = master(&base).await;
    let closed_dm = open_dm(&base, &orsa.session, "dennet").await;
    let gone_dm = open_dm(&base, &orsa.session, "falko").await;
    for dm in [&closed_dm, &gone_dm] {
        ask_as(
            &base,
            &orsa.session,
            Method::POST,
            &format!("/rooms/{dm}/notes"),
            Some(serde_json::json!({"key": "plan", "body": "kept", "by": "x"})),
            201,
        )
        .await;
    }
    let writes = |dm: &str| -> Vec<(Method, String, Option<Value>)> {
        note_routes(dm)
            .into_iter()
            .filter(|(method, _, _)| *method != Method::GET)
            .collect()
    };
    let close = |archived: bool| {
        let (base, master, dm) = (base.clone(), master.clone(), closed_dm.clone());
        async move {
            let closed = post(
                &base,
                &format!("/building/birebirs/{dm}/close"),
                ("x-session-token", &master),
                serde_json::json!({"archived": archived}),
            )
            .await;
            assert_eq!(closed.status(), 200);
        }
    };

    // Closed: both read, nobody writes.
    close(true).await;
    for session in [&orsa.session, &dennet.session] {
        for (method, path, body) in writes(&closed_dm) {
            let refusal = ask_as(&base, session, method, &path, body, 409).await;
            assert_eq!(refusal, "this conversation is closed — read-only");
        }
        assert_eq!(
            notes_of(&base, &closed_dm, session).await,
            [("plan".to_string(), "kept".to_string())]
        );
    }
    // Reopened: writable again, by either.
    close(false).await;
    ask_as(
        &base,
        &dennet.session,
        Method::PUT,
        &format!("/rooms/{closed_dm}/notes/plan"),
        Some(serde_json::json!({"body": "reopened", "by": "x"})),
        200,
    )
    .await;
    // Sealed: the notes answer as the conversation's history does.
    close(true).await;
    let sealed = post(
        &base,
        &format!("/building/birebirs/{closed_dm}/seal"),
        ("x-session-token", &master),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(sealed.status(), 200);
    for session in [&orsa.session, &dennet.session] {
        let (history, _) = ask(
            &base,
            Method::GET,
            &format!("/rooms/{closed_dm}/messages"),
            Some(("x-session-token", session.as_str())),
            None,
        )
        .await;
        let (read, _) = ask(
            &base,
            Method::GET,
            &format!("/rooms/{closed_dm}/notes"),
            Some(("x-session-token", session.as_str())),
            None,
        )
        .await;
        assert_eq!(
            read, history,
            "a sealed conversation's notes read as it does"
        );
        for (method, path, body) in writes(&closed_dm) {
            let (status, text) = ask(
                &base,
                method.clone(),
                &path,
                Some(("x-session-token", session.as_str())),
                body,
            )
            .await;
            assert!(
                status >= 400,
                "{method} {path} once sealed: {status} {text}"
            );
        }
    }

    // The other side leaves the Building: read-only, still readable.
    let members: Value = reqwest::Client::new()
        .get(format!("{base}/members"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let falko_id = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "falko")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let revoked = reqwest::Client::new()
        .delete(format!("{base}/members/{falko_id}"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap();
    assert!(revoked.status().is_success());
    for (method, path, body) in writes(&gone_dm) {
        let refusal = ask_as(&base, &orsa.session, method, &path, body, 409).await;
        assert_eq!(
            refusal,
            "this conversation is read-only — the other person is no longer a member here"
        );
    }
    assert_eq!(
        notes_of(&base, &gone_dm, &orsa.session).await,
        [("plan".to_string(), "kept".to_string())]
    );
}

/// A rank who is one of the two has no more say over the notes than the
/// other person: the Master's own writes name no writers, and the other
/// person edits and deletes the Master's note.
#[tokio::test]
async fn the_master_as_one_of_the_two_has_no_more_say_over_the_notes() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let wrenna = member(&base, "wrenna").await;
    let master = master(&base).await;
    // A rank opens one with any member.
    let dm = open_dm(&base, &master, "wrenna").await;
    let notes = format!("/rooms/{dm}/notes");
    let made = ask_as(
        &base,
        &master,
        Method::POST,
        &notes,
        Some(serde_json::json!({
            "key": "terms", "body": "from the Master", "by": "x", "can_write": ["master"]
        })),
        201,
    )
    .await;
    assert_eq!(made["can_write"], serde_json::json!([]));
    ask_as(
        &base,
        &wrenna.session,
        Method::POST,
        &notes,
        Some(serde_json::json!({"key": "mine", "body": "from wrenna", "by": "x"})),
        201,
    )
    .await;
    // The Master's edit cannot name writers on either note.
    for key in ["terms", "mine"] {
        let edited = ask_as(
            &base,
            &master,
            Method::PUT,
            &format!("{notes}/{key}"),
            Some(serde_json::json!({"body": "the Master's word", "by": "x", "can_write": ["master"]})),
            200,
        )
        .await;
        assert_eq!(edited["can_write"], serde_json::json!([]), "{key}");
    }
    // wrenna edits and deletes the Master's note.
    let edited = ask_as(
        &base,
        &wrenna.session,
        Method::PUT,
        &format!("{notes}/terms"),
        Some(serde_json::json!({"body": "wrenna's word", "by": "x"})),
        200,
    )
    .await;
    assert_eq!(edited["updated_by"], "wrenna");
    ask_as(
        &base,
        &wrenna.session,
        Method::DELETE,
        &format!("{notes}/terms"),
        None,
        204,
    )
    .await;
    assert_eq!(
        notes_of(&base, &dm, &master).await,
        [("mine".to_string(), "the Master's word".to_string())]
    );
}

/// Invite agent `name` into `room` and read its invite from its own Lobby.
async fn invite_agent(base: &str, room: &str, name: &str, key: &str) -> String {
    post(
        base,
        &format!("/rooms/{room}/invites"),
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name}),
    )
    .await
    .error_for_status()
    .unwrap();
    super::lobby_invite(base, key, room).await
}
