//! The caretaker is an identity, not a name (AUTH-26). The configured name
//! (`LOCA_CARETAKERS`) binds the first agent that wears it, once; after that
//! only that principal is the caretaker. A new identity that takes the same
//! name after a revoke, or a session that only says the name, gains nothing.

use super::*;

const MASTER: &str = "ct-master-key";
const BUILDING: &str = "ct-building-key";

async fn call(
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

async fn admit(base: &str, name: &str, kind: &str) -> (u16, Value) {
    call(
        reqwest::Method::POST,
        format!("{base}/members"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await
}

async fn admit_agent(base: &str, name: &str) -> String {
    let (status, v) = admit(base, name, "agent").await;
    assert!(status < 300, "admit {name}: {status} {v}");
    v["token"].as_str().unwrap().to_string()
}

async fn member_id(base: &str, name: &str) -> String {
    let (_, rows) = call(
        reqwest::Method::GET,
        format!("{base}/members"),
        &[("x-admin-token", MASTER)],
        None,
    )
    .await;
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no member {name}: {rows}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn residents(base: &str, key: &str) -> u16 {
    call(
        reqwest::Method::GET,
        format!("{base}/care/residents"),
        &[("x-room-token", key)],
        None,
    )
    .await
    .0
}

async fn care_memory(base: &str, key: &str) -> u16 {
    call(
        reqwest::Method::GET,
        format!("{base}/care/memory"),
        &[("x-room-token", key)],
        None,
    )
    .await
    .0
}

async fn notify_agents(base: &str, key: &str) -> u16 {
    call(
        reqwest::Method::POST,
        format!("{base}/notifications"),
        &[("x-room-token", key)],
        Some(serde_json::json!({
            "title": "update your kit",
            "body": "",
            "audience": { "agents": true },
        })),
    )
    .await
    .0
}

async fn call_into_care(base: &str, name: &str) -> u16 {
    call(
        reqwest::Method::POST,
        format!("{base}/rooms/iye/call"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": name })),
    )
    .await
    .0
}

async fn answer(base: &str, key: &str, signal_id: &str) -> u16 {
    call(
        reqwest::Method::POST,
        format!("{base}/care/summons/{signal_id}/reply"),
        &[("x-room-token", key)],
        Some(serde_json::json!({ "text": "it is me" })),
    )
    .await
    .0
}

async fn caretaker_names(base: &str) -> Value {
    call(reqwest::Method::GET, format!("{base}/health"), &[], None)
        .await
        .1["loca_agents"]
        .clone()
}

fn care_env(db: String) -> Vec<(&'static str, String)> {
    vec![
        ("DB_PATH", db),
        ("ROOM_TOKEN", BUILDING.into()),
        ("LOCA_AGENT_ROOM", "iye".into()),
        ("RESERVED_LOCA", "iye".into()),
        ("LOCA_CARETAKERS", "loca-care".into()),
    ]
}

/// Revoke the caretaker, admit a new agent under the same name: the new one
/// is not the caretaker. It gets no Care invite, no `/care/*` view, no right
/// to notify, and cannot answer a summons made to the one before it.
#[tokio::test]
async fn a_new_identity_under_a_revoked_caretakers_name_is_not_the_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ct.db").to_string_lossy().to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");

    let first = admit_agent(&base, "loca-care").await;
    assert_eq!(residents(&base, &first).await, 200);
    assert_eq!(care_memory(&base, &first).await, 200);
    let called = call_into_care(&base, "loca-care").await;
    assert!((200..300).contains(&called), "{called}");
    assert_eq!(
        caretaker_names(&base).await,
        serde_json::json!(["loca-care"])
    );

    // A summons made to the first caretaker, waiting when it is revoked.
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": "kll" })),
    )
    .await;
    assert!(status < 300);
    let (status, summons) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/kll/messages"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({
            "sender": "visitor", "sender_type": "user",
            "text": "@loca-care is anyone there?"
        })),
    )
    .await;
    assert!(status < 300, "{summons}");
    let signal_id = format!("summon:kll:{}:loca-care", summons["id"].as_u64().unwrap());

    let id = member_id(&base, "loca-care").await;
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/members/{id}"),
        &[("x-admin-token", MASTER)],
        None,
    )
    .await;
    assert!(status < 300, "revoke: {status}");
    assert_eq!(
        residents(&base, &first).await,
        401,
        "the revoked key is dead"
    );

    // Someone else takes the name.
    let second = admit_agent(&base, "loca-care").await;
    assert_ne!(member_id(&base, "loca-care").await, id);
    assert_eq!(residents(&base, &second).await, 403, "/care/residents");
    assert_eq!(care_memory(&base, &second).await, 403, "/care/memory");
    assert_eq!(
        notify_agents(&base, &second).await,
        403,
        "the right to notify"
    );
    assert_eq!(
        call_into_care(&base, "loca-care").await,
        403,
        "the Care invite"
    );
    assert_eq!(
        answer(&base, &second, &signal_id).await,
        403,
        "the pending summons"
    );
    // Clients no longer show anyone as the caretaker.
    assert_eq!(caretaker_names(&base).await, serde_json::json!([]));
}

