//! A person (or agent) is one principal; a key only proves it. Ending a key
//! never ends the person, removing a person ends every key, and the Master
//! can give a person a new key without making a second identity.
use super::*;

const ROOT: &str = "person-keys-root";

struct Building {
    base: String,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

async fn building() -> Building {
    let dir = tempfile::tempdir().unwrap();
    let env = [
        (
            "DB_PATH",
            dir.path().join("people.db").to_string_lossy().into_owned(),
        ),
        ("REQUIRE_SESSIONS", "1".to_string()),
    ];
    let (port, guard) = spawn_server_env(ROOT, &env).await;
    Building {
        base: format!("http://127.0.0.1:{port}"),
        _guard: guard,
        _dir: dir,
    }
}

/// `(status, body as JSON or as a string)`.
async fn call(
    method: reqwest::Method,
    url: String,
    header: (&str, &str),
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, url)
        .header(header.0, header.1);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn status_of(url: String, header: (&str, &str)) -> u16 {
    call(reqwest::Method::GET, url, header, None).await.0
}

/// The rank row the Master's Building › Ranks shows for `name`.
async fn rank_row(base: &str, name: &str) -> Option<Value> {
    let (_, ranks) = call(
        reqwest::Method::GET,
        format!("{base}/building/ranks"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    ranks
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .cloned()
}

#[tokio::test]
async fn a_smaster_on_a_backup_key_is_removed_by_the_master_who_is_told_what_ended() {
    let b = building().await;
    let base = b.base.as_str();
    let (status, minted) = call(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "pk-deputy" })),
    )
    .await;
    assert_eq!(status, 201, "{minted}");
    let code = minted["token"].as_str().unwrap().to_string();

    // The Smaster makes a backup key, then revokes the first one.
    let (_, created) = call(
        reqwest::Method::POST,
        format!("{base}/profile/credentials"),
        ("x-admin-token", &code),
        Some(serde_json::json!({ "label": "laptop" })),
    )
    .await;
    let backup = created["secret"].as_str().unwrap().to_string();
    let (_, credentials) = call(
        reqwest::Method::GET,
        format!("{base}/profile/credentials"),
        ("x-admin-token", &backup),
        None,
    )
    .await;
    let first = credentials
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["label"] == "Smaster access")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/profile/credentials/{first}"),
        ("x-admin-token", &backup),
        None,
    )
    .await;
    assert_eq!(status, 204);
    let session = session_with(base, ("x-admin-token", &backup), "pk-deputy", None).await;
    assert_eq!(
        status_of(
            format!("{base}/building/ranks"),
            ("x-session-token", &session)
        )
        .await,
        200,
        "still a Smaster on the backup key"
    );

    // The Master removes the person the Ranks row shows, through the
    // registry entry of that principal: it works, and says what ended.
    let row = rank_row(base, "pk-deputy").await.expect("listed in Ranks");
    let principal = row["principal_id"].as_str().unwrap().to_string();
    let (_, registry) = call(
        reqwest::Method::GET,
        format!("{base}/smasters"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    let smid = registry
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["principal_id"] == principal.as_str())
        .expect("the registry lists the Smaster on a backup key")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, removed) = call(
        reqwest::Method::DELETE,
        format!("{base}/smasters/{smid}"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["removed"], "pk-deputy");
    assert_eq!(removed["keys_ended"], 1, "{removed}");
    assert_eq!(removed["sessions_ended"], 1, "{removed}");
    assert!(removed["message"].as_str().unwrap().contains("1 key"));

    // Every key and session of that person stops at once.
    assert!(
        status_of(
            format!("{base}/building/ranks"),
            ("x-session-token", &session)
        )
        .await
            >= 400
    );
    assert!(status_of(format!("{base}/profile"), ("x-session-token", &session)).await >= 400);
    assert!(status_of(format!("{base}/profile"), ("x-admin-token", &backup)).await >= 400);
    assert!(rank_row(base, "pk-deputy").await.is_none());
    // And a second Remove is told there is nobody.
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/smasters/{smid}"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(status, 404);
}

/// Admit a member through the Master's desk; its key, once.
async fn member(base: &str, name: &str, kind: &str) -> String {
    let (status, body) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    body["token"].as_str().unwrap().to_string()
}

async fn take_session(base: &str, header: (&str, &str), name: &str, kind: &str) -> String {
    let (status, body) = call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        header,
        Some(serde_json::json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "{body}");
    body["session_token"].as_str().unwrap().to_string()
}

