//! A key is access; a human account is found again by its e-mail. The door
//! judges the key before it reads the e-mail; a free key makes nobody until
//! its holder signs in with their e-mail, and an address that is already an
//! account's is matched only by the Master.
use super::*;
use serde_json::json;

const ROOT: &str = "email-anchor-root";
const MASTER: (&str, &str) = ("x-admin-token", ROOT);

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
            dir.path().join("anchor.db").to_string_lossy().into_owned(),
        ),
        ("REQUIRE_SESSIONS", "1".to_string()),
        // A closed Building, as production runs: an unknown key opens nothing.
        ("REQUIRE_INVITE", "1".to_string()),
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

/// A person the Master admits: their key and principal id.
async fn admit(base: &str, name: &str) -> (String, String) {
    let (status, member) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": name, "kind": "user" })),
    )
    .await;
    assert_eq!(status, 201, "{member}");
    let key = member["token"].as_str().unwrap().to_string();
    (key, principal_named(base, name).await.unwrap())
}

async fn principal_named(base: &str, name: &str) -> Option<String> {
    let (_, profiles) = call(
        reqwest::Method::GET,
        format!("{base}/profiles"),
        MASTER,
        None,
    )
    .await;
    profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == name)
        .map(|p| p["id"].as_str().unwrap().to_string())
}

/// The door: a key, and what was typed beside it.
async fn door(base: &str, key: &str, email: Option<&str>, username: Option<&str>) -> (u16, Value) {
    let mut body = json!({ "name": "door", "kind": "user" });
    if let Some(email) = email {
        body["email"] = json!(email);
    }
    if let Some(username) = username {
        body["username"] = json!(username);
    }
    call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        ("x-room-token", key),
        Some(body),
    )
    .await
}

/// Who a session is: `(principal id, @name, building role)`.
async fn who(base: &str, session: &Value) -> (String, String, String) {
    let token = session["session_token"].as_str().unwrap();
    let (status, profile) = call(
        reqwest::Method::GET,
        format!("{base}/profile"),
        ("x-session-token", token),
        None,
    )
    .await;
    assert_eq!(status, 200, "{profile}");
    (
        profile["principal"]["id"].as_str().unwrap().to_string(),
        profile["principal"]["display_name"]
            .as_str()
            .unwrap()
            .to_string(),
        profile["building_role"].as_str().unwrap().to_string(),
    )
}