/// A session taken with the building key under the caretaker's name is a
/// label, not the caretaker.
#[tokio::test]
async fn a_building_key_session_named_like_the_caretaker_is_not_the_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ct-bk.db").to_string_lossy().to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let _real = admit_agent(&base, "loca-care").await;

    let (status, session) = call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[("x-room-token", BUILDING)],
        Some(serde_json::json!({ "name": "loca-care", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let token = session["session_token"].as_str().unwrap();
    let (status, _) = call(
        reqwest::Method::GET,
        format!("{base}/care/residents"),
        &[("x-session-token", token)],
        None,
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = call(
        reqwest::Method::GET,
        format!("{base}/care/memory"),
        &[("x-session-token", token)],
        None,
    )
    .await;
    assert_eq!(status, 403);
}

/// The binding survives a restart, and a restart after a revoke does not
/// hand the name to whoever wears it now.
#[tokio::test]
async fn the_binding_outlives_a_restart_and_a_restart_does_not_rebind_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("ct-restart.db")
        .to_string_lossy()
        .to_string();
    let (port, guard) = spawn_server_env(MASTER, &care_env(db.clone())).await;
    let base = format!("http://127.0.0.1:{port}");
    let first = admit_agent(&base, "loca-care").await;
    drop(guard);

    let (port, guard) = spawn_server_env(MASTER, &care_env(db.clone())).await;
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(
        residents(&base, &first).await,
        200,
        "still bound after a restart"
    );
    let id = member_id(&base, "loca-care").await;
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/members/{id}"),
        &[("x-admin-token", MASTER)],
        None,
    )
    .await;
    assert!(status < 300);
    let second = admit_agent(&base, "loca-care").await;
    drop(guard);

    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(
        residents(&base, &second).await,
        403,
        "a restart binds nothing anew"
    );
    assert_eq!(call_into_care(&base, "loca-care").await, 403);
}

/// A person cannot be admitted under a caretaker's name: the caretaker is an
/// agent.
#[tokio::test]
async fn a_person_is_not_admitted_under_the_caretakers_name() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ct-kind.db").to_string_lossy().to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let (status, v) = admit(&base, "loca-care", "user").await;
    assert_eq!(status, 409, "{v}");
    let care = admit_agent(&base, "loca-care").await;
    assert_eq!(residents(&base, &care).await, 200);
}

/// Every caretaker route reads the caretaker with one resolver: a session
/// header that names no live session proves nobody, whatever key comes with
/// it, and the summons answer is no exception.
#[tokio::test]
async fn a_forged_session_header_beside_the_caretakers_key_proves_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("ct-forged.db")
        .to_string_lossy()
        .to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let care = admit_agent(&base, "loca-care").await;
    let forged = [
        ("x-room-token", care.as_str()),
        ("x-session-token", "st_forged"),
    ];
    let (status, _) = call(
        reqwest::Method::GET,
        format!("{base}/care/residents"),
        &forged,
        None,
    )
    .await;
    assert_eq!(status, 401, "/care/residents");
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/care/summons/summon:kll:1:loca-care/reply"),
        &forged,
        Some(serde_json::json!({ "text": "hello" })),
    )
    .await;
    assert_eq!(status, 401, "a summons answer");
    // The key alone is the caretaker: no such summons, but past the door.
    assert_eq!(answer(&base, &care, "summon:kll:1:loca-care").await, 404);
}