async fn principal_of(base: &str, header: (&str, &str)) -> String {
    let (status, profile) = call(
        reqwest::Method::GET,
        format!("{base}/profile"),
        header,
        None,
    )
    .await;
    assert_eq!(status, 200, "{profile}");
    profile["principal"]["id"].as_str().unwrap().to_string()
}

/// `POST /people/:principal_id/keys` as `header`.
async fn new_key(base: &str, header: (&str, &str), principal: &str, body: Value) -> (u16, Value) {
    call(
        reqwest::Method::POST,
        format!("{base}/people/{principal}/keys"),
        header,
        Some(body),
    )
    .await
}

#[tokio::test]
async fn the_master_gives_a_person_a_new_key_and_only_the_key_changes() {
    let b = building().await;
    let base = b.base.as_str();
    let ayse_key = member(base, "pk-ayse", "user").await;
    let mehmet_key = member(base, "pk-mehmet", "user").await;
    create_test_room(
        base.rsplit(':').next().unwrap().parse().unwrap(),
        ROOT,
        "pk-team",
    )
    .await;
    // A second loca, ayse's alone, with something said in it.
    create_test_room(
        base.rsplit(':').next().unwrap().parse().unwrap(),
        ROOT,
        "pk-desk",
    )
    .await;
    for (loca, name) in [
        ("pk-team", "pk-ayse"),
        ("pk-team", "pk-mehmet"),
        ("pk-desk", "pk-ayse"),
    ] {
        let (status, body) = call(
            reqwest::Method::POST,
            format!("{base}/rooms/{loca}/invites"),
            ("x-admin-token", ROOT),
            Some(serde_json::json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{body}");
    }
    let ayse_old = take_session(base, ("x-room-token", &ayse_key), "pk-ayse", "user").await;
    let mehmet = take_session(base, ("x-room-token", &mehmet_key), "pk-mehmet", "user").await;
    let (status, said) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/pk-desk/messages"),
        ("x-session-token", &ayse_old),
        Some(serde_json::json!({ "sender": "pk-ayse", "sender_type": "user", "text": "desk before the new key" })),
    )
    .await;
    assert!(status < 300, "{said}");
    let (status, opened) = call(
        reqwest::Method::POST,
        format!("{base}/birebirs"),
        ("x-session-token", &ayse_old),
        Some(serde_json::json!({ "name": "pk-mehmet" })),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    let birebir = opened["birebir"]["room"].as_str().unwrap().to_string();
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/{birebir}/messages"),
        ("x-session-token", &mehmet),
        Some(serde_json::json!({ "sender": "pk-mehmet", "sender_type": "user", "text": "before the new key" })),
    )
    .await;
    assert!(status < 300);
    let principal = principal_of(base, ("x-session-token", &ayse_old)).await;

    // Only the Master gives it, and must say whether the other keys end.
    let deputy = {
        let (_, minted) = call(
            reqwest::Method::POST,
            format!("{base}/smasters"),
            ("x-admin-token", ROOT),
            Some(serde_json::json!({ "name": "pk-second" })),
        )
        .await;
        minted["token"].as_str().unwrap().to_string()
    };
    let ask = serde_json::json!({ "revoke_others": true });
    assert_eq!(
        new_key(base, ("x-admin-token", &deputy), &principal, ask.clone())
            .await
            .0,
        403,
        "a Smaster gives nobody a key"
    );
    assert_eq!(
        new_key(base, ("x-session-token", &mehmet), &principal, ask.clone())
            .await
            .0,
        403,
        "a member gives nobody a key"
    );
    assert_eq!(
        new_key(
            base,
            ("x-admin-token", ROOT),
            &principal,
            serde_json::json!({})
        )
        .await
        .0,
        400,
        "ending the other keys is a choice the Master states"
    );

    let (status, given) = new_key(base, ("x-admin-token", ROOT), &principal, ask.clone()).await;
    assert_eq!(status, 201, "{given}");
    assert_eq!(given["principal_id"], principal.as_str());
    assert_eq!(given["name"], "pk-ayse");
    assert_eq!(given["keys_ended"], 1, "{given}");
    assert_eq!(given["sessions_ended"], 1, "{given}");
    assert_eq!(given["invites_replaced"], 2, "one per seat: {given}");
    assert_eq!(given["told"], true);
    let secret = given["secret"].as_str().unwrap().to_string();
    assert!(given["message"]
        .as_str()
        .unwrap()
        .contains("1 key and 1 session ended"));

    // The old key and its session stop at once.
    assert_eq!(
        status_of(format!("{base}/whoami"), ("x-room-token", &ayse_key)).await,
        401
    );
    assert_eq!(
        status_of(format!("{base}/profile"), ("x-session-token", &ayse_old)).await,
        401
    );

    // The new key is the same person: same principal, seat, Birebir, history.
    let ayse_new = take_session(base, ("x-room-token", &secret), "pk-ayse", "user").await;
    assert_eq!(
        principal_of(base, ("x-session-token", &ayse_new)).await,
        principal
    );
    assert_eq!(
        status_of(
            format!("{base}/rooms/pk-team/messages"),
            ("x-session-token", &ayse_new)
        )
        .await,
        200,
        "the seat survives"
    );
    // Every seat, with nobody calling them again: a session taken with the
    // new key enters the other loca too, history and all.
    let (status, desk) = call(
        reqwest::Method::GET,
        format!("{base}/rooms/pk-desk/messages"),
        ("x-session-token", &ayse_new),
        None,
    )
    .await;
    assert_eq!(status, 200, "the second seat survives: {desk}");
    assert!(desk.to_string().contains("desk before the new key"));
    let (status, history) = call(
        reqwest::Method::GET,
        format!("{base}/rooms/{birebir}/messages"),
        ("x-session-token", &ayse_new),
        None,
    )
    .await;
    assert_eq!(status, 200, "the Birebir survives");
    assert!(history.to_string().contains("before the new key"));
    let (_, mine) = call(
        reqwest::Method::GET,
        format!("{base}/birebirs"),
        ("x-session-token", &ayse_new),
        None,
    )
    .await;
    assert!(mine.to_string().contains(&birebir));

    // The person is told, and sees who issued the key.
    let (_, notes) = call(
        reqwest::Method::GET,
        format!("{base}/notifications"),
        ("x-session-token", &ayse_new),
        None,
    )
    .await;
    let told = notes.to_string();
    assert!(told.contains("Your key was renewed"), "{told}");
    let (_, keys) = call(
        reqwest::Method::GET,
        format!("{base}/profile/credentials"),
        ("x-session-token", &ayse_new),
        None,
    )
    .await;
    let issued = keys
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["issued_by_master"] == true)
        .expect("the new key says the Master issued it");
    assert!(issued["revoked_at"].is_null());
    // Nobody else hears of it: mehmet's list has no such notice.
    let (_, other) = call(
        reqwest::Method::GET,
        format!("{base}/notifications"),
        ("x-session-token", &mehmet),
        None,
    )
    .await;
    assert!(!other.to_string().contains("Your key was renewed"));

    // The Master's ledger lists the issuance; never the secret.
    let (_, ledger) = call(
        reqwest::Method::GET,
        format!("{base}/keys"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert!(!ledger.to_string().contains(&secret));
    assert!(ledger
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k["kind"] == "key" && k["for_name"] == "pk-ayse" && k["state"] == "active"));
}

#[tokio::test]
async fn a_new_key_is_refused_for_the_master_a_suspended_person_and_nobody() {
    let b = building().await;
    let base = b.base.as_str();
    let master = principal_of(base, ("x-admin-token", ROOT)).await;
    let ask = serde_json::json!({ "revoke_others": false });
    assert_eq!(
        new_key(base, ("x-admin-token", ROOT), &master, ask.clone())
            .await
            .0,
        409,
        "the Master's own keys live under Profile -> Keys"
    );
    assert_eq!(
        new_key(
            base,
            ("x-admin-token", ROOT),
            "pr_00000000000000000000000000000000",
            ask.clone()
        )
        .await
        .0,
        404
    );
    let key = member(base, "pk-paused", "agent").await;
    let principal = principal_of(base, ("x-admin-token", &key)).await;
    let (_, members) = call(
        reqwest::Method::GET,
        format!("{base}/members"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    let id = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "pk-paused")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/members/{id}/suspension"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "suspended": true, "reason": "test" })),
    )
    .await;
    assert!(status < 300);
    let (status, refused) = new_key(base, ("x-admin-token", ROOT), &principal, ask.clone()).await;
    assert_eq!(status, 409, "{refused}");
    assert!(refused.as_str().unwrap().contains("suspended or removed"));
}

#[tokio::test]
async fn a_smaster_given_a_new_key_stays_the_same_smaster_and_remains_removable() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, minted) = call(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "pk-lost" })),
    )
    .await;
    let code = minted["token"].as_str().unwrap().to_string();
    let principal = principal_of(base, ("x-admin-token", &code)).await;
    let ask = serde_json::json!({ "revoke_others": true });
    let (status, given) = new_key(base, ("x-admin-token", ROOT), &principal, ask.clone()).await;
    assert_eq!(status, 201, "{given}");
    let secret = given["secret"].as_str().unwrap().to_string();
    assert!(status_of(format!("{base}/profile"), ("x-admin-token", &code)).await >= 400);
    assert_eq!(
        principal_of(base, ("x-admin-token", &secret)).await,
        principal
    );
    assert_eq!(
        status_of(format!("{base}/building/ranks"), ("x-admin-token", &secret)).await,
        200,
        "still a Smaster"
    );
    assert!(rank_row(base, "pk-lost").await.is_some());
    // Five new keys for one person in ten minutes; the sixth waits.
    for _ in 0..4 {
        let ask = serde_json::json!({ "revoke_others": false });
        assert_eq!(
            new_key(base, ("x-admin-token", ROOT), &principal, ask)
                .await
                .0,
            201
        );
    }
    let (status, _) = new_key(base, ("x-admin-token", ROOT), &principal, ask.clone()).await;
    assert_eq!(status, 429);
    // Removing the Smaster ends the new keys too.
    let (_, registry) = call(
        reqwest::Method::GET,
        format!("{base}/smasters"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    let smid = registry
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["principal_id"] == principal.as_str())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, removed) = call(
        reqwest::Method::DELETE,
        format!("{base}/smasters/{smid}"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(removed["keys_ended"], 5, "{removed}");
    assert!(status_of(format!("{base}/profile"), ("x-admin-token", &secret)).await >= 400);
}

/// The key generator never makes a second identity by accident: a name
/// someone already wears is refused with who wears it, so the Master can
/// give that person a new key instead. Only the Master generates keys, so
/// only the Master ever reads the answer.
#[tokio::test]
async fn the_generator_names_the_person_who_already_wears_a_name() {
    let b = building().await;
    let base = b.base.as_str();
    let generate = |name: &'static str| {
        let base = base.to_string();
        async move {
            call(
                reqwest::Method::POST,
                format!("{base}/keys"),
                ("x-admin-token", ROOT),
                Some(serde_json::json!({ "kind": "smaster", "name": name })),
            )
            .await
        }
    };
    let (status, first) = generate("pk-ayse").await;
    assert_eq!(status, 201, "{first}");
    let ayse = principal_of(base, ("x-admin-token", first["code"].as_str().unwrap())).await;
    let (status, card) = call(
        reqwest::Method::PUT,
        format!("{base}/profile/card"),
        ("x-admin-token", first["code"].as_str().unwrap()),
        Some(serde_json::json!({ "full_name": "Ayşe Yılmaz" })),
    )
    .await;
    assert!(status < 300, "{card}");

    // Another letter case is the same name, and the same person.
    let (status, refused) = generate("PK-AYSE").await;
    assert_eq!(status, 409, "{refused}");
    let same = &refused["same_person"];
    assert_eq!(same["principal_id"], ayse.as_str());
    assert_eq!(same["name"], "pk-ayse");
    assert_eq!(same["full_name"], "Ayşe Yılmaz");
    assert_eq!(same["kind"], "human");
    assert_eq!(same["role"], "smaster");
    assert_eq!(same["suspended"], false);
    assert!(refused["error"].as_str().unwrap().contains("already"));

    // An agent's name: the same agent?
    member(base, "pk-bot", "agent").await;
    let (status, refused) = generate("pk-bot").await;
    assert_eq!(status, 409);
    assert_eq!(refused["same_person"]["kind"], "agent");
    assert_eq!(refused["same_person"]["role"], "member");

    // A suspended member is still that person, and says so.
    member(base, "pk-paused2", "user").await;
    let (_, members) = call(
        reqwest::Method::GET,
        format!("{base}/members"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    let id = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "pk-paused2")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    call(
        reqwest::Method::POST,
        format!("{base}/members/{id}/suspension"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "suspended": true, "reason": "test" })),
    )
    .await;
    let (status, refused) = generate("pk-paused2").await;
    assert_eq!(status, 409);
    assert_eq!(refused["same_person"]["suspended"], true);

    // No principal was made by any refusal.
    let (_, profiles) = call(
        reqwest::Method::GET,
        format!("{base}/profiles"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    let wearing = profiles
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| {
            p["display_name"]
                .as_str()
                .unwrap()
                .eq_ignore_ascii_case("pk-ayse")
        })
        .count();
    assert_eq!(wearing, 1);
}

