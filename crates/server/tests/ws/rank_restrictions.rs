//! A ban or mute the Master puts on a Smaster holds: rank is not an
//! exemption, only the Master stands above the loca's restrictions
//! (PRINCIPLES "Smaster": where it conflicts with the Master, the Master
//! wins). The other ranks' limits on restricting are unchanged.
use super::moderation_kit::*;
use super::*;

/// A Smaster's own key and a session taken with it.
pub(super) async fn smaster_with_key(base: &str, name: &str) -> (String, String) {
    let made: Value = post(
        base,
        "/smasters",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let key = made["token"].as_str().unwrap().to_string();
    let session = take_session(base, ("x-admin-token", &key), name).await;
    (key, session)
}

/// What the loca socket's door answers `session`: 101 when it upgrades.
async fn socket_door(port: u16, room: &str, session: &str) -> u16 {
    socket_door_with(
        port,
        &format!("room={room}"),
        &[format!("loca.session.{session}")],
    )
    .await
}

/// What the loca socket's door answers these credentials (subprotocols) and
/// query: 101 when it upgrades.
pub(super) async fn socket_door_with(port: u16, query: &str, credentials: &[String]) -> u16 {
    let mut request = format!("ws://127.0.0.1:{port}/ws?{query}")
        .into_client_request()
        .unwrap();
    let mut protocols = vec!["loca.v1".to_string()];
    protocols.extend(credentials.iter().cloned());
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&protocols.join(", ")).unwrap(),
    );
    match tokio_tungstenite::connect_async(request).await {
        Ok(_) => 101,
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(other) => panic!("socket door: {other}"),
    }
}

/// A REST read of the loca's history: its status and body.
pub(super) async fn read(base: &str, room: &str, auth: (&str, &str)) -> (u16, String) {
    let answer = reqwest::Client::new()
        .get(format!("{base}/rooms/{room}/messages"))
        .header(auth.0, auth.1)
        .send()
        .await
        .unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

/// A REST post to the loca: its status and body.
pub(super) async fn say(
    base: &str,
    room: &str,
    auth: (&str, &str),
    sender: &str,
    text: &str,
) -> (u16, String) {
    let answer = post(
        base,
        &format!("/rooms/{room}/messages"),
        auth,
        serde_json::json!({"sender": sender, "sender_type": "user", "text": text}),
    )
    .await;
    (answer.status().as_u16(), answer.text().await.unwrap())
}

/// A moderation act by someone other than the Master: its status.
async fn moderate_as(base: &str, room: &str, auth: (&str, &str), action: &str, name: &str) -> u16 {
    post(
        base,
        &format!("/rooms/{room}/moderate"),
        auth,
        serde_json::json!({"action": action, "name": name}),
    )
    .await
    .status()
    .as_u16()
}

/// The socket ends (a close frame, or the stream simply stops).
async fn ends(ws: &mut Socket) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(WsMessage::Close(_))) => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .expect("the socket stayed open");
}

#[tokio::test]
async fn a_ban_the_master_puts_on_a_smaster_holds_until_lifted() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (deputy_key, deputy) = smaster_with_key(&base, "deputy").await;
    let ayse = member(&base, "ayse").await;
    invite(&base, "desk", "ayse").await;
    let mut d = seat(port, "desk", &deputy).await;
    assert_eq!(
        read(&base, "desk", ("x-session-token", &deputy)).await.0,
        200
    );

    moderate(&base, "desk", "ban", "deputy").await;
    moderate(&base, "desk", "ban", "ayse").await;
    let kicked = next(&mut d, |v| v["t"] == "kicked").await;
    assert_eq!(kicked["banned"], true);
    ends(&mut d).await;

    // The door answers the Smaster as it answers any banned person, by
    // session and by the Smaster's own key alike.
    assert_eq!(socket_door(port, "desk", &deputy).await, 403);
    assert_eq!(socket_door(port, "desk", &ayse.session).await, 403);
    let as_banned = read(&base, "desk", ("x-session-token", &ayse.session)).await;
    assert_eq!(as_banned.0, 403);
    assert_eq!(
        read(&base, "desk", ("x-session-token", &deputy)).await,
        as_banned
    );
    assert_eq!(
        read(&base, "desk", ("x-admin-token", &deputy_key)).await,
        as_banned
    );
    let posted = say(&base, "desk", ("x-session-token", &deputy), "deputy", "hi").await;
    assert_eq!(posted, as_banned);
    let posted = say(
        &base,
        "desk",
        ("x-admin-token", &deputy_key),
        "deputy",
        "hi",
    )
    .await;
    assert_eq!(posted, as_banned);
    // Nor can the Smaster lift the Master's ban on themselves.
    assert_eq!(
        moderate_as(
            &base,
            "desk",
            ("x-session-token", &deputy),
            "unban",
            "deputy"
        )
        .await,
        403
    );

    moderate(&base, "desk", "unban", "deputy").await;
    let mut d = seat(port, "desk", &deputy).await;
    assert_eq!(
        read(&base, "desk", ("x-session-token", &deputy)).await.0,
        200
    );
    assert_eq!(
        read(&base, "desk", ("x-admin-token", &deputy_key)).await.0,
        200
    );
    let posted = say(
        &base,
        "desk",
        ("x-session-token", &deputy),
        "deputy",
        "back",
    )
    .await;
    assert_eq!(posted.0, 201, "{}", posted.1);
    send(
        &mut d,
        serde_json::json!({"t": "send", "text": "back over the socket"}),
    )
    .await;
    next(&mut d, |v| {
        v["t"] == "msg" && v["message"]["text"] == "back over the socket"
    })
    .await;
    // Ayse is still out: lifting one ban lifts no other.
    assert_eq!(socket_door(port, "desk", &ayse.session).await, 403);
}

