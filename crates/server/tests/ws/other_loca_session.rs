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

#[tokio::test]
async fn a_floor_locas_invite_opens_its_socket_whatever_session_came_with_it() {
    let db = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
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
    let key = as_master(
        post.clone(),
        &base,
        "/members",
        Some(serde_json::json!({"name": "dev", "kind": "agent"})),
    )
    .await["token"]
        .as_str()
        .unwrap()
        .to_string();
    // The agent's identity exists once it holds a session.
    as_master(
        post.clone(),
        &base,
        "/rooms",
        Some(serde_json::json!({"name": "ground"})),
    )
    .await;
    as_master(
        post.clone(),
        &base,
        "/rooms/ground/invites",
        Some(serde_json::json!({"name": "dev"})),
    )
    .await;
    let ground = lobby_invite(&base, &key, "ground").await;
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
    let profiles = as_master(reqwest::Method::GET, &base, "/profiles", None).await;
    let dev = profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == "dev")
        .unwrap_or_else(|| panic!("no dev in {profiles}"))["id"]
        .as_str()
        .unwrap()
        .to_string();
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
    as_master(
        post.clone(),
        &base,
        "/rooms/upstairs/invites",
        Some(serde_json::json!({"name": "dev"})),
    )
    .await;
    let upstairs = lobby_invite(&base, &key, "upstairs").await;

    // The ground loca's session beside the floor loca's own invite: in.
    assert_eq!(
        socket_door_with(
            port,
            "room=upstairs&name=dev",
            &[
                format!("loca.room.{upstairs}"),
                format!("loca.session.{session}")
            ],
        )
        .await,
        101
    );
    // Without that invite the floor loca still does not exist for it,
    // and another loca's invite opens nothing here.
    assert_eq!(
        socket_door_with(
            port,
            "room=upstairs&name=dev",
            &[format!("loca.session.{session}")]
        )
        .await,
        404
    );
    assert_eq!(
        socket_door_with(
            port,
            "room=upstairs&name=dev",
            &[
                format!("loca.room.{ground}"),
                format!("loca.session.{session}")
            ],
        )
        .await,
        404
    );
}