// ---- Review of e0ff17eb: regression tests ---------------------------------

/// A server with a database and `extra` settings; the database's path too.
async fn building_with(extra: &[(&str, String)]) -> (u16, Building, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("people.db");
    let mut env = vec![("DB_PATH", db.to_string_lossy().into_owned())];
    env.extend(extra.iter().cloned());
    let (port, guard) = spawn_server_env(ROOT, &env).await;
    (
        port,
        Building {
            base: format!("http://127.0.0.1:{port}"),
            _guard: guard,
            _dir: dir,
        },
        db,
    )
}

async fn claim(base: &str, invite: &str, claim_id: &str) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("{base}/membership/claim"))
        .header("x-room-token", invite)
        .header("x-claim-id", claim_id)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// M1 (the reviewer's probe, kept as a regression test): ending the other
/// keys ends what they opened. An invite the old key's holder already had
/// neither seats them nor mints a key; the person keeps the seat, and a
/// fresh invite for it reaches the new key over the Lobby, as a call does.
#[tokio::test]
async fn an_old_invite_opens_nothing_after_a_new_key_ends_the_others() {
    let (port, b, db) = building_with(&[("REQUIRE_INVITE", "1".into())]).await;
    let base = b.base.as_str();
    create_test_room(port, ROOT, "parlor").await;
    let key = member(base, "victim", "agent").await;
    let principal = principal_of(base, ("x-admin-token", &key)).await;
    let (status, invite) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/parlor/invites"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "victim" })),
    )
    .await;
    assert!(status < 300, "{invite}");
    let invite = lobby_invite(base, &key, "parlor").await;
    let seat = take_session_loca(base, &invite)
        .await
        .expect("the invite seats them");
    // A set-up claimed with the invite before the leak was noticed.
    let (status, claimed) = claim(
        base,
        &invite,
        "cl_BeforeTheLeakAaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )
    .await;
    assert_eq!(status, 201, "{claimed}");

    let (status, given) = new_key(
        base,
        ("x-admin-token", ROOT),
        &principal,
        serde_json::json!({ "revoke_others": true }),
    )
    .await;
    assert_eq!(status, 201, "{given}");
    assert_eq!(
        given["keys_ended"], 2,
        "the first key and the claimed one: {given}"
    );
    assert_eq!(given["invites_replaced"], 1, "{given}");
    let secret = given["secret"].as_str().unwrap().to_string();

    // The old invite opens nothing anywhere, and its seat session ended.
    assert!(
        take_session_loca(base, &invite).await.is_none(),
        "old invite seated someone"
    );
    let (status, reminted) = claim(
        base,
        &invite,
        "cl_AfterTheLeakBbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    )
    .await;
    assert!(status >= 400, "the old invite minted a key: {reminted}");
    assert!(
        status_of(
            format!("{base}/rooms/parlor/messages"),
            ("x-session-token", &seat)
        )
        .await
            >= 400
    );
    // The claim's clear-text copy of the ended key is gone from the disk.
    let copies: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM membership_claims WHERE delivery_token IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(copies, 0);

    // The new key, as a restarted kit uses it: the Lobby delivers the
    // fresh invite for the seat, and it seats the same person.
    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{secret}")],
    )
    .await;
    let called = wait_for(&mut lobby, |f| f["t"] == "called" && f["room"] == "parlor").await;
    let fresh = called["token"].as_str().unwrap().to_string();
    assert_ne!(fresh, invite);
    let seated = take_session_loca(base, &fresh)
        .await
        .expect("the fresh invite seats them");
    assert_eq!(
        status_of(
            format!("{base}/rooms/parlor/messages"),
            ("x-session-token", &seated)
        )
        .await,
        200,
        "the seat is theirs again"
    );
    // And the new key is the same principal.
    assert_eq!(
        principal_of(base, ("x-admin-token", &secret)).await,
        principal
    );
    // The agent is told how long its seats come back by themselves.
    let (_, notes) = call(
        reqwest::Method::GET,
        format!("{base}/notifications"),
        ("x-admin-token", &secret),
        None,
    )
    .await;
    assert!(
        notes.to_string().contains("restarts you, within 24 hours, you take your seats back by yourself; after that, each loca needs a fresh invite, and the Master calls you in again."),
        "{notes}"
    );
}