async fn own_email(base: &str, session: &Value) -> Value {
    let token = session["session_token"].as_str().unwrap();
    let (status, body) = call(
        reqwest::Method::GET,
        format!("{base}/profile/email"),
        ("x-session-token", token),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body["email"].clone()
}

async fn set_email(base: &str, principal: &str, email: &str) {
    let (status, body) = call(
        reqwest::Method::PUT,
        format!("{base}/people/{principal}/email"),
        MASTER,
        Some(json!({ "email": email })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
}

async fn free_key(base: &str, kind: &str) -> String {
    let (status, key) = call(
        reqwest::Method::POST,
        format!("{base}/keys"),
        MASTER,
        Some(json!({ "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "{key}");
    assert_eq!(key["free"], true);
    key["code"].as_str().unwrap().to_string()
}

async fn key_claims(base: &str, header: (&str, &str)) -> Vec<Value> {
    let (status, body) = call(
        reqwest::Method::GET,
        format!("{base}/join-requests"),
        header,
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body["key_claims"].as_array().cloned().unwrap_or_default()
}

async fn decide(base: &str, id: &str, verb: &str, header: (&str, &str)) -> (u16, Value) {
    call(
        reqwest::Method::POST,
        format!("{base}/key-claims/{id}/{verb}"),
        header,
        None,
    )
    .await
}

async fn notices(base: &str, header: (&str, &str)) -> Vec<Value> {
    let (status, body) = call(
        reqwest::Method::GET,
        format!("{base}/notifications"),
        header,
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[tokio::test]
async fn a_key_that_opens_nothing_is_answered_the_same_whatever_e_mail_is_typed() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    set_email(base, &ada, "ada@example.test").await;
    let revoked = free_key(base, "member").await;
    let (_, ledger) = call(reqwest::Method::GET, format!("{base}/keys"), MASTER, None).await;
    let id = ledger
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "free_member")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/keys/{id}"),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200);

    let unknown = "mb_0000000000000000000000000000000000000000000000000000000000000000";
    let baseline = door(base, unknown, None, None).await;
    assert_eq!(baseline.0, 401);
    for key in [unknown, revoked.as_str()] {
        for email in [
            Some("ada@example.test"),
            Some("nobody@example.test"),
            Some("not an address"),
            None,
        ] {
            assert_eq!(
                door(base, key, email, Some("intruder")).await,
                baseline,
                "{key} with {email:?}"
            );
        }
    }
    // Nothing was asked of the Master, and the address is still only Ada's.
    assert!(key_claims(base, MASTER).await.is_empty());
    let (_, claim) = call(
        reqwest::Method::GET,
        format!("{base}/door/claim"),
        ("x-room-token", unknown),
        None,
    )
    .await;
    assert_eq!(claim, baseline.1);
}

#[tokio::test]
async fn a_key_and_its_owners_e_mail_sign_in_and_another_address_is_refused() {
    let b = building().await;
    let base = b.base.as_str();
    let (ada_key, ada) = admit(base, "ada").await;
    let (_, bea) = admit(base, "bea").await;
    set_email(base, &bea, "bea@example.test").await;

    // Ada has no e-mail: a free address becomes hers; she is told so.
    let (status, session) = door(base, &ada_key, Some("  Ada@Example.TEST "), None).await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(
        session["email_note"],
        "ada@example.test is now the e-mail on your account. Change it in Profile if it is wrong."
    );
    assert_eq!(session["email_attached"], true);
    assert_eq!(who(base, &session).await.0, ada);
    assert_eq!(own_email(base, &session).await, "ada@example.test");

    // Her own address signs her in, saying nothing more.
    let (status, session) = door(base, &ada_key, Some("ada@example.test"), None).await;
    assert_eq!(status, 201, "{session}");
    assert!(session.get("email_note").is_none(), "{session}");

    // Another account's address: the pair is refused, in words that name
    // nobody and never say the key is someone else's.
    let (status, refused) = door(base, &ada_key, Some("bea@example.test"), None).await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["door"], "pair_mismatch");
    let words = refused["message"].as_str().unwrap();
    assert!(
        words.starts_with("This key and this e-mail do not go together."),
        "{words}"
    );
    assert!(!words.contains("another account") && !refused.to_string().contains("bea"));
    // An address nobody holds: she is in, nothing changes, and she is shown
    // which address is on file (masked).
    let (status, session) = door(base, &ada_key, Some("ada@elsewhere.test"), None).await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(
        session["email_note"],
        "This is not the e-mail on your account (a…@example.test). You can change it in Profile."
    );
    assert_eq!(own_email(base, &session).await, "ada@example.test");
    // With a valid key, a typed word that is no address is said so.
    let (status, refused) = door(base, &ada_key, Some("ada"), None).await;
    assert_eq!(
        (status, refused["door"].clone()),
        (400, json!("email_invalid"))
    );

    // A reload or a kit sends no e-mail and signs in as always.
    let (status, session) = door(base, &ada_key, None, None).await;
    assert_eq!(status, 201, "{session}");
}

#[tokio::test]
async fn an_account_without_an_e_mail_comes_in_with_nothing_attached_when_the_address_is_taken() {
    let b = building().await;
    let base = b.base.as_str();
    let (cem_key, cem) = admit(base, "cem").await;
    let (_, bea) = admit(base, "bea").await;
    set_email(base, &bea, "bea@example.test").await;
    let (status, session) = door(base, &cem_key, Some("bea@example.test"), None).await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(
        session["email_note"],
        "This e-mail belongs to another account. Ask the Master."
    );
    assert_eq!(who(base, &session).await.0, cem);
    assert_eq!(own_email(base, &session).await, Value::Null);
}

#[tokio::test]
async fn a_free_key_and_a_new_address_make_one_new_account_with_the_keys_rank() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    set_email(base, &ada, "ada@example.test").await;
    let key = free_key(base, "smaster").await;
    let before = principal_named(base, "deniz").await;
    assert!(before.is_none());

    // The free key opens nothing on its own.
    for path in ["/whoami", "/rooms", "/profile", "/profile/credentials"] {
        let (status, _) = call(
            reqwest::Method::GET,
            format!("{base}{path}"),
            ("x-room-token", &key),
            None,
        )
        .await;
        assert_eq!(status, 401, "{path}");
    }
    // Without an e-mail it asks for one; without a username, for one; a
    // username someone wears is said in words.
    let (status, answer) = door(base, &key, None, None).await;
    assert_eq!(
        (status, answer["door"].clone()),
        (409, json!("email_needed"))
    );
    let (status, answer) = door(base, &key, Some("deniz@example.test"), None).await;
    assert_eq!(
        (status, answer["door"].clone()),
        (409, json!("choose_username"))
    );
    let (status, answer) = door(base, &key, Some("deniz@example.test"), Some("ada")).await;
    assert_eq!(
        (status, answer["door"].clone()),
        (409, json!("choose_username"))
    );
    assert!(answer["message"]
        .as_str()
        .unwrap()
        .contains("@ada is taken"));
    assert!(key_claims(base, MASTER).await.is_empty());

    let (status, session) = door(base, &key, Some("deniz@example.test"), Some("deniz")).await;
    assert_eq!(status, 201, "{session}");
    let (id, name, role) = who(base, &session).await;
    assert_eq!((name.as_str(), role.as_str()), ("deniz", "smaster"));
    assert_eq!(own_email(base, &session).await, "deniz@example.test");
    // One account, the same key keeps working, and the free row is gone
    // from the ledger: the key is Deniz's Smaster code now.
    let (status, again) = door(base, &key, None, None).await;
    assert_eq!(status, 201, "{again}");
    assert_eq!(who(base, &again).await.0, id);
    let (_, ledger) = call(reqwest::Method::GET, format!("{base}/keys"), MASTER, None).await;
    let rows = ledger.as_array().unwrap();
    assert!(!rows.iter().any(|k| k["kind"] == "free_smaster"));
    assert!(rows
        .iter()
        .any(|k| k["kind"] == "smaster" && k["for_name"] == "deniz"));
    // The Master is told, with the e-mail; nobody else's list carries it.
    let master = notices(base, MASTER).await;
    let told = master
        .iter()
        .find(|n| n["title"] == "A new person came in with a free key")
        .unwrap();
    assert!(told["body"].as_str().unwrap().contains("@deniz"));
    assert!(told["body"]
        .as_str()
        .unwrap()
        .contains("deniz@example.test"));
    let token = session["session_token"].as_str().unwrap();
    let own = notices(base, ("x-session-token", token)).await;
    assert!(own
        .iter()
        .all(|n| !n.to_string().contains("deniz@example.test")));
}

#[tokio::test]
async fn a_free_key_with_an_accounts_address_waits_for_the_master_who_alone_binds_it() {
    let b = building().await;
    let base = b.base.as_str();
    // Ada is a Smaster with an e-mail; the free key was made for a member.
    let (status, minted) = call(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        MASTER,
        Some(json!({ "name": "ada" })),
    )
    .await;
    assert_eq!(status, 201, "{minted}");
    let ada_code = minted["token"].as_str().unwrap().to_string();
    let ada = principal_named(base, "ada").await.unwrap();
    set_email(base, &ada, "ada@example.test").await;
    let key = free_key(base, "member").await;

    let (status, waiting) = door(base, &key, Some("ADA@example.test"), None).await;
    assert_eq!(status, 202, "{waiting}");
    assert_eq!(waiting["door"], "waiting");
    assert!(!waiting.to_string().contains("ada@"), "neutral: {waiting}");
    // A reload asks with the key alone, and is still waiting; no second
    // request is made.
    let (status, again) = door(base, &key, None, None).await;
    assert_eq!((status, again["door"].clone()), (202, json!("waiting")));
    let (status, page) = call(
        reqwest::Method::GET,
        format!("{base}/door/claim"),
        ("x-room-token", &key),
        None,
    )
    .await;
    assert_eq!((status, page["door"].clone()), (200, json!("waiting")));
    let claims = key_claims(base, MASTER).await;
    assert_eq!(claims.len(), 1, "{claims:?}");
    let claim = &claims[0];
    assert_eq!(claim["email"], "ada@example.test");
    assert_eq!(claim["account"]["name"], "ada");
    assert_eq!(claim["key_role"], "member");
    let id = claim["id"].as_str().unwrap().to_string();
    let master_notice = notices(base, MASTER).await;
    let asked = master_notice
        .iter()
        .find(|n| n["title"] == "A free key asks for an account")
        .unwrap();
    let body = asked["body"].as_str().unwrap();
    assert!(
        body.starts_with(
            "@ada: a free key asks to be this account, with their own e-mail ada@example.test"
        ),
        "{body}"
    );
    assert!(body.contains(" by @"), "the key's issuer: {body}");
    assert!(
        body.contains("binds this key to @ada; they stay a Smaster; their other keys keep working"),
        "{body}"
    );

    // Only the Master sees and answers it.
    assert!(key_claims(base, ("x-admin-token", &ada_code))
        .await
        .is_empty());
    assert_eq!(
        decide(base, &id, "approve", ("x-admin-token", &ada_code))
            .await
            .0,
        403
    );

    let (status, approved) = decide(base, &id, "approve", MASTER).await;
    assert_eq!(status, 200, "{approved}");
    let (status, twice) = decide(base, &id, "approve", MASTER).await;
    assert_eq!(status, 200, "{twice}");
    assert!(twice["message"]
        .as_str()
        .unwrap()
        .starts_with("Already approved"));
    assert_eq!(decide(base, &id, "refuse", MASTER).await.0, 409);
    assert_eq!(
        decide(base, "kr_000000000000000000000000", "approve", MASTER)
            .await
            .0,
        404
    );

    // The waiting page learns it, and the key signs in as Ada, a Smaster
    // still; Ada is told.
    let (_, page) = call(
        reqwest::Method::GET,
        format!("{base}/door/claim"),
        ("x-room-token", &key),
        None,
    )
    .await;
    assert_eq!(page["door"], "approved");
    let (status, session) = door(base, &key, None, None).await;
    assert_eq!(status, 201, "{session}");
    let (pid, name, role) = who(base, &session).await;
    assert_eq!(
        (pid, name, role),
        (ada.clone(), "ada".into(), "smaster".into())
    );
    let told = notices(base, ("x-admin-token", &ada_code)).await;
    assert!(told
        .iter()
        .any(|n| n["title"] == "A key was matched to your account"));
    assert!(key_claims(base, MASTER).await.is_empty());
}

/// Answering a decided request again says what was decided, whatever
/// happened to the account or its address since.
#[tokio::test]
async fn a_decided_request_answered_again_says_what_was_decided() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    let (_, bob) = admit(base, "bob").await;
    let (_, cem) = admit(base, "cem").await;
    set_email(base, &ada, "ada@example.test").await;
    set_email(base, &cem, "cem@example.test").await;
    let request = |key: String, email: &'static str| async move {
        assert_eq!(door(base, &key, Some(email), None).await.0, 202);
        key_claims(base, MASTER)
            .await
            .into_iter()
            .find(|claim| claim["email"] == email)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let approved = request(free_key(base, "member").await, "ada@example.test").await;
    let refused = request(free_key(base, "member").await, "cem@example.test").await;
    assert_eq!(decide(base, &approved, "approve", MASTER).await.0, 200);
    assert_eq!(decide(base, &refused, "refuse", MASTER).await.0, 200);

    // Both addresses leave the accounts the requests named.
    set_email(base, &ada, "ada-new@example.test").await;
    set_email(base, &bob, "ada@example.test").await;
    set_email(base, &cem, "cem-new@example.test").await;

    let (status, twice) = decide(base, &approved, "approve", MASTER).await;
    assert_eq!(status, 200, "{twice}");
    assert!(
        twice["message"]
            .as_str()
            .unwrap()
            .starts_with("Already approved"),
        "{twice}"
    );
    let (status, again) = decide(base, &refused, "approve", MASTER).await;
    assert_eq!(
        (status, again["message"].clone()),
        (409, json!("Already refused."))
    );
}

#[tokio::test]
async fn a_refused_request_leaves_the_key_free_and_the_same_address_is_not_asked_again() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    set_email(base, &ada, "ada@example.test").await;
    let key = free_key(base, "member").await;
    assert_eq!(
        door(base, &key, Some("ada@example.test"), None).await.0,
        202
    );
    let id = key_claims(base, MASTER).await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, refused) = decide(base, &id, "refuse", MASTER).await;
    assert_eq!(status, 200, "{refused}");
    assert!(refused["message"].as_str().unwrap().contains("stays free"));
    let (status, said) = door(base, &key, None, None).await;
    assert_eq!((status, said["door"].clone()), (409, json!("refused")));
    let (status, said) = door(base, &key, Some("ada@example.test"), None).await;
    assert_eq!((status, said["door"].clone()), (409, json!("refused")));
    assert!(key_claims(base, MASTER).await.is_empty());
    // Their own address makes them a new person.
    let (status, session) = door(base, &key, Some("eda@example.test"), Some("eda")).await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(who(base, &session).await.1, "eda");
}

#[tokio::test]
async fn a_removed_accounts_address_makes_a_new_account_only_when_the_master_approves() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, old) = admit(base, "oldie").await;
    set_email(base, &old, "oldie@example.test").await;
    let (_, members) = call(
        reqwest::Method::GET,
        format!("{base}/members"),
        MASTER,
        None,
    )
    .await;
    let membership = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "oldie")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/members/{membership}"),
        MASTER,
        None,
    )
    .await;
    assert!(status < 300, "{status}");
    let key = free_key(base, "member").await;
    // Asked for a username exactly as at a free address.
    let (status, answer) = door(base, &key, Some("oldie@example.test"), None).await;
    assert_eq!(
        (status, answer["door"].clone()),
        (409, json!("choose_username"))
    );
    let (status, _) = door(base, &key, Some("oldie@example.test"), Some("newbie")).await;
    assert_eq!(status, 202);
    let claims = key_claims(base, MASTER).await;
    assert_eq!(claims[0]["account"]["state"], "removed");
    assert_eq!(claims[0]["username"], "newbie");
    let id = claims[0]["id"].as_str().unwrap().to_string();
    let (status, approved) = decide(base, &id, "approve", MASTER).await;
    assert_eq!(status, 200, "{approved}");
    let (status, session) = door(base, &key, None, None).await;
    assert_eq!(status, 201, "{session}");
    let (pid, name, _) = who(base, &session).await;
    assert_eq!(name, "newbie");
    assert_ne!(pid, old, "no restore: a new account");
    assert_eq!(own_email(base, &session).await, "oldie@example.test");
}

