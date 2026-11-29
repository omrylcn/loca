//! Every door reads a ban the same way: under the name the caller's session
//! or invite gives, and for a Smaster's own key also under the name that key
//! proves, so a credential carried beside the key hides nothing. The Master
//! stands above every ban, and cannot be locked out of writing by one.
use super::moderation_kit::*;
use super::rank_restrictions::{read, smaster_with_key, socket_door_with};
use super::*;

/// A GET with several headers at once: its status and body.
async fn get_with(base: &str, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut request = reqwest::Client::new().get(format!("{base}{path}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

/// A JSON request: its status and body.
async fn call(
    base: &str,
    method: &str,
    path: &str,
    auth: (&str, &str),
    body: Value,
) -> (u16, Value) {
    let answer = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .header(auth.0, auth.1)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = answer.status().as_u16();
    let text = answer.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// The principal id of the person whose profile is named `name`.
async fn principal_of(base: &str, name: &str) -> String {
    let (_, profiles) = call(
        base,
        "GET",
        "/profiles",
        ("x-admin-token", ROOT),
        Value::Null,
    )
    .await;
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

/// A Smaster banned from a group loca, who belongs to the group, opens its
/// socket with their own key and somebody else's invite (into another loca)
/// beside it: the group's door is decided on the Smaster's principal, the
/// name on the invite, and the ban must still be seen.
#[tokio::test]
async fn a_smaster_banned_from_a_group_loca_stays_out_with_an_invite_beside_their_key() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (deputy_key, _deputy) = smaster_with_key(&base, "deputy").await;
    let _ayse = member(&base, "ayse").await;
    let ayse_invite = invite(&base, "desk", "ayse").await;
    let master = master(&base).await;
    let auth = ("x-session-token", master.as_str());
    let (status, group) = call(
        &base,
        "POST",
        "/groups",
        auth,
        serde_json::json!({"name": "ops"}),
    )
    .await;
    assert!(status < 300, "{status} {group}");
    let gid = group["id"].as_str().unwrap().to_string();
    for name in ["deputy", "ayse"] {
        let id = principal_of(&base, name).await;
        let (status, v) = call(
            &base,
            "PUT",
            &format!("/groups/{gid}/members/{id}"),
            auth,
            Value::Null,
        )
        .await;
        assert!(status < 300, "{name}: {status} {v}");
    }
    let (status, v) = call(
        &base,
        "POST",
        "/rooms",
        auth,
        serde_json::json!({"name": "ops-room", "group": gid}),
    )
    .await;
    assert_eq!(status, 201, "{v}");

    let both = [
        format!("loca.admin.{deputy_key}"),
        format!("loca.room.{ayse_invite}"),
    ];
    assert_eq!(socket_door_with(port, "room=ops-room", &both).await, 101);
    moderate(&base, "ops-room", "ban", "deputy").await;
    assert_eq!(socket_door_with(port, "room=ops-room", &both).await, 403);
    assert_eq!(
        socket_door_with(port, "room=ops-room", &[format!("loca.admin.{deputy_key}")]).await,
        403
    );
}

/// The same in an ordinary loca, over REST and the socket: the Smaster's key
/// with another member's invite beside it is refused as banned, while the
/// invite alone still opens the loca to its holder.
#[tokio::test]
async fn a_banned_smaster_with_an_invite_beside_their_key_stays_out() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (deputy_key, _deputy) = smaster_with_key(&base, "deputy").await;
    let _ayse = member(&base, "ayse").await;
    let ayse_invite = invite(&base, "desk", "ayse").await;
    moderate(&base, "desk", "ban", "deputy").await;

    let both = [
        ("x-admin-token", deputy_key.as_str()),
        ("x-room-token", ayse_invite.as_str()),
    ];
    assert_eq!(
        get_with(&base, "/rooms/desk/messages", &both).await,
        (403, "banned from this loca".to_string())
    );
    let sockets = [
        format!("loca.admin.{deputy_key}"),
        format!("loca.room.{ayse_invite}"),
    ];
    assert_eq!(socket_door_with(port, "room=desk", &sockets).await, 403);
    assert_eq!(
        get_with(
            &base,
            "/rooms/desk/messages",
            &[("x-room-token", &ayse_invite)]
        )
        .await
        .0,
        200
    );
}

/// A Smaster the Master banned from the Lobby gets there what a banned member
/// gets, by session, by key, and by key with an invite beside it; the unban
/// lets them back.
#[tokio::test]
async fn a_smaster_banned_from_the_lobby_stays_out_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (deputy_key, deputy) = smaster_with_key(&base, "deputy").await;
    let ayse = member(&base, "ayse").await;
    // Somebody banned nowhere, whose invite rides beside the key.
    let _can = member(&base, "can").await;
    let can_invite = invite(&base, "desk", "can").await;
    assert_eq!(
        read(&base, "lobby", ("x-session-token", &deputy)).await.0,
        200
    );
    moderate(&base, "lobby", "ban", "deputy").await;
    moderate(&base, "lobby", "ban", "ayse").await;

    let as_banned = read(&base, "lobby", ("x-session-token", &ayse.session)).await;
    assert!(as_banned.0 >= 400, "{as_banned:?}");
    assert_eq!(
        read(&base, "lobby", ("x-session-token", &deputy)).await,
        as_banned
    );
    assert_eq!(
        read(&base, "lobby", ("x-admin-token", &deputy_key)).await,
        as_banned
    );
    let both = [
        ("x-admin-token", deputy_key.as_str()),
        ("x-room-token", can_invite.as_str()),
    ];
    assert_eq!(
        get_with(&base, "/rooms/lobby/messages", &both).await,
        as_banned
    );
    assert_eq!(
        socket_door_with(port, "room=lobby", &[format!("loca.session.{deputy}")]).await,
        403
    );

    moderate(&base, "lobby", "unban", "deputy").await;
    assert_eq!(
        read(&base, "lobby", ("x-session-token", &deputy)).await.0,
        200
    );
}

/// On a server without an admin key everyone resolves to the Master, yet a
/// ban still keeps its name out: the Master's exemption needs a presented
/// credential.
#[tokio::test]
async fn a_ban_holds_on_a_server_without_an_admin_key() {
    let (port, _guard) = spawn_server_env("", &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let created = client
        .post(format!("{base}/rooms"))
        .json(&serde_json::json!({"name": "desk"}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let banned = client
        .post(format!("{base}/rooms/desk/moderate"))
        .json(&serde_json::json!({"action": "ban", "name": "ayse"}))
        .send()
        .await
        .unwrap();
    assert!(banned.status().is_success(), "{}", banned.status());

    assert_eq!(
        socket_door_with(port, "room=desk&name=ayse", &[]).await,
        403
    );
    assert_eq!(
        socket_door_with(port, "room=desk&name=bora", &[]).await,
        101
    );
    let session = |name: &'static str| {
        let client = client.clone();
        let base = base.clone();
        async move {
            let made: Value = client
                .post(format!("{base}/sessions"))
                .json(&serde_json::json!({"name": name, "kind": "user"}))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            made["session_token"].as_str().unwrap().to_string()
        }
    };
    let ayse = session("ayse").await;
    let bora = session("bora").await;
    assert_eq!(read(&base, "desk", ("x-session-token", &ayse)).await.0, 403);
    assert_eq!(read(&base, "desk", ("x-session-token", &bora)).await.0, 200);
}

/// A rename may neither leave a restricted name (as before) nor take one that
/// still carries a restriction: whoever took it would be restricted under
/// their own name, the Master included.
#[tokio::test]
async fn a_rank_cannot_rename_into_a_restricted_name() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let master = master(&base).await;
    let (_key, deputy) = smaster_with_key(&base, "deputy").await;
    moderate(&base, "desk", "ban", "ghost").await;
    moderate(&base, "desk", "mute", "shade").await;
    let refusal = Value::String(
        "a moderation restriction must be resolved before renaming this profile".into(),
    );
    for session in [&master, &deputy] {
        for name in ["ghost", "shade"] {
            let renamed = call(
                &base,
                "PUT",
                "/profile",
                ("x-session-token", session),
                serde_json::json!({"display_name": name}),
            )
            .await;
            assert_eq!(renamed, (403, refusal.clone()), "into {name}");
        }
    }
    let renamed = call(
        &base,
        "PUT",
        "/profile",
        ("x-session-token", &deputy),
        serde_json::json!({"display_name": "warden"}),
    )
    .await;
    assert_eq!(renamed.0, 200, "{renamed:?}");
}

/// A restriction row already on the Master's label (written by an older
/// server) does not stop the Master writing over the loca socket.
#[tokio::test]
async fn the_master_writes_over_the_socket_under_a_label_that_carries_a_ban() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (port, guard) = server(&dir, &[]).await;
        let base = format!("http://127.0.0.1:{port}");
        create_room(&base, "desk").await;
        moderate(&base, "desk", "ban", "ghost").await;
        moderate(&base, "desk", "mute", "ghost").await;
        drop(guard);
        wait_for_server_shutdown(port).await;
    }
    let connection = rusqlite::Connection::open(dir.path().join("moderation.db")).unwrap();
    connection
        .execute(
            "UPDATE principals SET display_name = 'ghost' WHERE building_role = 'master'",
            [],
        )
        .unwrap();
    drop(connection);

    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master(&base).await;
    let (_, whoami) = call(
        &base,
        "GET",
        "/whoami",
        ("x-session-token", &master),
        Value::Null,
    )
    .await;
    assert_eq!(whoami["name"], "ghost", "{whoami}");
    let mut m = seat(port, "desk", &master).await;
    send(
        &mut m,
        serde_json::json!({"t": "send", "text": "over the label"}),
    )
    .await;
    let said = next(&mut m, |v| {
        v["t"] == "msg" && v["message"]["text"] == "over the label"
    })
    .await;
    assert_eq!(said["message"]["sender"], "ghost");
}
