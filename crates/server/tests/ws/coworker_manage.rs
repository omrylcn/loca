//! Building › Coworker's management over HTTP: the Master's bulk assign (all
//! or nothing), a coworker's hand-back, a person's ask for an agent with no
//! coworker that the Master approves, the tab's lists whatever the coworker
//! rules say, and a coworker named at admission. Names are invented per test.
use super::my_loca::{
    ask, building, member, principal_id, send, sess, session, turn_rules, ADMIN, MASTER,
};
use super::*;
use serde_json::json;

/// A Building with two people, a Smaster, three agents with no coworker,
/// the caretaker (exempt) and the Master's own session.
struct Cast {
    base: String,
    ada: String,
    ada_id: String,
    kerem: String,
    kerem_id: String,
    selin: String,
    agents: Vec<(String, String)>,
    care_id: String,
    master: String,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

async fn cast(tag: &str) -> Cast {
    let dir = tempfile::tempdir().unwrap();
    let (port, guard) = building(&dir.path().join("manage.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, ada) = member(&base, &format!("ada-{tag}"), "user").await;
    let (_, kerem) = member(&base, &format!("kerem-{tag}"), "user").await;
    let mut agents = Vec::new();
    for name in ["atlas", "nova", "lyra"] {
        let (_, session) = member(&base, &format!("{name}-{tag}"), "agent").await;
        agents.push((principal_id(&base, &session).await, session));
    }
    let (_, care) = member(&base, "loca-care", "agent").await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        &ADMIN,
        Some(json!({ "name": format!("selin-{tag}") })),
    )
    .await;
    assert!(status < 300, "{v}");
    let code = v["token"].as_str().unwrap().to_string();
    let selin = session(
        &base,
        ("x-admin-token", &code),
        &format!("selin-{tag}"),
        "user",
    )
    .await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    Cast {
        ada_id: principal_id(&base, &ada).await,
        kerem_id: principal_id(&base, &kerem).await,
        care_id: principal_id(&base, &care).await,
        base,
        ada,
        kerem,
        selin,
        agents,
        master,
        _guard: guard,
        _dir: dir,
    }
}

impl Cast {
    async fn tab(&self, who: &[(&str, &str)], query: &str) -> Value {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/coworker/agents{query}", self.base),
            who,
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v
    }

    async fn assign(&self, who: &[(&str, &str)], agents: &[&str], human: &str) -> (u16, Value) {
        send(
            reqwest::Method::PUT,
            format!("{}/coworker/assign", self.base),
            who,
            Some(json!({ "agents": agents, "principal_id": human })),
        )
        .await
    }

    async fn post(&self, who: &[(&str, &str)], path: &str) -> (u16, Value) {
        send(
            reqwest::Method::POST,
            format!("{}{path}", self.base),
            who,
            None,
        )
        .await
    }

    async fn coworker_of(&self, agent: &str) -> Value {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/people/{agent}/coworker", self.base),
            &ADMIN,
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v["coworker"].clone()
    }

    /// The first agent, asked by `approver` to wait always, says one message
    /// in the new loca `ground`: the held receipt.
    async fn held(&self, approver: &[(&str, &str)], ground: &str) -> Value {
        let (atlas, session) = &self.agents[0];
        let name = format!("atlas-{}", ground.rsplit('-').next().unwrap());
        let port = self.base.rsplit(':').next().unwrap().parse().unwrap();
        let (status, v) = send(
            reqwest::Method::PUT,
            format!("{}/people/{atlas}/outbox-policy", self.base),
            approver,
            Some(json!({ "policy": "always" })),
        )
        .await;
        assert_eq!(status, 200, "{v}");
        create_test_room(port, MASTER, ground).await;
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/rooms/{ground}/invites", self.base),
            &ADMIN,
            Some(json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{v}");
        let (status, held) = send(
            reqwest::Method::POST,
            format!("{}/rooms/{ground}/messages", self.base),
            &sess(session),
            Some(json!({ "sender": name, "sender_type": "agent", "text": "release notes" })),
        )
        .await;
        assert_eq!(status, 202, "{held}");
        held
    }

    async fn notice_titles(&self, who: &str) -> Vec<String> {
        let said = |n: &Value| n["title"].as_str().map(str::to_string);
        self.notices(who).await.iter().filter_map(said).collect()
    }

    /// The body of the one notice with this title.
    async fn notice_body(&self, who: &str, title: &str) -> String {
        let mut told = self.notices(who).await;
        told.retain(|n| n["title"] == title);
        assert_eq!(told.len(), 1, "{title}: {told:?}");
        told[0]["body"].as_str().unwrap_or_default().to_string()
    }

    async fn notices(&self, who: &str) -> Vec<Value> {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/notifications", self.base),
            &sess(who),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v["notifications"].as_array().cloned().unwrap_or_default()
    }
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|a| a["id"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn the_tab_lists_the_masters_agents_with_no_coworker_apart_with_the_rules_off() {
    let c = cast("cm1").await;
    let master = c.tab(&sess(&c.master), "").await;
    assert_eq!(master["rules_on"], false, "{master}");
    assert_eq!(
        master["agents"],
        json!([]),
        "none is the Master's own: {master}"
    );
    let unclaimed = ids(&master["unclaimed"]);
    for (agent, _) in &c.agents {
        assert!(unclaimed.contains(agent), "{master}");
    }
    assert!(
        !unclaimed.contains(&c.care_id),
        "the caretaker is exempt: {master}"
    );
    assert!(master.get("askable").is_none(), "{master}");
    assert!(master.get("everyone").is_none(), "{master}");
    // A person reads only the names, to ask for one.
    let ada = c.tab(&sess(&c.ada), "?all=1").await;
    assert!(ada.get("unclaimed").is_none(), "{ada}");
    assert!(
        ada.get("everyone").is_none(),
        "only the Master reads everyone's: {ada}"
    );
    let askable = ids(&ada["askable"]);
    assert_eq!(askable.len(), 3, "{ada}");
    assert!(
        ada["askable"][0].get("seats").is_none(),
        "names only: {ada}"
    );
    // An agent reads no tab.
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents", c.base),
        &sess(&c.agents[0].1),
        None,
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn bulk_assign_is_the_masters_and_one_refusal_changes_nothing() {
    let c = cast("cm2").await;
    let (atlas, nova) = (c.agents[0].0.as_str(), c.agents[1].0.as_str());
    let (status, _) = c.assign(&sess(&c.selin), &[atlas, nova], &c.ada_id).await;
    assert_eq!(status, 403, "a Smaster may not");
    let (status, _) = c.assign(&sess(&c.kerem), &[atlas], &c.ada_id).await;
    assert_eq!(status, 403, "a member may not");
    // One exempt agent in the batch: nothing changes for the others.
    let (status, v) = c
        .assign(&ADMIN, &[atlas, nova, &c.care_id], &c.ada_id)
        .await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(c.coworker_of(atlas).await["master"], true);
    assert_eq!(c.coworker_of(nova).await["master"], true);
    // A person's id among the agents: nothing changes either.
    let (status, _) = c.assign(&ADMIN, &[atlas, &c.kerem_id], &c.ada_id).await;
    assert_eq!(status, 409);
    assert_eq!(c.coworker_of(atlas).await["master"], true);
    let (status, v) = c.assign(&ADMIN, &[atlas, nova], &c.ada_id).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["agents"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(
        c.coworker_of(atlas).await["principal_id"],
        c.ada_id.as_str()
    );
    assert_eq!(c.coworker_of(nova).await["principal_id"], c.ada_id.as_str());
    let ada = c.tab(&sess(&c.ada), "").await;
    let mine = ids(&ada["agents"]);
    assert!(mine.contains(&atlas.to_string()) && mine.contains(&nova.to_string()));
    assert_eq!(ids(&ada["askable"]), vec![c.agents[2].0.clone()], "{ada}");
    assert!(c
        .notice_titles(&c.ada)
        .await
        .iter()
        .any(|t| t.starts_with("The Master made you @atlas-cm2")));
    let everyone = c.tab(&ADMIN, "?all=1").await;
    assert_eq!(
        everyone["everyone"][0]["coworker"]["principal_id"],
        c.ada_id.as_str(),
        "{everyone}"
    );
    assert_eq!(
        ids(&everyone["everyone"][0]["agents"]).len(),
        2,
        "{everyone}"
    );
}

#[tokio::test]
async fn only_its_coworker_hands_an_agent_back_and_the_master_and_agent_are_told() {
    let c = cast("cm3").await;
    turn_rules(&c.base, true).await;
    let atlas = c.agents[0].0.clone();
    let (status, _) = c.assign(&ADMIN, &[&atlas], &c.ada_id).await;
    assert_eq!(status, 200);
    let path = format!("/coworker/agents/{atlas}/hand-back");
    let (status, _) = c.post(&sess(&c.kerem), &path).await;
    assert_eq!(status, 404, "someone else's agent is not theirs");
    let (status, _) = c.post(&sess(&c.selin), &path).await;
    assert_eq!(status, 404, "nor a Smaster's");
    let (status, _) = c.post(&sess(&c.agents[0].1), &path).await;
    assert_eq!(status, 404, "nor the agent's");
    assert_eq!(
        c.coworker_of(&atlas).await["principal_id"],
        c.ada_id.as_str()
    );
    let (status, v) = c.post(&sess(&c.ada), &path).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(c.coworker_of(&atlas).await["master"], true);
    assert!(c
        .notice_titles(&c.master)
        .await
        .iter()
        .any(|t| t == "@ada-cm3 handed @atlas-cm3 back to you"));
    let told = c
        .notice_body(&c.master, "@ada-cm3 handed @atlas-cm3 back to you")
        .await;
    assert!(
        told.ends_with("Give it to someone in Building › Coworker."),
        "{told}"
    );
    assert!(c
        .notice_titles(&c.agents[0].1)
        .await
        .iter()
        .any(|t| t == "@ada-cm3 handed you back to the Master"));
}

/// While the rules are off nothing speaks of a coworker: the hand-back (the
/// person's Remove in their own loca) is done and nobody is told of it.
#[tokio::test]
async fn with_the_rules_off_a_hand_back_is_done_and_nobody_is_told() {
    let c = cast("cm9").await;
    let atlas = c.agents[0].0.clone();
    let (status, _) = c.assign(&ADMIN, &[&atlas], &c.ada_id).await;
    assert_eq!(status, 200);
    let told = async || {
        let mut titles = c.notice_titles(&c.master).await;
        titles.extend(c.notice_titles(&c.agents[0].1).await);
        titles
    };
    let before = told().await;
    let path = format!("/coworker/agents/{atlas}/hand-back");
    let (status, v) = c.post(&sess(&c.ada), &path).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(c.coworker_of(&atlas).await["master"], true);
    assert_eq!(told().await, before);
    // The agent's kit reads it here, and then names no coworker.
    let (status, own) = send(
        reqwest::Method::GET,
        format!("{}/profile/coworker", c.base),
        &sess(&c.agents[0].1),
        None,
    )
    .await;
    assert_eq!((status, &own["rules_on"]), (200, &false.into()), "{own}");
}

/// A message held before the rules went off still waits, now for the Master:
/// they alone are told, once, and in words that name no coworker.
#[tokio::test]
async fn a_hand_back_with_the_rules_off_tells_the_master_what_still_waits() {
    let c = cast("cm10").await;
    turn_rules(&c.base, true).await;
    let (atlas, atlas_session) = c.agents[0].clone();
    // Held for the Master, then for its coworker, who gives it back.
    c.held(&sess(&c.master), "ground-cm10").await;
    let (status, _) = c.assign(&ADMIN, &[&atlas], &c.ada_id).await;
    assert_eq!(status, 200);
    turn_rules(&c.base, false).await;
    let (master, agent) = (
        c.notice_titles(&c.master).await,
        c.notice_titles(&atlas_session).await,
    );
    let path = format!("/coworker/agents/{atlas}/hand-back");
    let (status, v) = c.post(&sess(&c.ada), &path).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(c.notice_titles(&atlas_session).await, agent);
    let title = "A message of @atlas-cm10 waits for you";
    let mut told = c.notices(&c.master).await;
    assert_eq!(told.len(), master.len() + 1);
    told.retain(|n| n["title"] == title);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["action"], "outbox");
    let words = told[0].to_string().to_lowercase();
    assert!(!words.contains("coworker"), "{words}");
    // It is theirs to answer.
    let (status, list) = send(
        reqwest::Method::GET,
        format!("{}/outbox", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{list}");
    assert!(list.to_string().contains("release notes"), "{list}");
}

/// While the rules are off nobody is asked to be a coworker, by an agent or
/// by a person who wants one: nothing is written and nobody hears of it.
/// What was asked before the switch went off is still answered.
#[tokio::test]
async fn while_the_rules_are_off_nobody_is_asked_to_be_a_coworker() {
    let c = cast("cm13").await;
    let (atlas, atlas_session) = c.agents[0].clone();
    let (nova, nova_session) = c.agents[1].clone();
    // Asked while they were on, and still waiting (`ask` turns them off again).
    let (status, earlier) = ask(&c.base, &nova_session, "kerem-cm13").await;
    assert_eq!(status, 202);
    let told = async || {
        let mut all = Vec::new();
        for who in [&c.ada, &c.kerem, &c.master, &atlas_session, &nova_session] {
            all.push(c.notice_titles(who).await);
        }
        all
    };
    let before = told().await;

    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/profile/coworker", c.base),
        &sess(&atlas_session),
        Some(json!({ "name": "ada-cm13" })),
    )
    .await;
    let says = "the coworker rules are off in this Building: nobody is asked to be a coworker \
                until the Master turns them on";
    assert_eq!((status, v.as_str()), (409, Some(says)), "{v}");
    let path = format!("/coworker/agents/{atlas}/ask");
    let (status, v) = c.post(&sess(&c.ada), &path).await;
    assert_eq!((status, v.as_str()), (409, Some(says)), "{v}");
    assert_eq!(told().await, before);
    let requests: i64 = rusqlite::Connection::open(c._dir.path().join("manage.db"))
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM coworkers WHERE agent_principal = ?1",
            [&atlas],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(requests, 0);

    let path = format!("/coworker-requests/{}/accept", earlier.unwrap());
    let (status, v) = c.post(&sess(&c.kerem), &path).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        c.coworker_of(&nova).await["principal_id"],
        c.kerem_id.as_str()
    );
}

#[tokio::test]
async fn a_persons_ask_waits_for_the_master_and_moves_what_waits_to_them() {
    let c = cast("cm4").await;
    turn_rules(&c.base, true).await;
    let (atlas, atlas_session) = (c.agents[0].0.clone(), c.agents[0].1.clone());
    // The Master asks the agent's messages to wait, and one waits.
    let held = c.held(&sess(&c.master), "ground-cm4").await;
    let path = format!("/coworker/agents/{atlas}/ask");
    let (status, _) = c.post(&sess(&atlas_session), &path).await;
    assert_eq!(status, 403, "an agent does not ask for itself here");
    let (status, asked) = c.post(&sess(&c.ada), &path).await;
    assert_eq!(status, 202, "{asked}");
    let id = asked["id"].as_str().unwrap().to_string();
    let (status, _) = c.post(&sess(&c.kerem), &path).await;
    assert_eq!(status, 409, "one ask waits at a time");
    // Ada cannot accept her own ask, rules off or on.
    let (status, v) = c
        .post(&sess(&c.ada), &format!("/coworker-requests/{id}/accept"))
        .await;
    assert_eq!(status, 409, "{v}");
    assert_eq!(c.coworker_of(&atlas).await["master"], true);
    // The Master reads it among the approvals, whatever the switch says.
    let tab = c.tab(&sess(&c.master), "").await;
    assert_eq!(tab["approvals"][0]["id"], id.as_str(), "{tab}");
    assert_eq!(tab["approvals"][0]["asked"], true, "{tab}");
    let (status, v) = c
        .post(&sess(&c.master), &format!("/coworker-requests/{id}/accept"))
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        c.coworker_of(&atlas).await["principal_id"],
        c.ada_id.as_str()
    );
    // What waited for the Master now waits for Ada.
    let (status, list) = send(
        reqwest::Method::GET,
        format!("{}/outbox", c.base),
        &sess(&c.ada),
        None,
    )
    .await;
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["holds"][0]["id"], held["hold_id"], "{list}");
    assert!(c
        .notice_titles(&atlas_session)
        .await
        .iter()
        .any(|t| t == "@ada-cm4 is your coworker now"));
    // An ask for an agent that has a coworker now is refused.
    let (status, _) = c.post(&sess(&c.kerem), &path).await;
    assert_eq!(status, 409);
    // With its Outbox free, the asker still cannot accept their own ask; the
    // Master declines it and the agent is told.
    let nova = c.agents[1].0.clone();
    let (status, asked) = c
        .post(&sess(&c.kerem), &format!("/coworker/agents/{nova}/ask"))
        .await;
    assert_eq!(status, 202, "{asked}");
    let id = asked["id"].as_str().unwrap().to_string();
    let (status, v) = c
        .post(&sess(&c.kerem), &format!("/coworker-requests/{id}/accept"))
        .await;
    assert_eq!(status, 409, "{v}");
    assert_eq!(c.coworker_of(&nova).await["master"], true);
    let (status, v) = c
        .post(
            &sess(&c.master),
            &format!("/coworker-requests/{id}/decline"),
        )
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(c.coworker_of(&nova).await["master"], true);
    assert!(c
        .notice_titles(&c.agents[1].1)
        .await
        .iter()
        .any(|t| t == "The Master declined @kerem-cm4 as your coworker"));
}

#[tokio::test]
async fn the_master_names_a_coworker_at_admission_and_nobody_else_does() {
    let c = cast("cm5").await;
    let smaster_key = {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/smasters", c.base),
            &ADMIN,
            Some(json!({ "name": "deniz-cm5" })),
        )
        .await;
        assert!(status < 300, "{v}");
        v["token"].as_str().unwrap().to_string()
    };
    let (status, _) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &[("x-admin-token", smaster_key.as_str())],
        Some(json!({ "name": "scout-cm5", "kind": "agent", "coworker": c.ada_id })),
    )
    .await;
    assert_eq!(status, 403, "a Smaster does not name a coworker");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "scout-cm5", "kind": "agent", "coworker": c.ada_id })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    assert_eq!(v["coworker"]["principal_id"], c.ada_id.as_str(), "{v}");
    let ada = c.tab(&sess(&c.ada), "").await;
    assert!(ada["agents"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["name"] == "scout-cm5"));
}