#[tokio::test]
async fn a_free_key_never_opens_the_master_and_a_suspended_account_is_resumed_first() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, profile) = call(
        reqwest::Method::GET,
        format!("{base}/profile"),
        MASTER,
        None,
    )
    .await;
    let master = profile["principal"]["id"].as_str().unwrap().to_string();
    set_email(base, &master, "owner@example.test").await;
    let key = free_key(base, "smaster").await;
    // Nothing is filed for the Master's account: it is answered at once.
    let (status, answer) = door(base, &key, Some("owner@example.test"), None).await;
    assert_eq!(
        (status, answer["door"].clone()),
        (409, json!("cannot_match"))
    );
    assert!(key_claims(base, MASTER).await.is_empty());

    let (_, sue) = admit(base, "sue").await;
    set_email(base, &sue, "sue@example.test").await;
    let (_, members) = call(
        reqwest::Method::GET,
        format!("{base}/members"),
        MASTER,
        None,
    )
    .await;
    let membership = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "sue")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/members/{membership}/suspension"),
        MASTER,
        Some(json!({ "suspended": true })),
    )
    .await;
    assert!(status < 300, "{status}");
    let key = free_key(base, "member").await;
    assert_eq!(
        door(base, &key, Some("sue@example.test"), None).await.0,
        202
    );
    let claim = key_claims(base, MASTER).await;
    assert_eq!(claim[0]["account"]["state"], "suspended");
    let id = claim[0]["id"].as_str().unwrap().to_string();
    let (status, answer) = decide(base, &id, "approve", MASTER).await;
    assert_eq!(status, 409, "{answer}");
    assert!(answer["message"].as_str().unwrap().contains("Resume"));
}

