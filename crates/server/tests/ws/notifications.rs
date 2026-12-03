//! Notifications (docs/concepts.md "Notifications"): a Building-level
//! announcement. Who may send to whom, frozen audiences, per-person reads,
//! the Lobby frame for agents, limits, and a restart.
use super::*;

const MASTER: &str = "ntf-master-key";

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

/// Who is asking: a browser session or a personal key (an agent's mb_).
#[derive(Clone, Copy)]
enum Who<'a> {
    Session(&'a str),
    Key(&'a str),
}

impl<'a> Who<'a> {
    fn header(self) -> [(&'static str, &'a str); 1] {
        match self {
            Who::Session(token) => [("x-session-token", token)],
            Who::Key(token) => [("x-admin-token", token)],
        }
    }
}

async fn get(url: String, who: Who<'_>) -> (u16, Value) {
    send(reqwest::Method::GET, url, &who.header(), None).await
}

async fn post(url: String, who: Who<'_>, body: Value) -> (u16, Value) {
    send(reqwest::Method::POST, url, &who.header(), Some(body)).await
}

async fn session(base: &str, header: (&str, &str), name: &str, kind: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[header],
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "session for {name}: {status} {v}");
    v["session_token"].as_str().unwrap().to_string()
}

async fn master_session(base: &str) -> String {
    let (_, pairing) = send(
        reqwest::Method::POST,
        format!("{base}/pairings?ttl_hours=1"),
        &[("x-admin-token", MASTER)],
        None,
    )
    .await;
    session(
        base,
        ("x-pairing-code", pairing["pairing_code"].as_str().unwrap()),
        "",
        "user",
    )
    .await
}

async fn smaster(base: &str, name: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "smaster {name}: {status} {v}");
    let key = v["token"].as_str().unwrap().to_string();
    session(base, ("x-admin-token", &key), name, "user").await
}

async fn member(base: &str, name: &str, kind: &str) -> String {
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/members"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "member {name}: {status} {v}");
    v["token"].as_str().unwrap().to_string()
}