/// A caretaker's summons is acknowledged and claimed by the caretaker's
/// identity alone: the Master saying `by: loca-care` does neither.
#[tokio::test]
async fn only_the_caretakers_identity_acks_and_claims_its_summons() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ct-ack.db").to_string_lossy().to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let care = admit_agent(&base, "loca-care").await;
    let called = call_into_care(&base, "loca-care").await;
    assert!((200..300).contains(&called), "{called}");
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": "kll" })),
    )
    .await;
    assert!(status < 300);
    let (status, summons) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/kll/messages"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({
            "sender": "visitor", "sender_type": "user",
            "text": "@loca-care who runs this loca?"
        })),
    )
    .await;
    assert!(status < 300, "{summons}");
    let id = summons["id"].as_u64().unwrap();
    let signal = format!("summon:kll:{id}:loca-care");
    let attention = format!("attention:kll:summon:{id}:loca-care");
    let ack = |headers: Vec<(&'static str, String)>| {
        let base = base.clone();
        let signal = signal.clone();
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            call(
                reqwest::Method::POST,
                format!("{base}/rooms/iye/care/{signal}/ack"),
                &headers,
                Some(serde_json::json!({ "by": "loca-care" })),
            )
            .await
            .0
        }
    };
    let claim = |headers: Vec<(&'static str, String)>| {
        let base = base.clone();
        let attention = attention.clone();
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            call(
                reqwest::Method::POST,
                format!("{base}/rooms/kll/attentions/{attention}/claim"),
                &headers,
                Some(serde_json::json!({ "by": "loca-care" })),
            )
            .await
            .0
        }
    };

    let master = vec![("x-admin-token", MASTER.to_string())];
    assert_eq!(
        ack(master.clone()).await,
        404,
        "the Master acks nothing by a name"
    );
    assert_eq!(
        claim(master).await,
        403,
        "the Master claims nothing by a name"
    );

    let (status, session) = call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[("x-room-token", care.as_str())],
        Some(serde_json::json!({ "name": "loca-care", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let own = vec![(
        "x-session-token",
        session["session_token"].as_str().unwrap().to_string(),
    )];
    assert_eq!(ack(own.clone()).await, 204, "the caretaker acks");
    assert_eq!(claim(own).await, 200, "the caretaker claims");
}

/// `/health` names one caretaker in `loca_agent`: a bound, live one when
/// there is one, before a configured name still waiting for its agent.
#[tokio::test]
async fn health_names_a_bound_caretaker_first() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("ct-health.db")
        .to_string_lossy()
        .to_string();
    let mut env = care_env(db);
    env.retain(|(key, _)| *key != "LOCA_CARETAKERS");
    env.push(("LOCA_CARETAKERS", "aaa-care,loca-care".into()));
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, health) = call(reqwest::Method::GET, format!("{base}/health"), &[], None).await;
    assert_eq!(
        health["loca_agent"], "aaa-care",
        "nobody bound yet: {health}"
    );
    admit_agent(&base, "loca-care").await;
    let (_, health) = call(reqwest::Method::GET, format!("{base}/health"), &[], None).await;
    assert_eq!(health["loca_agent"], "loca-care", "{health}");
    assert_eq!(
        health["loca_agents"],
        serde_json::json!(["aaa-care", "loca-care"])
    );
}

/// The invite a Lobby `called` frame hands this agent for `room`.
async fn invite_from<S>(socket: &mut S, room: &str) -> String
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let deadline = tokio::time::sleep(ASYNC_STATE_HANG_GUARD);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => panic!("no called frame for {room}"),
            item = socket.next() => match item {
                Some(Ok(WsMessage::Text(text))) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    if v["t"] == "called" && v["room"] == room {
                        return v["token"].as_str().unwrap().to_string();
                    }
                }
                Some(Ok(_)) => {}
                other => panic!("lobby ended: {other:?}"),
            }
        }
    }
}