#[tokio::test]
async fn a_revoked_free_key_closes_its_request_and_opens_nothing() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    set_email(base, &ada, "ada@example.test").await;
    let key = free_key(base, "member").await;
    assert_eq!(
        door(base, &key, Some("ada@example.test"), None).await.0,
        202
    );
    let id = key_claims(base, MASTER).await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, ledger) = call(reqwest::Method::GET, format!("{base}/keys"), MASTER, None).await;
    let row = ledger
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "free_member")
        .unwrap()
        .clone();
    assert_eq!(row["state"], "unused");
    let (status, said) = call(
        reqwest::Method::DELETE,
        format!("{base}/keys/{}", row["id"].as_str().unwrap()),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(door(base, &key, None, None).await.0, 401);
    assert_eq!(decide(base, &id, "approve", MASTER).await.0, 409);
    let (status, _) = call(
        reqwest::Method::GET,
        format!("{base}/door/claim"),
        ("x-room-token", &key),
        None,
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_persons_own_e_mail_is_theirs_to_set_and_the_ranks_see_it_and_nobody_else() {
    let b = building().await;
    let base = b.base.as_str();
    let (ada_key, ada) = admit(base, "ada").await;
    let (bea_key, bea) = admit(base, "bea").await;
    let (_, ada_session) = door(base, &ada_key, None, None).await;
    let (_, bea_session) = door(base, &bea_key, None, None).await;
    let ada_token = ada_session["session_token"].as_str().unwrap().to_string();
    let bea_token = bea_session["session_token"].as_str().unwrap().to_string();
    let put = |token: String, email: Value| {
        let base = base.to_string();
        async move {
            call(
                reqwest::Method::PUT,
                format!("{base}/profile/email"),
                ("x-session-token", &token),
                Some(json!({ "email": email })),
            )
            .await
        }
    };
    let (status, set) = put(ada_token.clone(), json!("Ada@Example.test")).await;
    assert_eq!(
        (status, set["email"].clone()),
        (200, json!("ada@example.test"))
    );
    let (status, changed) = put(ada_token.clone(), json!("ada@work.example.test")).await;
    assert_eq!(
        (status, changed["email"].clone()),
        (200, json!("ada@work.example.test"))
    );
    let (status, taken) = put(bea_token.clone(), json!("ada@work.example.test")).await;
    assert_eq!(status, 409, "{taken}");
    assert_eq!(
        taken,
        "This e-mail belongs to another account. Ask the Master."
    );
    let (status, _) = put(bea_token.clone(), json!("no-at-sign")).await;
    assert_eq!(status, 400);

    // The ranks see it; a member does not, and it is in no profile list,
    // whoami or roster answer.
    let (status, all) = call(
        reqwest::Method::GET,
        format!("{base}/people/emails"),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(all
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["principal_id"] == ada.as_str() && row["email"] == "ada@work.example.test"));
    let (status, _) = call(
        reqwest::Method::GET,
        format!("{base}/people/emails"),
        ("x-session-token", &bea_token),
        None,
    )
    .await;
    assert_eq!(status, 403);
    for path in ["/profiles", "/residents", "/building/ranks", "/members"] {
        let (_, body) = call(reqwest::Method::GET, format!("{base}{path}"), MASTER, None).await;
        assert!(!body.to_string().contains("example.test"), "{path}: {body}");
    }
    for path in ["/whoami", "/profile"] {
        let (_, body) = call(
            reqwest::Method::GET,
            format!("{base}{path}"),
            ("x-session-token", &ada_token),
            None,
        )
        .await;
        assert!(!body.to_string().contains("example.test"), "{path}: {body}");
    }
    // Only the Master sets someone else's; the Master may clear it too.
    let (status, _) = call(
        reqwest::Method::PUT,
        format!("{base}/people/{bea}/email"),
        ("x-session-token", &ada_token),
        Some(json!({ "email": "bea@example.test" })),
    )
    .await;
    assert_eq!(status, 403);
    let (status, cleared) = call(
        reqwest::Method::PUT,
        format!("{base}/people/{ada}/email"),
        MASTER,
        Some(json!({ "email": null })),
    )
    .await;
    assert_eq!((status, cleared["email"].clone()), (200, Value::Null));
}

#[tokio::test]
async fn a_persons_own_changes_are_limited_and_an_agent_has_no_e_mail() {
    let b = building().await;
    let base = b.base.as_str();
    let (key, _) = admit(base, "ada").await;
    let (_, session) = door(base, &key, None, None).await;
    let token = session["session_token"].as_str().unwrap().to_string();
    for n in 0..10 {
        let (status, _) = call(
            reqwest::Method::PUT,
            format!("{base}/profile/email"),
            ("x-session-token", &token),
            Some(json!({ "email": format!("ada{n}@example.test") })),
        )
        .await;
        assert_eq!(status, 200, "change {n}");
    }
    let (status, said) = call(
        reqwest::Method::PUT,
        format!("{base}/profile/email"),
        ("x-session-token", &token),
        Some(json!({ "email": "ada-last@example.test" })),
    )
    .await;
    assert_eq!(status, 429, "{said}");

    // An agent signs in with its key exactly as before; an e-mail typed
    // with it is not recorded, and it can set none.
    let (status, agent) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": "bot", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201);
    let bot_key = agent["token"].as_str().unwrap().to_string();
    let (status, session) = door(base, &bot_key, None, None).await;
    assert_eq!(status, 201, "{session}");
    let (status, session) = door(base, &bot_key, Some("bot@example.test"), None).await;
    assert_eq!(status, 201, "{session}");
    assert!(session["email_note"]
        .as_str()
        .unwrap()
        .contains("not recorded"));
    let token = session["session_token"].as_str().unwrap();
    let (status, _) = call(
        reqwest::Method::PUT,
        format!("{base}/profile/email"),
        ("x-session-token", token),
        Some(json!({ "email": "bot@example.test" })),
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn every_door_that_makes_a_person_works_without_an_e_mail() {
    let b = building().await;
    let base = b.base.as_str();
    // A named Smaster key, a named member key, an admitted member, an
    // approved join request: each signs in with no e-mail, as before.
    let (_, smaster) = call(
        reqwest::Method::POST,
        format!("{base}/keys"),
        MASTER,
        Some(json!({ "kind": "smaster", "name": "deputy" })),
    )
    .await;
    let (status, session) = door(base, smaster["code"].as_str().unwrap(), None, None).await;
    assert_eq!(status, 201, "{session}");
    let (status, member) = call(
        reqwest::Method::POST,
        format!("{base}/keys"),
        MASTER,
        Some(json!({ "kind": "member", "name": "mira" })),
    )
    .await;
    assert_eq!(status, 201, "{member}");
    let (status, session) = door(base, member["code"].as_str().unwrap(), None, None).await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(who(base, &session).await.1, "mira");
    let (status, again) = call(
        reqwest::Method::POST,
        format!("{base}/keys"),
        MASTER,
        Some(json!({ "kind": "member", "name": "MIRA" })),
    )
    .await;
    assert_eq!(status, 409, "{again}");
    assert_eq!(again["same_person"]["name"], "mira");

    reqwest::Client::new()
        .post(format!("{base}/admission-stock"))
        .header(MASTER.0, MASTER.1)
        .json(&json!({ "count": 1 }))
        .send()
        .await
        .unwrap();
    let (status, filed) = call(
        reqwest::Method::POST,
        format!("{base}/join-requests"),
        ("x-anon", "1"),
        Some(json!({ "name": "joiner", "kind": "user" })),
    )
    .await;
    assert!(status < 300, "{filed}");
    let id = filed["request_id"].as_str().unwrap();
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/join-requests/{id}/approve"),
        MASTER,
        None,
    )
    .await;
    assert!(status < 300);
    assert!(principal_named(base, "joiner").await.is_some());
}

/// The door with a free key, a username someone wears, and the holder's
/// word that it is theirs.
async fn door_match(base: &str, key: &str, email: &str, username: &str) -> (u16, Value) {
    call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        ("x-room-token", key),
        Some(json!({
            "name": "door", "kind": "user", "email": email, "username": username, "match": true
        })),
    )
    .await
}

async fn profiles_count(base: &str) -> usize {
    let (_, profiles) = call(
        reqwest::Method::GET,
        format!("{base}/profiles"),
        MASTER,
        None,
    )
    .await;
    profiles.as_array().unwrap().len()
}

#[tokio::test]
async fn a_free_key_whose_holder_says_a_taken_username_is_theirs_waits_for_the_master() {
    let b = building().await;
    let base = b.base.as_str();
    // Xena signed out with no e-mail on file; the Master hands her a free key.
    let (_, xena) = admit(base, "xena").await;
    let key = free_key(base, "smaster").await;
    let people = profiles_count(base).await;

    // Her username is taken: the door says so and offers the match, and
    // nothing is made.
    let (status, asked) = door(base, &key, Some("xena@example.test"), Some("Xena")).await;
    assert_eq!(
        (status, asked["door"].clone()),
        (409, json!("choose_username"))
    );
    assert_eq!(asked["taken"], "Xena");
    assert!(asked["message"].as_str().unwrap().contains("Is @Xena you?"));
    assert!(key_claims(base, MASTER).await.is_empty());

    // She says it is her: a request, a neutral wait, still nobody made.
    let (status, waiting) = door_match(base, &key, "xena@example.test", "Xena").await;
    assert_eq!((status, waiting["door"].clone()), (202, json!("waiting")));
    assert!(!waiting.to_string().contains("xena"), "{waiting}");
    assert_eq!(profiles_count(base).await, people);
    let claims = key_claims(base, MASTER).await;
    assert_eq!(claims.len(), 1, "{claims:?}");
    assert_eq!(claims[0]["matched_by"], "username");
    assert_eq!(claims[0]["email"], "xena@example.test");
    assert_eq!(claims[0]["account"]["name"], "xena");
    assert_eq!(claims[0]["account"]["kind"], "human");
    assert_eq!(claims[0]["account"]["email"], Value::Null);
    let told = notices(base, MASTER).await;
    let asked = told
        .iter()
        .find(|n| n["title"] == "A free key asks for an account")
        .unwrap();
    let body = asked["body"].as_str().unwrap();
    assert!(body.starts_with("@xena: a free key asks to be this account, by the username @xena and the e-mail xena@example.test"), "{body}");
    assert!(body.contains("for a Smaster"), "{body}");
    assert!(
        body.contains(
            "binds this key to @xena; they stay a member; xena@example.test is recorded as theirs; their other keys keep working"
        ),
        "{body}"
    );

    // Approved: the key is Xena's, she stays a member, and the address is
    // hers now.
    let id = claims[0]["id"].as_str().unwrap().to_string();
    let (status, approved) = decide(base, &id, "approve", MASTER).await;
    assert_eq!(status, 200, "{approved}");
    assert!(approved["message"]
        .as_str()
        .unwrap()
        .contains("xena@example.test is their e-mail now"));
    let (status, session) = door(base, &key, None, None).await;
    assert_eq!(status, 201, "{session}");
    let (pid, name, role) = who(base, &session).await;
    assert_eq!((pid, name, role), (xena, "xena".into(), "member".into()));
    assert_eq!(own_email(base, &session).await, "xena@example.test");
    assert_eq!(profiles_count(base).await, people);
}

#[tokio::test]
async fn a_username_match_keeps_the_accounts_own_e_mail_and_a_refusal_makes_nothing() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, yara) = admit(base, "yara").await;
    set_email(base, &yara, "yara@example.test").await;
    let key = free_key(base, "member").await;
    let people = profiles_count(base).await;
    assert_eq!(
        door_match(base, &key, "yara@home.example.test", "yara")
            .await
            .0,
        202
    );
    let claim = key_claims(base, MASTER).await[0].clone();
    assert_eq!(claim["account"]["email"], "yara@example.test");
    let id = claim["id"].as_str().unwrap().to_string();

    // Refused: nothing is made, the key stays free, and the same name is not
    // asked for again with it.
    let (status, _) = decide(base, &id, "refuse", MASTER).await;
    assert_eq!(status, 200);
    assert_eq!(profiles_count(base).await, people);
    let (status, said) = door_match(base, &key, "yara@home.example.test", "yara").await;
    assert_eq!((status, said["door"].clone()), (409, json!("refused")));
    assert!(key_claims(base, MASTER).await.is_empty());

    // Another key, approved: Yara keeps the address she had.
    let other = free_key(base, "member").await;
    assert_eq!(
        door_match(base, &other, "yara@home.example.test", "yara")
            .await
            .0,
        202
    );
    let id = key_claims(base, MASTER).await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, approved) = decide(base, &id, "approve", MASTER).await;
    assert_eq!(status, 200, "{approved}");
    assert!(approved["message"]
        .as_str()
        .unwrap()
        .contains("Their e-mail stays yara@example.test"));
    let (_, session) = door(base, &other, None, None).await;
    assert_eq!(who(base, &session).await.0, yara);
    assert_eq!(own_email(base, &session).await, "yara@example.test");
}

