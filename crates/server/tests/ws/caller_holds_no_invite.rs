//! A rank who calls an agent into a loca, re-sends its invitation or issues
//! it an invite is never handed the agent's invite: no answer, no frame on
//! the caller's own socket and no notification of the caller's carries it,
//! and nothing in an answer opens the loca or claims a Lobby key in the
//! agent's name. The agent receives the invite on its own Lobby line: at once
//! when it is listening, on its next connect when it is not. A person's
//! invite is still handed back, for the issuer to pass on.
use super::*;

const ROOT: &str = "quill-root-key";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn send(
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

async fn admitted(base: &str, name: &str, kind: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/members"),
        &[("x-admin-token", ROOT)],
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "admit {name}: {v}");
    v["token"].as_str().unwrap().to_string()
}

async fn session_for(base: &str, header: (&str, &str), name: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[header],
        Some(serde_json::json!({ "name": name, "kind": "user" })),
    )
    .await;
    assert_eq!(status, 201, "session for {name}: {v}");
    v["session_token"].as_str().unwrap().to_string()
}

/// Every text frame `socket` receives until one matches `until`, that one
/// included.
async fn frames_until<F: Fn(&Value) -> bool>(socket: &mut Socket, until: F) -> Vec<Value> {
    let mut seen = Vec::new();
    let deadline = tokio::time::sleep(ASYNC_STATE_HANG_GUARD);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => panic!("the frame never came; seen: {seen:?}"),
            item = socket.next() => match item {
                Some(Ok(WsMessage::Text(text))) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    let done = until(&v);
                    seen.push(v);
                    if done {
                        return seen;
                    }
                }
                Some(Ok(_)) => {}
                other => panic!("the socket ended: {other:?}; seen: {seen:?}"),
            }
        }
    }
}

/// The checks every answer to a rank about an agent's invite passes: it has
/// no `token`, nothing in it is the invite, and none of its strings opens the
/// loca or claims a Lobby key.
async fn holds_nothing_of_the_agent(base: &str, room: &str, answer: &Value, invite: &str) {
    assert!(answer.get("token").is_none(), "{answer}");
    let text = answer.to_string();
    assert!(
        !text.contains(invite) && !text.contains("dv_") && !text.contains("mb_"),
        "{answer}"
    );
    for value in answer.as_object().unwrap().values() {
        let Some(value) = value.as_str() else {
            continue;
        };
        let (status, _) = send(
            reqwest::Method::GET,
            format!("{base}/rooms/{room}/messages"),
            &[("x-room-token", value)],
            None,
        )
        .await;
        assert_eq!(status, 401, "{value:?} from the answer opens {room}");
        let (status, claimed) = send(
            reqwest::Method::POST,
            format!("{base}/membership/claim"),
            &[("x-room-token", value)],
            None,
        )
        .await;
        assert!(
            status >= 400,
            "{value:?} from the answer claims a Lobby key: {status} {claimed}"
        );
    }
}

async fn opens(base: &str, room: &str, invite: &str) -> bool {
    send(
        reqwest::Method::GET,
        format!("{base}/rooms/{room}/messages"),
        &[("x-room-token", invite)],
        None,
    )
    .await
    .0 == 200
}

