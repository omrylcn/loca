//! What the moderation WebSocket tests share: a closed server, people, a
//! loca, its socket, and waiting for frames.
use super::*;

pub(super) const ROOT: &str = "moderation-master";

pub(super) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A member of the Building, by the session taken with their own key.
pub(super) struct Who {
    pub(super) session: String,
}

pub(super) async fn server(
    dir: &tempfile::TempDir,
    extra: &[(&str, String)],
) -> (u16, ServerGuard) {
    let mut env = vec![
        (
            "DB_PATH",
            dir.path()
                .join("moderation.db")
                .to_string_lossy()
                .into_owned(),
        ),
        ("REQUIRE_SESSIONS", "1".into()),
        // No open house: a loca's door is its invites.
        ("REQUIRE_INVITE", "1".into()),
    ];
    env.extend(extra.iter().cloned());
    spawn_server_env(ROOT, &env).await
}

pub(super) async fn post(
    base: &str,
    path: &str,
    auth: (&str, &str),
    body: Value,
) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}{path}"))
        .header(auth.0, auth.1)
        .json(&body)
        .send()
        .await
        .unwrap()
}

pub(super) async fn take_session(base: &str, auth: (&str, &str), name: &str) -> String {
    let session: Value = post(
        base,
        "/sessions",
        auth,
        serde_json::json!({"name": name, "kind": "user"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    session["session_token"].as_str().unwrap().into()
}

pub(super) async fn member(base: &str, name: &str) -> Who {
    let admitted: Value = post(
        base,
        "/members",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name, "kind": "user"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let key = admitted["token"].as_str().unwrap().to_string();
    let session = take_session(base, ("x-room-token", &key), name).await;
    Who { session }
}

pub(super) async fn master(base: &str) -> String {
    take_session(base, ("x-admin-token", ROOT), "master").await
}

/// A loca opened by the Master.
pub(super) async fn create_room(base: &str, room: &str) {
    let created = post(
        base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": room, "extensions": ["notes"]}),
    )
    .await;
    assert_eq!(created.status(), 201, "create {room}");
}

/// Invite `name` into `room`; returns the invite.
pub(super) async fn invite(base: &str, room: &str, name: &str) -> String {
    let invited: Value = post(
        base,
        &format!("/rooms/{room}/invites"),
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    invited["token"].as_str().unwrap().into()
}

/// A seat in `room`: a loca socket that is not watching from the door.
pub(super) async fn seat(port: u16, room: &str, session: &str) -> Socket {
    let mut ws = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/ws?room={room}"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    wait_for(&mut ws, |v| v["t"] == "history").await;
    ws
}

/// The next frame that satisfies `pred`; others are passed over.
pub(super) async fn next(ws: &mut Socket, pred: impl Fn(&Value) -> bool) -> Value {
    // An upper bound for a stuck test under a loaded runner, not a budget.
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match ws.next().await.expect("socket closed").unwrap() {
                WsMessage::Text(text) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    if pred(&v) {
                        return v;
                    }
                }
                WsMessage::Ping(data) => ws.send(WsMessage::Pong(data)).await.unwrap(),
                WsMessage::Close(_) => panic!("socket closed"),
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("frame timeout"))
}

/// No frame satisfying `pred` within `ms`.
pub(super) async fn none_within(ws: &mut Socket, ms: u64, pred: impl Fn(&Value) -> bool) {
    let found = tokio::time::timeout(Duration::from_millis(ms), async {
        loop {
            match ws.next().await {
                Some(Ok(WsMessage::Text(text))) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    if pred(&v) {
                        return v;
                    }
                }
                Some(Ok(_)) => {}
                None | Some(Err(_)) => std::future::pending::<()>().await,
            }
        }
    })
    .await;
    assert!(found.is_err(), "unexpected frame {found:?}");
}

pub(super) async fn send(ws: &mut Socket, v: Value) {
    ws.send(WsMessage::Text(v.to_string().into()))
        .await
        .unwrap();
}

/// A server whose doors are open: no invite is needed (no `REQUIRE_INVITE`).
pub(super) async fn open_server(dir: &tempfile::TempDir) -> (u16, ServerGuard) {
    server(dir, &[("REQUIRE_INVITE", "0".into())]).await
}

pub(super) async fn moderate(base: &str, room: &str, action: &str, name: &str) {
    let done = post(
        base,
        &format!("/rooms/{room}/moderate"),
        ("x-admin-token", ROOT),
        serde_json::json!({"action": action, "name": name}),
    )
    .await;
    assert!(
        done.status().is_success(),
        "{action} {name}: {}",
        done.status()
    );
}

/// The principal id of the person whose profile is named `name`.
pub(super) async fn principal_of(base: &str, name: &str) -> String {
    let profiles: Value = reqwest::Client::new()
        .get(format!("{base}/profiles"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == name)
        .unwrap_or_else(|| panic!("no profile named {name}: {profiles}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}
