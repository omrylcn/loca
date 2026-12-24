//! A session taken for one loca, shown at a floor loca's socket door beside
//! that floor loca's own invite: the invite decides, as without a session.
//! A kit presented its one kept session at every loca; a floor loca refused
//! it as if it did not exist (404), so an agent's listener never got in
//! after a restart while its seat and invite were valid (2026-12-14).
use super::rank_restrictions::socket_door_with;
use super::*;

const MASTER: &str = "other-loca-session-master";

async fn as_master(method: reqwest::Method, base: &str, path: &str, body: Option<Value>) -> Value {
    let mut request = reqwest::Client::new()
        .request(method, format!("{base}{path}"))
        .header("x-admin-token", MASTER);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    let status = answer.status().as_u16();
    let text = answer.text().await.unwrap_or_default();
    assert!(status < 300, "{path}: {status} {text}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

/// One Building behind invite-only sessions: agent `dev` holds a session
/// taken for the Ground loca `ground`, and invites to `ground`, to a second
/// Ground loca `annex` and to the floor loca `upstairs` (floor `backend`,
/// where `dev` is a member).
struct World {
    port: u16,
    base: String,
    key: String,
    session: String,
    ground: String,
    annex: String,
    upstairs: String,
    _db: tempfile::TempDir,
    _server: Box<dyn std::any::Any>,
}

async fn invite(base: &str, key: &str, room: &str, name: &str) -> String {
    as_master(
        reqwest::Method::POST,
        base,
        &format!("/rooms/{room}/invites"),
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    lobby_invite(base, key, room).await
}

async fn agent(base: &str, name: &str) -> String {
    as_master(
        reqwest::Method::POST,
        base,
        "/members",
        Some(serde_json::json!({"name": name, "kind": "agent"})),
    )
    .await["token"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn principal(base: &str, name: &str) -> String {
    let profiles = as_master(reqwest::Method::GET, base, "/profiles", None).await;
    profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {profiles}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn world() -> World {
    let db = tempfile::tempdir().unwrap();
    let (port, server) = spawn_server_env(
        MASTER,
        &[
            (
                "DB_PATH",
                db.path().join("loca.db").to_str().unwrap().into(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let post = reqwest::Method::POST;
    let key = agent(&base, "dev").await;
    for name in ["ground", "annex"] {
        as_master(
            post.clone(),
            &base,
            "/rooms",
            Some(serde_json::json!({ "name": name })),
        )
        .await;
    }
    let ground = invite(&base, &key, "ground", "dev").await;
    let annex = invite(&base, &key, "annex", "dev").await;
    let session = reqwest::Client::new()
        .post(format!("{base}/sessions"))
        .header("x-room-token", &ground)
        .json(&serde_json::json!({"name": "dev", "kind": "agent", "loca": "ground"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["session_token"]
        .as_str()
        .unwrap()
        .to_string();
    let dev = principal(&base, "dev").await;
    let floor = as_master(
        post.clone(),
        &base,
        "/groups",
        Some(serde_json::json!({"name": "backend"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    as_master(
        reqwest::Method::PUT,
        &base,
        &format!("/groups/{floor}/members/{dev}"),
        None,
    )
    .await;
    as_master(
        post.clone(),
        &base,
        "/rooms",
        Some(serde_json::json!({"name": "upstairs", "group": floor})),
    )
    .await;
    let upstairs = invite(&base, &key, "upstairs", "dev").await;
    World {
        port,
        base,
        key,
        session,
        ground,
        annex,
        upstairs,
        _db: db,
        _server: Box::new(server),
    }
}

impl World {
    /// The socket door of `room` for `name`, with these credentials.
    async fn door(
        &self,
        room: &str,
        name: &str,
        invite: Option<&str>,
        session: Option<&str>,
    ) -> u16 {
        let mut credentials = Vec::new();
        if let Some(invite) = invite {
            credentials.push(format!("loca.room.{invite}"));
        }
        if let Some(session) = session {
            credentials.push(format!("loca.session.{session}"));
        }
        socket_door_with(self.port, &format!("room={room}&name={name}"), &credentials).await
    }
}

#[tokio::test]
async fn a_floor_locas_invite_opens_its_socket_whatever_session_came_with_it() {
    let w = world().await;
    // The ground loca's session beside the floor loca's own invite: in.
    assert_eq!(
        w.door("upstairs", "dev", Some(&w.upstairs), Some(&w.session))
            .await,
        101
    );
    // Without that invite the floor loca still does not exist for it,
    // and another loca's invite opens nothing here.
    assert_eq!(w.door("upstairs", "dev", None, Some(&w.session)).await, 404);
    assert_eq!(
        w.door("upstairs", "dev", Some(&w.ground), Some(&w.session))
            .await,
        404
    );
}

/// At a Ground loca the set-aside applies too: another Ground loca's
/// session beside this loca's own invite enters on the invite.
#[tokio::test]
async fn at_a_ground_loca_another_locas_session_beside_its_invite_enters() {
    let w = world().await;
    assert_eq!(
        w.door("annex", "dev", Some(&w.annex), Some(&w.session))
            .await,
        101
    );
}

/// An invalid session is answered first, whatever invite came with it.
#[tokio::test]
async fn an_ended_session_beside_a_good_invite_is_still_401() {
    let w = world().await;
    let ended = reqwest::Client::new()
        .delete(format!("{}/sessions", w.base))
        .header("x-session-token", &w.session)
        .send()
        .await
        .unwrap();
    assert_eq!(ended.status(), 204);
    assert_eq!(
        w.door("upstairs", "dev", Some(&w.upstairs), Some(&w.session))
            .await,
        401
    );
    assert_eq!(
        w.door("annex", "dev", Some(&w.annex), Some(&w.session))
            .await,
        401
    );
}

/// A token that is no invite sets nothing aside: the floor loca stays
/// unseen (404), never 401 or in.
#[tokio::test]
async fn a_made_up_invite_beside_another_locas_session_reveals_nothing() {
    let w = world().await;
    assert_eq!(
        w.door("upstairs", "dev", Some("not-an-invite"), Some(&w.session))
            .await,
        404
    );
}

/// A suspended agent's session is invalid (401) and its invite alone opens
/// nothing.
#[tokio::test]
async fn a_suspended_invite_holder_does_not_get_in_by_the_set_aside() {
    let w = world().await;
    let suspended = reqwest::Client::new()
        .post(format!(
            "{}/members/{}/suspension",
            w.base,
            member_ref(&w.key)
        ))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "suspended": true }))
        .send()
        .await
        .unwrap();
    assert!(suspended.status().is_success(), "{}", suspended.status());
    assert_eq!(
        w.door("upstairs", "dev", Some(&w.upstairs), Some(&w.session))
            .await,
        401
    );
    assert_ne!(
        w.door("upstairs", "dev", Some(&w.upstairs), None).await,
        101
    );
}

/// The invite decides who enters: another agent's session beside `dev`'s
/// invite does not let that agent in as `dev`, nor `dev` in as it.
#[tokio::test]
async fn another_agents_session_beside_an_invite_does_not_mix_identities() {
    let w = world().await;
    let other_key = agent(&w.base, "ops").await;
    let ops_ground = invite(&w.base, &other_key, "ground", "ops").await;
    let ops_session = reqwest::Client::new()
        .post(format!("{}/sessions", w.base))
        .header("x-room-token", &ops_ground)
        .json(&serde_json::json!({"name": "ops", "kind": "agent", "loca": "ground"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["session_token"]
        .as_str()
        .unwrap()
        .to_string();
    let enter = |name: &'static str| {
        let mut request = format!("ws://127.0.0.1:{}/ws?room=upstairs&name={name}", w.port)
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            HeaderValue::from_str(&format!(
                "loca.v1, loca.room.{}, loca.session.{ops_session}",
                w.upstairs
            ))
            .unwrap(),
        );
        tokio_tungstenite::connect_async(request)
    };
    let seated = || async {
        let mut members = Value::Null;
        for _ in 0..100 {
            members = as_master(
                reqwest::Method::GET,
                &w.base,
                "/rooms/upstairs/members",
                None,
            )
            .await;
            if members.to_string().contains("\"dev\"") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        members
    };
    // `dev`'s invite with `ops`'s session: in, as `dev` (the invite's). The
    // socket stays open until `dev` sits: one dropped at once can be seated
    // late by the server, after the next one, and take that one's seat.
    let (mut first, _) = enter("dev")
        .await
        .expect("the invite lets its own agent in");
    let members = seated().await;
    assert!(
        members.to_string().contains("\"dev\""),
        "dev never sat: {members}"
    );
    // Asking to be `ops` with `dev`'s invite: whoever sits is `dev`, the
    // invite's agent, never `ops` (not a member of the floor). The first
    // socket is told its seat was taken: the second sat on the same seat.
    let held = enter("ops").await;
    assert!(held.is_ok(), "the invite lets its own agent in");
    wait_for(&mut first, |v| v["t"] == "evicted").await;
    let members = seated().await;
    assert!(
        members.to_string().contains("\"dev\""),
        "dev left its seat: {members}"
    );
    assert!(
        !members.to_string().contains("\"ops\""),
        "ops sits in a floor loca it is no member of: {members}"
    );
}

/// Revoking the invite a set-aside socket entered on ends that socket.
#[tokio::test]
async fn revoking_the_invite_ends_a_socket_that_entered_by_the_set_aside() {
    let w = world().await;
    let mut request = format!("ws://127.0.0.1:{}/ws?room=upstairs&name=dev", w.port)
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&format!(
            "loca.v1, loca.room.{}, loca.session.{}",
            w.upstairs, w.session
        ))
        .unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let invites = as_master(
        reqwest::Method::GET,
        &w.base,
        "/rooms/upstairs/invites",
        None,
    )
    .await;
    let id = invites
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "dev")
        .unwrap_or_else(|| panic!("no dev invite in {invites}"))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let revoked = reqwest::Client::new()
        .delete(format!("{}/rooms/upstairs/invites/{id}", w.base))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap();
    assert!(revoked.status().is_success(), "{}", revoked.status());
    let ended = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match socket.next().await {
                None | Some(Err(_)) => return,
                Some(Ok(WsMessage::Close(_))) => return,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await;
    assert!(
        ended.is_ok(),
        "the socket stayed open after its invite was revoked"
    );
    // And the door no longer opens on it.
    assert_eq!(
        w.door("upstairs", "dev", Some(&w.upstairs), Some(&w.session))
            .await,
        404
    );
}

/// The coworker door still judges a socket that entered by the set-aside:
/// with the rules on, an agent whose coworker is not on the floor is held
/// out of the floor loca exactly as when it comes with its invite alone.
#[tokio::test]
async fn the_coworker_door_judges_a_set_aside_socket_like_an_invite_alone() {
    let w = world().await;
    // Before the rules: the set-aside opens the floor loca.
    assert_eq!(
        w.door("upstairs", "dev", Some(&w.upstairs), Some(&w.session))
            .await,
        101
    );
    as_master(
        reqwest::Method::POST,
        &w.base,
        "/members",
        Some(serde_json::json!({"name": "wren", "kind": "user"})),
    )
    .await;
    let dev = principal(&w.base, "dev").await;
    let wren = principal(&w.base, "wren").await;
    as_master(
        reqwest::Method::PUT,
        &w.base,
        &format!("/people/{dev}/coworker"),
        Some(serde_json::json!({ "principal_id": wren })),
    )
    .await;
    as_master(
        reqwest::Method::PUT,
        &w.base,
        "/building/settings",
        Some(serde_json::json!({ "coworker_rules": true })),
    )
    .await;
    let alone = w.door("upstairs", "dev", Some(&w.upstairs), None).await;
    let set_aside = w
        .door("upstairs", "dev", Some(&w.upstairs), Some(&w.session))
        .await;
    assert_ne!(alone, 101, "held by its coworker's floor");
    assert_eq!(set_aside, alone);
}

/// The set-aside session is gone for every later check of the socket, not
/// only the handshake: a live socket is judged again at every ping (about
/// 10 s) and frame, and kept the other loca's session it would be dropped
/// there, as before AUTH-27, only later.
#[tokio::test]
async fn a_set_aside_socket_stays_open_past_its_first_ping() {
    let w = world().await;
    let url = format!("ws://127.0.0.1:{}/ws?room=upstairs&name=dev", w.port);
    let mut socket = connect_ws_protocols(
        url,
        &[
            "loca.v1".into(),
            format!("loca.room.{}", w.upstairs),
            format!("loca.session.{}", w.session),
        ],
    )
    .await;
    let _ = wait_for(&mut socket, |v| v["t"] == "history").await;
    let mut pinged = false;
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(14);
    loop {
        match tokio::time::timeout_at(end, socket.next()).await {
            Err(_) => break,
            Ok(Some(Ok(WsMessage::Ping(_)))) => pinged = true,
            Ok(Some(Ok(WsMessage::Close(frame)))) => panic!("closed: {frame:?}"),
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => panic!("socket error: {error}"),
            Ok(None) => panic!("the socket ended"),
        }
    }
    assert!(pinged, "no ping came in 14 s");
}
