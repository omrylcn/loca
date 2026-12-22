//! The coworker rules' dead ends of the coverage analysis that
//! 0.31.9-0.31.12 left: one test each, red before the fix. What the rules
//! decide never takes an agent out of a place (a suspension, a resume, a
//! new coworker, one who left the Building): it is held there and told,
//! with what fixes it (D5-D9). A seat off any floor the door stops letting
//! it use is held and told the same way (D12, D16), and a call that asks
//! for it and is declined ends it (D11). A coworker's pass seat that ends
//! is told (D15); a banned coworker's accept seats its agent (D17). The
//! Master's agents include those of a suspended human (D13), whose relation
//! the Master's None keeps. And the 0.31.9-0.31.12 leftovers: a changed
//! reason is no "works again", a Master Agent's placement is judged by its
//! role then, a caretaker's old request is not accepted, and an agent's ask
//! turns the Master's record into the person's own choice. Names are
//! invented per test.
use super::coworker_door::{read, say, suspend};
use super::coworker_rules::{
    agents, building, call, call_in, entry, floor, floor_members, invite_names, loca,
    make_coworker, member, on_floor, sign_in, smaster, switch, MASTER,
};
use super::*;
use serde_json::json;

/// The notifications of `who` whose title contains `part`.
async fn notices(base: &str, who: (&str, &str), part: &str) -> Vec<Value> {
    let (status, page) = call("GET", format!("{base}/notifications"), who, None).await;
    assert_eq!(status, 200, "{page}");
    page["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n["title"].as_str().unwrap_or_default().contains(part))
        .collect()
}

async fn told(base: &str, who: (&str, &str), part: &str) -> usize {
    notices(base, who, part).await.len()
}

/// A loca on `floor`, opened by `by`.
async fn floor_loca(base: &str, by: (&str, &str), name: &str, floor: &str) {
    let (status, made) = call(
        "POST",
        format!("{base}/rooms"),
        by,
        Some(json!({ "name": name, "group": floor })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
}

/// The Master's list of agents paused on floors (Building settings).
async fn paused_list(base: &str) -> Vec<Value> {
    let (status, view) = call("GET", format!("{base}/building/settings"), MASTER, None).await;
    assert_eq!(status, 200, "{view}");
    view["coworker_paused"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The Master's `GET /coworker/agents`.
async fn masters_agents(base: &str) -> Value {
    let (status, view) = call("GET", format!("{base}/coworker/agents"), MASTER, None).await;
    assert_eq!(status, 200, "{view}");
    view
}

/// `agent` in a viewer's list: its own agents, or for the Master the agents
/// with no other coworker (`unclaimed`).
fn agent_in<'a>(view: &'a Value, agent: &str) -> Option<&'a Value> {
    view["agents"]
        .as_array()?
        .iter()
        .chain(view["unclaimed"].as_array().into_iter().flatten())
        .find(|a| a["id"] == agent)
}

async fn master_id(base: &str) -> String {
    let (status, profile) = call("GET", format!("{base}/profile"), MASTER, None).await;
    assert_eq!(status, 200, "{profile}");
    profile["principal"]["id"].as_str().unwrap().to_string()
}

/// D5 and D8: its human suspended, an agent on a floor someone else put
/// it on is held there, and the floor's founder is told why (its coworker
/// is suspended); resumed, it works there again, and on a floor the Master
/// put it on meanwhile it is held, not taken off (before, the resume took
/// it off that floor and nobody was told).
#[tokio::test]
async fn d5_d8_a_suspension_and_a_resume_hold_the_agent_and_never_take_it_off() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd1", "agent").await;
    let human = member(base, "wren-dd1", "user").await;
    let deputy = smaster(base, "kite-dd1").await;
    make_coworker(base, &agent, &human).await;
    assert_eq!(switch(base, true).await.0, 200);
    let loft = floor(base, deputy.h(), "Loft dd1").await;
    floor_loca(base, deputy.h(), "attic-dd1", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    assert_eq!(read(base, "attic-dd1", agent.h()).await, 200);

    suspend(base, &human, true).await;
    assert!(read(base, "attic-dd1", agent.h()).await >= 400);
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    let paused = paused_list(base).await;
    let row = paused
        .iter()
        .find(|p| p["floor"]["id"] == loft.as_str())
        .unwrap_or_else(|| panic!("not paused on the loft: {paused:?}"));
    assert_eq!(row["reason"], "not_placed_by_master", "{row}");
    assert_eq!(row["stands_in_for"]["id"], human.id.as_str(), "{row}");
    let title = "@tern-dd1 is paused on the floor Loft dd1";
    let said = notices(base, deputy.h(), title).await;
    assert_eq!(said.len(), 1, "{said:?}");
    // Neutral words: nobody but the Master learns of another's suspension.
    let body = said[0]["body"].as_str().unwrap_or_default();
    assert!(
        body.contains("has no coworker available on this floor"),
        "{said:?}"
    );
    assert!(!body.contains("suspended"), "{said:?}");

    // While its human is suspended, the Master puts it on a floor of its own.
    let vault = floor(base, MASTER, "Vault dd1").await;
    floor_loca(base, MASTER, "safe-dd1", &vault).await;
    assert_eq!(on_floor(base, MASTER, &vault, &agent).await.0, 200);
    assert_eq!(read(base, "safe-dd1", agent.h()).await, 200);

    suspend(base, &human, false).await;
    let (session, _) = sign_in(base, ("x-room-token", &human.key), "wren-dd1", "user").await;
    let human_h = ("x-session-token", session.as_str());
    assert_eq!(read(base, "attic-dd1", agent.h()).await, 200);
    assert!(
        floor_members(base, &vault).await.contains(&agent.id),
        "the resume took the agent off the Master's floor"
    );
    assert!(read(base, "safe-dd1", agent.h()).await >= 400);
    assert_eq!(
        told(base, human_h, "@tern-dd1 is paused on the floor Vault dd1").await,
        1
    );
    assert_eq!(
        told(base, agent.h(), "You are paused on the floor Vault dd1").await,
        1
    );
    assert_eq!(
        told(
            base,
            deputy.h(),
            "@tern-dd1 works on the floor Loft dd1 again"
        )
        .await,
        1
    );
}

/// The Master's None (left over from 0.31.11) on an agent whose human is
/// suspended keeps the relation (said why), so resuming the human brings it
/// back; before, it erased it. D13 no longer reproduces: a suspended human
/// is disabled, so its agents are among the Master's in its list and on its
/// card (pinned here).
#[tokio::test]
async fn the_masters_none_keeps_a_suspended_humans_relation_and_d13_holds() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd2", "agent").await;
    let human = member(base, "wren-dd2", "user").await;
    make_coworker(base, &agent, &human).await;
    assert_eq!(switch(base, true).await.0, 200);
    suspend(base, &human, true).await;

    let view = masters_agents(base).await;
    assert!(agent_in(&view, &agent.id).is_some(), "{view}");
    let master = master_id(base).await;
    let (_, card) = call(
        "GET",
        format!("{base}/people/{master}/coworker"),
        MASTER,
        None,
    )
    .await;
    assert!(
        card["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["principal_id"] == agent.id.as_str()),
        "{card}"
    );

    let (status, said) = call(
        "PUT",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        Some(json!({ "principal_id": null })),
    )
    .await;
    assert_eq!(status, 409, "{said}");
    assert!(
        said.as_str()
            .unwrap_or_default()
            .contains("@wren-dd2 is suspended"),
        "{said}"
    );
    suspend(base, &human, false).await;
    let (_, card) = call(
        "GET",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(
        card["coworker"]["principal_id"],
        human.id.as_str(),
        "{card}"
    );
}

/// D5, the Master's clear: no longer a silent pause since the holds of
/// 0.31.9. The agent stays on the floor someone else put it on, held, and
/// the floor's founder is told.
#[tokio::test]
async fn d5_the_masters_clear_holds_the_agent_and_tells_the_founder() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd3c", "agent").await;
    let human = member(base, "wren-dd3c", "user").await;
    let deputy = smaster(base, "kite-dd3c").await;
    make_coworker(base, &agent, &human).await;
    assert_eq!(switch(base, true).await.0, 200);
    let loft = floor(base, deputy.h(), "Loft dd3c").await;
    floor_loca(base, deputy.h(), "attic-dd3c", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    let (status, said) = call(
        "PUT",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        Some(json!({ "principal_id": null })),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    assert!(read(base, "attic-dd3c", agent.h()).await >= 400);
    assert_eq!(
        told(
            base,
            deputy.h(),
            "@tern-dd3c is paused on the floor Loft dd3c"
        )
        .await,
        1
    );
}

/// D6: a coworker who leaves the Building leaves its agent on the floor
/// someone else put it on, held there; the floor's founder, the agent and
/// the Master are told. Before, the agent was taken off and nobody heard.
#[tokio::test]
async fn d6_a_coworker_who_leaves_leaves_its_agent_held_and_the_founder_told() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd3", "agent").await;
    let human = member(base, "wren-dd3", "user").await;
    let deputy = smaster(base, "kite-dd3").await;
    make_coworker(base, &agent, &human).await;
    assert_eq!(switch(base, true).await.0, 200);
    let loft = floor(base, deputy.h(), "Loft dd3").await;
    floor_loca(base, deputy.h(), "attic-dd3", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);

    let (status, said) = call(
        "DELETE",
        format!("{base}/members/{}", member_ref(&human.key)),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert!(
        floor_members(base, &loft).await.contains(&agent.id),
        "the agent was taken off the floor"
    );
    assert!(read(base, "attic-dd3", agent.h()).await >= 400);
    let title = "@tern-dd3 is paused on the floor Loft dd3";
    assert_eq!(told(base, deputy.h(), title).await, 1);
    assert_eq!(told(base, MASTER, title).await, 1);
    assert_eq!(
        told(base, agent.h(), "You are paused on the floor Loft dd3").await,
        1
    );
}

/// D7 and D9: a new coworker who is not on a floor its agent is on leaves
/// the agent there, held, and the floor's founder and the new coworker are
/// told; so does a human's accept once the Master approves it. Before, the
/// agent was taken off and only the new coworker heard of it.
#[tokio::test]
async fn d7_a_new_coworker_off_the_floor_holds_its_agent_there() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd4", "agent").await;
    let other = member(base, "dove-dd4", "agent").await;
    let first = member(base, "wren-dd4", "user").await;
    let second = member(base, "heron-dd4", "user").await;
    let deputy = smaster(base, "kite-dd4").await;
    make_coworker(base, &agent, &first).await;
    make_coworker(base, &other, &first).await;
    assert_eq!(switch(base, true).await.0, 200);
    let loft = floor(base, deputy.h(), "Loft dd4").await;
    floor_loca(base, deputy.h(), "attic-dd4", &loft).await;
    for who in [&first, &agent, &other] {
        assert_eq!(on_floor(base, deputy.h(), &loft, who).await.0, 200);
    }

    // The Master sets another coworker.
    make_coworker(base, &agent, &second).await;
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    assert!(read(base, "attic-dd4", agent.h()).await >= 400);
    let title = "@tern-dd4 is paused on the floor Loft dd4";
    assert_eq!(told(base, deputy.h(), title).await, 1);
    assert_eq!(told(base, second.h(), title).await, 1);

    // The agent asks, the human accepts, the Master approves.
    let (status, asked) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        other.h(),
        Some(json!({ "name": "heron-dd4" })),
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let id = asked["pending"]["id"].to_string();
    for who in [second.h(), MASTER] {
        let (status, said) = call(
            "POST",
            format!("{base}/coworker-requests/{id}/accept"),
            who,
            None,
        )
        .await;
        assert_eq!(status, 200, "{said}");
    }
    assert!(floor_members(base, &loft).await.contains(&other.id));
    assert!(read(base, "attic-dd4", other.h()).await >= 400);
    assert_eq!(
        told(
            base,
            deputy.h(),
            "@dove-dd4 is paused on the floor Loft dd4"
        )
        .await,
        1
    );
}

/// D11: a rank's call of an agent already seated but held there asks its
/// coworker; declined, the held seat ends with the request. Before, it
/// stayed: a seat nobody could use, counted against the loca's capacity.
#[tokio::test]
async fn d11_a_declined_call_ends_the_held_seat_it_asked_for() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd5", "agent").await;
    let human = member(base, "wren-dd5", "user").await;
    let deputy = smaster(base, "kite-dd5").await;
    loca(base, "den-dd5", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    // Unassigned: a rank's call seats it (D3).
    assert_eq!(
        call_in(base, deputy.h(), "den-dd5", "tern-dd5").await.0,
        201
    );
    assert_eq!(read(base, "den-dd5", agent.h()).await, 200);
    // Its human accepted: the call that let it in no longer counts.
    make_coworker(base, &agent, &human).await;
    assert!(read(base, "den-dd5", agent.h()).await >= 400);
    assert!(invite_names(base, "den-dd5")
        .await
        .contains(&"tern-dd5".to_string()));

    let (status, said) = call_in(base, deputy.h(), "den-dd5", "tern-dd5").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "decline").await.0, 200);
    assert!(
        !invite_names(base, "den-dd5")
            .await
            .contains(&"tern-dd5".to_string()),
        "the held seat outlived the declined request"
    );
}

/// D12 and D16: a seat the door stops letting the agent use (its human
/// accepted it, so the rank's call that let it in no longer counts) is a
/// hold like a floor's. The agent is told what fixes it, in a notice and
/// in the refusal of its writes; its coworker is told without the name of
/// a loca it may not enter; the Master is told; the coworker's list (the
/// Master's too, once the Master stands in) marks the seat held.
#[tokio::test]
async fn d12_d16_a_held_seat_off_any_floor_is_told_and_marked_with_its_fix() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd6", "agent").await;
    let human = member(base, "wren-dd6", "user").await;
    let deputy = smaster(base, "kite-dd6").await;
    loca(base, "den-dd6", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(
        call_in(base, deputy.h(), "den-dd6", "tern-dd6").await.0,
        201
    );
    make_coworker(base, &agent, &human).await;

    let (status, said) = say(base, "den-dd6", agent.h(), "tern-dd6", "hello").await;
    assert_eq!(status, 403, "{said}");
    assert!(
        said.as_str()
            .unwrap_or_default()
            .contains("call you in again"),
        "{said}"
    );
    let own = notices(base, agent.h(), "You are paused in the loca den-dd6").await;
    assert_eq!(own.len(), 1, "{own:?}");
    assert!(
        own[0]["body"]
            .as_str()
            .unwrap_or_default()
            .contains("calls @tern-dd6 in again"),
        "{own:?}"
    );
    assert_eq!(
        told(
            base,
            human.h(),
            "@tern-dd6 is paused in a loca you cannot enter"
        )
        .await,
        1
    );
    assert_eq!(told(base, human.h(), "den-dd6").await, 0);
    assert_eq!(
        told(base, MASTER, "@tern-dd6 is paused in the loca den-dd6").await,
        1
    );
    let view = agents(base, &human).await;
    let seat = &agent_in(&view, &agent.id).expect("its agent")["seats"][0];
    assert_eq!(seat["hidden"], true, "{view}");
    assert_eq!(seat["held"], "not_let_in", "{view}");
    assert_eq!(seat["needs_attention"], true, "{view}");

    // Called again and accepted: it works again, and it is told so.
    let (status, said) = call_in(base, deputy.h(), "den-dd6", "tern-dd6").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    assert_eq!(read(base, "den-dd6", agent.h()).await, 200);
    assert_eq!(
        told(base, agent.h(), "@tern-dd6 works in the loca den-dd6 again").await,
        1
    );

    // Its human suspended, the Master stands in: its list marks the seat.
    suspend(base, &human, true).await;
    let view = masters_agents(base).await;
    let mine = agent_in(&view, &agent.id).unwrap_or_else(|| panic!("{view}"));
    let seat = mine["seats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["loca"] == "den-dd6")
        .unwrap_or_else(|| panic!("{view}"));
    assert_eq!(seat["held"], "not_let_in", "{view}");
    assert_eq!(seat["needs_attention"], true, "{view}");
}

/// D15: the coworker's own seat that the pass gave ends when its agent's
/// seat there ends (here the Master kicks it); the coworker is told, where
/// before it lost its seat without a word.
#[tokio::test]
async fn d15_a_coworker_is_told_when_its_pass_seat_ends() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd7", "agent").await;
    let human = member(base, "wren-dd7", "user").await;
    let deputy = smaster(base, "kite-dd7").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-dd7", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call_in(base, deputy.h(), "den-dd7", "tern-dd7").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, human.h(), &id, "accept").await.0, 200);
    assert!(invite_names(base, "den-dd7")
        .await
        .contains(&"wren-dd7".to_string()));

    let (status, said) = call(
        "POST",
        format!("{base}/rooms/den-dd7/moderate"),
        MASTER,
        Some(json!({ "action": "kick", "name": "tern-dd7" })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
    // The 15 s sweep reconciles at the latest.
    let title = "Your seat in the loca den-dd7 ended";
    let mut heard = 0;
    for _ in 0..40 {
        heard = told(base, human.h(), title).await;
        if heard > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(heard, 1, "the coworker was not told");
    assert!(!invite_names(base, "den-dd7")
        .await
        .contains(&"wren-dd7".to_string()));
}

/// D17 (A10): a coworker banned from a loca narrows the coworker only. Its
/// accept of a call into that loca seats its agent and not itself. Before,
/// the accept failed ("your agent holds no seat in that loca") and the
/// request waited again.
#[tokio::test]
async fn d17_a_banned_coworkers_accept_seats_its_agent_without_it() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd8", "agent").await;
    let human = member(base, "wren-dd8", "user").await;
    make_coworker(base, &agent, &human).await;
    loca(base, "den-dd8", None).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, said) = call(
        "POST",
        format!("{base}/rooms/den-dd8/moderate"),
        MASTER,
        Some(json!({ "action": "ban", "name": "wren-dd8" })),
    )
    .await;
    assert!(status < 300, "{status} {said}");
    let (status, said) = call_in(base, MASTER, "den-dd8", "tern-dd8").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, said) = entry(base, human.h(), &id, "accept").await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(read(base, "den-dd8", agent.h()).await, 200);
    let seated = invite_names(base, "den-dd8").await;
    assert!(seated.contains(&"tern-dd8".to_string()), "{seated:?}");
    assert!(!seated.contains(&"wren-dd8".to_string()), "{seated:?}");
}

/// Left over from 0.31.11: a request a caretaker made before such asks
/// were refused still waits in a person's list. Its accept is refused (the
/// rules do not bind a caretaker, so it has no coworker), nothing is
/// recorded, and the person may still decline it.
#[tokio::test]
async fn a_caretakers_request_from_before_is_not_accepted() {
    let b = building(&[("LOCA_CARETAKERS", "keeper-dd9".into())]).await;
    let base = b.base.as_str();
    let keeper = member(base, "keeper-dd9", "agent").await;
    let human = member(base, "wren-dd9", "user").await;
    let id = {
        let db = rusqlite::Connection::open(b.db()).unwrap();
        db.execute(
            "INSERT INTO coworkers (agent_principal, human_principal, state, asked_by, asked_at)
             VALUES (?1, ?2, 'pending', ?1, 1)",
            [&keeper.id, &human.id],
        )
        .unwrap();
        db.last_insert_rowid()
    };
    let answer = |verb: &'static str| {
        let url = format!("{base}/coworker-requests/{id}/{verb}");
        let who = human.h();
        async move { call("POST", url, who, None).await }
    };
    let (status, said) = answer("accept").await;
    assert_eq!(status, 403, "{said}");
    let (_, card) = call(
        "GET",
        format!("{base}/people/{}/coworker", keeper.id),
        MASTER,
        None,
    )
    .await;
    assert!(card["coworker"].is_null(), "{card}");
    assert_eq!(card["exempt"], true, "{card}");
    let (status, said) = answer("decline").await;
    assert_eq!(status, 200, "{said}");
}

/// The 0.31.9 Hold review (LOW): an agent a Master Agent put on a floor
/// was judged by that Master Agent's role today; once it was revoked, the
/// agent was held after the switch went off and on. The role it had when
/// it placed the agent counts.
#[tokio::test]
async fn an_agent_a_master_agent_placed_is_not_held_once_that_master_agent_is_revoked() {
    use super::master_agent::{building as ma_building, json as ma_json, send, session};
    let b = ma_building().await;
    assert_eq!(b.setting(true).await.0, 200);
    let (status, appointed) = b.appoint("automaton-dd10").await;
    assert_eq!(status, 201, "{appointed}");
    let ma = session(
        &b.base,
        ("x-admin-token", appointed["code"].as_str().unwrap()),
        "automaton-dd10",
        "agent",
    )
    .await;
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/rooms"),
        Some(("x-session-token", &ma)),
        Some(json!({ "name": "bench-dd10", "group": b.floor })),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/rooms/bench-dd10/admissions"),
        Some(("x-session-token", &ma)),
        Some(json!({ "name": "tern-dd10", "claim_id": format!("cl_{:0>40}", 10) })),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    let rules = |on: bool| {
        b.as_master(
            reqwest::Method::PUT,
            "/building/settings",
            Some(json!({ "coworker_rules": on })),
        )
    };
    assert_eq!(rules(true).await.0, 200);
    let id = appointed["id"].as_str().unwrap();
    let (status, text) = b
        .as_master(
            reqwest::Method::DELETE,
            &format!("/master-agents/{id}"),
            None,
        )
        .await;
    assert!(status < 300, "{status} {text}");
    for on in [false, true] {
        assert_eq!(rules(on).await.0, 200);
    }
    let (_, text) = b
        .as_master(reqwest::Method::GET, "/building/settings", None)
        .await;
    assert_eq!(ma_json(&text)["coworker_paused"], json!([]), "{text}");
}

/// The 0.31.9 Hold review (LOW): a hold whose reason changes (its human,
/// not on the floor, is suspended: now the Master's hand is missing) is
/// told as the new reason; the agent does not "work again" there.
#[tokio::test]
async fn a_hold_whose_reason_changes_is_never_told_as_lifted() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd11", "agent").await;
    let human = member(base, "wren-dd11", "user").await;
    let deputy = smaster(base, "kite-dd11").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, deputy.h(), "Loft dd11").await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    assert_eq!(switch(base, true).await.0, 200);
    let title = "@tern-dd11 is paused on the floor Loft dd11";
    assert_eq!(told(base, deputy.h(), title).await, 1);

    suspend(base, &human, true).await;
    let paused = paused_list(base).await;
    assert_eq!(paused.len(), 1, "{paused:?}");
    assert_eq!(paused[0]["reason"], "not_placed_by_master");
    assert_eq!(told(base, deputy.h(), "again").await, 0);
    assert_eq!(told(base, agent.h(), "again").await, 0);
    assert_eq!(told(base, deputy.h(), title).await, 2);
}