#[tokio::test]
async fn a_mute_the_master_puts_on_a_smaster_holds_until_lifted() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (_deputy_key, deputy) = smaster_with_key(&base, "deputy").await;
    let ayse = member(&base, "ayse").await;
    invite(&base, "desk", "ayse").await;
    let master = master(&base).await;
    let mut m = seat(port, "desk", &master).await;
    let mut d = seat(port, "desk", &deputy).await;

    moderate(&base, "desk", "mute", "deputy").await;
    moderate(&base, "desk", "mute", "ayse").await;
    // Muted, the Smaster still reads: a mute stops writing only.
    assert_eq!(
        read(&base, "desk", ("x-session-token", &deputy)).await.0,
        200
    );
    send(
        &mut d,
        serde_json::json!({"t": "send", "text": "over the mute"}),
    )
    .await;
    none_within(&mut m, 800, |v| {
        v["t"] == "msg" && v["message"]["text"] == "over the mute"
    })
    .await;
    let as_muted = say(
        &base,
        "desk",
        ("x-session-token", &ayse.session),
        "ayse",
        "hi",
    )
    .await;
    assert_eq!(as_muted.0, 403);
    let posted = say(&base, "desk", ("x-session-token", &deputy), "deputy", "hi").await;
    assert_eq!(posted, as_muted);
    assert_eq!(
        moderate_as(
            &base,
            "desk",
            ("x-session-token", &deputy),
            "unmute",
            "deputy"
        )
        .await,
        403
    );

    moderate(&base, "desk", "unmute", "deputy").await;
    send(
        &mut d,
        serde_json::json!({"t": "send", "text": "heard again"}),
    )
    .await;
    next(&mut m, |v| {
        v["t"] == "msg" && v["message"]["text"] == "heard again"
    })
    .await;
    let posted = say(
        &base,
        "desk",
        ("x-session-token", &deputy),
        "deputy",
        "and here",
    )
    .await;
    assert_eq!(posted.0, 201, "{}", posted.1);
    let still = say(
        &base,
        "desk",
        ("x-session-token", &ayse.session),
        "ayse",
        "hi",
    )
    .await;
    assert_eq!(still, as_muted);
}