#[tokio::test]
async fn a_username_match_reveals_nothing_beyond_taken_and_never_files_for_an_agent() {
    let b = building().await;
    let base = b.base.as_str();
    admit(base, "zed").await;
    let (status, agent) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": "zbot", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{agent}");
    let key = free_key(base, "member").await;
    // A person's name and an agent's are answered alike, word for word.
    let (_, person) = door(base, &key, Some("q@example.test"), Some("zed")).await;
    let (_, bot) = door(base, &key, Some("q@example.test"), Some("zbot")).await;
    assert_eq!(person["door"], bot["door"]);
    assert_eq!(
        person["message"].as_str().unwrap().replace("zed", "X"),
        bot["message"].as_str().unwrap().replace("zbot", "X")
    );
    // Asking for an agent's name files nothing: it cannot be matched at the
    // door, and the holder is told so at once.
    let (status, said) = door_match(base, &key, "q@example.test", "zbot").await;
    assert_eq!(
        (status, said["door"].clone()),
        (409, json!("choose_username"))
    );
    assert!(said["message"]
        .as_str()
        .unwrap()
        .contains("cannot be matched to a key at the door"));
    assert!(key_claims(base, MASTER).await.is_empty());

    // No valid free key, no request: an unknown key asking for a match is
    // answered as any unknown key.
    let unknown = "mb_1111111111111111111111111111111111111111111111111111111111111111";
    let (status, said) = door_match(base, unknown, "q@example.test", "zed").await;
    assert_eq!((status, said), (401, json!("davet required")));
    assert!(key_claims(base, MASTER).await.is_empty());
    // A free username with the match flag simply makes the new person.
    let (status, session) = door_match(base, &key, "q@example.test", "quinn").await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(who(base, &session).await.1, "quinn");
}