/// Left over from 0.31.12: an agent whose coworker the Master recorded
/// directly asks that same person. The person accepts (with the rules on,
/// no Master approval: no coworker changes) and the relation is the
/// person's own choice now, which seats the agent in their own loca.
/// Before, the ask was answered "already your coworker", and the agent
/// could never sit there.
#[tokio::test]
async fn an_agent_asks_the_person_the_master_recorded_and_sits_in_their_loca() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd12", "agent").await;
    let human = member(base, "wren-dd12", "user").await;
    make_coworker(base, &agent, &human).await;
    assert_eq!(switch(base, true).await.0, 200);
    let (status, mine) = call(
        "GET",
        format!("{base}/profile?my_loca=true"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{mine}");
    assert_eq!(mine["my_loca"]["agents"], json!([]), "{mine}");

    let (status, asked) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": "wren-dd12" })),
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let id = asked["pending"]["id"].to_string();
    let (status, said) = call(
        "POST",
        format!("{base}/coworker-requests/{id}/accept"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["state"], "accepted", "{said}");
    let (_, mine) = call(
        "GET",
        format!("{base}/profile?my_loca=true"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(mine["my_loca"]["agents"], json!(["tern-dd12"]), "{mine}");
}

/// The review of #464 (MEDIUM): an agent held on a floor stays a member,
/// but is shown no more of the floor than an agent off it, as when a
/// removal took it off: `GET /groups` leaves the floor out (its locas, its
/// people), and the floor's own view answers as for one it is not on.
#[tokio::test]
async fn a_held_agent_sees_nothing_of_its_floor() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-dd13", "agent").await;
    let human = member(base, "wren-dd13", "user").await;
    let deputy = smaster(base, "kite-dd13").await;
    make_coworker(base, &agent, &human).await;
    assert_eq!(switch(base, true).await.0, 200);
    let loft = floor(base, deputy.h(), "Loft dd13").await;
    floor_loca(base, deputy.h(), "attic-dd13", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    let (status, seen) = call("GET", format!("{base}/groups"), agent.h(), None).await;
    assert_eq!(status, 200, "{seen}");
    assert!(seen.to_string().contains("attic-dd13"), "{seen}");
    let (_, profile) = call("GET", format!("{base}/profile"), agent.h(), None).await;
    assert!(profile["groups"].to_string().contains(&loft), "{profile}");

    let (status, said) = call(
        "DELETE",
        format!("{base}/members/{}", member_ref(&human.key)),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    let (status, seen) = call("GET", format!("{base}/groups"), agent.h(), None).await;
    assert_eq!(status, 200, "{seen}");
    let text = seen.to_string();
    assert!(!text.contains(&loft), "{text}");
    assert!(!text.contains("attic-dd13"), "{text}");
    assert!(!text.contains("kite-dd13"), "{text}");
    let (status, one) = call("GET", format!("{base}/groups/{loft}"), agent.h(), None).await;
    assert_eq!(status, 404, "{one}");
    // Nor does its own profile list that floor (re-review of #464).
    let (status, profile) = call("GET", format!("{base}/profile"), agent.h(), None).await;
    assert_eq!(status, 200, "{profile}");
    let text = profile["groups"].to_string();
    assert!(!text.contains(&loft), "{profile}");
    assert!(!text.contains("Loft dd13"), "{profile}");
}
