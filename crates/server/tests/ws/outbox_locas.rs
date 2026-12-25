//! The Outbox per loca: an agent's coworker (the Master while it has none)
//! chooses for each loca the agent is in whether its messages there wait,
//! and how they are checked; where nobody chose, the agent's own setting is
//! the default, and nothing is ever below the Building's least. Names are
//! invented per test.
use super::my_loca::{principal_id, send, sess, ADMIN};
use super::outbox::{cast, Cast};
use super::*;
use serde_json::json;

/// The levels of `agent`'s locas as `who` reads them.
async fn locas_of(base: &str, who: &str, agent: &str) -> (u16, Value) {
    send(
        reqwest::Method::GET,
        format!("{base}/coworker/agents/{agent}/outbox/locas"),
        &sess(who),
        None,
    )
    .await
}

/// `who` chooses `level` for `agent` in `room`; `None` goes back to the default.
async fn choose(
    base: &str,
    who: &str,
    (agent, room): (&str, &str),
    level: Option<&str>,
) -> (u16, Value) {
    let url = format!("{base}/coworker/agents/{agent}/outbox/locas/{room}");
    match level {
        Some(level) => {
            send(
                reqwest::Method::PUT,
                url,
                &sess(who),
                Some(json!({ "level": level })),
            )
            .await
        }
        None => send(reqwest::Method::DELETE, url, &sess(who), None).await,
    }
}

/// One loca's row in a list of levels.
fn row<'a>(view: &'a Value, room: &str) -> &'a Value {
    view["locas"]
        .as_array()
        .unwrap_or_else(|| panic!("no list: {view}"))
        .iter()
        .find(|l| l["loca"] == room)
        .unwrap_or_else(|| panic!("{room} is not listed: {view}"))
}

fn listed(view: &Value, room: &str) -> bool {
    view["locas"]
        .as_array()
        .is_some_and(|all| all.iter().any(|l| l["loca"] == room))
}

impl Cast {
    async fn level(&self, who: &str, room: &str, level: &str) -> (u16, Value) {
        choose(&self.base, who, (&self.tern_id, room), Some(level)).await
    }

    async fn levels(&self, who: &str) -> (u16, Value) {
        locas_of(&self.base, who, &self.tern_id).await
    }

    async fn least(&self, least: &str) {
        let (status, v) = send(
            reqwest::Method::PUT,
            format!("{}/building/outbox", self.base),
            &sess(&self.master),
            Some(json!({ "least_policy": least })),
        )
        .await;
        assert_eq!(status, 200, "least {least}: {v}");
    }

    fn rows_in(&self, room: &str) -> i64 {
        let conn = rusqlite::Connection::open(&self.db).unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM outbox_loca_levels WHERE room = ?1",
            [room],
            |r| r.get(0),
        )
        .unwrap()
    }
}

#[tokio::test]
async fn a_loca_set_to_me_holds_while_a_free_one_delivers() {
    let c = cast("ol1").await;
    let (status, v) = c.level(&c.wren, &c.ground, "me").await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c.level(&c.wren, &c.annex, "free").await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c.post(&c.ground, &c.tern, "held here", json!({})).await;
    assert_eq!(status, 202, "{v}");
    assert_eq!(v["approver"], c.wren_name.as_str());
    let (status, v) = c.post(&c.annex, &c.tern, "free there", json!({})).await;
    assert_eq!(status, 201, "{v}");
    // A loca chosen free stays free under a stricter default.
    assert_eq!(c.policy(&sess(&c.wren), "always").await.0, 200);
    let (status, v) = c.post(&c.annex, &c.tern, "still free", json!({})).await;
    assert_eq!(status, 201, "{v}");

    let (status, view) = c.levels(&c.wren).await;
    assert_eq!(status, 200, "{view}");
    let ground = row(&view, &c.ground);
    assert_eq!(ground["level"], "me", "{view}");
    assert_eq!(ground["chosen"], true);
    assert_eq!(ground["in_force"], "me");
    assert_eq!(ground["set_by"], c.wren_name.as_str());
    assert!(ground["set_at"].as_u64().unwrap() > 0);
    assert_eq!(ground["hidden"], false);
    let annex = row(&view, &c.annex);
    assert_eq!(
        (&annex["level"], &annex["in_force"]),
        (&json!("free"), &json!("free"))
    );
}