/// Who may restrict whom is unchanged: nobody restricts the Master (whose
/// profile is named `Master`), a Smaster does not restrict another Smaster,
/// and a loca's Operator still bans an ordinary member.
#[tokio::test]
async fn who_may_restrict_whom_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    // An open house: Ayse sits by membership, so no invite a higher rank
    // issued stands between the Operator and the ban.
    let (port, _guard) = open_server(&dir).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (_k1, deputy) = smaster_with_key(&base, "deputy").await;
    let (_k2, other) = smaster_with_key(&base, "warden").await;
    let master = master(&base).await;
    let _m = seat(port, "desk", &master).await;
    let _w = seat(port, "desk", &other).await;
    for action in ["ban", "mute"] {
        assert_eq!(
            moderate_as(
                &base,
                "desk",
                ("x-session-token", &deputy),
                action,
                "Master"
            )
            .await,
            403,
            "{action} the Master"
        );
        assert_eq!(
            moderate_as(
                &base,
                "desk",
                ("x-session-token", &deputy),
                action,
                "warden"
            )
            .await,
            403,
            "{action} a Smaster"
        );
    }
    let posted = say(
        &base,
        "desk",
        ("x-session-token", &master),
        "master",
        "still here",
    )
    .await;
    assert_eq!(posted.0, 201, "{}", posted.1);
    assert_eq!(socket_door(port, "desk", &other).await, 101);

    // The Operator: an ordinary member appointed to this loca.
    let op = member(&base, "olcay").await;
    let op_id = principal_of(&base, "olcay").await;
    let appointed = post(
        &base,
        "/rooms/desk/operators",
        ("x-admin-token", ROOT),
        serde_json::json!({"principal_id": op_id}),
    )
    .await;
    assert!(appointed.status().is_success(), "{}", appointed.status());
    let ayse = member(&base, "ayse").await;
    let mut a = seat(port, "desk", &ayse.session).await;
    assert_eq!(
        moderate_as(
            &base,
            "desk",
            ("x-session-token", &op.session),
            "ban",
            "ayse"
        )
        .await,
        200
    );
    next(&mut a, |v| v["t"] == "kicked" && v["banned"] == true).await;
    assert_eq!(socket_door(port, "desk", &ayse.session).await, 403);
    // The Operator does not reach a Smaster.
    assert_eq!(
        moderate_as(
            &base,
            "desk",
            ("x-session-token", &op.session),
            "ban",
            "warden"
        )
        .await,
        403
    );
}