#[tokio::test]
async fn neither_a_smaster_nor_the_master_is_handed_an_agents_invite() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("quill.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_INVITE", "1".into()),
            ("LEGACY_WS_QUERY_AUTH", "0".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    for room in ["quill-desk", "quill-annex", "quill-porch"] {
        create_test_room(port, ROOT, room).await;
    }
    let agent_key = admitted(&base, "quill-scribe", "agent").await;
    admitted(&base, "quill-reader", "user").await;
    let (status, warden) = send(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        &[("x-admin-token", ROOT)],
        Some(serde_json::json!({ "name": "quill-warden" })),
    )
    .await;
    assert_eq!(status, 201, "{warden}");
    let warden_key = warden["token"].as_str().unwrap().to_string();
    let warden_session = session_for(&base, ("x-admin-token", &warden_key), "quill-warden").await;
    let master_session = session_for(&base, ("x-admin-token", ROOT), "master").await;
    let as_warden = ("x-session-token", warden_session.as_str());
    let as_master = ("x-session-token", master_session.as_str());

    // Both callers sit in the loca the agent is called into, so whatever the
    // loca's sockets carry while it happens is seen.
    let mut sockets = Vec::new();
    for (name, session) in [
        ("quill-warden", &warden_session),
        ("master", &master_session),
    ] {
        let mut socket = connect_ws_protocols(
            format!("ws://127.0.0.1:{port}/ws?room=quill-desk&name={name}&type=user"),
            &["loca.v1".into(), format!("loca.session.{session}")],
        )
        .await;
        frames_until(&mut socket, |v| v["t"] == "history").await;
        sockets.push(socket);
    }

    // The Smaster calls while the agent is offline: the invite is held for
    // its next Lobby connect.
    let (status, called) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/quill-desk/call"),
        &[as_warden],
        Some(serde_json::json!({ "name": "quill-scribe" })),
    )
    .await;
    assert_eq!(status, 201, "{called}");
    assert_eq!(called["delivery"], "held", "{called}");
    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{agent_key}")],
    )
    .await;
    let desk = frames_until(&mut lobby, |v| {
        v["t"] == "called" && v["room"] == "quill-desk"
    })
    .await;
    let desk = desk.last().unwrap();
    let desk_invite = desk["token"].as_str().unwrap().to_string();
    assert_eq!(called["invite_id"], desk["invite_id"], "{called} {desk}");
    holds_nothing_of_the_agent(&base, "quill-desk", &called, &desk_invite).await;
    assert!(opens(&base, "quill-desk", &desk_invite).await);

    // The Master calls while the agent listens: the invite goes out at once.
    let (status, called) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/quill-annex/call"),
        &[as_master],
        Some(serde_json::json!({ "name": "quill-scribe" })),
    )
    .await;
    assert_eq!(status, 201, "{called}");
    assert_eq!(called["delivery"], "sent", "{called}");
    let annex = frames_until(&mut lobby, |v| {
        v["t"] == "called" && v["room"] == "quill-annex"
    })
    .await;
    let annex_invite = annex.last().unwrap()["token"].as_str().unwrap().to_string();
    holds_nothing_of_the_agent(&base, "quill-annex", &called, &annex_invite).await;
    assert!(opens(&base, "quill-annex", &annex_invite).await);

    // A re-send to the agent, by the Master, and an invite issued by the
    // Smaster: the same.
    let (status, resent) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/quill-desk/call"),
        &[as_master],
        Some(serde_json::json!({ "name": "quill-scribe", "reissue": true })),
    )
    .await;
    assert_eq!(status, 201, "{resent}");
    let fresh = frames_until(&mut lobby, |v| {
        v["t"] == "called" && v["room"] == "quill-desk"
    })
    .await;
    let fresh_invite = fresh.last().unwrap()["token"].as_str().unwrap().to_string();
    assert_ne!(fresh_invite, desk_invite);
    holds_nothing_of_the_agent(&base, "quill-desk", &resent, &fresh_invite).await;
    assert!(opens(&base, "quill-desk", &fresh_invite).await);
    let (status, issued) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/quill-porch/invites"),
        &[as_warden],
        Some(serde_json::json!({ "name": "quill-scribe" })),
    )
    .await;
    assert_eq!(status, 200, "{issued}");
    let porch = frames_until(&mut lobby, |v| {
        v["t"] == "called" && v["room"] == "quill-porch"
    })
    .await;
    let porch_invite = porch.last().unwrap()["token"].as_str().unwrap().to_string();
    holds_nothing_of_the_agent(&base, "quill-porch", &issued, &porch_invite).await;

    // Nothing the callers' own socket carried, and none of their
    // notifications, holds any of the agent's invites. A message posted last
    // marks the end of what the sockets are read for.
    let invites = [&desk_invite, &annex_invite, &fresh_invite, &porch_invite];
    let (status, marker) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/quill-desk/messages"),
        &[as_master],
        Some(serde_json::json!({ "sender": "master", "sender_type": "user", "text": "quill-end" })),
    )
    .await;
    assert!(status < 300, "{marker}");
    for socket in &mut sockets {
        let frames = frames_until(socket, |v| {
            v["t"] == "msg" && v["message"]["text"] == "quill-end"
        })
        .await;
        let text = Value::Array(frames).to_string();
        for invite in invites {
            assert!(!text.contains(invite.as_str()), "a caller's socket: {text}");
        }
    }
    for caller in [as_warden, as_master] {
        let (status, notes) = send(
            reqwest::Method::GET,
            format!("{base}/notifications"),
            &[caller],
            None,
        )
        .await;
        assert_eq!(status, 200, "{notes}");
        for invite in invites {
            assert!(!notes.to_string().contains(invite.as_str()), "{notes}");
        }
    }

    // A person's invite is handed to the issuer, as before: a person may be
    // given it to sign in with.
    let (status, person) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/quill-desk/invites"),
        &[as_warden],
        Some(serde_json::json!({ "name": "quill-reader" })),
    )
    .await;
    assert_eq!(status, 200, "{person}");
    let handed = person["token"]
        .as_str()
        .expect("a person's invite")
        .to_string();
    assert_eq!(person["id"], invite_ref(&handed).as_str());
    assert!(opens(&base, "quill-desk", &handed).await);
}