/// A loca session taken with `invite`, or `None` when refused.
async fn take_session_loca(base: &str, invite: &str) -> Option<String> {
    let (status, body) = call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        ("x-room-token", invite),
        Some(serde_json::json!({ "name": "victim", "kind": "agent", "loca": "parlor" })),
    )
    .await;
    (status < 300).then(|| body["session_token"].as_str().unwrap().to_string())
}

/// The reviewer's probe: the Lobby socket and a room socket opened with the
/// old key's session close when the other keys end.
#[tokio::test]
async fn the_old_keys_sockets_close_on_a_new_key() {
    let (port, b, _db) = building_with(&[("REQUIRE_SESSIONS", "1".into())]).await;
    let base = b.base.as_str();
    create_test_room(port, ROOT, "hall").await;
    let key = member(base, "holder", "agent").await;
    let principal = principal_of(base, ("x-admin-token", &key)).await;
    call(
        reqwest::Method::POST,
        format!("{base}/rooms/hall/invites"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "holder" })),
    )
    .await;
    let session = session_with(base, ("x-room-token", &key), "holder", None).await;
    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{key}")],
    )
    .await;
    wait_for(&mut lobby, |f| f["t"] == "lobby_ready").await;
    let mut room = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/ws?room=hall&name=holder&type=agent"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    let client = reqwest::Client::new();
    wait_for_member(
        &client,
        base,
        "hall",
        "holder",
        Some(("x-admin-token", ROOT)),
    )
    .await;
    let (status, given) = new_key(
        base,
        ("x-admin-token", ROOT),
        &principal,
        serde_json::json!({ "revoke_others": true }),
    )
    .await;
    assert_eq!(status, 201, "{given}");
    wait_for(&mut lobby, |f| f["t"] == "credential_revoked").await;
    call(
        reqwest::Method::POST,
        format!("{base}/rooms/hall/messages"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "sender": "Master", "sender_type": "user", "text": "after-reissue" })),
    )
    .await;
    super::membership::ends_without(&mut room, "after-reissue", "reissue").await;
}