/// An invite alone never acts outside its own loca. The caretaker's Care
/// invite acknowledges, claims and resolves what was delivered to it in
/// Care; it does not answer a summons, which writes into another loca: that
/// takes the caretaker's own key or session.
#[tokio::test]
async fn a_care_invite_acts_in_care_but_never_answers_into_another_loca() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("ct-invite.db")
        .to_string_lossy()
        .to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let key = admit_agent(&base, "loca-care").await;
    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{key}")],
    )
    .await;
    let called = call_into_care(&base, "loca-care").await;
    assert!((200..300).contains(&called), "{called}");
    let invite = invite_from(&mut lobby, "iye").await;
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": "kll" })),
    )
    .await;
    assert!(status < 300);
    let summon = |n: u32| {
        let base = base.clone();
        async move {
            let (status, message) = call(
                reqwest::Method::POST,
                format!("{base}/rooms/kll/messages"),
                &[("x-admin-token", MASTER)],
                Some(serde_json::json!({
                    "sender": "visitor", "sender_type": "user",
                    "text": format!("@loca-care question {n}")
                })),
            )
            .await;
            assert!(status < 300, "{message}");
            let id = message["id"].as_u64().unwrap();
            (
                format!("summon:kll:{id}:loca-care"),
                format!("attention:kll:summon:{id}:loca-care"),
            )
        }
    };
    let post = |path: String, token: String| {
        let base = base.clone();
        async move {
            call(
                reqwest::Method::POST,
                format!("{base}{path}"),
                &[("x-room-token", token.as_str())],
                Some(serde_json::json!({ "by": "loca-care", "text": "an answer" })),
            )
            .await
            .0
        }
    };

    let (signal, attention) = summon(1).await;
    assert_eq!(
        post(format!("/rooms/iye/care/{signal}/ack"), invite.clone()).await,
        204,
        "ack with the Care invite"
    );
    assert_eq!(
        post(
            format!("/rooms/kll/attentions/{attention}/claim"),
            invite.clone()
        )
        .await,
        200,
        "claim with the Care invite"
    );
    assert_eq!(
        post(
            format!("/rooms/kll/attentions/{attention}/resolve"),
            invite.clone()
        )
        .await,
        200,
        "resolve with the Care invite"
    );

    let (signal, _) = summon(2).await;
    assert_eq!(
        post(format!("/care/summons/{signal}/reply"), invite.clone()).await,
        403,
        "the Care invite does not answer into kll"
    );
    assert_eq!(
        post(format!("/care/summons/{signal}/reply"), key.clone()).await,
        201,
        "the caretaker's own key does"
    );
}

/// An invite never writes a message into another loca, not even through a
/// session minted from it: a session taken with the Care invite does not
/// answer a summons; the caretaker's membership key does.
#[tokio::test]
async fn a_session_minted_from_the_care_invite_does_not_answer_into_another_loca() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("ct-invite-session.db")
        .to_string_lossy()
        .to_string();
    let (port, _guard) = spawn_server_env(MASTER, &care_env(db)).await;
    let base = format!("http://127.0.0.1:{port}");
    let key = admit_agent(&base, "loca-care").await;
    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{key}")],
    )
    .await;
    let called = call_into_care(&base, "loca-care").await;
    assert!((200..300).contains(&called), "{called}");
    let invite = invite_from(&mut lobby, "iye").await;
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": "kll" })),
    )
    .await;
    assert!(status < 300);
    let (status, session) = call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[("x-room-token", invite.as_str())],
        Some(serde_json::json!({ "name": "loca-care", "kind": "agent" })),
    )
    .await;
    assert!(status < 300, "{status} {session}");
    let session = session["session_token"].as_str().unwrap().to_string();
    let (status, message) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/kll/messages"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({
            "sender": "visitor", "sender_type": "user",
            "text": "@loca-care are you there?"
        })),
    )
    .await;
    assert!(status < 300, "{message}");
    let signal = format!("summon:kll:{}:loca-care", message["id"].as_u64().unwrap());
    let reply = |headers: Vec<(&'static str, String)>| {
        let base = base.clone();
        let signal = signal.clone();
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            call(
                reqwest::Method::POST,
                format!("{base}/care/summons/{signal}/reply"),
                &headers,
                Some(serde_json::json!({ "text": "here" })),
            )
            .await
            .0
        }
    };
    assert_eq!(
        reply(vec![("x-session-token", session.clone())]).await,
        403,
        "a session minted from the Care invite"
    );
    assert_eq!(
        reply(vec![("x-room-token", invite), ("x-session-token", session)]).await,
        403,
        "the Care invite with its session"
    );
    assert_eq!(
        reply(vec![("x-room-token", key)]).await,
        201,
        "the caretaker's key"
    );
}