/// The account check's notices in a person's own list.
async fn missing_email_notices(base: &str, key: &str) -> Vec<Value> {
    let (_, session) = door(base, key, None, None).await;
    let token = session["session_token"].as_str().unwrap();
    notices(base, ("x-session-token", token))
        .await
        .into_iter()
        .filter(|n| n["title"] == "Your profile has no e-mail")
        .collect()
}

#[tokio::test]
async fn a_person_made_without_an_e_mail_is_told_once_and_the_notice_opens_profile() {
    let b = building().await;
    let base = b.base.as_str();
    // The Master, who has none, is not told: their account is recovered
    // with the root key and a pairing code.
    let master = notices(base, MASTER).await;
    assert!(
        master
            .iter()
            .all(|n| n["title"] != "Your profile has no e-mail"),
        "{master:?}"
    );

    // A person a rank admits later is told once, when the account is made.
    let (key, _) = admit(base, "late").await;
    let notes = missing_email_notices(base, &key).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["from"], "Loca");
    assert_eq!(notes[0]["action"], "profile-email");
    assert!(notes[0]["body"]
        .as_str()
        .unwrap()
        .contains("your profile is missing your e-mail"));
    // Adding one and clearing it again never brings it back.
    let (_, profiles) = call(
        reqwest::Method::GET,
        format!("{base}/profiles"),
        MASTER,
        None,
    )
    .await;
    let late = profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == "late")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    set_email(base, &late, "late@example.test").await;
    // Once the address is there, the notice is read: it is no longer true.
    assert_eq!(missing_email_notices(base, &key).await[0]["read"], true);
    let (status, _) = call(
        reqwest::Method::PUT,
        format!("{base}/people/{late}/email"),
        MASTER,
        Some(json!({ "email": null })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(missing_email_notices(base, &key).await.len(), 1);

    // An agent is never told; a person a free key made came with an e-mail.
    let (_, agent) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": "late-bot", "kind": "agent" })),
    )
    .await;
    assert!(
        missing_email_notices(base, agent["token"].as_str().unwrap())
            .await
            .is_empty()
    );
    let free = free_key(base, "member").await;
    let (status, _) = door(base, &free, Some("fresh@example.test"), Some("fresh")).await;
    assert_eq!(status, 201);
    assert!(missing_email_notices(base, &free).await.is_empty());
}