#[tokio::test]
async fn an_unchosen_loca_follows_the_agents_default() {
    let c = cast("ol2").await;
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let ours = c.birebir(&c.wren, &c.tern_name).await;
    let (status, v) = c.post(&c.ground, &c.tern, "outside", json!({})).await;
    assert_eq!(status, 202, "{v}");
    let (status, v) = c.post(&ours, &c.tern, "ours", json!({})).await;
    assert_eq!(status, 201, "{v}");

    let (status, view) = c.levels(&c.wren).await;
    assert_eq!(status, 200, "{view}");
    let ground = row(&view, &c.ground);
    assert_eq!(ground["chosen"], false, "{view}");
    assert!(ground["level"].is_null(), "{view}");
    assert!(ground["set_by"].is_null(), "{view}");
    assert_eq!(ground["in_force"], "me");
    assert_eq!(row(&view, &ours)["in_force"], "free", "{view}");
    assert_eq!(view["default"]["policy"], "outside");
    assert_eq!(view["default"]["check"], "me");

    // Back to the default: the row goes, the default holds again.
    assert_eq!(c.level(&c.wren, &c.annex, "free").await.0, 200);
    let (status, view) = choose(&c.base, &c.wren, (&c.tern_id, &c.annex), None).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(row(&view, &c.annex)["chosen"], false);
    let (status, v) = c.post(&c.annex, &c.tern, "default again", json!({})).await;
    assert_eq!(status, 202, "{v}");
}

#[tokio::test]
async fn the_least_raises_a_free_loca() {
    let c = cast("ol3").await;
    let ours = c.birebir(&c.wren, &c.tern_name).await;
    for room in [&c.ground, &ours] {
        let (status, v) = c.level(&c.wren, room, "free").await;
        assert_eq!(status, 200, "{v}");
    }
    c.least("outside").await;
    let (status, v) = c.post(&c.ground, &c.tern, "outside", json!({})).await;
    assert_eq!(status, 202, "the least holds outside: {v}");
    let (status, v) = c.post(&ours, &c.tern, "ours", json!({})).await;
    assert_eq!(status, 201, "but not in their own places: {v}");
    let (_, view) = c.levels(&c.wren).await;
    assert_eq!(row(&view, &c.ground)["level"], "free", "{view}");
    assert_eq!(row(&view, &c.ground)["in_force"], "me", "{view}");
    c.least("always").await;
    let (status, v) = c.post(&ours, &c.tern, "ours again", json!({})).await;
    assert_eq!(status, 202, "always holds everywhere: {v}");
}

#[tokio::test]
async fn only_the_approver_sets_a_level_and_only_within_the_buildings_bound() {
    let c = cast("ol4").await;
    for (who, what) in [
        (&c.heron, "another person"),
        (&c.tern, "the agent itself"),
        (&c.master, "the Master beside a coworker"),
    ] {
        let (status, v) = c.level(who, &c.ground, "free").await;
        assert_eq!(status, 403, "{what}: {v}");
        let (status, v) = c.levels(who).await;
        assert_eq!(status, 403, "{what} reads: {v}");
    }
    let (status, v) = send(
        reqwest::Method::PUT,
        format!(
            "{}/coworker/agents/{}/outbox/locas/{}",
            c.base, c.tern_id, c.ground
        ),
        &ADMIN,
        Some(json!({ "level": "me" })),
    )
    .await;
    assert_eq!(status, 403, "the root key alone: {v}");
    let (status, v) = c.level(&c.wren, &c.ground, "sometimes").await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = c.level(&c.wren, "nowhere-ol4", "me").await;
    assert_eq!(status, 404, "{v}");
    let (status, v) = c.level(&c.wren, &c.ground, "send").await;
    assert_eq!(status, 409, "send while the Master does not allow it: {v}");
    assert!(v.to_string().contains("does not allow"), "{v}");
    c.least("always").await;
    let (status, v) = c.level(&c.wren, &c.ground, "free").await;
    assert_eq!(status, 409, "below the least: {v}");
    assert!(v.to_string().contains("least"), "{v}");
    let (status, v) = c.level(&c.wren, &c.ground, "me").await;
    assert_eq!(status, 200, "{v}");
    let conn = rusqlite::Connection::open(&c.db).unwrap();
    let written: i64 = conn
        .query_row("SELECT COUNT(*) FROM outbox_loca_levels", [], |r| r.get(0))
        .unwrap();
    assert_eq!(written, 1, "only the one allowed choice was written");
}

