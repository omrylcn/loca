//! Leaving the Building (PRINCIPLES "Authority and departure matrix":
//! Leave). A member ends their own membership with their own Building
//! sign-in: every seat, key and session it authorized ends with it, and the
//! words already said stay with their locas. A Smaster leaves as the
//! Master's removal of a Smaster ends them. A loca invite cannot leave the
//! Building, the Master cannot leave their own, and nobody leaves without
//! saying so.
use super::*;

const MASTER: &str = "leave-building-master";
const ROOM: &str = "leave-table";

async fn admit_key(base: &str, name: &str) -> String {
    let member: Value = reqwest::Client::new()
        .post(format!("{base}/members"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": name, "kind": "agent" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = member["token"].as_str().unwrap().to_string();
    keep_member_key(base, name, &key);
    key
}

async fn leave(base: &str, session: Option<&str>, confirm: &str) -> u16 {
    let mut request = reqwest::Client::new()
        .post(format!("{base}/membership/leave"))
        .json(&serde_json::json!({ "confirm": confirm }));
    if let Some(token) = session {
        request = request.header("x-session-token", token);
    }
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn a_member_leaves_the_building_and_everything_it_opened_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        MASTER,
        &[
            ("REQUIRE_INVITE", "1".into()),
            (
                "DB_PATH",
                dir.path().join("leave.db").to_str().unwrap().into(),
            ),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    create_test_room(port, MASTER, ROOM).await;

    let key = admit_key(&base, "leaver").await;
    let invite = invite_for(&base, MASTER, ROOM, "leaver").await;
    let own = session_with(&base, ("x-room-token", &key), "leaver", None).await;
    let seat = session_with(&base, ("x-room-token", &invite), "leaver", Some(ROOM)).await;
    let said = client
        .post(format!("{base}/rooms/{ROOM}/messages"))
        .header("x-session-token", &seat)
        .json(&serde_json::json!({ "sender": "leaver", "sender_type": "agent", "text": "my last words" }))
        .send()
        .await
        .unwrap();
    assert!(said.status().is_success(), "{}", said.status());

    // Nobody leaves without a session, through a loca invite, or unasked.
    assert_eq!(leave(&base, None, "leave").await, 401);
    assert_eq!(leave(&base, Some(&seat), "leave").await, 403);
    assert_eq!(leave(&base, Some(&own), "").await, 400);
    let whoami = |token: String| {
        let client = client.clone();
        let base = base.clone();
        async move {
            client
                .get(format!("{base}/whoami"))
                .header("x-room-token", token)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    assert_eq!(
        whoami(key.clone()).await,
        200,
        "still a member before leaving"
    );

    assert_eq!(leave(&base, Some(&own), "leave").await, 200);

    // The membership, its key, its invite and both sessions are gone.
    assert_ne!(whoami(key.clone()).await, 200);
    for token in [&own, &seat] {
        let read = client
            .get(format!("{base}/rooms/{ROOM}/messages"))
            .header("x-session-token", token)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16();
        assert_eq!(read, 401, "a session of a member who left opens nothing");
    }
    let members: Vec<Value> = client
        .get(format!("{base}/members"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(members.iter().all(|m| m["name"] != "leaver"), "{members:?}");
    // What was said stays with the loca.
    let history: Vec<Value> = client
        .get(format!("{base}/rooms/{ROOM}/messages"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(history.iter().any(|m| m["text"] == "my last words"));
    // Leaving twice finds nothing to leave.
    assert_eq!(leave(&base, Some(&own), "leave").await, 401);
}

#[tokio::test]
async fn a_smaster_leaves_the_building_as_a_removed_smaster_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        MASTER,
        &[
            ("REQUIRE_INVITE", "1".into()),
            (
                "DB_PATH",
                dir.path().join("leave.db").to_str().unwrap().into(),
            ),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let minted: Value = client
        .post(format!("{base}/smasters"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": "leaving-deputy" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let code = minted["token"].as_str().unwrap().to_string();
    let signed_in: Value = client
        .post(format!("{base}/sessions"))
        .header("x-admin-token", &code)
        .json(&serde_json::json!({ "name": "leaving-deputy", "kind": "user" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let own = signed_in["session_token"].as_str().unwrap().to_string();
    let smasters = || {
        let client = client.clone();
        let base = base.clone();
        async move {
            let listed: Vec<Value> = client
                .get(format!("{base}/smasters"))
                .header("x-admin-token", MASTER)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            listed
                .iter()
                .filter_map(|s| s["name"].as_str().map(str::to_string))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(smasters().await, vec!["leaving-deputy".to_string()]);
    assert_eq!(leave(&base, Some(&own), "").await, 400);

    assert_eq!(leave(&base, Some(&own), "leave").await, 200);

    // The rank, its code and its session are gone, as when the Master
    // removes a Smaster.
    assert!(smasters().await.is_empty());
    let again = client
        .post(format!("{base}/sessions"))
        .header("x-admin-token", &code)
        .json(&serde_json::json!({ "name": "leaving-deputy", "kind": "user" }))
        .send()
        .await
        .unwrap()
        .status();
    assert!(!again.is_success(), "the code opens nothing: {again}");
    assert_eq!(leave(&base, Some(&own), "leave").await, 401);
}

async fn as_master(method: reqwest::Method, url: String, body: Option<Value>) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, url)
        .header("x-admin-token", MASTER);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    let status = answer.status().as_u16();
    (status, answer.json().await.unwrap_or(Value::Null))
}

/// A Smaster's code and a session signed in with it.
async fn smaster_signed_in(base: &str, name: &str) -> (String, String) {
    let (status, minted) = as_master(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "{status} {minted}");
    let code = minted["token"].as_str().unwrap().to_string();
    let signed_in: Value = reqwest::Client::new()
        .post(format!("{base}/sessions"))
        .header("x-admin-token", &code)
        .json(&serde_json::json!({ "name": name, "kind": "user" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    (
        code,
        signed_in["session_token"].as_str().unwrap().to_string(),
    )
}

async fn principal_named(base: &str, name: &str) -> String {
    let (_, profiles) = as_master(reqwest::Method::GET, format!("{base}/profiles"), None).await;
    profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == name)
        .and_then(|p| p["id"].as_str())
        .unwrap_or_else(|| panic!("no profile named {name}"))
        .to_string()
}

/// The seat of `room` as the Master reads it: who holds it now, and whether
/// the history keeps `principal`'s appointment as ended.
async fn seat(base: &str, room: &str, principal: &str) -> (Value, bool) {
    let (status, view) = as_master(
        reqwest::Method::GET,
        format!("{base}/rooms/{room}/operators"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    let ended_in_history = view["history"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["principal_id"] == principal && row["revoked_at"].is_u64());
    (view["appointed"].clone(), ended_in_history)
}

async fn appoint(base: &str, room: &str, principal: &str) -> u16 {
    as_master(
        reqwest::Method::POST,
        format!("{base}/rooms/{room}/operators"),
        Some(serde_json::json!({ "principal_id": principal })),
    )
    .await
    .0
}

/// PRINCIPLES: a vacant seat remains visibly unassigned. Whoever ends their
/// place in the Building, by leaving or by the Master's removal, Smaster or
/// member, holds no Operator seat afterwards, across a restart too; each
/// loca's history keeps the appointment with its end, and the seat can be
/// given again.
#[tokio::test]
async fn an_operator_who_leaves_or_is_removed_leaves_the_seat_vacant() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("seats.db");
    let env = [
        ("REQUIRE_INVITE", "1".to_string()),
        ("DB_PATH", db.to_str().unwrap().to_string()),
    ];
    let (port, guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");

    // Two Smasters each open a loca, and so hold its seat.
    let (_, leaving_smaster) = smaster_signed_in(&base, "seat-leaving-deputy").await;
    let (removed_code, removed_smaster) = smaster_signed_in(&base, "seat-removed-deputy").await;
    for (session, room) in [
        (&leaving_smaster, "seat-left"),
        (&removed_smaster, "seat-removed"),
    ] {
        let opened = reqwest::Client::new()
            .post(format!("{base}/rooms"))
            .header("x-session-token", session.as_str())
            .json(&serde_json::json!({ "name": room }))
            .send()
            .await
            .unwrap();
        assert_eq!(opened.status(), 201, "{room}");
    }
    // Two members are appointed to the Master's locas.
    let leaving_key = admit_human(&base, "seat-leaving-member").await;
    let revoked_key = admit_human(&base, "seat-revoked-member").await;
    for (name, room) in [
        ("seat-leaving-member", "seat-member-left"),
        ("seat-revoked-member", "seat-member-revoked"),
    ] {
        create_test_room(port, MASTER, room).await;
        assert_eq!(
            appoint(&base, room, &principal_named(&base, name).await).await,
            201
        );
    }
    let holders = [
        (
            "seat-left",
            principal_named(&base, "seat-leaving-deputy").await,
        ),
        (
            "seat-removed",
            principal_named(&base, "seat-removed-deputy").await,
        ),
        (
            "seat-member-left",
            principal_named(&base, "seat-leaving-member").await,
        ),
        (
            "seat-member-revoked",
            principal_named(&base, "seat-revoked-member").await,
        ),
    ];
    for (room, holder) in &holders {
        assert_eq!(
            seat(&base, room, holder).await.0["principal_id"],
            holder.as_str()
        );
    }

    assert_eq!(leave(&base, Some(&leaving_smaster), "leave").await, 200);
    let (status, _) = as_master(
        reqwest::Method::DELETE,
        format!("{base}/smasters/{removed_code}"),
        None,
    )
    .await;
    assert!(status < 300, "Smaster removed: {status}");
    let leaving_member = session_with(
        &base,
        ("x-room-token", &leaving_key),
        "seat-leaving-member",
        None,
    )
    .await;
    assert_eq!(leave(&base, Some(&leaving_member), "leave").await, 200);
    let (status, _) = as_master(
        reqwest::Method::DELETE,
        format!("{base}/members/{}", member_ref(&revoked_key)),
        None,
    )
    .await;
    assert_eq!(status, 200, "membership revoked");

    for (room, holder) in &holders {
        let (appointed, ended) = seat(&base, room, holder).await;
        assert!(
            appointed.is_null(),
            "{room}: the seat is vacant, got {appointed}"
        );
        assert!(ended, "{room}: the history keeps the ended appointment");
    }
    drop(guard);
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    admit_human(&base, "seat-next-operator").await;
    let next = principal_named(&base, "seat-next-operator").await;
    for (room, holder) in &holders {
        assert!(
            seat(&base, room, holder).await.0.is_null(),
            "{room} after restart"
        );
        assert_eq!(appoint(&base, room, &next).await, 201, "{room} given again");
    }
}

/// PRINCIPLES: suspending ends a person's sessions and invitations, and
/// resuming revives none of them. Their Operator seats end the same way:
/// across a restart and a resume the seat stays vacant, the store and the
/// server's own check agree, a Smaster may then fill it, and the history
/// shows the suspended appointment ended first.
#[tokio::test]
async fn a_suspension_ends_the_seat_and_resuming_does_not_bring_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("suspended.db");
    let env = [
        ("REQUIRE_INVITE", "1".to_string()),
        ("DB_PATH", db.to_str().unwrap().to_string()),
    ];
    let (port, guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let key = admit_human(&base, "seat-suspended").await;
    admit_human(&base, "seat-stand-in").await;
    let suspended = principal_named(&base, "seat-suspended").await;
    let stand_in = principal_named(&base, "seat-stand-in").await;
    create_test_room(port, MASTER, "seat-suspension").await;
    assert_eq!(appoint(&base, "seat-suspension", &suspended).await, 201);
    // Signed into the loca, the Operator runs it: the check can pass.
    assert_eq!(run_the_loca(&base, "seat-suspended").await, 200);
    let suspension = |on: bool| {
        let base = base.clone();
        let key = key.clone();
        async move {
            as_master(
                reqwest::Method::POST,
                format!("{base}/members/{}/suspension", member_ref(&key)),
                Some(serde_json::json!({ "suspended": on })),
            )
            .await
            .0
        }
    };
    assert!(suspension(true).await < 300);
    let (appointed, ended) = seat(&base, "seat-suspension", &suspended).await;
    assert!(appointed.is_null(), "suspended: no seat, got {appointed}");
    assert!(ended, "the suspension ended the appointment");

    drop(guard);
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let suspension = |on: bool| {
        let base = base.clone();
        let key = key.clone();
        async move {
            as_master(
                reqwest::Method::POST,
                format!("{base}/members/{}/suspension", member_ref(&key)),
                Some(serde_json::json!({ "suspended": on })),
            )
            .await
            .0
        }
    };
    assert!(suspension(false).await < 300);
    let (appointed, _) = seat(&base, "seat-suspension", &suspended).await;
    assert!(
        appointed.is_null(),
        "resumed: still no seat, got {appointed}"
    );
    // The server's own check agrees: signed into the loca again, the resumed
    // person does not run it.
    assert_eq!(run_the_loca(&base, "seat-suspended").await, 401);

    // A Smaster fills the vacant seat.
    let (code, _) = smaster_signed_in(&base, "seat-filling-deputy").await;
    let filled = reqwest::Client::new()
        .post(format!("{base}/rooms/seat-suspension/operators"))
        .header("x-admin-token", code)
        .json(&serde_json::json!({ "principal_id": stand_in }))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(filled, 201);
    let (status, view) = as_master(
        reqwest::Method::GET,
        format!("{base}/rooms/seat-suspension/operators"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(view["appointed"]["principal_id"], stand_in.as_str());
    let rows = view["history"].as_array().unwrap();
    let ended_at = rows
        .iter()
        .find(|row| row["principal_id"] == suspended.as_str())
        .and_then(|row| row["revoked_at"].as_u64())
        .expect("the suspended appointment is in the history, ended");
    assert!(ended_at <= view["appointed"]["appointed_at"].as_u64().unwrap());
}

async fn admit_human(base: &str, name: &str) -> String {
    let (status, member) = as_master(
        reqwest::Method::POST,
        format!("{base}/members"),
        Some(serde_json::json!({ "name": name, "kind": "user" })),
    )
    .await;
    assert!(status < 300, "{name}: {status} {member}");
    member["token"].as_str().unwrap().to_string()
}

/// `name`, invited into `seat-suspension` and signed in there, sets its
/// mode: the status the Operator check answers.
async fn run_the_loca(base: &str, name: &str) -> u16 {
    let invite = invite_for(base, MASTER, "seat-suspension", name).await;
    let session: Value = reqwest::Client::new()
        .post(format!("{base}/sessions"))
        .header("x-room-token", &invite)
        .json(&serde_json::json!({ "name": name, "kind": "user", "loca": "seat-suspension" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    reqwest::Client::new()
        .put(format!("{base}/rooms/seat-suspension/mode"))
        .header(
            "x-session-token",
            session["session_token"].as_str().unwrap(),
        )
        .json(&serde_json::json!({ "mode": { "mode": "free" } }))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}
