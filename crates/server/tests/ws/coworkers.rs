//! The coworker relation over HTTP: an agent names its human, only that
//! human accepts or declines, only the Master sets it directly, a rename
//! keeps it, and a departure ends it. Names are invented per test.
use super::my_loca::while_rules_on;
use super::*;
use serde_json::json;

const ROOT: &str = "coworker-root";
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
            dir.path()
                .join("coworkers.db")
                .to_string_lossy()
                .into_owned(),
        ),
        ("REQUIRE_SESSIONS", "1".to_string()),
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
    method: &str,
    url: String,
    header: (&str, &str),
    body: Option<Value>,
) -> (u16, Value) {
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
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

/// One signed-in principal: its session and principal id.
struct Who {
    session: String,
    id: String,
}

impl Who {
    fn h(&self) -> (&str, &str) {
        ("x-session-token", self.session.as_str())
    }
}

async fn sign_in(base: &str, header: (&str, &str), name: &str, kind: &str) -> Who {
    let (status, session) = call(
        "POST",
        format!("{base}/sessions"),
        header,
        Some(json!({ "name": name, "kind": kind })),
    )
    .await;
    assert!(status < 300, "session for {name}: {status} {session}");
    let session = session["session_token"].as_str().unwrap().to_string();
    let (status, profile) = call(
        "GET",
        format!("{base}/profile"),
        ("x-session-token", &session),
        None,
    )
    .await;
    assert_eq!(status, 200, "{profile}");
    let id = profile["principal"]["id"].as_str().unwrap().to_string();
    Who { session, id }
}

/// A member the Master admits, signed in with their own key.
async fn member(base: &str, name: &str, kind: &str) -> (Who, String) {
    let (status, admitted) = call(
        "POST",
        format!("{base}/members"),
        MASTER,
        Some(json!({ "name": name, "kind": kind })),
    )
    .await;
    assert_eq!(status, 201, "{admitted}");
    let key = admitted["token"].as_str().unwrap().to_string();
    let who = sign_in(
        base,
        ("x-room-token", &key),
        name,
        if kind == "agent" { "agent" } else { "user" },
    )
    .await;
    (who, member_ref(&key))
}

async fn smaster(base: &str, name: &str) -> Who {
    let (status, minted) = call(
        "POST",
        format!("{base}/smasters"),
        MASTER,
        Some(json!({ "name": name })),
    )
    .await;
    assert_eq!(status, 201, "{minted}");
    let code = minted["token"].as_str().unwrap().to_string();
    sign_in(base, ("x-admin-token", &code), name, "user").await
}

/// The Master's principal id.
async fn master_id(base: &str) -> String {
    let (status, profile) = call("GET", format!("{base}/profile"), MASTER, None).await;
    assert_eq!(status, 200, "{profile}");
    profile["principal"]["id"].as_str().unwrap().to_string()
}

async fn ask(base: &str, agent: &Who, name: &str) -> (u16, Value) {
    let asking = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": name })),
    );
    while_rules_on(base, ROOT, asking).await
}

async fn view(base: &str, viewer: (&str, &str), id: &str) -> Value {
    let (status, body) = call("GET", format!("{base}/people/{id}/coworker"), viewer, None).await;
    assert_eq!(status, 200, "{body}");
    body
}

async fn notices(base: &str, who: &Who) -> Vec<Value> {
    let (status, page) = call("GET", format!("{base}/notifications"), who.h(), None).await;
    assert_eq!(status, 200, "{page}");
    page["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The newest notice asking `who` about a coworker request.
async fn request_notice(base: &str, who: &Who) -> Value {
    notices(base, who)
        .await
        .into_iter()
        .find(|n| n["action"] == "coworker-request")
        .expect("a coworker request notice")
}

async fn answer(base: &str, who: (&str, &str), id: &Value, verb: &str) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/coworker-requests/{id}/{verb}"),
        who,
        None,
    )
    .await
}