impl Cast {
    /// The membership id (`mbid_`) of the member named `name`.
    async fn membership(&self, name: &str) -> String {
        let (status, members) = send(
            reqwest::Method::GET,
            format!("{}/members", self.base),
            &ADMIN,
            None,
        )
        .await;
        assert_eq!(status, 200, "{members}");
        members
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap_or_else(|| panic!("no member named {name}: {members}"))["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

/// A suspended agent in a bulk Set refuses the batch with 409 "is
/// suspended", as the contract says, and changes nothing.
#[tokio::test]
async fn a_suspended_agent_refuses_a_bulk_set_with_409() {
    let c = cast("cm6").await;
    let atlas = c.agents[0].0.clone();
    let nova = c.agents[1].0.clone();
    let id = c.membership("nova-cm6").await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members/{id}/suspension", c.base),
        &ADMIN,
        Some(json!({ "suspended": true })),
    )
    .await;
    assert!(status < 300, "{status} {v}");
    let (status, v) = c
        .assign(&sess(&c.master), &[&atlas, &nova], &c.ada_id)
        .await;
    assert_eq!(status, 409, "{v}");
    assert!(v.to_string().contains("nova-cm6 is suspended"), "{v}");
    assert!(
        c.coworker_of(&atlas).await["master"] == true,
        "nothing changed"
    );
}

/// The Master's Approve of an agent's join request names its coworker in
/// the approval's own transaction (design §13, "Add people: optional
/// coworker"); anyone else, or a person who may not be one, changes
/// nothing and admits nobody.
#[tokio::test]
async fn an_approve_names_the_agents_coworker_with_the_admission() {
    let c = cast("cm7").await;
    let file = |name: &'static str| {
        let base = c.base.clone();
        async move {
            let (status, v) = send(
                reqwest::Method::POST,
                format!("{base}/join-requests"),
                &[],
                Some(json!({ "name": name, "kind": "agent" })),
            )
            .await;
            assert_eq!(status, 201, "{v}");
            v["request_id"].as_str().unwrap().to_string()
        }
    };
    let approve = |id: String, who: Vec<(&'static str, String)>, coworker: Option<String>| {
        let base = c.base.clone();
        async move {
            let who: Vec<(&str, &str)> = who.iter().map(|(k, v)| (*k, v.as_str())).collect();
            send(
                reqwest::Method::POST,
                format!("{base}/join-requests/{id}/approve"),
                &who,
                coworker.map(|human| json!({ "coworker": human })),
            )
            .await
        }
    };
    let master = vec![("x-session-token", c.master.clone())];
    let request = file("scout-cm7").await;
    // A coworker who is not a person: refused, and nobody is admitted.
    let (status, v) = approve(request.clone(), master.clone(), Some(c.agents[0].0.clone())).await;
    assert_eq!(status, 400, "{v}");
    let (status, pending) = send(
        reqwest::Method::GET,
        format!("{}/join-requests", c.base),
        &ADMIN,
        None,
    )
    .await;
    assert_eq!(status, 200, "{pending}");
    assert!(
        pending.to_string().contains("scout-cm7"),
        "still waits: {pending}"
    );
    // The Smaster approves admissions, never with a coworker.
    let selin = vec![("x-session-token", c.selin.clone())];
    let (status, v) = approve(request.clone(), selin, Some(c.ada_id.clone())).await;
    assert_eq!(status, 403, "{v}");
    let (status, v) = approve(request.clone(), master, Some(c.ada_id.clone())).await;
    assert_eq!(status, 200, "{v}");
    let ada = c.tab(&sess(&c.ada), "").await;
    let scout = ada["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "scout-cm7")
        .cloned()
        .unwrap_or_else(|| panic!("scout is ada's: {ada}"));
    assert_eq!(
        c.coworker_of(scout["id"].as_str().unwrap()).await["principal_id"],
        c.ada_id.as_str()
    );
    assert!(c
        .notice_titles(&c.ada)
        .await
        .iter()
        .any(|t| t.contains("scout-cm7")));
}

/// The Master's tab carries who may be made a coworker, and, while the
/// coworker rules are on, where each agent would be paused with each of
/// them.
#[tokio::test]
async fn the_tab_says_who_may_be_chosen_and_where_an_agent_would_be_paused() {
    let c = cast("cm8").await;
    let tab = c.tab(&sess(&c.master), "").await;
    let candidates: Vec<&str> = tab["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(candidates.contains(&"ada-cm8") && candidates.contains(&"selin-cm8"));
    assert!(
        !candidates.iter().any(|n| n.starts_with("atlas")),
        "no agent"
    );
    assert!(
        tab["unclaimed"][0]["paused_with"] == json!([]),
        "rules off: {tab}"
    );
    let ada = c.tab(&sess(&c.ada), "").await;
    assert!(ada.get("candidates").is_none(), "the Master's alone: {ada}");
    // Atlas on a floor kerem is on and ada is not: with the rules on, ada
    // as its coworker would leave it paused there; kerem would not.
    let (status, floor) = send(
        reqwest::Method::POST,
        format!("{}/groups", c.base),
        &ADMIN,
        Some(json!({ "name": "Harbour-cm8" })),
    )
    .await;
    assert_eq!(status, 201, "{floor}");
    let floor = floor["id"].as_str().unwrap().to_string();
    for who in [&c.agents[0].0, &c.kerem_id] {
        let (status, v) = send(
            reqwest::Method::PUT,
            format!("{}/groups/{floor}/members/{who}", c.base),
            &ADMIN,
            None,
        )
        .await;
        assert!(status < 300, "{status} {v}");
    }
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/building/settings", c.base),
        &ADMIN,
        Some(json!({ "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let tab = c.tab(&sess(&c.master), "").await;
    let atlas = tab["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == c.agents[0].0.as_str())
        .cloned()
        .unwrap();
    let with = |who: &str| {
        atlas["paused_with"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["principal_id"] == who)
            .map(|p| p["floors"].clone())
    };
    assert_eq!(with(&c.ada_id), Some(json!(["Harbour-cm8"])), "{atlas}");
    assert_eq!(with(&c.kerem_id), None, "kerem is on it: {atlas}");
}

/// Attack: GET /coworker/agents as each role gives exactly what the
/// permission matrix allows: the Master's lists and choices to the Master
/// alone; a person, a Smaster with no agents and an agent nothing more.
#[tokio::test]
async fn the_tab_gives_each_role_only_its_own_fields() {
    let c = cast("cm9").await;
    let master = c.tab(&sess(&c.master), "?all=1").await;
    for field in ["unclaimed", "candidates", "everyone", "approvals"] {
        assert!(
            master.get(field).is_some(),
            "the Master's {field}: {master}"
        );
    }
    for (who, as_) in [(&c.ada, "a person"), (&c.selin, "a Smaster")] {
        let view = c.tab(&sess(who), "?all=1").await;
        for field in ["unclaimed", "candidates", "everyone", "approvals"] {
            assert!(view.get(field).is_none(), "{as_} gets no {field}: {view}");
        }
        assert!(view.get("askable").is_some(), "{as_}: {view}");
        assert!(!view.to_string().contains("paused_with"), "{as_}: {view}");
    }
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents", c.base),
        &sess(&c.agents[0].1),
        None,
    )
    .await;
    assert_eq!(status, 403, "an agent");
}

/// A coworker named at admission is given that person's own
/// choice for agents that become theirs, bounded by the Building.
#[tokio::test]
async fn a_coworker_named_at_admission_gives_the_agent_their_default() {
    let c = cast("cm10").await;
    turn_rules(&c.base, true).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/coworker/outbox-default", c.base),
        &sess(&c.ada),
        Some(json!({ "policy": "always", "check": "advise" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "scout-cm10", "kind": "agent", "coworker": c.ada_id })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    let ada = c.tab(&sess(&c.ada), "").await;
    let scout = ada["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "scout-cm10")
        .cloned()
        .unwrap();
    assert_eq!(scout["outbox"]["policy"], "always", "{scout}");
    assert_eq!(scout["outbox"]["check"], "advise", "{scout}");
    // The name admitted already, with a coworker: refused, not dropped.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "scout-cm10", "kind": "agent", "coworker": c.kerem_id })),
    )
    .await;
    assert_eq!(status, 409, "{v}");
    assert_eq!(
        c.coworker_of(scout["id"].as_str().unwrap()).await["principal_id"],
        c.ada_id.as_str(),
        "unchanged"
    );
    // A coworker that is not a principal id is refused by the one parser,
    // and nobody is admitted with it.
    for broken in [json!(5), json!(["x"]), json!({ "principal_id": "x" })] {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/members", c.base),
            &ADMIN,
            Some(json!({ "name": "lark-cm10", "kind": "agent", "coworker": broken })),
        )
        .await;
        assert_eq!(status, 400, "{broken}: {v}");
    }
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "lark-cm10", "kind": "agent" })),
    )
    .await;
    assert_eq!(
        (status, v.get("already")),
        (201, None),
        "admitted only now: {v}"
    );
    // An Approve of a request that no longer waits, with a
    // coworker, is refused.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests/jr_gone/approve", c.base),
        &sess(&c.master),
        Some(json!({ "coworker": c.ada_id })),
    )
    .await;
    assert_eq!(status, 409, "{v}");
}

/// Where the Outbox cannot work (writers not
/// proven), an Accept with an Outbox choice is refused and writes nothing.
#[tokio::test]
async fn an_accept_where_the_outbox_cannot_work_writes_no_policy() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("open.db");
    let (port, guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let (wren_key, _) = member(&base, "wren-cm11", "user").await;
    let (_, tern) = member(&base, "tern-cm11", "agent").await;
    let (status, id) = ask(&base, &tern, "wren-cm11").await;
    assert_eq!(status, 202);
    let id = id.unwrap();
    drop(guard);
    wait_for_server_shutdown(port).await;
    // The same database, where writers are not proven.
    let (port, _guard) =
        spawn_server_env(MASTER, &[("DB_PATH", db.to_str().unwrap().into())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let wren = session(&base, ("x-room-token", &wren_key), "wren-cm11", "user").await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/coworker-requests/{id}/accept"),
        &sess(&wren),
        Some(json!({ "outbox": { "policy": "always", "check": "me" } })),
    )
    .await;
    assert_eq!(status, 409, "{v}");
    let policies: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM outbox_policies", [], |r| r.get(0))
        .unwrap();
    assert_eq!(policies, 0, "no row");
}

/// An admitted agent's Outbox is written in the admission's own
/// transaction: when it cannot be written, nothing is admitted, by
/// `POST /members` or by a join request's Approve, which still waits.
#[tokio::test]
async fn an_admission_whose_outbox_cannot_be_written_admits_nobody() {
    let c = cast("cm12").await;
    turn_rules(&c.base, true).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/coworker/outbox-default", c.base),
        &sess(&c.ada),
        Some(json!({ "policy": "always", "check": "advise" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests", c.base),
        &[],
        Some(json!({ "name": "wisp-cm12", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    let request = v["request_id"].as_str().unwrap().to_string();
    let db = rusqlite::Connection::open(c._dir.path().join("manage.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER outbox_blocked BEFORE INSERT ON outbox_policies
         BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
    )
    .unwrap();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "scout-cm12", "kind": "agent", "coworker": c.ada_id })),
    )
    .await;
    assert!(status >= 500, "refused: {status} {v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests/{request}/approve", c.base),
        &sess(&c.master),
        Some(json!({ "coworker": c.ada_id })),
    )
    .await;
    assert!(status >= 500, "refused: {status} {v}");
    let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(
        count("SELECT COUNT(*) FROM members WHERE name IN ('scout-cm12', 'wisp-cm12')"),
        0,
        "nobody admitted"
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM join_requests WHERE name = 'wisp-cm12' AND status = 'pending'"),
        1,
        "the request still waits"
    );
    db.execute_batch("DROP TRIGGER outbox_blocked;").unwrap();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests/{request}/approve", c.base),
        &sess(&c.master),
        Some(json!({ "coworker": c.ada_id })),
    )
    .await;
    assert!(status < 300, "{v}");
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM outbox_policies p JOIN members m ON m.principal_id = p.agent_principal
              WHERE m.name = 'wisp-cm12' AND p.policy = 'always'"
        ),
        1,
        "its coworker's default, written with it"
    );
}

/// A field the admission does not know is refused, never dropped: a
/// misspelt `coworker` admits nobody, by either door.
#[tokio::test]
async fn a_misspelt_coworker_is_refused_and_admits_nobody() {
    let c = cast("cm13").await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests", c.base),
        &[],
        Some(json!({ "name": "scout-cm13", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    let request = v["request_id"].as_str().unwrap().to_string();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests/{request}/approve", c.base),
        &sess(&c.master),
        Some(json!({ "cowroker": c.ada_id })),
    )
    .await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "scout2-cm13", "kind": "agent", "cowroker": c.ada_id })),
    )
    .await;
    assert_eq!(status, 400, "{v}");
    // A field of the wrong kind is refused too, never read as a default.
    for broken in [
        json!({ "name": "scout2-cm13", "kind": 5 }),
        json!({ "name": 5, "kind": "agent" }),
    ] {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/members", c.base),
            &ADMIN,
            Some(broken.clone()),
        )
        .await;
        assert_eq!(status, 400, "{broken}: {v}");
    }
    let db = rusqlite::Connection::open(c._dir.path().join("manage.db")).unwrap();
    let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(
        count("SELECT COUNT(*) FROM members WHERE name IN ('scout-cm13', 'scout2-cm13')"),
        0,
        "nobody admitted"
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM join_requests WHERE name = 'scout-cm13' AND status = 'pending'"
        ),
        1,
        "the request still waits"
    );
    // `null`, as no body, names nobody: approved with no coworker.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/join-requests/{request}/approve", c.base),
        &sess(&c.master),
        Some(serde_json::Value::Null),
    )
    .await;
    assert!(status < 300, "{v}");
}