#[tokio::test]
async fn a_message_behind_a_waiting_one_still_waits_after_its_loca_turns_free() {
    let c = cast("ol5").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    let (status, first) = c.post(&c.ground, &c.tern, "first", json!({})).await;
    assert_eq!(status, 202, "{first}");
    assert_eq!(c.level(&c.wren, &c.ground, "free").await.0, 200);
    let (status, v) = c.post(&c.ground, &c.tern, "second", json!({})).await;
    assert_eq!(status, 202, "behind the first: {v}");
    let (status, v) = c.post(&c.annex, &c.tern, "elsewhere", json!({})).await;
    assert_eq!(status, 201, "another loca has no line: {v}");
    let (status, v) = c
        .decide(&sess(&c.wren), &first["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn a_deleted_loca_takes_its_levels() {
    let c = cast("ol6").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    assert_eq!(c.level(&c.wren, &c.annex, "me").await.0, 200);
    assert_eq!(c.rows_in(&c.ground), 1);
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/rooms/{}/settings", c.base, c.ground),
        &ADMIN,
        Some(json!({ "archived": true })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = send(
        reqwest::Method::DELETE,
        format!("{}/rooms/{}/records", c.base, c.ground),
        &ADMIN,
        None,
    )
    .await;
    assert!(status < 300, "{status} {v}");
    assert_eq!(c.rows_in(&c.ground), 0, "the deleted loca's row is gone");
    assert_eq!(c.rows_in(&c.annex), 1, "another loca's stays");
    let (_, view) = c.levels(&c.wren).await;
    assert!(!listed(&view, &c.ground), "{view}");
    assert!(listed(&view, &c.annex), "{view}");
}

#[tokio::test]
async fn a_new_coworker_finds_the_levels_as_they_were() {
    let c = cast("ol7").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    let heron_id = principal_id(&c.base, &c.heron).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/people/{}/coworker", c.base, c.tern_id),
        &ADMIN,
        Some(json!({ "principal_id": heron_id })),
    )
    .await;
    assert_eq!(status, 200, "the Master's own decision: {v}");
    let (status, view) = c.levels(&c.heron).await;
    assert_eq!(status, 200, "{view}");
    let ground = row(&view, &c.ground);
    assert_eq!(ground["level"], "me", "{view}");
    assert_eq!(ground["set_by"], c.wren_name.as_str(), "{view}");
    assert_eq!(c.levels(&c.wren).await.0, 403, "the old coworker");
    let (status, v) = c.post(&c.ground, &c.tern, "to heron", json!({})).await;
    assert_eq!(status, 202, "{v}");
    assert_eq!(v["approver"], "heron-ol7");
}

#[tokio::test]
async fn while_any_loca_is_not_free_the_agent_keeps_its_approver() {
    let c = cast("ol8").await;
    let heron = "heron-ol8";
    // A loca chosen free reviews nothing: the agent may still ask.
    assert_eq!(c.level(&c.wren, &c.ground, "free").await.0, 200);
    let (status, earlier) = super::my_loca::ask(&c.base, &c.tern, heron).await;
    assert_eq!(status, 202, "nothing is reviewed");
    assert_eq!(c.level(&c.wren, &c.annex, "me").await.0, 200);
    let (status, _) = super::my_loca::ask(&c.base, &c.tern, heron).await;
    assert_eq!(status, 409, "one loca's level binds the agent");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{}/accept", c.base, earlier.unwrap()),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!(
        (status, &v["state"]),
        (200, &json!("awaiting_master")),
        "an accept waits for the Master's word: {v}"
    );
}

#[tokio::test]
async fn a_loca_set_to_advise_is_checked_by_the_model_whatever_the_agents_step() {
    let c = super::outbox_model::cast("ol10").await;
    let (status, v) = c
        .agent_outbox(
            &c.wren,
            json!({ "policy": "always", "check": "me", "rules": ["Only about Release 14."] }),
        )
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, first) = c.say("the agent's own step", json!({})).await;
    assert_eq!(status, 202, "{first}");
    assert_eq!(
        c.stored(&first["hold_id"], "judge_state"),
        None,
        "\"I check\": the model is not asked"
    );
    let (status, v) = choose(&c.base, &c.wren, (&c.tern_id, &c.ground), Some("advise")).await;
    assert_eq!(status, 200, "{v}");
    let (status, held) = c.say("the migration passed on staging", json!({})).await;
    assert_eq!(status, 202, "{held}");
    let hold = c.judged(&held["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "pass", "{hold}");
    assert_eq!(hold["state"], "pending", "advice only");
}

#[tokio::test]
async fn a_loca_the_coworker_may_not_be_told_of_is_chosen_by_its_handle() {
    let c = cast("ol11").await;
    let theirs = c.birebir(&c.master, &c.tern_name).await;
    let (status, view) = c.levels(&c.wren).await;
    assert_eq!(status, 200, "{view}");
    assert!(
        !view.to_string().contains(&theirs),
        "the Birebir's id leaked: {view}"
    );
    let hidden: Vec<&Value> = view["locas"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["hidden"] == true)
        .collect();
    assert_eq!(hidden.len(), 1, "{view}");
    assert!(hidden[0]["loca"].is_null() && hidden[0]["loca_name"].is_null());
    let seat = hidden[0]["seat"].as_str().unwrap().to_string();
    let (status, v) = c.level(&c.wren, &theirs, "me").await;
    assert_eq!(status, 404, "not by its id: {v}");
    let (status, v) = c.level(&c.wren, &seat, "advise").await;
    assert_eq!(status, 409, "a Birebir is never sent to the model: {v}");
    assert!(
        !v.to_string().contains("Birebir"),
        "an unnamed loca's kind is not told: {v}"
    );
    let ours = c.birebir(&c.wren, &c.tern_name).await;
    let (status, v) = c.level(&c.wren, &ours, "advise").await;
    assert_eq!(status, 409, "{v}");
    assert!(v.to_string().contains("a Birebir is never sent"), "{v}");
    let (status, v) = c.level(&c.wren, &seat, "me").await;
    assert_eq!(status, 200, "{v}");
    assert!(!v.to_string().contains(&theirs), "{v}");
    let (status, v) = c.post(&theirs, &c.tern, "to the Master", json!({})).await;
    assert_eq!(status, 202, "{v}");
}

/// The bodies of `who`'s notices titled `title`, newest first.
async fn told(c: &Cast, who: &str, title: &str) -> Vec<String> {
    c.notices(who)
        .await
        .iter()
        .filter(|n| n["title"] == title)
        .map(|n| n["body"].as_str().unwrap().to_string())
        .collect()
}

async fn set_coworker(c: &Cast, human: &str) {
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/people/{}/coworker", c.base, c.tern_id),
        &ADMIN,
        Some(json!({ "principal_id": human })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn a_new_approver_is_told_how_many_locas_keep_their_own_level() {
    let c = cast("ol12").await;
    let made = format!("The Master made you @{}'s coworker", c.tern_name);
    let two = "2 locas keep their own level";
    let (heron_id, wren_id) = (
        principal_id(&c.base, &c.heron).await,
        principal_id(&c.base, &c.wren).await,
    );
    // None chosen: the notice says nothing of levels.
    set_coworker(&c, &heron_id).await;
    let plain = told(&c, &c.heron, &made).await;
    assert_eq!(plain.len(), 1, "{plain:?}");
    assert!(!plain[0].contains("level"), "{plain:?}");
    // One free, one held: both keep their own.
    assert_eq!(c.level(&c.heron, &c.ground, "free").await.0, 200);
    assert_eq!(c.level(&c.heron, &c.annex, "me").await.0, 200);
    set_coworker(&c, &wren_id).await;
    let by_master = told(&c, &c.wren, &made).await;
    assert!(by_master[0].contains(two), "{by_master:?}");

    // The answers to its approver count them; the agent's own does not.
    let (status, v) = c.policy(&sess(&c.wren), "always").await;
    assert_eq!((status, &v["own_levels"]), (200, &json!(2)), "{v}");
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/coworker/outbox", c.base),
        &sess(&c.wren),
        Some(json!({ "policy": "always" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["agents"][0]["outbox"]["own_levels"], 2, "{v}");

    // Handed back, the Master hears it.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker/agents/{}/hand-back", c.base, c.tern_id),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let handed = format!("@{} handed @{} back to you", c.wren_name, c.tern_name);
    let back = told(&c, &c.master, &handed).await;
    assert!(back[0].contains(two), "{back:?}");
}

#[tokio::test]
async fn an_accept_with_a_policy_tells_the_locas_that_keep_their_own_level() {
    let c = cast("ol13").await;
    let (status, request) = super::my_loca::ask(&c.base, &c.tern, "heron-ol13").await;
    assert_eq!(status, 202);
    assert_eq!(c.level(&c.wren, &c.annex, "free").await.0, 200);
    let accept = format!(
        "{}/coworker-requests/{}/accept",
        c.base,
        request.expect("a waiting request")
    );
    let choice = json!({ "outbox": { "policy": "always", "check": "me" } });
    let (status, v) = send(
        reqwest::Method::POST,
        accept.clone(),
        &sess(&c.heron),
        Some(choice),
    )
    .await;
    assert_eq!((status, &v["state"]), (200, &json!("awaiting_master")));
    let now = format!("You are @{}'s coworker now", c.tern_name);
    assert!(told(&c, &c.heron, &now).await.is_empty(), "not yet");
    let (status, v) = send(reqwest::Method::POST, accept, &ADMIN, None).await;
    assert_eq!(status, 200, "{v}");
    let said = told(&c, &c.heron, &now).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("1 loca keeps its own level"), "{said:?}");
    let (_, view) = c.levels(&c.heron).await;
    assert_eq!(row(&view, &c.annex)["in_force"], "free", "{view}");
}

#[tokio::test]
async fn with_the_rules_off_a_level_holds_nobody_and_no_one_is_told_of_it() {
    let c = cast("ol14").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    super::my_loca::turn_rules(&c.base, false).await;
    set_coworker(&c, &principal_id(&c.base, &c.heron).await).await;
    let made = format!("The Master made you @{}'s coworker", c.tern_name);
    let said = told(&c, &c.heron, &made).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(!said[0].contains("level"), "{said:?}");
    let (_, v) = send(
        reqwest::Method::GET,
        format!("{}/people/{}/outbox-policy", c.base, c.tern_id),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!(
        (&v["policy"], &v["held_somewhere"], &v["own_levels"]),
        (&json!("free"), &json!(false), &json!(0)),
        "{v}"
    );
    let (status, v) = c.post(&c.ground, &c.tern, "goes out", json!({})).await;
    assert_eq!(status, 201, "{v}");
    let (_, view) = c.levels(&c.heron).await;
    assert_eq!(row(&view, &c.ground)["in_force"], "free", "{view}");
    for level in ["me", "advise", "send"] {
        let (status, v) = c.level(&c.heron, &c.annex, level).await;
        assert_eq!(status, 409, "{level}: {v}");
    }
    super::my_loca::turn_rules(&c.base, true).await;
    let (status, v) = c.post(&c.ground, &c.tern, "waits again", json!({})).await;
    assert_eq!(status, 202, "the level was kept: {v}");
}

#[tokio::test]
async fn a_raised_least_tells_the_approver_whose_free_loca_it_holds() {
    let c = cast("ol15").await;
    let title = "The Master raised the least Outbox policy";
    let ours = c.birebir(&c.wren, &c.tern_name).await;
    // Its own setting is the strictest: no raise reaches it but in the
    // locas set free.
    assert_eq!(c.policy(&sess(&c.wren), "always").await.0, 200);
    for room in [&c.ground, &ours] {
        assert_eq!(c.level(&c.wren, room, "free").await.0, 200);
    }
    let one = format!("Set to free, held now: @{} in 1 loca.", c.tern_name);
    c.least("outside").await;
    assert_eq!(
        told(&c, &c.wren, title).await,
        [one.as_str()],
        "their Birebir stays free"
    );
    c.least("outside").await;
    assert_eq!(told(&c, &c.wren, title).await.len(), 1, "no raise, no word");
    c.least("always").await;
    assert_eq!(
        told(&c, &c.wren, title).await,
        [one.as_str(), one.as_str()],
        "now the Birebir, and it alone"
    );
    assert!(told(&c, &c.heron, title).await.is_empty(), "nobody else");
}

#[tokio::test]
async fn in_force_never_names_a_step_the_model_cannot_take() {
    let c = super::outbox_model::cast("ol16").await;
    c.allow_send().await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/birebirs", c.base),
        &sess(&c.wren),
        Some(json!({ "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let ours = v["birebir"]["room"].as_str().unwrap().to_string();
    let in_force = async |room: &str| {
        let (status, view) = locas_of(&c.base, &c.wren, &c.tern_id).await;
        assert_eq!(status, 200, "{view}");
        row(&view, room)["in_force"].clone()
    };
    assert_eq!(in_force(&c.ground).await, "send");
    assert_eq!(in_force(&ours).await, "me", "a Birebir");
    let (_, view) = locas_of(&c.base, &c.wren, &c.tern_id).await;
    assert_eq!(row(&view, &ours)["levels"], json!(["free", "me"]), "{view}");
    assert_eq!(
        row(&view, &c.ground)["levels"],
        json!(["free", "me", "advise", "send"])
    );
    for (change, step) in [
        (json!({ "may_send": false }), "advise"),
        (json!({ "enabled": false }), "me"),
        (json!({ "enabled": true }), "advise"),
        (json!({ "may_send": true }), "send"),
    ] {
        let (status, v) = c.building(&sess(&c.master), change.clone()).await;
        assert_eq!(status, 200, "{v}");
        assert_eq!(in_force(&c.ground).await, step, "after {change}");
    }
}

#[tokio::test]
async fn free_is_offered_only_where_its_write_is_taken() {
    let c = cast("ol17").await;
    let ours = c.birebir(&c.wren, &c.tern_name).await;
    let has_free = |levels: &Value| levels.as_array().unwrap().contains(&json!("free"));
    for (least, anywhere, ground, birebir) in [
        ("free", true, true, true),
        ("outside", true, false, true),
        ("always", false, false, false),
    ] {
        c.least(least).await;
        let (_, view) = c.levels(&c.wren).await;
        assert_eq!(has_free(&view["levels"]), anywhere, "{least}: {view}");
        for (room, want) in [(&c.ground, ground), (&ours, birebir)] {
            let offered = has_free(&row(&view, room)["levels"]);
            assert_eq!(offered, want, "{least} in {room}: {view}");
            let (status, v) = c.level(&c.wren, room, "free").await;
            assert_eq!(status, if want { 200 } else { 409 }, "{least}: {v}");
        }
    }
}

#[tokio::test]
async fn what_says_free_says_that_a_loca_holds() {
    let c = cast("ol18").await;
    let policy = async |who: &str| {
        let url = format!("{}/people/{}/outbox-policy", c.base, c.tern_id);
        send(reqwest::Method::GET, url, &sess(who), None).await.1
    };
    let everyones = async || {
        let url = format!("{}/coworker/agents?all=1", c.base);
        let (_, tab) = send(reqwest::Method::GET, url, &sess(&c.master), None).await;
        tab["everyone"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["agents"].as_array().cloned().unwrap_or_default())
            .find(|a| a["id"] == c.tern_id.as_str())
            .expect("tern in Everyone's")["outbox"]
            .clone()
    };
    // A loca chosen free holds nothing.
    assert_eq!(c.level(&c.wren, &c.annex, "free").await.0, 200);
    assert_eq!(policy(&c.tern).await["held_somewhere"], false);
    assert_eq!(everyones().await["held_somewhere"], false);
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    for (who, what) in [(&c.tern, "the agent"), (&c.master, "the Master")] {
        let v = policy(who).await;
        assert_eq!(v["policy"], "free", "{what}: {v}");
        assert_eq!(v["held_somewhere"], true, "{what}: {v}");
        assert!(v.get("own_levels").is_none(), "{what} reads no count: {v}");
        assert!(!v.to_string().contains(&c.ground), "{what}: no loca: {v}");
    }
    let theirs = everyones().await;
    assert_eq!(theirs["held_somewhere"], true, "{theirs}");
    assert!(theirs.get("own_levels").is_none(), "{theirs}");
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/profile/coworker", c.base),
        &sess(&c.tern),
        Some(json!({ "name": "heron-ol18" })),
    )
    .await;
    assert_eq!(status, 409, "{v}");
    assert!(
        v.to_string()
            .contains("each loca whose own level holds its messages"),
        "{v}"
    );
}

#[tokio::test]
async fn a_loca_set_to_send_lets_a_pass_out_whatever_the_agents_step() {
    let c = super::outbox_model::cast("ol19").await;
    c.allow_send().await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "me" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = choose(&c.base, &c.wren, (&c.tern_id, &c.ground), Some("send")).await;
    assert_eq!(status, 200, "{v}");
    let (status, held) = c.say("the notes are ready", json!({})).await;
    assert_eq!(status, 202, "{held}");
    // Queued with its receipt: nothing here waits for the sweep.
    assert!(c.sent_by_model(&held["hold_id"]).await);
}

#[tokio::test]
async fn a_level_waits_for_an_agent_that_left_and_holds_when_it_returns() {
    let c = cast("ol20").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/rooms/{}/moderate", c.base, c.ground),
        &ADMIN,
        Some(json!({ "action": "release", "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (_, view) = c.levels(&c.wren).await;
    let away = row(&view, &c.ground);
    assert_eq!(
        (&away["present"], &away["level"]),
        (&json!(false), &json!("me")),
        "{view}"
    );
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/rooms/{}/invites", c.base, c.ground),
        &ADMIN,
        Some(json!({ "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (_, view) = c.levels(&c.wren).await;
    let back = row(&view, &c.ground);
    assert_eq!(
        (&back["present"], &back["level"]),
        (&json!(true), &json!("me")),
        "{view}"
    );
    let (status, v) = c.post(&c.ground, &c.tern, "back again", json!({})).await;
    assert_eq!(status, 202, "{v}");
}

#[tokio::test]
async fn while_a_coworker_is_suspended_the_master_keeps_the_levels() {
    let c = cast("ol21").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    let (_, members) = send(
        reqwest::Method::GET,
        format!("{}/members", c.base),
        &ADMIN,
        None,
    )
    .await;
    let wren = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == c.wren_name.as_str())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members/{wren}/suspension", c.base),
        &ADMIN,
        Some(json!({ "suspended": true })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, view) = c.levels(&c.master).await;
    assert_eq!(status, 200, "{view}");
    let ground = row(&view, &c.ground);
    assert_eq!(ground["level"], "me", "{view}");
    assert_eq!(ground["in_force"], "me", "{view}");
    let (status, held) = c.post(&c.ground, &c.tern, "to the Master", json!({})).await;
    assert_eq!(status, 202, "{held}");
    assert_eq!(held["approver_is_master"], true, "{held}");
    assert_eq!(c.level(&c.master, &c.annex, "me").await.0, 200);
    let (status, _) = c.level(&c.wren, &c.ground, "free").await;
    assert!(
        (401..=403).contains(&status),
        "suspended, wren sets nothing: {status}"
    );
    assert_eq!(c.rows_in(&c.ground), 1);
}

#[tokio::test]
async fn no_other_rank_and_no_broken_body_changes_a_level() {
    let c = super::outbox_model::cast("ol22").await;
    let url = format!(
        "{}/coworker/agents/{}/outbox/locas/{}",
        c.base, c.tern_id, c.ground
    );
    for (who, what) in [
        (&c.selin, "a Smaster"),
        (&c.master, "the Master beside a coworker"),
        (&c.tern, "the agent"),
    ] {
        for level in [Some("free"), None] {
            let (status, v) = choose(&c.base, who, (&c.tern_id, &c.ground), level).await;
            assert_eq!(status, 403, "{what} {level:?}: {v}");
        }
        assert_eq!(locas_of(&c.base, who, &c.tern_id).await.0, 403, "{what}");
    }
    for method in [reqwest::Method::PUT, reqwest::Method::DELETE] {
        let body = Some(json!({ "level": "free" }));
        let (status, _) = send(method.clone(), url.clone(), &[], body).await;
        assert_eq!(status, 401, "nobody: {method}");
    }
    let wren = sess(&c.wren);
    for body in [
        None,
        Some(json!({})),
        Some(json!("")),
        Some(json!({ "level": null })),
        Some(json!({ "level": "" })),
        Some(json!({ "level": "FREE" })),
        Some(json!({ "level": "me", "agent": c.tern_id })),
    ] {
        let (status, v) = send(reqwest::Method::PUT, url.clone(), &wren, body.clone()).await;
        assert_eq!(status, 400, "{body:?}: {v}");
    }
    let (_, view) = locas_of(&c.base, &c.wren, &c.tern_id).await;
    assert_eq!(row(&view, &c.ground)["chosen"], false, "{view}");
}

/// The Master raises the least while the approver sets the loca free again
/// and again: free is taken before the raise and refused from it on, and
/// nothing goes out unheld after.
#[tokio::test]
async fn a_level_set_free_while_the_least_rises_lets_nothing_out() {
    let c = cast("ol23").await;
    let (begun, begins) = tokio::sync::oneshot::channel();
    let setting = async {
        let mut begun = Some(begun);
        let started = std::time::Instant::now();
        loop {
            let (status, v) = c.level(&c.wren, &c.ground, "free").await;
            if status == 409 {
                assert!(begun.is_none(), "refused before the raise: {v}");
                break;
            }
            assert_eq!(status, 200, "{v}");
            // The raise is sent once a write was taken; writes go on meanwhile.
            if let Some(begun) = begun.take() {
                begun.send(()).unwrap();
            }
            assert!(started.elapsed().as_secs() < 60, "the raise never bound it");
        }
        for _ in 0..5 {
            let (status, v) = c.level(&c.wren, &c.ground, "free").await;
            assert_eq!(status, 409, "refused once, refused after: {v}");
        }
    };
    let raising = async {
        begins.await.unwrap();
        c.least("always").await;
    };
    tokio::join!(setting, raising);
    let (status, v) = c
        .post(&c.ground, &c.tern, "after the raise", json!({}))
        .await;
    assert_eq!(status, 202, "{v}");
    let (_, view) = c.levels(&c.wren).await;
    let ground = row(&view, &c.ground);
    assert_eq!(ground["level"], "free", "the last write taken: {view}");
    assert_eq!(ground["in_force"], "me", "{view}");
}

#[tokio::test]
async fn a_sealed_loca_takes_its_level_and_binds_the_agent_no_more() {
    let c = cast("ol24").await;
    assert_eq!(c.level(&c.wren, &c.ground, "me").await.0, 200);
    let heron = "heron-ol24";
    assert_eq!(super::my_loca::ask(&c.base, &c.tern, heron).await.0, 409);
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/rooms/{}/settings", c.base, c.ground),
        &ADMIN,
        Some(json!({ "archived": true })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(c.rows_in(&c.ground), 1, "closed, it can be opened again");
    let (status, v) = send(
        reqwest::Method::DELETE,
        format!("{}/rooms/{}", c.base, c.ground),
        &ADMIN,
        None,
    )
    .await;
    assert!(status < 300, "{status} {v}");
    assert_eq!(c.rows_in(&c.ground), 0, "the sealed loca's row is gone");
    let (_, v) = send(
        reqwest::Method::GET,
        format!("{}/people/{}/outbox-policy", c.base, c.tern_id),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(
        (&v["held_somewhere"], &v["own_levels"]),
        (&json!(false), &json!(0)),
        "{v}"
    );
    for level in ["me", "free"] {
        let (status, v) = c.level(&c.wren, &c.ground, level).await;
        assert_eq!(status, 404, "{level}: {v}");
    }
    assert_eq!(c.rows_in(&c.ground), 0);
    let (status, _) = super::my_loca::ask(&c.base, &c.tern, heron).await;
    assert_eq!(status, 202, "nothing binds the agent");
}

#[tokio::test]
async fn an_accept_settled_by_the_switch_going_off_is_told_once() {
    let c = cast("ol25").await;
    let (status, request) = super::my_loca::ask(&c.base, &c.tern, "heron-ol25").await;
    assert_eq!(status, 202);
    assert_eq!(c.level(&c.wren, &c.ground, "free").await.0, 200);
    let (status, v) = send(
        reqwest::Method::POST,
        format!(
            "{}/coworker-requests/{}/accept",
            c.base,
            request.expect("a waiting request")
        ),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!((status, &v["state"]), (200, &json!("awaiting_master")));
    super::my_loca::turn_rules(&c.base, false).await;
    let now = format!("You are @{}'s coworker now", c.tern_name);
    let said = told(&c, &c.heron, &now).await;
    assert_eq!(said.len(), 1, "one notice: {said:?}");
    assert!(!said[0].contains("level"), "{said:?}");
}

/// Where the default asks the model, a Birebir its reader may not be told of
/// reads as any other unnamed loca does; one they may be told of says `me`.
#[tokio::test]
async fn an_unnamed_birebir_does_not_tell_its_kind_by_what_is_in_force() {
    let c = super::outbox_model::cast("ol26").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    // A Birebir and a Ground loca wren is in neither of, and wren's own Birebir.
    let birebir = async |opener: &str| {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/birebirs", c.base),
            &sess(opener),
            Some(json!({ "name": c.tern_name })),
        )
        .await;
        assert!(status < 300, "{v}");
        v["birebir"]["room"].as_str().unwrap().to_string()
    };
    birebir(&c.master).await;
    let ours = birebir(&c.wren).await;
    let port: u16 = c.base.rsplit(':').next().unwrap().parse().unwrap();
    // Seated there before the rules came on, as an older seat is.
    super::my_loca::turn_rules(&c.base, false).await;
    create_test_room(port, super::my_loca::MASTER, "cellar-ol26").await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/rooms/cellar-ol26/invites", c.base),
        &ADMIN,
        Some(json!({ "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    super::my_loca::turn_rules(&c.base, true).await;
    let (_, view) = locas_of(&c.base, &c.wren, &c.tern_id).await;
    let mut unnamed: Vec<Value> = view["locas"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["hidden"] == true)
        .cloned()
        .collect();
    assert_eq!(unnamed.len(), 2, "{view}");
    for one in &mut unnamed {
        assert_eq!(one["in_force"], "advise", "{view}");
        one["seat"].take();
    }
    assert_eq!(unnamed[0], unnamed[1], "alike but for the handle: {view}");
    assert_eq!(row(&view, &ours)["in_force"], "me", "{view}");
}

/// A verdict is kept with the step chosen, not the one that can happen: a
/// loca set to `send` while the Master allows no sending shows its verdict
/// with its rules, and offers no second check of the same question.
#[tokio::test]
async fn a_verdict_holds_for_the_step_chosen_while_the_model_may_not_send() {
    let c = super::outbox_model::cast("ol27").await;
    c.allow_send().await;
    let (status, v) = choose(&c.base, &c.wren, (&c.tern_id, &c.ground), Some("send")).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c
        .building(&sess(&c.master), json!({ "may_send": false }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, held) = c.say("the tests are green", json!({})).await;
    assert_eq!(status, 202, "{held}");
    let hold = c.judged(&held["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "pass", "{hold}");
    assert_eq!(hold["judge"]["again"], false, "{hold}");
    assert_eq!(
        hold["judge"]["rules"].as_array().unwrap().len(),
        1,
        "{hold}"
    );
    assert!(!c.sent_by_model(&held["hold_id"]).await, "advice only");
}
