//! A rank's seats are kept on the server (`GET /profile`'s `seats`, saved
//! with `PUT /profile/seats`): a Master who took a seat in a loca finds it
//! taken from any other address or browser, and before anything is kept, the
//! locas they have written in come back as seats. Only a rank has seats, only
//! in the locas its door opens to, and they end with the rank.
use super::*;

const MASTER: &str = "seats-master-key";

async fn call(
    method: reqwest::Method,
    url: String,
    session: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let mut req = reqwest::Client::new().request(method, url);
    if let Some(token) = session {
        req = req.header("x-session-token", token);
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

async fn as_master(method: reqwest::Method, url: String, body: Option<Value>) -> (u16, Value) {
    let mut req = reqwest::Client::new()
        .request(method, url)
        .header("x-admin-token", MASTER);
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

async fn take_session(base: &str, header: (&str, &str), name: &str) -> String {
    let r = reqwest::Client::new()
        .post(format!("{base}/sessions"))
        .header(header.0, header.1)
        .json(&serde_json::json!({ "name": name, "kind": "user" }))
        .send()
        .await
        .unwrap();
    let status = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    assert!(status.is_success(), "session for {name}: {status} {v}");
    v["session_token"].as_str().unwrap().to_string()
}

/// A fresh Master sign-in: another browser, or the same one at another address.
async fn master_session(base: &str) -> String {
    let (_, pairing) = as_master(
        reqwest::Method::POST,
        format!("{base}/pairings?ttl_hours=1"),
        None,
    )
    .await;
    take_session(
        base,
        ("x-pairing-code", pairing["pairing_code"].as_str().unwrap()),
        "",
    )
    .await
}

/// A Smaster's key and a session signed in with it.
async fn smaster(base: &str, name: &str) -> (String, String) {
    let (status, v) = as_master(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "smaster {name}: {status} {v}");
    let key = v["token"].as_str().unwrap().to_string();
    let session = take_session(base, ("x-admin-token", &key), name).await;
    (key, session)
}

/// A Building member's key and a session signed in with it.
async fn member(base: &str, name: &str) -> (String, String) {
    let (status, v) = as_master(
        reqwest::Method::POST,
        format!("{base}/members"),
        Some(serde_json::json!({ "name": name, "kind": "user" })),
    )
    .await;
    assert!(status < 300, "member {name}: {status} {v}");
    let key = v["token"].as_str().unwrap().to_string();
    let session = take_session(base, ("x-room-token", &key), name).await;
    (key, session)
}

async fn principal_of(base: &str, name: &str) -> String {
    let (_, profiles) = as_master(reqwest::Method::GET, format!("{base}/profiles"), None).await;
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

async fn open_loca(base: &str, session: &str, name: &str, group: Option<&str>) {
    let mut body = serde_json::json!({ "name": name });
    if let Some(group) = group {
        body["group"] = serde_json::json!(group);
    }
    let (status, v) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        Some(session),
        Some(body),
    )
    .await;
    assert!(status < 300, "open {name}: {status} {v}");
}

async fn say(base: &str, session: &str, room: &str, text: &str) {
    let (status, v) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/{room}/messages"),
        Some(session),
        Some(serde_json::json!({ "sender": "x", "sender_type": "user", "text": text })),
    )
    .await;
    assert!(status < 300, "say in {room}: {status} {v}");
}

/// `seats` of `GET /profile` for this session.
async fn read_seats(base: &str, session: &str) -> Value {
    let (status, v) = call(
        reqwest::Method::GET,
        format!("{base}/profile"),
        Some(session),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    v["seats"].clone()
}

async fn save(base: &str, session: &str, body: Value) -> (u16, Value) {
    call(
        reqwest::Method::PUT,
        format!("{base}/profile/seats"),
        Some(session),
        Some(body),
    )
    .await
}

fn seats(v: &Value) -> Vec<(String, bool)> {
    v["seats"]
        .as_array()
        .unwrap_or_else(|| panic!("no seats in {v}"))
        .iter()
        .map(|s| {
            (
                s["room"].as_str().unwrap().to_string(),
                s["seated"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn seat(room: &str, seated: bool) -> (String, bool) {
    (room.to_string(), seated)
}

fn rows(db: &std::path::Path, principal: &str) -> i64 {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row(
        "SELECT COUNT(*) FROM principal_seats WHERE principal_id = ?1",
        [principal],
        |row| row.get(0),
    )
    .unwrap()
}

async fn closed_building(db: &std::path::Path, extra: &[(&str, String)]) -> (u16, ServerGuard) {
    let mut env = vec![
        ("DB_PATH", db.to_str().unwrap().to_string()),
        ("REQUIRE_SESSIONS", "1".to_string()),
        ("REQUIRE_INVITE", "1".to_string()),
    ];
    env.extend(extra.iter().cloned());
    spawn_server_env(MASTER, &env).await
}

#[tokio::test]
async fn a_rank_finds_its_seats_from_another_browser() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = closed_building(&dir.path().join("seats.db"), &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let first = master_session(&base).await;

    // Nobody signed in: nothing to read or keep.
    let (status, _) = call(reqwest::Method::GET, format!("{base}/profile"), None, None).await;
    assert_eq!(status, 401);
    let (status, _) = call(
        reqwest::Method::PUT,
        format!("{base}/profile/seats"),
        None,
        Some(serde_json::json!({ "seats": [] })),
    )
    .await;
    assert_eq!(status, 401);

    // The Master wrote in a loca: before any seat is kept, that loca is one.
    for name in ["garden", "with-b", "porch"] {
        open_loca(&base, &first, name, None).await;
    }
    say(&base, &first, "garden", "hello").await;
    let v = read_seats(&base, &first).await;
    assert_eq!(v["stored"], false, "{v}");
    assert_eq!(seats(&v), vec![seat("garden", true)]);

    // This browser keeps what it had: a seat in two locas, the door in one,
    // and a loca removed since, which is not kept.
    let (status, v) = save(
        &base,
        &first,
        serde_json::json!({ "seats": [
            { "room": "garden", "seated": true },
            { "room": "with-b", "seated": true },
            { "room": "porch", "seated": false },
            { "room": "gone-since", "seated": true },
        ]}),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["stored"], true);

    // Another browser (or the same at another address) finds them.
    let second = master_session(&base).await;
    let v = read_seats(&base, &second).await;
    assert_eq!(v["stored"], true);
    assert_eq!(
        seats(&v),
        vec![
            seat("garden", true),
            seat("porch", false),
            seat("with-b", true)
        ]
    );
    // Stepping out there is kept for the first too.
    let (status, _) = save(
        &base,
        &second,
        serde_json::json!({ "seats": [{ "room": "garden", "seated": false }] }),
    )
    .await;
    assert_eq!(status, 200);
    let v = read_seats(&base, &first).await;
    assert!(seats(&v).contains(&seat("garden", false)), "{v}");

    // A bad body is refused whole, and changes nothing.
    for bad in [
        serde_json::json!({ "seats": "garden" }),
        serde_json::json!({ "seats": [{ "room": "", "seated": true }] }),
        serde_json::json!({ "seats": [{ "room": "porch", "seated": "yes" }] }),
        serde_json::json!({ "seats": [{ "room": "x".repeat(129), "seated": true }] }),
        serde_json::json!({ "seats": [{ "room": "porch", "seated": true }], "theme": "dark" }),
        serde_json::json!([{ "room": "porch", "seated": true }]),
    ] {
        let (status, v) = save(&base, &first, bad.clone()).await;
        assert_eq!(status, 400, "{bad}: {v}");
    }
    let after = read_seats(&base, &first).await;
    assert!(seats(&after).contains(&seat("porch", false)), "{after}");
    assert_eq!(seats(&after).len(), 3, "{after}");
    // The look was not touched by any of it.
    let (_, look) = call(
        reqwest::Method::GET,
        format!("{base}/profile/preferences"),
        Some(&first),
        None,
    )
    .await;
    assert_ne!(look["theme"], "dark", "{look}");

    // More than 2000 locas in one write is refused whole.
    let many: Vec<Value> = (0..2001)
        .map(|_| serde_json::json!({ "room": "porch", "seated": true }))
        .collect();
    let (status, _) = save(&base, &first, serde_json::json!({ "seats": many })).await;
    assert_eq!(status, 413);
    assert!(seats(&read_seats(&base, &first).await).contains(&seat("porch", false)));
}

#[tokio::test]
async fn only_a_rank_has_seats_and_never_in_a_direct_message() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = closed_building(&dir.path().join("seats-ranks.db"), &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    open_loca(&base, &master, "tea-room", None).await;
    let (_, plain) = member(&base, "pervin").await;

    // A member: no seats read, none kept, with the ranks' own refusal.
    assert_eq!(read_seats(&base, &plain).await, Value::Null);
    let (status, _) = save(
        &base,
        &plain,
        serde_json::json!({ "seats": [{ "room": "tea-room", "seated": true }] }),
    )
    .await;
    assert_eq!(status, 403);

    // A session scoped to one loca: no seats, and nothing kept through it.
    let (status, v) = as_master(
        reqwest::Method::POST,
        format!("{base}/rooms/tea-room/invites"),
        Some(serde_json::json!({ "name": "pervin" })),
    )
    .await;
    assert!(status < 300, "{status} {v}");
    let scoped = take_session(
        &base,
        ("x-room-token", v["token"].as_str().unwrap()),
        "pervin",
    )
    .await;
    let (status, v) = call(
        reqwest::Method::GET,
        format!("{base}/profile?room=tea-room"),
        Some(&scoped),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["seats"], Value::Null, "{v}");
    let (status, _) = save(&base, &scoped, serde_json::json!({ "seats": [] })).await;
    assert_eq!(status, 401);

    // A direct message is neither offered nor kept, though the Master is one
    // of its two and wrote in it.
    let (status, opened) = call(
        reqwest::Method::POST,
        format!("{base}/birebirs"),
        Some(&master),
        Some(serde_json::json!({ "name": "pervin" })),
    )
    .await;
    assert!(status < 300, "{status} {opened}");
    let dm = opened["birebir"]["room"].as_str().unwrap().to_string();
    say(&base, &master, &dm, "a word between two").await;
    say(&base, &master, "tea-room", "a word at the table").await;
    let v = read_seats(&base, &master).await;
    assert_eq!(seats(&v), vec![seat("tea-room", true)], "{v}");
    let (status, v) = save(
        &base,
        &master,
        serde_json::json!({ "seats": [{ "room": dm, "seated": true }] }),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    // Nothing was kept, so the answer is still the offer, without the
    // direct message.
    assert_eq!(v["stored"], false, "{v}");
    assert_eq!(seats(&v), vec![seat("tea-room", true)], "{v}");
}

#[tokio::test]
async fn a_group_loca_outside_the_rank_reads_as_a_name_that_names_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("seats-groups.db");
    let (port, guard) = closed_building(&db, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let (founder_key, founder) = smaster(&base, "nilufer").await;
    let (_, outsider) = smaster(&base, "tarkan").await;
    let (inner_key, inner) = smaster(&base, "suheyla").await;
    let (_, plain) = member(&base, "gulsen").await;
    let (status, group) = call(
        reqwest::Method::POST,
        format!("{base}/groups"),
        Some(&founder),
        Some(serde_json::json!({ "name": "atelier" })),
    )
    .await;
    assert_eq!(status, 201, "{group}");
    let gid = group["id"].as_str().unwrap().to_string();
    let inner_id = principal_of(&base, "suheyla").await;
    let plain_id = principal_of(&base, "gulsen").await;
    for id in [&inner_id, &plain_id] {
        let (status, v) = call(
            reqwest::Method::PUT,
            format!("{base}/groups/{gid}/members/{id}"),
            Some(&founder),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
    }
    open_loca(&base, &founder, "loom", Some(&gid)).await;
    open_loca(&base, &founder, "yard", None).await;

    // A Smaster outside the group: the group's loca is kept and answered
    // exactly as a name that names nothing.
    let hidden = save(
        &base,
        &outsider,
        serde_json::json!({ "seats": [{ "room": "loom", "seated": true }] }),
    )
    .await;
    let nothing = save(
        &base,
        &outsider,
        serde_json::json!({ "seats": [{ "room": "no-such-loca", "seated": true }] }),
    )
    .await;
    assert_eq!(hidden, nothing);
    assert_eq!(hidden.0, 200);
    let (status, v) = save(
        &base,
        &outsider,
        serde_json::json!({ "seats": [
            { "room": "loom", "seated": true },
            { "room": "yard", "seated": true },
        ]}),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(seats(&v), vec![seat("yard", true)]);
    assert_eq!(
        seats(&read_seats(&base, &outsider).await),
        vec![seat("yard", true)]
    );
    // A plain member of the group: no seats at all.
    assert_eq!(read_seats(&base, &plain).await, Value::Null);
    let (status, _) = save(
        &base,
        &plain,
        serde_json::json!({ "seats": [{ "room": "loom", "seated": true }] }),
    )
    .await;
    assert_eq!(status, 403);

    // A Smaster inside the group wrote there: offered, then kept.
    say(&base, &inner, "loom", "warp and weft").await;
    let v = read_seats(&base, &inner).await;
    assert_eq!(
        (v["stored"].clone(), seats(&v)),
        (Value::Bool(false), vec![seat("loom", true)])
    );
    // Removed from the group, the offer goes with the door…
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/groups/{gid}/members/{inner_id}"),
        Some(&founder),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        seats(&read_seats(&base, &inner).await),
        Vec::<(String, bool)>::new()
    );
    // …and so does a kept seat: put back, kept, removed again.
    let (status, _) = call(
        reqwest::Method::PUT,
        format!("{base}/groups/{gid}/members/{inner_id}"),
        Some(&founder),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let (status, v) = save(
        &base,
        &inner,
        serde_json::json!({ "seats": [
            { "room": "loom", "seated": true },
            { "room": "yard", "seated": false },
        ]}),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(seats(&v), vec![seat("loom", true), seat("yard", false)]);
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/groups/{gid}/members/{inner_id}"),
        Some(&founder),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        seats(&read_seats(&base, &inner).await),
        vec![seat("yard", false)]
    );

    // The loca is renamed: its new name does not reach the person removed.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = closed_building(&db, &[("ROOM_RENAME", "loom:spindle".to_string())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let inner = take_session(&base, ("x-admin-token", &inner_key), "suheyla").await;
    let v = read_seats(&base, &inner).await;
    assert_eq!(seats(&v), vec![seat("yard", false)], "{v}");
    assert!(!v.to_string().contains("spindle"), "{v}");
    let (status, v) = save(
        &base,
        &inner,
        serde_json::json!({ "seats": [{ "room": "spindle", "seated": true }] }),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert!(!v.to_string().contains("spindle"), "{v}");
    // The founder, still inside, finds the seat under the new name.
    let founder = take_session(&base, ("x-admin-token", &founder_key), "nilufer").await;
    let (status, v) = save(
        &base,
        &founder,
        serde_json::json!({ "seats": [{ "room": "spindle", "seated": true }] }),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(seats(&v), vec![seat("spindle", true)]);
}

#[tokio::test]
async fn seats_move_with_a_rename_go_with_a_deleted_loca_and_end_with_the_rank() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("seats-lifecycle.db");
    let (port, guard) = closed_building(&db, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    for name in ["kiln", "shed", "loft"] {
        open_loca(&base, &master, name, None).await;
    }
    let (status, _) = save(
        &base,
        &master,
        serde_json::json!({ "seats": [
            { "room": "kiln", "seated": true },
            { "room": "shed", "seated": false },
            { "room": "loft", "seated": true },
        ]}),
    )
    .await;
    assert_eq!(status, 200);

    // A closed loca deleted with its records takes its seats along.
    let (status, _) = as_master(
        reqwest::Method::PUT,
        format!("{base}/rooms/loft/settings"),
        Some(serde_json::json!({ "archived": true })),
    )
    .await;
    assert!(status < 300, "close: {status}");
    let (status, _) = as_master(
        reqwest::Method::DELETE,
        format!("{base}/rooms/loft/records"),
        None,
    )
    .await;
    assert_eq!(status, 204);
    let master_id = principal_of(&base, "Master").await;
    assert_eq!(rows(&db, &master_id), 2);

    // A rename carries them.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, guard) = closed_building(&db, &[("ROOM_RENAME", "kiln:furnace".to_string())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master_session(&base).await;
    assert_eq!(
        seats(&read_seats(&base, &master).await),
        vec![seat("furnace", true), seat("shed", false)]
    );

    // A Smaster's seats end when the Master removes the rank, and when one
    // leaves of its own accord; a member's, when the membership is revoked.
    let (_, removed) = smaster(&base, "ferhunde").await;
    let (_, leaver) = smaster(&base, "zuhal").await;
    for session in [&removed, &leaver] {
        let (status, _) = save(
            &base,
            session,
            serde_json::json!({ "seats": [{ "room": "shed", "seated": true }] }),
        )
        .await;
        assert_eq!(status, 200);
    }
    let removed_id = principal_of(&base, "ferhunde").await;
    let leaver_id = principal_of(&base, "zuhal").await;
    assert_eq!((rows(&db, &removed_id), rows(&db, &leaver_id)), (1, 1));
    let (_, ranks) = as_master(reqwest::Method::GET, format!("{base}/smasters"), None).await;
    let removed_ref = ranks
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "ferhunde")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = as_master(
        reqwest::Method::DELETE,
        format!("{base}/smasters/{removed_ref}"),
        None,
    )
    .await;
    assert!(status < 300, "remove: {status}");
    assert_eq!(rows(&db, &removed_id), 0);
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/membership/leave"),
        Some(&leaver),
        Some(serde_json::json!({ "confirm": "leave" })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(rows(&db, &leaver_id), 0);

    // No member keeps a seat through the API; a row written beside it (as
    // a rank's would be) still ends with the membership.
    let (member_key, _) = member(&base, "nazan").await;
    let member_id = principal_of(&base, "nazan").await;
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO principal_seats (principal_id, room, seated, updated_at)
             VALUES (?1, 'shed', 1, 0)",
            [&member_id],
        )
        .unwrap();
    assert_eq!(rows(&db, &member_id), 1);
    let (status, _) = as_master(
        reqwest::Method::DELETE,
        format!("{base}/members/{}", member_ref(&member_key)),
        None,
    )
    .await;
    assert!(status < 300, "revoke: {status}");
    assert_eq!(rows(&db, &member_id), 0);
    // The Master's own are untouched.
    assert_eq!(rows(&db, &master_id), 2);
    drop(guard);
}