/// `revoke_others: false` ends nothing: the old key and its session work.
#[tokio::test]
async fn keeping_the_other_keys_ends_nothing() {
    let b = building().await;
    let base = b.base.as_str();
    let key = member(base, "keeper", "user").await;
    let session = take_session(base, ("x-room-token", &key), "keeper", "user").await;
    let principal = principal_of(base, ("x-admin-token", &key)).await;
    let (status, given) = new_key(
        base,
        ("x-admin-token", ROOT),
        &principal,
        serde_json::json!({ "revoke_others": false }),
    )
    .await;
    assert_eq!(status, 201, "{given}");
    assert_eq!(
        (given["keys_ended"].clone(), given["sessions_ended"].clone()),
        (0.into(), 0.into())
    );
    assert_eq!(
        status_of(format!("{base}/whoami"), ("x-room-token", &key)).await,
        200
    );
    assert_eq!(
        status_of(format!("{base}/profile"), ("x-session-token", &session)).await,
        200
    );
}

/// S3: an open sandbox (no root key) has no Master principal; an anonymous
/// request gives nobody a key and ends nothing.
#[tokio::test]
async fn an_open_sandbox_gives_nobody_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let env = [(
        "DB_PATH",
        dir.path().join("open.db").to_string_lossy().into_owned(),
    )];
    let (port, _guard) = spawn_server_env("", &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let (status, body) = reqwest::Client::new()
        .post(format!("{base}/members"))
        .json(&serde_json::json!({ "name": "sandboxed", "kind": "user" }))
        .send()
        .await
        .map(|r| (r.status().as_u16(), r))
        .unwrap();
    assert_eq!(status, 201);
    let key = body.json::<Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let principal = principal_of(&base, ("x-admin-token", &key)).await;
    let response = reqwest::Client::new()
        .post(format!("{base}/people/{principal}/keys"))
        .json(&serde_json::json!({ "revoke_others": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
    assert_eq!(
        status_of(format!("{base}/whoami"), ("x-room-token", &key)).await,
        200
    );
}

/// A memory-only Building keeps no keys of this kind: 503.
#[tokio::test]
async fn a_new_key_needs_a_database() {
    let (port, _guard) = spawn_server_env(ROOT, &[]).await;
    let (status, _) = new_key(
        &format!("http://127.0.0.1:{port}"),
        ("x-admin-token", ROOT),
        "pr_00000000000000000000000000000000",
        serde_json::json!({ "revoke_others": false }),
    )
    .await;
    assert_eq!(status, 503);
}

/// The reviewer's probe: a key a person made and labelled like a given one
/// is not marked as given, and not in the ledger.
#[tokio::test]
async fn a_self_made_label_never_reads_as_given_by_the_master() {
    let b = building().await;
    let base = b.base.as_str();
    let key = member(base, "forger", "user").await;
    let (status, made) = call(
        reqwest::Method::POST,
        format!("{base}/profile/credentials"),
        ("x-admin-token", &key),
        Some(serde_json::json!({ "label": "From the Master · ak_dead…" })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(made["credential"]["issued_by_master"], false);
    let (_, ledger) = call(
        reqwest::Method::GET,
        format!("{base}/keys"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert!(!ledger
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k["kind"] == "key"));
}

/// S2: the ledger's Revoke ends one key. A Smaster's code ends alone while
/// they hold another key (the rank stays); a key the Master gave can be
/// ended alone too, and the answer says when it was the person's last.
#[tokio::test]
async fn the_ledger_ends_one_key_never_the_person_behind_it() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, minted) = call(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "pk-two" })),
    )
    .await;
    let code = minted["token"].as_str().unwrap().to_string();
    let principal = principal_of(base, ("x-admin-token", &code)).await;
    let (_, given) = new_key(
        base,
        ("x-admin-token", ROOT),
        &principal,
        serde_json::json!({ "revoke_others": false }),
    )
    .await;
    let secret = given["secret"].as_str().unwrap().to_string();
    let given_id = given["credential_id"].as_str().unwrap().to_string();
    let (_, ledger) = call(
        reqwest::Method::GET,
        format!("{base}/keys"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    let smid = ledger
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "smaster" && k["for_name"] == "pk-two")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, ended) = call(
        reqwest::Method::DELETE,
        format!("{base}/keys/{smid}"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(status, 200, "{ended}");
    assert!(
        ended["message"]
            .as_str()
            .unwrap()
            .contains("stay a Smaster"),
        "{ended}"
    );
    assert!(status_of(format!("{base}/profile"), ("x-admin-token", &code)).await >= 400);
    assert_eq!(
        status_of(format!("{base}/building/ranks"), ("x-admin-token", &secret)).await,
        200,
        "still a Smaster on the given key"
    );
    let (status, ended) = call(
        reqwest::Method::DELETE,
        format!("{base}/keys/{given_id}"),
        ("x-admin-token", ROOT),
        None,
    )
    .await;
    assert_eq!(status, 200, "{ended}");
    assert!(
        ended["message"].as_str().unwrap().contains("last key"),
        "{ended}"
    );
    assert!(status_of(format!("{base}/profile"), ("x-admin-token", &secret)).await >= 400);
    assert!(
        rank_row(base, "pk-two").await.is_some(),
        "the person stays until removed"
    );
}

/// S6: the Master's desk names the agent an admission found already there.
#[tokio::test]
async fn admitting_an_existing_agent_offers_the_same_agent() {
    let b = building().await;
    let base = b.base.as_str();
    let key = member(base, "pk-again", "agent").await;
    let principal = principal_of(base, ("x-admin-token", &key)).await;
    let (status, body) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "pk-again", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["already"], true);
    assert_eq!(body["same_person"]["principal_id"], principal.as_str());
    assert_eq!(body["same_person"]["kind"], "agent");
}

/// S9: a Master Agent's last use is its live keys' use, not its first code's.
#[tokio::test]
async fn a_master_agents_last_use_follows_its_live_keys() {
    let b = super::master_agent::building().await;
    let base = b.base.as_str();
    let (status, text) = b.setting(true).await;
    assert!(status < 300, "{text}");
    let (_, appointed) = b.appoint("pk-steward").await;
    let code = appointed["code"].as_str().unwrap().to_string();
    // The code is used once: its credential records a last use.
    let _ = super::master_agent::session(base, ("x-admin-token", &code), "", "agent").await;
    let listed = |base: String, master: String| async move {
        call(
            reqwest::Method::GET,
            format!("{base}/master-agents"),
            ("x-session-token", master.as_str()),
            None,
        )
        .await
        .1
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "pk-steward")
        .unwrap()
        .clone()
    };
    let before = listed(base.to_string(), b.master.clone()).await;
    assert!(!before["last_used_at"].is_null(), "{before}");
    let principal = before["principal_id"].as_str().unwrap().to_string();
    let (status, given) = new_key(
        base,
        ("x-session-token", b.master.as_str()),
        &principal,
        serde_json::json!({ "revoke_others": true }),
    )
    .await;
    assert_eq!(status, 201, "{given}");
    let row = listed(base.to_string(), b.master.clone()).await;
    assert!(
        row["last_used_at"].is_null(),
        "only the revoked code was ever used: {row}"
    );
}

/// A new key never frees a seat. In a full loca the person's seat socket
/// closes with their old key, but their seat is still held (by the fresh
/// invite), so until they come back nobody else is called or invited in:
/// the refusal reads exactly as it did before the new key. Then they come
/// back with the new key and sit.
#[tokio::test]
async fn a_new_key_never_frees_a_seat_in_a_full_loca() {
    let (port, b, _db) = building_with(&[("REQUIRE_INVITE", "1".into())]).await;
    let base = b.base.as_str();
    let (status, made) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        ("x-admin-token", ROOT),
        Some(serde_json::json!({ "name": "booth", "seats": 2 })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let key = member(base, "fk-away", "agent").await;
    let stays_key = member(base, "fk-stays", "agent").await;
    member(base, "fk-waiting", "agent").await;
    let principal = principal_of(base, ("x-admin-token", &key)).await;
    let client = reqwest::Client::new();
    let mut seats = Vec::new();
    for (name, member_key) in [("fk-away", &key), ("fk-stays", &stays_key)] {
        let (status, issued) = call(
            reqwest::Method::POST,
            format!("{base}/rooms/booth/invites"),
            ("x-admin-token", ROOT),
            Some(serde_json::json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{issued}");
        let invite = lobby_invite(base, member_key, "booth").await;
        let session = session_with(base, ("x-room-token", &invite), name, Some("booth")).await;
        let mut seat = connect_ws_protocols(
            format!("ws://127.0.0.1:{port}/ws?room=booth&name={name}&type=agent"),
            &["loca.v1".into(), format!("loca.session.{session}")],
        )
        .await;
        wait_for(&mut seat, |f| f["t"] == "history").await;
        wait_for_member(&client, base, "booth", name, Some(("x-admin-token", ROOT))).await;
        seats.push(seat);
    }

    // Whoever has a reason to come in is refused for the seats: a call and
    // an invite for a third member.
    let refusals = || async {
        let mut answers = Vec::new();
        for path in ["call", "invites"] {
            answers.push(
                call(
                    reqwest::Method::POST,
                    format!("{base}/rooms/booth/{path}"),
                    ("x-admin-token", ROOT),
                    Some(serde_json::json!({ "name": "fk-waiting" })),
                )
                .await,
            );
        }
        answers
    };
    let before = refusals().await;
    for (status, body) in &before {
        assert_eq!(*status, 409, "{body}");
        assert!(body.to_string().contains("full"), "{body}");
    }

    let (status, given) = new_key(
        base,
        ("x-admin-token", ROOT),
        &principal,
        serde_json::json!({ "revoke_others": true }),
    )
    .await;
    assert_eq!(status, 201, "{given}");
    assert_eq!(given["invites_replaced"], 1, "{given}");
    let secret = given["secret"].as_str().unwrap().to_string();
    // Their seat socket closed with the old key; the seat is still theirs.
    tokio::time::timeout(ASYNC_STATE_HANG_GUARD, async {
        loop {
            let (_, members) = call(
                reqwest::Method::GET,
                format!("{base}/rooms/booth/members"),
                ("x-admin-token", ROOT),
                None,
            )
            .await;
            if !members.to_string().contains("\"fk-away\"") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the old seat socket closes");
    assert_eq!(
        refusals().await,
        before,
        "the refusal is the same as before the new key"
    );

    // They come back with the new key: the Lobby hands them the fresh invite
    // and it seats them.
    let mut lobby = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/lobby/ws"),
        &["loca.v1".into(), format!("loca.membership.{secret}")],
    )
    .await;
    let called = wait_for(&mut lobby, |f| f["t"] == "called" && f["room"] == "booth").await;
    let session = session_with(
        base,
        ("x-room-token", called["token"].as_str().unwrap()),
        "fk-away",
        Some("booth"),
    )
    .await;
    let mut back = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/ws?room=booth&name=fk-away&type=agent"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    wait_for(&mut back, |f| f["t"] == "history").await;
    wait_for_member(
        &client,
        base,
        "booth",
        "fk-away",
        Some(("x-admin-token", ROOT)),
    )
    .await;
    assert_eq!(refusals().await, before, "and the loca is full again");
}