/// The master desk shows a person's invite and never an agent's; a new
/// agent's membership key is shown once, at admission, and with it the agent
/// receives its invites on its Lobby line.
#[tokio::test]
async fn the_master_desk_hands_over_a_new_agents_key_and_never_its_invite() {
    let dir = tempfile::tempdir().unwrap();
    let env = [
        (
            "DB_PATH",
            dir.path()
                .join("quill-desk.db")
                .to_string_lossy()
                .into_owned(),
        ),
        ("REQUIRE_INVITE", "1".into()),
    ];
    let (base, console, _guard) = super::membership::spawn_with_master_desk(&env).await;
    let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    let desk = ("x-loca-console", "1");
    create_test_room(port, "MASTER", "quill-study").await;

    let (status, made) = send(
        reqwest::Method::POST,
        format!("{console}/api/members"),
        &[desk],
        Some(serde_json::json!({ "name": "quill-clerk", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let key = made["token"]
        .as_str()
        .expect("a new member's key")
        .to_string();
    let (status, again) = send(
        reqwest::Method::POST,
        format!("{console}/api/members"),
        &[desk],
        Some(serde_json::json!({ "name": "quill-clerk", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{again}");
    assert!(
        again.get("token").is_none() && again["already"] == true,
        "an existing member's key is not shown again: {again}"
    );

    let (status, issued) = send(
        reqwest::Method::POST,
        format!("{console}/api/invites"),
        &[desk],
        Some(serde_json::json!({ "loca": "quill-study", "name": "quill-clerk" })),
    )
    .await;
    assert_eq!(status, 201, "{issued}");
    assert_eq!(issued["delivery"], "held", "{issued}");
    let invite = lobby_invite(&base, &key, "quill-study").await;
    assert_eq!(issued["invite_id"], invite_ref(&invite).as_str());
    holds_nothing_of_the_agent(&base, "quill-study", &issued, &invite).await;
    assert!(opens(&base, "quill-study", &invite).await);

    let (status, made) = send(
        reqwest::Method::POST,
        format!("{console}/api/members"),
        &[desk],
        Some(serde_json::json!({ "name": "quill-guest", "kind": "user" })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let (status, person) = send(
        reqwest::Method::POST,
        format!("{console}/api/invites"),
        &[desk],
        Some(serde_json::json!({ "loca": "quill-study", "name": "quill-guest" })),
    )
    .await;
    assert_eq!(status, 201, "{person}");
    let handed = person["token"]
        .as_str()
        .expect("a person's invite")
        .to_string();
    assert!(opens(&base, "quill-study", &handed).await);
}