/// One request by `auth`, as a (status, body) pair.
async fn ask(
    base: &str,
    method: &str,
    path: &str,
    auth: (&str, &str),
    body: Option<Value>,
) -> (u16, String) {
    let mut request = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .header(auth.0, auth.1);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

/// Every management route of one loca, as `(method, path, body)`.
fn management(room: &str) -> Vec<(&'static str, String, Option<Value>)> {
    let j = |v: Value| Some(v);
    vec![
        (
            "PUT",
            format!("/rooms/{room}/mode"),
            j(serde_json::json!({"mode": {"mode": "paused"}})),
        ),
        (
            "POST",
            format!("/rooms/{room}/lead"),
            j(serde_json::json!({"name": "ayse"})),
        ),
        (
            "PUT",
            format!("/rooms/{room}/settings"),
            j(serde_json::json!({"live": false})),
        ),
        ("GET", format!("/rooms/{room}/invites"), None),
        (
            "POST",
            format!("/rooms/{room}/invites"),
            j(serde_json::json!({"name": "ayse"})),
        ),
        ("DELETE", format!("/rooms/{room}/invites/dv_nothing"), None),
        (
            "POST",
            format!("/rooms/{room}/moderate"),
            j(serde_json::json!({"action": "mute", "name": "ayse"})),
        ),
        (
            "POST",
            format!("/rooms/{room}/call"),
            j(serde_json::json!({"name": "ayse"})),
        ),
        (
            "POST",
            format!("/rooms/{room}/operators"),
            j(serde_json::json!({"principal_id": "nobody"})),
        ),
        ("DELETE", format!("/rooms/{room}/operators"), None),
        (
            "PUT",
            format!("/rooms/{room}/extensions"),
            j(serde_json::json!({"extensions": ["notes"]})),
        ),
        (
            "PUT",
            format!("/rooms/{room}/group"),
            j(serde_json::json!({"group": null})),
        ),
        ("DELETE", format!("/rooms/{room}"), None),
        ("GET", format!("/rooms/{room}/archive"), None),
        ("DELETE", format!("/rooms/{room}/records"), None),
    ]
}

const BANNED: (u16, &str) = (403, "banned from this loca");

/// A Smaster the Master banned from a loca does not run it from outside
/// either: every route of that loca gives them the door's banned answer, by
/// session and by key, they cannot create an invite into it under any name,
/// and they still run another loca. The unban gives the loca back; the
/// Master is unaffected throughout.
#[tokio::test]
async fn a_banned_smaster_runs_nothing_of_that_loca() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    create_room(&base, "yard").await;
    let (deputy_key, deputy) = smaster_with_key(&base, "deputy").await;
    let _ayse = member(&base, "ayse").await;
    let _can = member(&base, "can").await;
    moderate(&base, "desk", "ban", "deputy").await;

    let mut otherwise = Vec::new();
    for auth in [
        ("x-session-token", deputy.as_str()),
        ("x-admin-token", deputy_key.as_str()),
    ] {
        for (method, path, body) in management("desk") {
            let got = ask(&base, method, &path, auth, body).await;
            if (got.0, got.1.as_str()) != BANNED {
                otherwise.push(format!("{} {method} {path} -> {got:?}", auth.0));
            }
        }
        for name in ["ayse", "can", "deputy", "anyone"] {
            let got = ask(
                &base,
                "POST",
                "/rooms/desk/invites",
                auth,
                Some(serde_json::json!({"name": name})),
            )
            .await;
            if (got.0, got.1.as_str()) != BANNED {
                otherwise.push(format!("{} invite {name} -> {got:?}", auth.0));
            }
        }
    }
    assert!(otherwise.is_empty(), "{otherwise:#?}");
    let invites = ask(
        &base,
        "GET",
        "/rooms/desk/invites",
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(invites.0, 200, "{invites:?}");
    assert_eq!(invites.1, "[]", "an invite reached the loca: {}", invites.1);

    // Another loca is still theirs to run.
    let auth = ("x-session-token", deputy.as_str());
    for (method, path, body) in [
        (
            "PUT",
            "/rooms/yard/mode",
            serde_json::json!({"mode": {"mode": "paused"}}),
        ),
        (
            "PUT",
            "/rooms/yard/settings",
            serde_json::json!({"live": false}),
        ),
        (
            "POST",
            "/rooms/yard/invites",
            serde_json::json!({"name": "ayse"}),
        ),
        (
            "POST",
            "/rooms/yard/moderate",
            serde_json::json!({"action": "mute", "name": "can"}),
        ),
    ] {
        let got = ask(&base, method, path, auth, Some(body)).await;
        assert!(got.0 < 300, "{method} {path} -> {got:?}");
    }
    // The Master runs the loca the Smaster is banned from.
    let got = ask(
        &base,
        "PUT",
        "/rooms/desk/mode",
        ("x-admin-token", ROOT),
        Some(serde_json::json!({"mode": {"mode": "paused"}})),
    )
    .await;
    assert!(got.0 < 300, "{got:?}");

    moderate(&base, "desk", "unban", "deputy").await;
    for (method, path, body) in [
        (
            "PUT",
            "/rooms/desk/mode",
            serde_json::json!({"mode": {"mode": "free"}}),
        ),
        (
            "POST",
            "/rooms/desk/invites",
            serde_json::json!({"name": "ayse"}),
        ),
        (
            "POST",
            "/rooms/desk/moderate",
            serde_json::json!({"action": "mute", "name": "can"}),
        ),
    ] {
        let got = ask(&base, method, path, auth, Some(body)).await;
        assert!(got.0 < 300, "after the unban {method} {path} -> {got:?}");
    }
}

/// A Smaster posting with their own key and no session names the sender
/// freely; the mute follows the person, so another sender name is refused
/// like a muted member. The unmute lets them post again.
#[tokio::test]
async fn a_muted_smaster_is_refused_under_any_sender_name() {
    let dir = tempfile::tempdir().unwrap();
    // Sessions are not required, so a key may post with the body's name.
    let (port, _guard) = server(&dir, &[("REQUIRE_SESSIONS", "0".into())]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let (deputy_key, _deputy) = smaster_with_key(&base, "deputy").await;
    let ayse = member(&base, "ayse").await;
    invite(&base, "desk", "ayse").await;
    moderate(&base, "desk", "mute", "deputy").await;
    moderate(&base, "desk", "mute", "ayse").await;

    let as_muted = say(
        &base,
        "desk",
        ("x-session-token", &ayse.session),
        "ayse",
        "hi",
    )
    .await;
    assert_eq!(as_muted.0, 403, "{as_muted:?}");
    for sender in ["deputy", "someone-else"] {
        let posted = say(&base, "desk", ("x-admin-token", &deputy_key), sender, "hi").await;
        assert_eq!(posted, as_muted, "as {sender}");
    }

    moderate(&base, "desk", "unmute", "deputy").await;
    let posted = say(
        &base,
        "desk",
        ("x-admin-token", &deputy_key),
        "someone-else",
        "back",
    )
    .await;
    assert_eq!(posted.0, 201, "{posted:?}");
}