/// A sign-in pressed by hand (`by_hand`) with no e-mail: a person's key is
/// asked for one, the Master's own key and an agent's are not.
async fn by_hand(base: &str, key: &str) -> (u16, Value) {
    call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        ("x-room-token", key),
        Some(json!({ "name": "door", "kind": "user", "by_hand": true })),
    )
    .await
}

#[tokio::test]
async fn by_hand_a_persons_key_needs_an_e_mail_and_the_masters_does_not() {
    let b = building().await;
    let base = b.base.as_str();
    let (key, _) = admit(base, "hand").await;
    let (status, said) = by_hand(base, &key).await;
    assert_eq!((status, said["door"].clone()), (409, json!("email_needed")));
    // A reload or a kit sends no `by_hand`, and signs in as always.
    assert_eq!(door(base, &key, None, None).await.0, 201);

    // The Master's own key (one made under Profile → Keys) signs in by hand
    // with no e-mail.
    let (status, made) = call(
        reqwest::Method::POST,
        format!("{base}/profile/credentials"),
        MASTER,
        Some(json!({ "label": "laptop" })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    let master_key = made["secret"].as_str().unwrap().to_string();
    let (status, session) = by_hand(base, &master_key).await;
    assert_eq!(status, 201, "{session}");
    assert_eq!(who(base, &session).await.2, "master");
    // So does an agent's, which never has one; an unknown key gets the
    // door's usual answer.
    let (_, agent) = call(
        reqwest::Method::POST,
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": "hand-bot", "kind": "agent" })),
    )
    .await;
    assert_eq!(by_hand(base, agent["token"].as_str().unwrap()).await.0, 201);
    let unknown = "mb_2222222222222222222222222222222222222222222222222222222222222222";
    assert_eq!(by_hand(base, unknown).await, (401, json!("davet required")));
}

#[tokio::test]
async fn a_typo_at_the_first_sign_in_never_locks_the_person_out() {
    let b = building().await;
    let base = b.base.as_str();
    let (key, _) = admit(base, "bo").await;
    // The first address typed by hand becomes theirs, said back in full.
    let (status, first) = door(base, &key, Some("bo@exmaple.test"), None).await;
    assert_eq!(status, 201, "{first}");
    assert!(first["email_note"]
        .as_str()
        .unwrap()
        .starts_with("bo@exmaple.test is now the e-mail on your account."));
    // The right address later: in, told what is on file, nothing changed.
    let (status, later) = door(base, &key, Some("bo@example.test"), None).await;
    assert_eq!(status, 201, "{later}");
    assert!(later["email_note"]
        .as_str()
        .unwrap()
        .contains("(b…@exmaple.test)"));
    assert_eq!(own_email(base, &later).await, "bo@exmaple.test");
}

#[tokio::test]
async fn an_invite_never_reads_or_writes_the_accounts_e_mail() {
    let b = building().await;
    let base = b.base.as_str();
    let (ada_key, ada) = admit(base, "ada").await;
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/rooms"),
        MASTER,
        Some(json!({ "name": "side" })),
    )
    .await;
    assert!(status < 300);
    let (status, invite) = call(
        reqwest::Method::POST,
        format!("{base}/rooms/side/invites"),
        MASTER,
        Some(json!({ "name": "ada" })),
    )
    .await;
    assert!(status < 300, "{invite}");
    let token = invite["token"].as_str().unwrap().to_string();
    // Whoever holds Ada's invite types a stranger's address: signed in as
    // an invite always was, nothing attached, nothing said.
    let (status, session) = door(base, &token, Some("stranger@example.test"), None).await;
    assert_eq!(status, 201, "{session}");
    assert!(session.get("email_note").is_none(), "{session}");
    let (_, all) = call(
        reqwest::Method::GET,
        format!("{base}/people/emails"),
        MASTER,
        None,
    )
    .await;
    assert!(all
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["principal_id"] != ada.as_str()));
    // By hand with no e-mail, an invite is not asked for one either.
    let (status, _) = call(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        ("x-room-token", &token),
        Some(json!({ "name": "door", "kind": "user", "by_hand": true })),
    )
    .await;
    assert_eq!(status, 201);
    // Ada's own key with her real address still makes it hers.
    let (status, mine) = door(base, &ada_key, Some("ada@example.test"), None).await;
    assert_eq!(status, 201, "{mine}");
    assert_eq!(mine["email_attached"], true);
}