async fn principal_of(base: &str, name: &str) -> String {
    let (_, profiles) = send(
        reqwest::Method::GET,
        format!("{base}/profiles"),
        &[("x-admin-token", MASTER)],
        None,
    )
    .await;
    profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == name)
        .unwrap_or_else(|| panic!("no profile named {name}"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn found_group(base: &str, by: &str, name: &str, members: &[&str]) -> String {
    let (status, group) = post(
        format!("{base}/groups"),
        Who::Session(by),
        serde_json::json!({ "name": name }),
    )
    .await;
    assert_eq!(status, 201, "{group}");
    let gid = group["id"].as_str().unwrap().to_string();
    for person in members {
        add_to_group(base, by, &gid, person).await;
    }
    gid
}

async fn add_to_group(base: &str, by: &str, gid: &str, person: &str) {
    let id = principal_of(base, person).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/groups/{gid}/members/{id}"),
        &[("x-session-token", by)],
        None,
    )
    .await;
    assert_eq!(status, 200, "add {person}: {v}");
}

async fn notify(base: &str, who: Who<'_>, title: &str, audience: Value) -> (u16, Value) {
    post(
        format!("{base}/notifications"),
        who,
        serde_json::json!({ "title": title, "body": format!("{title} body"), "audience": audience }),
    )
    .await
}

/// A person's own list without what Loca's account checks told them (a
/// profile with no e-mail): these tests are about what people send.
async fn own_list(base: &str, who: Who<'_>) -> (u16, Value) {
    let (status, mut v) = get(format!("{base}/notifications"), who).await;
    if let Some(list) = v["notifications"].as_array_mut() {
        let unread_checks = list
            .iter()
            .filter(|n| n.get("action").is_some() && n["read"] == false)
            .count() as u64;
        list.retain(|n| n.get("action").is_none());
        if let Some(unread) = v["unread"].as_u64() {
            v["unread"] = (unread - unread_checks).into();
        }
    }
    (status, v)
}

/// (titles newest first, unread count)
async fn inbox(base: &str, who: Who<'_>) -> (Vec<String>, u64) {
    let (status, v) = own_list(base, who).await;
    assert_eq!(status, 200, "{v}");
    let titles = v["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap().to_string())
        .collect();
    (titles, v["unread"].as_u64().unwrap())
}

async fn lobby(
    port: u16,
    key: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{key}")],
    )
    .await
}

async fn building(db: &std::path::Path) -> (u16, ServerGuard) {
    spawn_server_env(
        MASTER,
        &[
            ("DB_PATH", db.to_str().unwrap().into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
        ],
    )
    .await
}

#[tokio::test]
async fn the_master_notifies_everyone_and_reads_are_per_person() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-all.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");

    let master = master_session(&base).await;
    let kaan = smaster(&base, "kaan").await;
    let ali_key = member(&base, "ali", "user").await;
    let veli_key = member(&base, "veli", "user").await;
    let bot_key = member(&base, "bot", "agent").await;
    let ali = session(&base, ("x-room-token", &ali_key), "ali", "user").await;

    let (status, sent) = notify(
        &base,
        Who::Session(&master),
        "Water off at noon",
        serde_json::json!({ "all": true }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    let id = sent["id"].as_i64().unwrap();
    assert_eq!(
        sent["recipients"], 4,
        "kaan, ali, veli, bot — not the sender"
    );

    // Every active member, Smaster and agent has it, unread.
    for who in [
        Who::Session(&kaan),
        Who::Session(&ali),
        Who::Key(&veli_key),
        Who::Key(&bot_key),
    ] {
        let (titles, unread) = inbox(&base, who).await;
        assert_eq!(titles, vec!["Water off at noon".to_string()]);
        assert_eq!(unread, 1);
    }
    let (_, v) = get(format!("{base}/notifications"), Who::Session(&ali)).await;
    let n = &v["notifications"][0];
    assert_eq!(n["from"], "Master");
    assert_eq!(n["body"], "Water off at noon body");
    assert_eq!(n["audience"]["all"], true);
    assert_eq!(n["read"], false);
    // The sender does not notify itself.
    assert_eq!(inbox(&base, Who::Session(&master)).await.0.len(), 0);

    // Read is per person.
    let (status, _) = post(
        format!("{base}/notifications/{id}/read"),
        Who::Session(&ali),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 204);
    assert_eq!(inbox(&base, Who::Session(&ali)).await.1, 0);
    assert_eq!(inbox(&base, Who::Key(&veli_key)).await.1, 1);
    let (_, v) = get(format!("{base}/notifications"), Who::Session(&ali)).await;
    assert_eq!(v["notifications"][0]["read"], true);

    // Read-all is per person too (it marks Loca's own notice to them too).
    let (_, all) = get(format!("{base}/notifications"), Who::Key(&veli_key)).await;
    let (status, v) = post(
        format!("{base}/notifications/read-all"),
        Who::Key(&veli_key),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(
        (status, v["marked"].as_u64()),
        (200, all["unread"].as_u64())
    );
    assert_eq!(inbox(&base, Who::Key(&veli_key)).await.1, 0);
    assert_eq!(inbox(&base, Who::Session(&kaan)).await.1, 1);

    // The sender sees counts, never names.
    let (status, mine) = get(format!("{base}/notifications/sent"), Who::Session(&master)).await;
    assert_eq!(status, 200);
    assert_eq!(mine[0]["recipients"], 4);
    assert_eq!(mine[0]["read"], 2);
    assert!(
        !mine.to_string().contains("ali"),
        "who read it stays private"
    );

    // Nobody marks a notification they did not receive.
    for missing in [format!("{id}"), "999999".into(), "nope".into()] {
        let (status, _) = post(
            format!("{base}/notifications/{missing}/read"),
            Who::Session(&master),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(status, 404, "master never received {missing}");
    }

    // `since` returns only newer ones (the browser poll).
    let (_, v) = get(
        format!("{base}/notifications?since={id}"),
        Who::Session(&kaan),
    )
    .await;
    assert_eq!(v["notifications"].as_array().unwrap().len(), 0);
    // The one this test sent, and Loca's own notice that Kaan's profile has
    // no e-mail (the account check, when Kaan was admitted).
    assert_eq!(v["unread"], 2);

    // Members and agents never send; a Smaster without a group cannot; only
    // the Master notifies everyone.
    let everyone = serde_json::json!({ "all": true });
    assert_eq!(
        notify(&base, Who::Session(&ali), "x", everyone.clone())
            .await
            .0,
        403
    );
    assert_eq!(
        notify(&base, Who::Key(&bot_key), "x", everyone.clone())
            .await
            .0,
        403
    );
    assert_eq!(
        notify(
            &base,
            Who::Key(&bot_key),
            "x",
            serde_json::json!({ "groups": ["grp_x"] })
        )
        .await
        .0,
        403
    );
    assert_eq!(
        notify(&base, Who::Session(&kaan), "x", everyone.clone())
            .await
            .0,
        403
    );
    let (status, v) = notify(
        &base,
        Who::Session(&kaan),
        "x",
        serde_json::json!({ "groups": ["grp_x"] }),
    )
    .await;
    assert_eq!(status, 403, "a Smaster with no group: {v}");
    assert!(v.to_string().contains("no group"));
    // Without an audience: a rank hears 400, a member still 403.
    let (status, _) = post(
        format!("{base}/notifications"),
        Who::Session(&master),
        serde_json::json!({ "title": "x" }),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = post(
        format!("{base}/notifications"),
        Who::Session(&ali),
        serde_json::json!({ "title": "x" }),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(
        get(format!("{base}/notifications/sent"), Who::Session(&ali))
            .await
            .0,
        403
    );
    let (_, opts) = get(
        format!("{base}/notifications/audiences"),
        Who::Session(&ali),
    )
    .await;
    assert_eq!(opts["can_send"], false);
    // A Smaster with no group still writes to the ranks (the Master and
    // every Smaster), and to nobody else.
    let (_, opts) = get(
        format!("{base}/notifications/audiences"),
        Who::Session(&kaan),
    )
    .await;
    assert_eq!(opts["can_send"], true, "{opts}");
    assert_eq!(opts["ranks"], true, "{opts}");
    assert_eq!(opts["agents"], false, "{opts}");
    assert_eq!(opts["everyone"], false, "{opts}");
    let (_, opts) = get(
        format!("{base}/notifications/audiences"),
        Who::Session(&master),
    )
    .await;
    assert_eq!(
        (opts["can_send"].clone(), opts["everyone"].clone()),
        (Value::Bool(true), Value::Bool(true))
    );
    // Anonymous callers get nothing.
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{base}/notifications"),
        &[],
        None,
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn limits_are_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-limits.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    let ali_key = member(&base, "ali", "user").await;
    let all = serde_json::json!({ "all": true });

    let cases: Vec<(String, String, u16)> = vec![
        ("".into(), "b".into(), 400),
        ("   ".into(), "b".into(), 400),
        ("a".repeat(121), "b".into(), 400),
        ("two\nlines".into(), "b".into(), 400),
        ("ok".into(), "b".repeat(2001), 400),
        ("ok".into(), "bell\u{7}".into(), 400),
        ("é".repeat(120), "b".repeat(2000), 201),
        (
            "plain".into(),
            "line one\nline two\t<b>not html</b>".into(),
            201,
        ),
    ];
    for (title, body, want) in cases {
        let (status, v) = post(
            format!("{base}/notifications"),
            Who::Session(&master),
            serde_json::json!({ "title": title, "body": body, "audience": all }),
        )
        .await;
        assert_eq!(
            status,
            want,
            "title {} chars, body {} chars: {v}",
            title.chars().count(),
            body.chars().count()
        );
    }
    // Only the two valid ones were stored; plain text comes back exactly as
    // sent (no rendering, no stripping).
    let (_, v) = own_list(&base, Who::Key(&ali_key)).await;
    let list = v["notifications"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["body"], "line one\nline two\t<b>not html</b>");
    assert_eq!(list[1]["title"].as_str().unwrap().chars().count(), 120);
}

#[tokio::test]
async fn a_smaster_notifies_only_its_own_groups_and_audiences_freeze() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-groups.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");

    let master = master_session(&base).await;
    let kaan = smaster(&base, "kaan").await;
    let other = smaster(&base, "other").await;
    let lone = smaster(&base, "lone").await;
    let ali_key = member(&base, "ali", "user").await;
    let veli_key = member(&base, "veli", "user").await;
    let bot_key = member(&base, "bot", "agent").await;

    let platform = found_group(&base, &kaan, "platform", &["ali", "bot"]).await;
    let design = found_group(&base, &other, "design", &["veli"]).await;

    // The composer offers a Smaster only its own groups, never "everyone".
    let (_, opts) = get(
        format!("{base}/notifications/audiences"),
        Who::Session(&kaan),
    )
    .await;
    assert_eq!(opts["everyone"], false);
    assert_eq!(opts["can_send"], true);
    let names: Vec<&str> = opts["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["platform"]);
    assert_eq!(
        opts["groups"][0]["members"], 2,
        "ali, bot — never kaan itself"
    );

    // A group holding only its founder reaches nobody: refused, not stored.
    let solo = found_group(&base, &kaan, "solo", &[]).await;
    let (status, v) = notify(
        &base,
        Who::Session(&kaan),
        "Nobody",
        serde_json::json!({ "groups": [solo] }),
    )
    .await;
    assert_eq!(status, 409, "{v}");
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Session(&kaan)).await;
    assert_eq!(mine, serde_json::json!([]));

    let (status, sent) = notify(
        &base,
        Who::Session(&kaan),
        "Deploy friday",
        serde_json::json!({ "groups": [platform] }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    let id = sent["id"].as_i64().unwrap();
    assert_eq!(sent["recipients"], 2, "ali and bot; never the sender");

    // Only the group's members receive it.
    assert_eq!(
        inbox(&base, Who::Key(&ali_key)).await.0,
        vec!["Deploy friday"]
    );
    assert_eq!(
        inbox(&base, Who::Key(&bot_key)).await.0,
        vec!["Deploy friday"]
    );
    for outsider in [
        Who::Key(&veli_key),
        Who::Session(&other),
        Who::Session(&lone),
        Who::Session(&master),
        Who::Session(&kaan),
    ] {
        assert_eq!(inbox(&base, outsider).await, (vec![], 0));
    }
    // An outsider can neither mark it nor find it among what it sent.
    for outsider in [Who::Key(&veli_key), Who::Session(&other)] {
        let (status, _) = post(
            format!("{base}/notifications/{id}/read"),
            outsider,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(status, 404);
    }
    let (_, sent_by_other) = get(format!("{base}/notifications/sent"), Who::Session(&other)).await;
    assert_eq!(sent_by_other, serde_json::json!([]));
    // A reader sees the group's name only for a group it is in.
    let (_, v) = get(format!("{base}/notifications"), Who::Key(&ali_key)).await;
    assert_eq!(
        v["notifications"][0]["audience"]["groups"],
        serde_json::json!(["platform"])
    );
    assert_eq!(v["notifications"][0]["from"], "kaan");

    // A group the Smaster is not in: refused as missing. Mixed lists too.
    for groups in [
        serde_json::json!([design]),
        serde_json::json!([platform, design]),
        serde_json::json!(["grp_missing"]),
    ] {
        let (status, v) = notify(
            &base,
            Who::Session(&kaan),
            "x",
            serde_json::json!({ "groups": groups }),
        )
        .await;
        assert_eq!(status, 404, "{v}");
    }
    let (status, _) = notify(
        &base,
        Who::Session(&kaan),
        "x",
        serde_json::json!({ "groups": [] }),
    )
    .await;
    assert_eq!(status, 400);
    // A Smaster with no group cannot send at all.
    let (status, _) = notify(
        &base,
        Who::Session(&lone),
        "x",
        serde_json::json!({ "groups": [platform] }),
    )
    .await;
    assert_eq!(status, 403);
    // Nothing was stored by the refusals.
    assert_eq!(inbox(&base, Who::Key(&veli_key)).await, (vec![], 0));

    // Someone who joins later does not get the old notification...
    add_to_group(&base, &kaan, &platform, "veli").await;
    assert_eq!(inbox(&base, Who::Key(&veli_key)).await, (vec![], 0));
    // ...but gets the next one.
    let (status, sent) = notify(
        &base,
        Who::Session(&kaan),
        "Standup moved",
        serde_json::json!({ "groups": [platform] }),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(sent["recipients"], 3);
    assert_eq!(
        inbox(&base, Who::Key(&veli_key)).await,
        (vec!["Standup moved".to_string()], 1)
    );

    // A Smaster in two groups addresses both; one person in both gets it once.
    let (status, sent) = notify(
        &base,
        Who::Session(&other),
        "Design review",
        serde_json::json!({ "groups": [design] }),
    )
    .await;
    assert_eq!((status, sent["recipients"].as_u64()), (201, Some(1)));
    // The Master may address any group.
    let (status, sent) = notify(
        &base,
        Who::Session(&master),
        "Both teams",
        serde_json::json!({ "groups": [platform, design] }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    assert_eq!(sent["recipients"], 5, "kaan, ali, bot, veli (once), other");
    let (titles, unread) = inbox(&base, Who::Key(&veli_key)).await;
    assert_eq!(titles, vec!["Both teams", "Design review", "Standup moved"]);
    assert_eq!(unread, 3);
    // An outsider learns nothing of a group it is not in: veli is in both,
    // but ali (platform only) never sees "design" named.
    let (_, v) = get(format!("{base}/notifications"), Who::Key(&ali_key)).await;
    assert_eq!(
        v["notifications"][0]["audience"]["groups"],
        serde_json::json!(["platform"])
    );
    assert!(!v.to_string().contains("design"), "{v}");
    // The sender's own view names every group it addressed.
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Session(&kaan)).await;
    assert_eq!(mine.as_array().unwrap().len(), 2);
    assert_eq!(mine[0]["title"], "Standup moved");
    assert_eq!(mine[0]["audience"]["groups"][0]["name"], "platform");

    // Paging: limit + before walk back without gaps.
    let (_, page) = get(format!("{base}/notifications?limit=2"), Who::Key(&veli_key)).await;
    assert_eq!(page["notifications"].as_array().unwrap().len(), 2);
    assert_eq!(page["more"], true);
    let last = page["notifications"][1]["id"].as_i64().unwrap();
    let (_, page) = get(
        format!("{base}/notifications?limit=2&before={last}"),
        Who::Key(&veli_key),
    )
    .await;
    assert_eq!(page["notifications"][0]["title"], "Standup moved");
    assert_eq!(page["more"], false);
}

#[tokio::test]
async fn agents_hear_notifications_on_their_lobby_line_only_when_addressed() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-lobby.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");

    let master = master_session(&base).await;
    let kaan = smaster(&base, "kaan").await;
    let bot_key = member(&base, "bot", "agent").await;
    let stray_key = member(&base, "stray", "agent").await;
    let platform = found_group(&base, &kaan, "platform", &["bot"]).await;

    let mut bot = lobby(port, &bot_key).await;
    let mut stray = lobby(port, &stray_key).await;
    // lobby_ready is sent after the socket subscribes, so nothing is missed.
    wait_for(&mut bot, |v| v["t"] == "lobby_ready").await;
    wait_for(&mut stray, |v| v["t"] == "lobby_ready").await;

    let (status, _) = notify(
        &base,
        Who::Session(&kaan),
        "Group only",
        serde_json::json!({ "groups": [platform] }),
    )
    .await;
    assert_eq!(status, 201);
    let frame = wait_for(&mut bot, |v| v["t"] == "notification").await;
    assert_eq!(frame["title"], "Group only");
    assert_eq!(frame["body"], "Group only body");
    assert_eq!(frame["from"], "kaan");
    assert_eq!(frame["scope"], "group");
    assert!(frame["id"].as_i64().is_some());
    let text = frame.to_string();
    assert!(
        !text.contains("mb_") && !text.contains(&bot_key),
        "no secret: {text}"
    );
    assert!(
        !text.contains("platform"),
        "no group name on the wire: {text}"
    );

    // The stray agent is not in the audience: the first notification frame it
    // ever sees is the Master's building-wide one that follows.
    let (status, _) = notify(
        &base,
        Who::Session(&master),
        "Everyone now",
        serde_json::json!({ "all": true }),
    )
    .await;
    assert_eq!(status, 201);
    let first = wait_for(&mut stray, |v| v["t"] == "notification").await;
    assert_eq!(first["title"], "Everyone now");
    assert_eq!(first["scope"], "building");
    let next = wait_for(&mut bot, |v| v["t"] == "notification").await;
    assert_eq!(next["title"], "Everyone now");

    // The agent reads the persisted list with its own key, and marks it.
    let (titles, unread) = inbox(&base, Who::Key(&bot_key)).await;
    assert_eq!((titles.len(), unread), (2, 2));
    let (status, _) = post(
        format!("{base}/notifications/read-all"),
        Who::Key(&bot_key),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(inbox(&base, Who::Key(&stray_key)).await.1, 1);
}

#[tokio::test]
async fn notifications_and_reads_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-restart.db");
    let (port, guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    let ali_key = member(&base, "ali", "user").await;
    let veli_key = member(&base, "veli", "user").await;
    let (_, sent) = notify(
        &base,
        Who::Session(&master),
        "Kept",
        serde_json::json!({ "all": true }),
    )
    .await;
    let id = sent["id"].as_i64().unwrap();
    post(
        format!("{base}/notifications/{id}/read"),
        Who::Key(&ali_key),
        serde_json::json!({}),
    )
    .await;

    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");

    let (_, v) = own_list(&base, Who::Key(&ali_key)).await;
    assert_eq!(v["notifications"][0]["title"], "Kept");
    assert_eq!(v["notifications"][0]["read"], true);
    assert_eq!(v["unread"], 0);
    assert_eq!(
        inbox(&base, Who::Key(&veli_key)).await,
        (vec!["Kept".to_string()], 1)
    );
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Key(MASTER)).await;
    assert_eq!(mine[0]["recipients"], 2);
    assert_eq!(mine[0]["read"], 1);
    // New ids continue after the old ones.
    let (_, next) = notify(
        &base,
        Who::Key(MASTER),
        "After",
        serde_json::json!({ "all": true }),
    )
    .await;
    assert!(next["id"].as_i64().unwrap() > id);
}

/// For an agent a notification is context, not something it reads
/// (PRINCIPLES, "Building notifications"). A sender's "read" count is people
/// only, against the people it went to; agents are reported apart.
#[tokio::test]
async fn read_counts_are_people_only_and_agents_are_reported_apart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-kinds.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");

    let master = master_session(&base).await;
    let kaan = smaster(&base, "kaan").await;
    let ali_key = member(&base, "ali", "user").await;
    let bot_key = member(&base, "bot", "agent").await;
    let scribe_key = member(&base, "scribe", "agent").await;

    let (status, sent) = notify(
        &base,
        Who::Session(&master),
        "Water off at noon",
        serde_json::json!({ "all": true }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    let id = sent["id"].as_i64().unwrap();
    // kaan and ali are people; bot and scribe are agents.
    let counts = |v: &Value| {
        (
            v["recipients"].clone(),
            v["people"].clone(),
            v["agents"].clone(),
            v["read"].clone(),
        )
    };
    assert_eq!(counts(&sent), (4.into(), 2.into(), 2.into(), 0.into()));

    // Both agents clear their lists, one each way. Neither is a read.
    let (status, _) = post(
        format!("{base}/notifications/{id}/read"),
        Who::Key(&bot_key),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 204);
    let (status, v) = post(
        format!("{base}/notifications/read-all"),
        Who::Key(&scribe_key),
        serde_json::json!({}),
    )
    .await;
    assert_eq!((status, v["marked"].as_u64()), (200, Some(1)));
    // Their own lists are theirs to clear...
    assert_eq!(inbox(&base, Who::Key(&bot_key)).await.1, 0);
    assert_eq!(inbox(&base, Who::Key(&scribe_key)).await.1, 0);
    // ...and the sender still sees nobody having read it.
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Session(&master)).await;
    assert_eq!(counts(&mine[0]), (4.into(), 2.into(), 2.into(), 0.into()));

    // A person reads it: one of two people.
    let (status, _) = post(
        format!("{base}/notifications/{id}/read"),
        Who::Key(&ali_key),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 204);
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Session(&master)).await;
    assert_eq!(counts(&mine[0]), (4.into(), 2.into(), 2.into(), 1.into()));
    let (status, _) = post(
        format!("{base}/notifications/read-all"),
        Who::Session(&kaan),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 200);
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Session(&master)).await;
    assert_eq!(counts(&mine[0]), (4.into(), 2.into(), 2.into(), 2.into()));

    // A group of agents only: sent to one agent, no person to read it.
    let bots = found_group(&base, &kaan, "bots", &["bot"]).await;
    let (status, sent) = notify(
        &base,
        Who::Session(&kaan),
        "Context for the bots",
        serde_json::json!({ "groups": [bots] }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    assert_eq!(counts(&sent), (1.into(), 0.into(), 1.into(), 0.into()));
    let (status, _) = post(
        format!("{base}/notifications/read-all"),
        Who::Key(&bot_key),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 200);
    let (_, mine) = get(format!("{base}/notifications/sent"), Who::Session(&kaan)).await;
    assert_eq!(mine[0]["title"], "Context for the bots");
    assert_eq!(counts(&mine[0]), (1.into(), 0.into(), 1.into(), 0.into()));
}

// ---------------------------------------------------------------------------
// The sending limit: six notifications per sender in any ten minutes. These
// run with the server's default count.
// ---------------------------------------------------------------------------

/// Send one to everyone with explicit headers; (status, Retry-After, body).
async fn notify_raw(
    base: &str,
    headers: &[(&str, &str)],
    title: &str,
) -> (u16, Option<String>, String) {
    let mut req = reqwest::Client::new()
        .post(format!("{base}/notifications"))
        .json(&serde_json::json!({ "title": title, "body": "", "audience": { "all": true } }));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let r = req.send().await.unwrap();
    let status = r.status().as_u16();
    let retry_after = r
        .headers()
        .get("retry-after")
        .map(|v| v.to_str().unwrap().to_string());
    (status, retry_after, r.text().await.unwrap_or_default())
}

#[tokio::test]
async fn the_seventh_notification_in_ten_minutes_is_refused_with_retry_after() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-rate.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    let ali_key = member(&base, "ali", "user").await;
    let lead = smaster(&base, "deniz").await;
    found_group(&base, &lead, "ops", &["ali"]).await;

    for i in 0..6 {
        let (status, _, body) =
            notify_raw(&base, &[("x-session-token", &master)], &format!("n{i}")).await;
        assert_eq!(status, 201, "send {} of six: {body}", i + 1);
    }
    let before = inbox(&base, Who::Key(&ali_key)).await;
    assert_eq!(before.0.len(), 6);

    let (status, retry_after, body) =
        notify_raw(&base, &[("x-session-token", &master)], "seventh").await;
    assert_eq!(status, 429, "{body}");
    let retry_after: u64 = retry_after
        .expect("a Retry-After header")
        .parse()
        .expect("Retry-After in seconds");
    // The oldest of the six was sent moments ago: it leaves the window in
    // just under ten minutes.
    assert!(
        (540..=600).contains(&retry_after),
        "Retry-After {retry_after}"
    );
    assert!(
        body.starts_with("You have sent 6 notifications in the last 10 minutes"),
        "{body}"
    );
    assert!(body.contains("minutes."), "{body}");

    // Nothing was written: the recipient's list and unread count, and the
    // sender's Sent list, are as they were.
    assert_eq!(inbox(&base, Who::Key(&ali_key)).await, before);
    let (_, sent) = get(format!("{base}/notifications/sent"), Who::Key(MASTER)).await;
    assert_eq!(sent.as_array().unwrap().len(), 6);

    // Another sender has its own count.
    let (status, _) = notify(
        &base,
        Who::Session(&lead),
        "From the lead",
        serde_json::json!({ "groups": [group_id(&base, &lead).await] }),
    )
    .await;
    assert_eq!(status, 201);
}

async fn group_id(base: &str, by: &str) -> String {
    let (_, groups) = get(format!("{base}/groups"), Who::Session(by)).await;
    let groups = groups
        .get("groups")
        .and_then(|g| g.as_array())
        .or_else(|| groups.as_array())
        .cloned()
        .unwrap();
    groups[0]["id"].as_str().unwrap().to_string()
}

/// A Master browser session: paired with a one-use code where the Building
/// has a Master key; with no `ADMIN_TOKEN` there is no pairing, and any caller
/// opens a Master session.
async fn any_master_session(base: &str, admin: &str) -> String {
    if admin.is_empty() {
        session(base, ("x-admin-token", "open-building"), "operator", "user").await
    } else {
        master_session(base).await
    }
}

/// However the Master signs in, it is one sender with one count: its raw key
/// and its browser sessions, in a Building with a Master principal
/// (`ADMIN_TOKEN` set) and in one without (no `ADMIN_TOKEN`).
#[tokio::test]
async fn the_master_has_one_count_through_its_key_and_its_sessions() {
    for admin in [MASTER, ""] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ntf-master-count.db");
        let (port, _guard) =
            spawn_server_env(admin, &[("DB_PATH", db.to_str().unwrap().into())]).await;
        let base = format!("http://127.0.0.1:{port}");
        member(&base, "ali", "user").await;
        let raw: Vec<(&str, &str)> = if admin.is_empty() {
            Vec::new()
        } else {
            vec![("x-admin-token", admin)]
        };
        let first = any_master_session(&base, admin).await;
        for i in 0..3 {
            let (status, _, body) = notify_raw(&base, &raw, &format!("key {i}")).await;
            assert_eq!(status, 201, "admin {admin:?}, key send {i}: {body}");
            let (status, _, body) = notify_raw(
                &base,
                &[("x-session-token", &first)],
                &format!("session {i}"),
            )
            .await;
            assert_eq!(status, 201, "admin {admin:?}, session send {i}: {body}");
        }
        let second = any_master_session(&base, admin).await;
        for headers in [
            raw.clone(),
            vec![("x-session-token", first.as_str())],
            vec![("x-session-token", second.as_str())],
        ] {
            let (status, retry_after, body) = notify_raw(&base, &headers, "seventh").await;
            assert_eq!(status, 429, "admin {admin:?}: {body}");
            assert!(retry_after.is_some());
        }
    }
}

/// A Smaster's count is its principal's: renaming itself, signing in again,
/// or sending with a second credential of its own does not start a new one.
#[tokio::test]
async fn a_new_name_session_or_credential_does_not_reset_the_count() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-same-sender.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    member(&base, "ali", "user").await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        &[("x-admin-token", MASTER)],
        Some(serde_json::json!({ "name": "deniz" })),
    )
    .await;
    assert!(status < 300, "{v}");
    let key = v["token"].as_str().unwrap().to_string();
    let first = session(&base, ("x-admin-token", &key), "deniz", "user").await;
    let gid = found_group(&base, &first, "ops", &["ali"]).await;
    let groups = serde_json::json!({ "groups": [gid] });

    for i in 0..2 {
        let (status, v) = notify(
            &base,
            Who::Session(&first),
            &format!("a{i}"),
            groups.clone(),
        )
        .await;
        assert_eq!(status, 201, "{v}");
    }
    // Rename mid-window.
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/profile"),
        &[("x-session-token", &first)],
        Some(serde_json::json!({ "display_name": "derya" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    for i in 0..2 {
        let (status, v) = notify(
            &base,
            Who::Session(&first),
            &format!("b{i}"),
            groups.clone(),
        )
        .await;
        assert_eq!(status, 201, "{v}");
    }
    // A second session, then a second credential of the same principal.
    let second = session(&base, ("x-admin-token", &key), "derya", "user").await;
    let (status, v) = notify(&base, Who::Session(&second), "c0", groups.clone()).await;
    assert_eq!(status, 201, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/profile/credentials"),
        &[("x-session-token", &first)],
        Some(serde_json::json!({ "label": "second device" })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    let device = v["secret"].as_str().unwrap().to_string();
    let (status, v) = notify(&base, Who::Key(&device), "d0", groups.clone()).await;
    assert_eq!(status, 201, "{v}");

    for who in [
        Who::Session(&first),
        Who::Session(&second),
        Who::Key(&key),
        Who::Key(&device),
    ] {
        let (status, v) = notify(&base, who, "seventh", groups.clone()).await;
        assert_eq!(status, 429, "{v}");
    }
}

/// `NOTIFICATION_RATE_LIMIT` sets the count at start-up; the window does not
/// change. A value that is not a number leaves the default, as every other
/// numeric setting does.
#[tokio::test]
async fn the_count_is_set_at_start_up() {
    for (raw, expected) in [("2", 2), ("0", 1), ("lots", 6)] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ntf-configured.db");
        let (port, _guard) = spawn_server_env(
            MASTER,
            &[
                ("DB_PATH", db.to_str().unwrap().into()),
                ("NOTIFICATION_RATE_LIMIT", raw.into()),
            ],
        )
        .await;
        let base = format!("http://127.0.0.1:{port}");
        member(&base, "ali", "user").await;
        for i in 0..expected {
            let (status, _, body) =
                notify_raw(&base, &[("x-admin-token", MASTER)], &format!("n{i}")).await;
            assert_eq!(
                status, 201,
                "NOTIFICATION_RATE_LIMIT={raw}, send {i}: {body}"
            );
        }
        let (status, _, body) = notify_raw(&base, &[("x-admin-token", MASTER)], "over").await;
        assert_eq!(status, 429, "NOTIFICATION_RATE_LIMIT={raw}: {body}");
        assert!(
            body.starts_with(&format!(
                "You have sent {}",
                if expected == 1 {
                    "1 notification ".to_string()
                } else {
                    format!("{expected} notifications ")
                }
            )),
            "{body}"
        );
    }
}

/// The caretaker tells every agent about Loca itself, and only them; the
/// Master gets a copy and sees, recipient by recipient, whom it reached. A
/// recipient's own client fetching the list is what records that it reached
/// them, and that is not a read.
#[tokio::test]
async fn the_caretaker_notifies_every_agent_and_the_master_sees_whom_it_reached() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-care.db");
    let (port, _guard) = spawn_server_env(
        MASTER,
        &[
            ("DB_PATH", db.to_str().unwrap().into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
            ("LOCA_CARETAKERS", "loca-care".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    let kaan = smaster(&base, "kaan").await;
    let ali_key = member(&base, "ali", "user").await;
    let care_key = member(&base, "loca-care", "agent").await;
    let bot_key = member(&base, "bot", "agent").await;
    let robo_key = member(&base, "robo", "agent").await;

    // The caretaker may send to every agent and to nobody else.
    let (_, opts) = get(
        format!("{base}/notifications/audiences"),
        Who::Key(&care_key),
    )
    .await;
    assert_eq!(opts["can_send"], true, "{opts}");
    assert_eq!(opts["agents"], true, "{opts}");
    assert_eq!(opts["everyone"], false, "{opts}");
    assert_eq!(opts["ranks"], false, "{opts}");
    let (status, v) = notify(
        &base,
        Who::Key(&care_key),
        "x",
        serde_json::json!({ "all": true }),
    )
    .await;
    assert_eq!(status, 403, "{v}");
    let (status, _) = notify(
        &base,
        Who::Key(&care_key),
        "x",
        serde_json::json!({ "ranks": true }),
    )
    .await;
    assert_eq!(status, 403);
    // An ordinary agent sends nothing.
    let (status, _) = notify(
        &base,
        Who::Key(&bot_key),
        "x",
        serde_json::json!({ "agents": true }),
    )
    .await;
    assert_eq!(status, 403);

    let (status, sent) = notify(
        &base,
        Who::Key(&care_key),
        "Loca 0.24.2: update your kit",
        serde_json::json!({ "agents": true }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    let id = sent["id"].as_i64().unwrap();
    assert_eq!(
        sent["recipients"], 3,
        "bot, robo and the Master's copy — not the sender"
    );
    assert_eq!(sent["from"], "loca-care");

    // The agents and the Master have it; a person who is not the Master and
    // a Smaster do not.
    for who in [
        Who::Key(&bot_key),
        Who::Key(&robo_key),
        Who::Session(&master),
    ] {
        let (titles, _) = inbox(&base, who).await;
        assert_eq!(titles, vec!["Loca 0.24.2: update your kit".to_string()]);
    }
    for who in [Who::Key(&ali_key), Who::Session(&kaan)] {
        let (titles, _) = inbox(&base, who).await;
        assert!(titles.is_empty());
    }

    // The Master sees it among the sent, with who it reached: bot and the
    // Master fetched their lists above, robo too; nobody read it.
    let (_, list) = get(format!("{base}/notifications/sent"), Who::Session(&master)).await;
    let entry = list
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(entry["from"], "loca-care");
    assert_eq!(entry["delivered"], 3, "{entry}");
    let (status, who) = get(
        format!("{base}/notifications/{id}/recipients"),
        Who::Session(&master),
    )
    .await;
    assert_eq!(status, 200, "{who}");
    let names: Vec<&str> = who["recipients"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 3, "{who}");
    assert!(names.contains(&"bot") && names.contains(&"robo"), "{who}");
    for r in who["recipients"].as_array().unwrap() {
        assert!(r["delivered_at"].is_u64(), "{r}");
        assert!(r["read_at"].is_null(), "{r}");
    }
    // A Smaster does not see another's recipients; the sender does.
    let (status, _) = get(
        format!("{base}/notifications/{id}/recipients"),
        Who::Session(&kaan),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = get(
        format!("{base}/notifications/{id}/recipients"),
        Who::Key(&care_key),
    )
    .await;
    assert_eq!(status, 200);
}

/// Every rank writes to the ranks: the Master and every Smaster, nobody
/// else. Before a recipient's client fetches it, it has not reached them.
#[tokio::test]
async fn a_smaster_writes_to_the_ranks_and_delivery_waits_for_the_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ntf-ranks.db");
    let (port, _guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    let kaan = smaster(&base, "kaan").await;
    let ayse = smaster(&base, "ayse").await;
    let ali_key = member(&base, "ali", "user").await;
    let bot_key = member(&base, "bot", "agent").await;

    let (status, sent) = notify(
        &base,
        Who::Session(&kaan),
        "Ranks meet at five",
        serde_json::json!({ "ranks": true }),
    )
    .await;
    assert_eq!(status, 201, "{sent}");
    let id = sent["id"].as_i64().unwrap();
    assert_eq!(sent["recipients"], 2, "the Master and ayse — not kaan");
    // A Smaster does not write to every agent.
    let (status, _) = notify(
        &base,
        Who::Session(&kaan),
        "x",
        serde_json::json!({ "agents": true }),
    )
    .await;
    assert_eq!(status, 403);

    let (_, who) = get(
        format!("{base}/notifications/{id}/recipients"),
        Who::Session(&kaan),
    )
    .await;
    for r in who["recipients"].as_array().unwrap() {
        assert!(r["delivered_at"].is_null(), "nobody fetched yet: {r}");
    }
    let (titles, _) = inbox(&base, Who::Session(&ayse)).await;
    assert_eq!(titles, vec!["Ranks meet at five".to_string()]);
    for who in [Who::Key(&ali_key), Who::Key(&bot_key)] {
        let (titles, _) = inbox(&base, who).await;
        assert!(titles.is_empty());
    }
    let (_, who) = get(
        format!("{base}/notifications/{id}/recipients"),
        Who::Session(&master),
    )
    .await;
    let ayse_row = who["recipients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "ayse")
        .unwrap()
        .clone();
    assert!(ayse_row["delivered_at"].is_u64(), "{ayse_row}");
    let master_row = who["recipients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] != "ayse")
        .unwrap()
        .clone();
    assert!(
        master_row["delivered_at"].is_null(),
        "the Master's own list was not fetched: {master_row}"
    );
}
