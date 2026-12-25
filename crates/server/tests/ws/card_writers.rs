//! Who writes whose card and picture, on the real binary (ARCHITECTURE
//! AUTH-24): an agent's card by the agent, its accepted coworker and the
//! Master (always, whoever its coworker is); a human's by that human alone;
//! a Smaster writes nobody's and keeps only the picture's removal. Every
//! write is checked as one's own is, the setter is recorded, and the agent
//! is told.
use serde_json::json;

use super::my_loca::while_rules_on;
use super::picture_bytes::png;
use super::*;

const ROOT: &str = "card-writers-root";

struct Building {
    db: std::path::PathBuf,
    base: String,
    _dir: tempfile::TempDir,
    _guard: ServerGuard,
}

async fn boot() -> Building {
    boot_with(&[]).await
}

/// The same Building with `more` in its environment.
async fn boot_with(more: &[(&'static str, String)]) -> Building {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("writers.db");
    let mut env = vec![
        ("DB_PATH", db.to_string_lossy().to_string()),
        ("REQUIRE_INVITE", "1".into()),
    ];
    env.extend_from_slice(more);
    let (port, guard) = spawn_server_env(ROOT, &env).await;
    Building {
        db,
        base: format!("http://127.0.0.1:{port}"),
        _dir: dir,
        _guard: guard,
    }
}

/// One call with a key as `x-admin-token`: the status and the answer's text.
async fn call(
    base: &str,
    method: reqwest::Method,
    path: &str,
    key: &str,
    body: Option<reqwest::Body>,
) -> (u16, String) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{base}{path}"))
        .header("x-admin-token", key);
    if let Some(body) = body {
        request = request.body(body);
    }
    let response = request.send().await.unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

async fn call_json(
    base: &str,
    method: reqwest::Method,
    path: &str,
    key: &str,
    body: Value,
) -> (u16, String) {
    let response = reqwest::Client::new()
        .request(method, format!("{base}{path}"))
        .header("x-admin-token", key)
        .json(&body)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

async fn member_key(base: &str, name: &str, kind: &str) -> String {
    let (status, text) = call_json(
        base,
        reqwest::Method::POST,
        "/members",
        ROOT,
        json!({ "name": name, "kind": kind }),
    )
    .await;
    assert!((200..300).contains(&status), "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn smaster_key(base: &str, name: &str) -> String {
    let (status, text) = call_json(
        base,
        reqwest::Method::POST,
        "/smasters",
        ROOT,
        json!({ "name": name }),
    )
    .await;
    assert!((200..300).contains(&status), "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn principal(base: &str, key: &str) -> Value {
    let (status, text) = call(base, reqwest::Method::GET, "/profile", key, None).await;
    assert_eq!(status, 200, "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["principal"].clone()
}

async fn id_of(base: &str, key: &str) -> String {
    principal(base, key).await["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn notices(base: &str, key: &str) -> Vec<Value> {
    let (_, text) = call(base, reqwest::Method::GET, "/notifications", key, None).await;
    serde_json::from_str::<Value>(&text).unwrap()["notifications"]
        .as_array()
        .unwrap()
        .clone()
}

async fn put_card(base: &str, writer: &str, target: &str, body: Value) -> (u16, String) {
    call_json(
        base,
        reqwest::Method::PUT,
        &format!("/profiles/{target}/card"),
        writer,
        body,
    )
    .await
}

async fn put_picture(base: &str, writer: &str, target: &str, bytes: Vec<u8>) -> (u16, String) {
    call(
        base,
        reqwest::Method::PUT,
        &format!("/profiles/{target}/picture"),
        writer,
        Some(bytes.into()),
    )
    .await
}

async fn clear_picture(base: &str, writer: &str, target: &str) -> (u16, String) {
    call(
        base,
        reqwest::Method::DELETE,
        &format!("/profiles/{target}/picture"),
        writer,
        None,
    )
    .await
}

async fn can_edit(base: &str, viewer: &str, target: &str) -> Value {
    let (status, text) = call(
        base,
        reqwest::Method::GET,
        &format!("/profiles/{target}/card"),
        viewer,
        None,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

fn picture_set_by(building: &Building, principal: &str) -> Option<String> {
    rusqlite::Connection::open(&building.db)
        .unwrap()
        .query_row(
            "SELECT picture_set_by FROM principals WHERE id = ?1",
            [principal],
            |row| row.get(0),
        )
        .unwrap()
}

#[tokio::test]
async fn an_agents_card_is_written_by_itself_its_coworker_and_the_master_only() {
    let building = boot().await;
    let base = building.base.as_str();
    let ada = member_key(base, "cw-ada", "user").await;
    let cy = member_key(base, "cw-cy", "user").await;
    let bot = member_key(base, "cw-bot", "agent").await;
    let solo = member_key(base, "cw-solo", "agent").await;
    let deputy = smaster_key(base, "cw-deputy").await;
    let (ada_id, cy_id, bot_id, solo_id) = (
        id_of(base, &ada).await,
        id_of(base, &cy).await,
        id_of(base, &bot).await,
        id_of(base, &solo).await,
    );
    // The Master makes Ada bot's coworker; solo keeps the Master.
    let (status, text) = call_json(
        base,
        reqwest::Method::PUT,
        &format!("/people/{bot_id}/coworker"),
        ROOT,
        json!({ "principal_id": ada_id }),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let refused = "only the agent itself, its coworker and the Master change an agent's card";

    // Whoever may write sees the card to write; nobody else, whether or
    // not the person exists.
    let seen = can_edit(base, &ada, &bot_id).await;
    assert_eq!(seen["can_edit"], true, "{seen}");
    assert!(seen["card"].is_object(), "{seen}");
    assert_eq!(can_edit(base, ROOT, &bot_id).await["can_edit"], true);
    assert_eq!(can_edit(base, ROOT, &solo_id).await["can_edit"], true);
    for (viewer, target) in [
        (&cy, &bot_id),
        (&deputy, &bot_id),
        (&ada, &solo_id),
        (&ada, &cy_id),
        (&bot, &ada_id),
        (&cy, &"pr_nobody".to_string()),
    ] {
        assert_eq!(
            can_edit(base, viewer, target).await,
            json!({ "can_edit": false }),
            "{target}"
        );
    }

    // The coworker writes it, checked as the agent's own; the agent is told.
    let told = notices(base, &bot).await.len();
    let (status, text) = put_card(base, &ada, &bot_id, json!({ "icon": "nope" })).await;
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("`icon` must be one of"), "{text}");
    let (status, text) = put_card(
        base,
        &ada,
        &bot_id,
        json!({ "full_name": "Helper Bot", "icon": "owl", "avatar_color": "teal" }),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let card = principal(base, &bot).await;
    assert_eq!(card["full_name"], "Helper Bot");
    assert_eq!(card["icon"], "owl");
    let after = notices(base, &bot).await;
    assert_eq!(after.len(), told + 1, "the refused body told nobody");
    let notice = after
        .iter()
        .find(|n| n["title"] == "Your card was changed")
        .unwrap_or_else(|| panic!("{after:?}"));
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("@cw-ada (your coworker)"), "{body}");
    assert!(body.contains("full name, icon and avatar colour"), "{body}");

    // Anyone else is refused with the sentence, and nothing changes.
    for writer in [&cy, &deputy] {
        let (status, text) = put_card(base, writer, &bot_id, json!({ "icon": "cat" })).await;
        assert_eq!(status, 403, "{text}");
        assert!(text.contains(refused), "{text}");
    }
    // A human's card is that human's alone: not the Master's, not its agent's.
    for (writer, target) in [(ROOT, &cy_id), (&bot, &ada_id), (&ada, &cy_id)] {
        let (status, text) = put_card(base, writer, target, json!({ "icon": "cat" })).await;
        assert_eq!(status, 403, "{text}");
    }
    // A person nobody can find: the ranks hear so, anyone else as refused.
    assert_eq!(
        put_card(base, &cy, "pr_nobody", json!({ "icon": "cat" }))
            .await
            .0,
        403
    );
    assert_eq!(
        put_card(base, ROOT, "pr_nobody", json!({ "icon": "cat" }))
            .await
            .0,
        404
    );
    assert_eq!(principal(base, &bot).await["icon"], "owl");
    assert_eq!(principal(base, &cy).await["icon"], Value::Null);

    // The Master may always, even where the coworker is someone else;
    // writing its own through this route tells nobody.
    let (status, text) = put_card(base, ROOT, &bot_id, json!({ "icon": "fox" })).await;
    assert_eq!(status, 200, "{text}");
    let (status, text) = put_card(base, ROOT, &solo_id, json!({ "full_name": "Lone Agent" })).await;
    assert_eq!(status, 200, "{text}");
    let master_told = notices(base, ROOT).await.len();
    let master_id = id_of(base, ROOT).await;
    assert_eq!(
        put_card(base, ROOT, &master_id, json!({ "icon": "sun" }))
            .await
            .0,
        200
    );
    assert_eq!(notices(base, ROOT).await.len(), master_told);
    let told = notices(base, &bot).await.len();
    // The agent's own later edit wins, and tells nobody.
    let (status, text) = put_card(base, &bot, &bot_id, json!({ "icon": "cat" })).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(principal(base, &bot).await["icon"], "cat");
    assert_eq!(notices(base, &bot).await.len(), told);

    // The picture: the same writers, the same checks, the setter recorded.
    let (status, text) = put_picture(base, &ada, &bot_id, b"not a picture".to_vec()).await;
    assert_eq!(status, 415, "{text}");
    let (status, text) = put_picture(base, &ada, &bot_id, png(64, 64)).await;
    assert_eq!(status, 200, "{text}");
    assert!(principal(base, &bot).await["picture"].is_string());
    assert_eq!(picture_set_by(&building, &bot_id), Some(ada_id.clone()));
    assert!(notices(base, &bot).await.iter().any(|n| n["title"]
        == "Your profile picture was changed"
        && n["body"]
            .as_str()
            .unwrap()
            .contains("@cw-ada (your coworker)")));
    for writer in [&cy, &deputy] {
        let (status, text) = put_picture(base, writer, &bot_id, png(66, 66)).await;
        assert_eq!(status, 403, "{text}");
        assert!(text.contains(refused), "{text}");
    }
    assert_eq!(put_picture(base, ROOT, &cy_id, png(66, 66)).await.0, 403);
    let (status, text) = put_picture(base, ROOT, &solo_id, png(68, 68)).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(picture_set_by(&building, &solo_id), Some(master_id));

    // Removing it: the coworker may; another member may not; a Smaster
    // still may (a member's or an agent's), and the agent is told each time.
    let (status, text) = clear_picture(base, &cy, &bot_id).await;
    assert_eq!(status, 403, "{text}");
    let told = notices(base, &bot).await.len();
    let (status, text) = clear_picture(base, &ada, &bot_id).await;
    assert_eq!(status, 204, "{text}");
    assert!(principal(base, &bot).await["picture"].is_null());
    assert_eq!(picture_set_by(&building, &bot_id), None);
    assert_eq!(notices(base, &bot).await.len(), told + 1);
    let (status, text) = clear_picture(base, &deputy, &solo_id).await;
    assert_eq!(status, 204, "{text}");
    assert!(notices(base, &solo)
        .await
        .iter()
        .any(|n| n["title"] == "Your profile picture was removed"
            && n["body"].as_str().unwrap().contains("(a Smaster)")));
}

#[tokio::test]
async fn a_coworker_who_is_replaced_writes_the_card_no_more() {
    let building = boot().await;
    let base = building.base.as_str();
    let ada = member_key(base, "cw2-ada", "user").await;
    let cy = member_key(base, "cw2-cy", "user").await;
    let bot = member_key(base, "cw2-bot", "agent").await;
    let (ada_id, cy_id, bot_id) = (
        id_of(base, &ada).await,
        id_of(base, &cy).await,
        id_of(base, &bot).await,
    );
    let set = |human: String| {
        let path = format!("/people/{bot_id}/coworker");
        async move {
            call_json(
                base,
                reqwest::Method::PUT,
                &path,
                ROOT,
                json!({ "principal_id": human }),
            )
            .await
        }
    };
    assert_eq!(set(ada_id.clone()).await.0, 200);
    assert_eq!(
        put_card(base, &ada, &bot_id, json!({ "icon": "owl" }))
            .await
            .0,
        200
    );
    assert_eq!(
        put_card(base, &cy, &bot_id, json!({ "icon": "cat" }))
            .await
            .0,
        403
    );
    // The relation moves to Cy: Ada's hand is gone at once, Cy's is there.
    assert_eq!(set(cy_id.clone()).await.0, 200);
    assert_eq!(
        put_card(base, &ada, &bot_id, json!({ "icon": "fox" }))
            .await
            .0,
        403
    );
    assert_eq!(
        put_card(base, &cy, &bot_id, json!({ "icon": "cat" }))
            .await
            .0,
        200
    );
    assert_eq!(principal(base, &bot).await["icon"], "cat");
}

/// The Master makes `human` the accepted coworker of `agent`.
async fn coworker_of(base: &str, agent: &str, human: &str) {
    let (status, text) = call_json(
        base,
        reqwest::Method::PUT,
        &format!("/people/{agent}/coworker"),
        ROOT,
        json!({ "principal_id": human }),
    )
    .await;
    assert_eq!(status, 200, "{text}");
}

#[tokio::test]
async fn a_write_that_changes_nothing_tells_no_one_and_the_masters_tells_the_coworker() {
    let building = boot().await;
    let base = building.base.as_str();
    let ada = member_key(base, "cw3-ada", "user").await;
    let bot = member_key(base, "cw3-bot", "agent").await;
    let (ada_id, bot_id) = (id_of(base, &ada).await, id_of(base, &bot).await);
    coworker_of(base, &bot_id, &ada_id).await;
    let (status, text) = put_card(base, &ada, &bot_id, json!({ "icon": "owl" })).await;
    assert_eq!(status, 200, "{text}");
    let (bot_told, ada_told) = (
        notices(base, &bot).await.len(),
        notices(base, &ada).await.len(),
    );

    // An empty body, and one that sets what is already there: answered
    // with the card, and nobody is told.
    for body in [json!({}), json!({ "icon": "owl" })] {
        let (status, text) = put_card(base, &ada, &bot_id, body.clone()).await;
        assert_eq!(status, 200, "{body}: {text}");
        let (status, text) = put_card(base, ROOT, &bot_id, body.clone()).await;
        assert_eq!(status, 200, "{body}: {text}");
    }
    assert_eq!(notices(base, &bot).await.len(), bot_told);
    assert_eq!(notices(base, &ada).await.len(), ada_told);

    // A body naming two fields, one of them unchanged, names the other only.
    let (status, text) = put_card(
        base,
        &ada,
        &bot_id,
        json!({ "icon": "owl", "avatar_color": "teal" }),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let told = notices(base, &bot).await;
    assert_eq!(told.len(), bot_told + 1, "{told:?}");
    let body = told
        .iter()
        .find(|n| n["title"] == "Your card was changed")
        .and_then(|n| n["body"].as_str())
        .unwrap_or_else(|| panic!("{told:?}"))
        .to_string();
    assert!(
        body.contains("changed your card (avatar colour)."),
        "{body}"
    );
    // The coworker's own write tells the coworker nothing.
    assert_eq!(notices(base, &ada).await.len(), ada_told);

    // The Master changes the card: the agent and its coworker are told,
    // once each, in the same words about whose card it is.
    let (status, text) = put_card(base, ROOT, &bot_id, json!({ "icon": "fox" })).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(notices(base, &bot).await.len(), bot_told + 2);
    let heard = notices(base, &ada).await;
    assert_eq!(heard.len(), ada_told + 1, "{heard:?}");
    let notice = heard
        .iter()
        .find(|n| n["title"] == "@cw3-bot's card was changed")
        .unwrap_or_else(|| panic!("{heard:?}"));
    let body = notice["body"].as_str().unwrap();
    assert!(
        body.contains("(the Master) changed @cw3-bot's card (icon)."),
        "{body}"
    );
    assert!(
        body.contains("@cw3-bot's own later change replaces it."),
        "{body}"
    );
    // So for the picture, set and removed.
    assert_eq!(put_picture(base, ROOT, &bot_id, png(64, 64)).await.0, 200);
    assert_eq!(clear_picture(base, ROOT, &bot_id).await.0, 204);
    let heard = notices(base, &ada).await;
    assert_eq!(heard.len(), ada_told + 3, "{heard:?}");
    assert!(heard
        .iter()
        .any(|n| n["title"] == "@cw3-bot's profile picture was removed"));
    // Removing a picture that is not there tells no one.
    assert_eq!(clear_picture(base, ROOT, &bot_id).await.0, 204);
    assert_eq!(notices(base, &ada).await.len(), ada_told + 3);

    // The picture shown already, sent again by someone else: its setter
    // stays who set it, and nobody is told.
    assert_eq!(put_picture(base, &ada, &bot_id, png(70, 70)).await.0, 200);
    assert_eq!(picture_set_by(&building, &bot_id), Some(ada_id.clone()));
    let bot_told = notices(base, &bot).await.len();
    assert_eq!(put_picture(base, ROOT, &bot_id, png(70, 70)).await.0, 200);
    assert_eq!(picture_set_by(&building, &bot_id), Some(ada_id.clone()));
    assert_eq!(notices(base, &bot).await.len(), bot_told);
    assert_eq!(notices(base, &ada).await.len(), ada_told + 3);

    // A suspended coworker is told nothing of the Master's change; back,
    // they find no notice of it.
    let suspend = |on: bool| {
        let path = format!("/members/{}/suspension", member_ref(&ada));
        async move {
            call_json(
                base,
                reqwest::Method::POST,
                &path,
                ROOT,
                json!({ "suspended": on }),
            )
            .await
        }
    };
    let (status, text) = suspend(true).await;
    assert!((200..300).contains(&status), "{text}");
    let (status, text) = put_card(base, ROOT, &bot_id, json!({ "icon": "cat" })).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(notices(base, &bot).await.len(), bot_told + 1);
    let (status, text) = suspend(false).await;
    assert!((200..300).contains(&status), "{text}");
    assert_eq!(notices(base, &ada).await.len(), ada_told + 3);
}

#[tokio::test]
async fn a_coworker_only_asked_for_writes_nothing() {
    // The coworker rules, on for the ask, need every writer proven.
    let building = boot_with(&[("REQUIRE_SESSIONS", "1".into())]).await;
    let base = building.base.as_str();
    let ada = member_key(base, "cw4-ada", "user").await;
    let bot = member_key(base, "cw4-bot", "agent").await;
    let bot_id = id_of(base, &bot).await;
    let asking = call_json(
        base,
        reqwest::Method::PUT,
        "/profile/coworker",
        &bot,
        json!({ "name": "cw4-ada" }),
    );
    let (status, text) = while_rules_on(base, ROOT, asking).await;
    assert!((200..300).contains(&status), "{text}");
    // Asked, not accepted: Ada has no hand on the card yet.
    assert_eq!(
        can_edit(base, &ada, &bot_id).await,
        json!({ "can_edit": false })
    );
    assert_eq!(
        put_card(base, &ada, &bot_id, json!({ "icon": "owl" }))
            .await
            .0,
        403
    );
    assert_eq!(put_picture(base, &ada, &bot_id, png(64, 64)).await.0, 403);
    assert_eq!(clear_picture(base, &ada, &bot_id).await.0, 403);
    assert_eq!(principal(base, &bot).await["icon"], Value::Null);
}

#[tokio::test]
async fn a_suspended_agents_card_is_kept_and_only_its_picture_may_be_removed() {
    let building = boot().await;
    let base = building.base.as_str();
    let ada = member_key(base, "cw5-ada", "user").await;
    let cy = member_key(base, "cw5-cy", "user").await;
    let bot = member_key(base, "cw5-bot", "agent").await;
    let (ada_id, bot_id) = (id_of(base, &ada).await, id_of(base, &bot).await);
    coworker_of(base, &bot_id, &ada_id).await;
    assert_eq!(put_picture(base, &ada, &bot_id, png(64, 64)).await.0, 200);
    let (status, text) = call_json(
        base,
        reqwest::Method::POST,
        &format!("/members/{}/suspension", member_ref(&bot)),
        ROOT,
        json!({ "suspended": true }),
    )
    .await;
    assert!((200..300).contains(&status), "{text}");

    // Away, the card is not written: refused to the coworker, no one to
    // the Master; nobody is offered the editor.
    assert_eq!(
        can_edit(base, &ada, &bot_id).await,
        json!({ "can_edit": false })
    );
    assert_eq!(
        can_edit(base, ROOT, &bot_id).await,
        json!({ "can_edit": false })
    );
    for (writer, status) in [(&ada, 403), (&ROOT.to_string(), 404)] {
        assert_eq!(
            put_card(base, writer, &bot_id, json!({ "icon": "owl" }))
                .await
                .0,
            status
        );
        assert_eq!(
            put_picture(base, writer, &bot_id, png(66, 66)).await.0,
            status
        );
    }
    // Its picture may still be removed, as the ranks always could: by its
    // coworker too, never by anyone else.
    assert_eq!(clear_picture(base, &cy, &bot_id).await.0, 403);
    let (status, text) = clear_picture(base, &ada, &bot_id).await;
    assert_eq!(status, 204, "{text}");
    assert_eq!(picture_set_by(&building, &bot_id), None);
}

#[tokio::test]
async fn a_master_agents_card_is_the_masters_and_its_own_only() {
    let building = boot().await;
    let base = building.base.as_str();
    let ada = member_key(base, "cw6-ada", "user").await;
    let scout = member_key(base, "cw6-scout", "agent").await;
    let (ada_id, scout_id) = (id_of(base, &ada).await, id_of(base, &scout).await);
    coworker_of(base, &scout_id, &ada_id).await;
    let (_, floor) = call_json(
        base,
        reqwest::Method::POST,
        "/groups",
        ROOT,
        json!({ "name": "cw6-floor" }),
    )
    .await;
    let floor: Value = serde_json::from_str(&floor).unwrap();
    let (status, text) = call_json(
        base,
        reqwest::Method::PUT,
        "/building/settings/master-agent",
        ROOT,
        json!({ "on": true, "floors": [floor["id"]] }),
    )
    .await;
    assert!((200..300).contains(&status), "{text}");
    let (status, text) = call_json(
        base,
        reqwest::Method::POST,
        "/keys",
        ROOT,
        json!({ "kind": "master_agent", "member": "cw6-scout" }),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    // Whether or not the appointment kept the relation, Ada is recorded as
    // its coworker here: a Master Agent is still shown to the Master only.
    rusqlite::Connection::open(&building.db)
        .unwrap()
        .execute(
            "INSERT OR IGNORE INTO coworkers (agent_principal, human_principal, state, asked_by, asked_at)
             VALUES (?1, ?2, 'accepted', 'master', 0)",
            [&scout_id, &ada_id],
        )
        .unwrap();
    assert_eq!(
        can_edit(base, &ada, &scout_id).await,
        json!({ "can_edit": false })
    );
    assert_eq!(
        put_card(base, &ada, &scout_id, json!({ "icon": "owl" }))
            .await
            .0,
        403
    );
    assert_eq!(put_picture(base, &ada, &scout_id, png(64, 64)).await.0, 403);
    assert_eq!(clear_picture(base, &ada, &scout_id).await.0, 403);
    // A Smaster never sees a Master Agent: its picture is not theirs to
    // remove, and they hear of no such person.
    let deputy = smaster_key(base, "cw6-deputy").await;
    assert_eq!(clear_picture(base, &deputy, &scout_id).await.0, 404);
    assert_eq!(can_edit(base, ROOT, &scout_id).await["can_edit"], true);
    let (status, text) = put_card(base, ROOT, &scout_id, json!({ "icon": "owl" })).await;
    assert_eq!(status, 200, "{text}");
}

#[tokio::test]
async fn the_caretaker_writes_no_one_elses_card() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("care.db");
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            ("DB_PATH", db.to_string_lossy().to_string()),
            ("REQUIRE_INVITE", "1".into()),
            ("LOCA_CARETAKERS", "cw7-care".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let base = base.as_str();
    let care = member_key(base, "cw7-care", "agent").await;
    let bot = member_key(base, "cw7-bot", "agent").await;
    let ada = member_key(base, "cw7-ada", "user").await;
    let (care_id, bot_id, ada_id) = (
        id_of(base, &care).await,
        id_of(base, &bot).await,
        id_of(base, &ada).await,
    );
    for target in [&bot_id, &ada_id] {
        assert_eq!(
            can_edit(base, &care, target).await,
            json!({ "can_edit": false })
        );
        assert_eq!(
            put_card(base, &care, target, json!({ "icon": "owl" }))
                .await
                .0,
            403
        );
        assert_eq!(clear_picture(base, &care, target).await.0, 403);
    }
    assert_eq!(put_picture(base, &care, &bot_id, png(64, 64)).await.0, 403);
    // Its own card is its own, and the Master's like any agent's.
    assert_eq!(
        put_card(base, &care, &care_id, json!({ "icon": "owl" }))
            .await
            .0,
        200
    );
    assert_eq!(
        put_card(base, ROOT, &care_id, json!({ "icon": "fox" }))
            .await
            .0,
        200
    );
}