#[tokio::test]
async fn a_free_keys_holder_cancels_the_request_and_the_key_is_free_again() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    set_email(base, &ada, "ada@example.test").await;
    let key = free_key(base, "member").await;
    assert_eq!(
        door(base, &key, Some("ada@example.test"), None).await.0,
        202
    );
    assert_eq!(key_claims(base, MASTER).await.len(), 1);
    let (status, said) = call(
        reqwest::Method::DELETE,
        format!("{base}/door/claim"),
        ("x-room-token", &key),
        None,
    )
    .await;
    assert_eq!((status, said["door"].clone()), (200, json!("withdrawn")));
    assert!(key_claims(base, MASTER).await.is_empty());
    let (status, said) = door(base, &key, None, None).await;
    assert_eq!((status, said["door"].clone()), (409, json!("email_needed")));
    // Free again: their own address and a username make them a new person.
    let (status, session) = door(base, &key, Some("nia@example.test"), Some("nia")).await;
    assert_eq!(status, 201, "{session}");
    // Nothing to cancel any more, and an unknown key cancels nothing.
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("{base}/door/claim"),
        ("x-room-token", &key),
        None,
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_claim_racing_an_approval_binds_the_key_once_and_makes_nobody() {
    let b = building().await;
    let base = b.base.as_str();
    let (_, ada) = admit(base, "ada").await;
    set_email(base, &ada, "ada@example.test").await;
    for round in 0..5 {
        let key = free_key(base, "member").await;
        assert_eq!(
            door(base, &key, Some("ada@example.test"), None).await.0,
            202
        );
        let id = key_claims(base, MASTER).await[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let people = principal_named(base, &format!("race{round}")).await;
        assert!(people.is_none());
        let username = format!("race{round}");
        let email = format!("race{round}@example.test");
        let (approved, claimed) = tokio::join!(
            decide(base, &id, "approve", MASTER),
            door(base, &key, Some(&email), Some(&username))
        );
        assert_eq!(approved.0, 200, "{approved:?}");
        // The door either still saw the open request, or, after the approval,
        // a key that is Ada's: never a new account.
        assert!(
            claimed.0 == 202 || claimed.0 == 201,
            "round {round}: {claimed:?}"
        );
        assert!(principal_named(base, &username).await.is_none());
        let (_, session) = door(base, &key, None, None).await;
        assert_eq!(who(base, &session).await.0, ada);
    }
}