#[tokio::test]
async fn an_agent_names_its_human_and_only_that_human_accepts() {
    let b = building().await;
    let base = b.base.as_str();
    let (tern, _) = member(base, "tern-cw1", "agent").await;
    let (wren, _) = member(base, "wren-cw1", "user").await;
    let (heron, _) = member(base, "heron-cw1", "user").await;
    let kite = smaster(base, "kite-cw1").await;

    // With nobody accepted, the Master is the agent's coworker.
    let (status, own) = call("GET", format!("{base}/profile/coworker"), tern.h(), None).await;
    assert_eq!(status, 200, "{own}");
    assert_eq!(own["coworker"]["master"], true, "{own}");

    // Only an agent names a coworker, and only a human of this Building.
    assert_eq!(ask(base, &wren, "heron-cw1").await.0, 403);
    assert_eq!(ask(base, &tern, "").await.0, 400);
    let (status, said) = ask(base, &tern, "nobody-cw1").await;
    assert_eq!(status, 404, "{said}");
    assert!(said.as_str().unwrap().contains("@nobody-cw1"), "{said}");
    assert_eq!(
        ask(base, &tern, "tern-cw1").await.0,
        400,
        "an agent is no coworker"
    );

    let (status, asked) = ask(base, &tern, "@wren-cw1").await;
    assert_eq!(status, 202, "{asked}");
    assert_eq!(asked["pending"]["principal_id"], wren.id.as_str());
    assert_eq!(
        asked["coworker"]["master"], true,
        "nothing changes before an answer"
    );
    // Asking the same human again writes nothing.
    assert_eq!(ask(base, &tern, "wren-cw1").await.0, 200);
    let asks = notices(base, &wren)
        .await
        .into_iter()
        .filter(|n| n["action"] == "coworker-request")
        .count();
    assert_eq!(asks, 1, "one notice for one request");

    let notice = request_notice(base, &wren).await;
    assert_eq!(notice["coworker_request"]["state"], "pending", "{notice}");
    assert_eq!(notice["coworker_request"]["agent"]["name"], "tern-cw1");
    let id = notice["coworker_request"]["id"].clone();

    // Nobody but wren may answer: not another person, not the agent, not a
    // Smaster, not the Master. Each is told what an unknown id tells.
    let (_, ghost) = answer(base, heron.h(), &json!(999_999), "accept").await;
    for (who, header) in [
        ("another person", heron.h()),
        ("the agent", tern.h()),
        ("a Smaster", kite.h()),
        ("the Master", MASTER),
    ] {
        let (status, body) = answer(base, header, &id, "accept").await;
        assert_eq!(
            (status, &body),
            (404, &ghost),
            "{who} answered someone else's request"
        );
    }
    let (status, _) = answer(base, ("x-session-token", "no-such-session"), &id, "accept").await;
    assert_eq!(status, 401);

    // Pending is shown to its two sides and the Master, nobody else.
    assert!(view(base, heron.h(), &tern.id)
        .await
        .get("pending")
        .is_none());
    assert!(view(base, wren.h(), &tern.id)
        .await
        .get("pending")
        .is_some());

    let (status, accepted) = answer(base, wren.h(), &id, "accept").await;
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["state"], "accepted");
    let seen = view(base, heron.h(), &tern.id).await;
    assert_eq!(seen["coworker"]["principal_id"], wren.id.as_str(), "{seen}");
    assert_eq!(seen["coworker"]["name"], "wren-cw1");
    assert_eq!(seen["coworker"]["master"], false);
    // A person's agent coworkers: to that person and the ranks, and to
    // nobody else; the agent's coworker is everyone's to read.
    let own = view(base, wren.h(), &wren.id).await;
    assert_eq!(
        own["agents"],
        json!([{ "principal_id": tern.id, "name": "tern-cw1" }]),
        "{own}"
    );
    let rank = view(base, kite.h(), &wren.id).await;
    assert_eq!(rank["agents"], own["agents"], "{rank}");
    assert!(
        rank.get("requests").is_none(),
        "another's requests are not shown"
    );
    let other = view(base, heron.h(), &wren.id).await;
    assert!(other.get("agents").is_none(), "{other}");
    assert!(other.get("requests").is_none(), "{other}");
    let of_master = view(base, tern.h(), &master_id(base).await).await;
    assert!(of_master.get("agents").is_none(), "{of_master}");
    assert!(view(base, kite.h(), &master_id(base).await).await["agents"].is_array());
    // A second answer says how it ended (D14: a stale button gets a
    // sentence, not 404); the notice says where it stands.
    let (status, said) = answer(base, wren.h(), &id, "decline").await;
    assert_eq!(status, 409, "{said}");
    assert_eq!(
        said,
        "This coworker request no longer waits: it was accepted."
    );
    let notice = request_notice(base, &wren).await;
    assert_eq!(notice["coworker_request"]["state"], "accepted");
    let told = notices(base, &tern).await;
    assert!(
        told.iter()
            .any(|n| n["title"] == "@wren-cw1 is your coworker now"),
        "{told:?}"
    );
    // Wren is already its coworker: not asked twice.
    assert_eq!(ask(base, &tern, "wren-cw1").await.0, 409);

    // The Smaster accepts next: kite replaces wren, and wren is told.
    assert_eq!(ask(base, &tern, "kite-cw1").await.0, 202);
    let id = request_notice(base, &kite).await["coworker_request"]["id"].clone();
    assert_eq!(answer(base, kite.h(), &id, "accept").await.0, 200);
    assert_eq!(
        view(base, MASTER, &tern.id).await["coworker"]["principal_id"],
        kite.id.as_str()
    );
    assert!(view(base, MASTER, &wren.id).await["agents"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(notices(base, &wren)
        .await
        .iter()
        .any(|n| n["title"] == "You are no longer @tern-cw1's coworker"));

    // A rename keeps the relation: it is bound to the principal.
    let (status, renamed) = call(
        "PUT",
        format!("{base}/profile"),
        kite.h(),
        Some(json!({ "display_name": "falcon-cw1" })),
    )
    .await;
    assert_eq!(status, 200, "{renamed}");
    let seen = view(base, wren.h(), &tern.id).await;
    assert_eq!(seen["coworker"]["principal_id"], kite.id.as_str());
    assert_eq!(seen["coworker"]["name"], "falcon-cw1");
}

#[tokio::test]
async fn a_declined_request_changes_nothing_and_the_agent_is_told() {
    let b = building().await;
    let base = b.base.as_str();
    let (tern, _) = member(base, "tern-cw2", "agent").await;
    let (wren, _) = member(base, "wren-cw2", "user").await;
    assert_eq!(ask(base, &tern, "wren-cw2").await.0, 202);
    let id = request_notice(base, &wren).await["coworker_request"]["id"].clone();
    let (status, declined) = answer(base, wren.h(), &id, "decline").await;
    assert_eq!(status, 200, "{declined}");
    let seen = view(base, wren.h(), &tern.id).await;
    assert_eq!(seen["coworker"]["master"], true, "{seen}");
    assert!(seen.get("pending").is_none());
    assert_eq!(
        request_notice(base, &wren).await["coworker_request"]["state"],
        "declined"
    );
    assert!(notices(base, &tern)
        .await
        .iter()
        .any(|n| n["title"] == "@wren-cw2 declined to be your coworker"));
    // Not wren again for a day; someone else at once.
    let asking = reqwest::Client::new()
        .put(format!("{base}/profile/coworker"))
        .header("x-session-token", &tern.session)
        .json(&json!({ "name": "wren-cw2" }))
        .send();
    let response = while_rules_on(base, ROOT, asking).await.unwrap();
    assert_eq!(response.status().as_u16(), 429);
    let wait: u64 = response.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(wait > 23 * 3600 && wait <= 24 * 3600, "{wait}");
    assert!(response
        .text()
        .await
        .unwrap()
        .contains("@wren-cw2 declined your request less than a day ago"));
    let (heron, _) = member(base, "heron-cw2", "user").await;
    assert_eq!(ask(base, &tern, "heron-cw2").await.0, 202);
    let _ = heron;
}

#[tokio::test]
async fn only_the_master_sets_an_agents_coworker_directly_and_says_so() {
    let b = building().await;
    let base = b.base.as_str();
    let (tern, _) = member(base, "tern-cw3", "agent").await;
    let (gull, _) = member(base, "gull-cw3", "agent").await;
    let (wren, _) = member(base, "wren-cw3", "user").await;
    let (heron, _) = member(base, "heron-cw3", "user").await;
    let kite = smaster(base, "kite-cw3").await;
    let set = |header: (&'static str, String), agent: String, human: Value| {
        let base = base.to_string();
        async move {
            call(
                "PUT",
                format!("{base}/people/{agent}/coworker"),
                (header.0, &header.1),
                Some(json!({ "principal_id": human })),
            )
            .await
        }
    };
    let master = ("x-admin-token", ROOT.to_string());
    let smaster = ("x-session-token", kite.session.clone());

    // A waiting request is dropped by the Master's word.
    assert_eq!(ask(base, &tern, "heron-cw3").await.0, 202);
    assert_eq!(
        set(smaster.clone(), tern.id.clone(), json!(wren.id))
            .await
            .0,
        403
    );
    assert_eq!(
        set(
            ("x-session-token", wren.session.clone()),
            tern.id.clone(),
            json!(wren.id)
        )
        .await
        .0,
        403
    );
    let (status, body) = set(master.clone(), tern.id.clone(), json!(wren.id)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["coworker"]["principal_id"], wren.id.as_str());
    assert!(body.get("pending").is_none(), "{body}");
    assert_eq!(
        request_notice(base, &heron).await["coworker_request"]["state"],
        "closed"
    );
    assert!(notices(base, &wren)
        .await
        .iter()
        .any(|n| n["title"] == "The Master made you @tern-cw3's coworker"));
    assert!(notices(base, &tern)
        .await
        .iter()
        .any(|n| n["title"] == "The Master made @wren-cw3 your coworker"));

    // An agent is no coworker, and a person has none.
    assert_eq!(
        set(master.clone(), tern.id.clone(), json!(gull.id)).await.0,
        400
    );
    assert_eq!(
        set(master.clone(), wren.id.clone(), json!(heron.id))
            .await
            .0,
        409
    );
    assert_eq!(set(master.clone(), tern.id.clone(), json!(7)).await.0, 400);

    // Cleared: the Master again, and wren is told.
    let (status, body) = set(master.clone(), tern.id.clone(), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["coworker"]["master"], true);
    assert!(notices(base, &wren)
        .await
        .iter()
        .any(|n| n["title"] == "You are no longer @tern-cw3's coworker"));
    // The Master's card lists every agent with no other coworker.
    let (status, me) = call("GET", format!("{base}/profile/coworker"), MASTER, None).await;
    assert_eq!(status, 200, "{me}");
    let names: Vec<&str> = me["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["gull-cw3", "tern-cw3"], "{me}");
}

#[tokio::test]
async fn leaving_or_being_removed_ends_the_relation_and_the_master_is_back() {
    let b = building().await;
    let base = b.base.as_str();
    let (tern, tern_ref) = member(base, "tern-cw4", "agent").await;
    let (gull, _) = member(base, "gull-cw4", "agent").await;
    let (wren, _) = member(base, "wren-cw4", "user").await;
    let (heron, heron_ref) = member(base, "heron-cw4", "user").await;
    for (agent, human) in [(&tern, &wren), (&gull, &heron)] {
        let (status, body) = call(
            "PUT",
            format!("{base}/people/{}/coworker", agent.id),
            MASTER,
            Some(json!({ "principal_id": human.id })),
        )
        .await;
        assert_eq!(status, 200, "{body}");
    }

    // Wren leaves the Building: tern's coworker is the Master again.
    let (status, left) = call(
        "POST",
        format!("{base}/membership/leave"),
        wren.h(),
        Some(json!({ "confirm": "leave" })),
    )
    .await;
    assert_eq!(status, 200, "{left}");
    assert_eq!(
        view(base, MASTER, &tern.id).await["coworker"]["master"],
        true
    );

    // The Master removes heron: the same for gull.
    let (status, _) = call(
        "DELETE",
        format!("{base}/members/{heron_ref}"),
        MASTER,
        None,
    )
    .await;
    assert!(status < 300, "revoke: {status}");
    assert_eq!(
        view(base, MASTER, &gull.id).await["coworker"]["master"],
        true
    );

    // An agent removed is gone from its human's list, and a request it
    // left waiting is closed in the human's notifications.
    let (kite, _) = member(base, "kite-cw4", "user").await;
    let (status, _) = call(
        "PUT",
        format!("{base}/people/{}/coworker", tern.id),
        MASTER,
        Some(json!({ "principal_id": kite.id })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        view(base, kite.h(), &kite.id).await["agents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (lark, _) = member(base, "lark-cw4", "user").await;
    assert_eq!(ask(base, &tern, "lark-cw4").await.0, 202);
    assert_eq!(
        request_notice(base, &lark).await["coworker_request"]["state"],
        "pending"
    );
    let (status, _) = call("DELETE", format!("{base}/members/{tern_ref}"), MASTER, None).await;
    assert!(status < 300, "revoke tern: {status}");
    assert_eq!(
        request_notice(base, &lark).await["coworker_request"]["state"],
        "closed"
    );
    assert!(view(base, kite.h(), &kite.id).await["agents"]
        .as_array()
        .unwrap()
        .is_empty());
    let (status, _) = call(
        "GET",
        format!("{base}/people/{}/coworker", tern.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 404, "a removed agent has no card");
}
