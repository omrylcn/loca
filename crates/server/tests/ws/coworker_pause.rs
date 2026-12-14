//! Owner's decision (2026-12-14, variant A, built as the first step of the
//! holds of the coverage analysis): the coworker rules switch turns on even
//! while an agent sits on a floor without its coworker. Such an agent is
//! held (paused) on that floor: the door refuses its reads and writes there,
//! it keeps its membership, and it works again by itself once it has its
//! coworker there or the Master lets it stay. The floor's founder, the
//! agent, its coworker and the Master (once, for all) are told when a hold
//! starts and when it ends; the Master is never taken into the floor.
//! Names are invented per test.
use super::coworker_door::{read, say};
use super::coworker_rules::{
    building, call, floor, floor_members, invite_names, make_coworker, member, on_floor, smaster,
    switch, MASTER,
};
use super::*;
use serde_json::json;

/// How many of `who`'s notifications have a title containing `part`.
async fn count(base: &str, who: (&str, &str), part: &str) -> usize {
    let (status, page) = call("GET", format!("{base}/notifications"), who, None).await;
    assert_eq!(status, 200, "{page}");
    page["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|n| n["title"].as_str().unwrap_or_default().contains(part))
        .count()
}

/// A loca on `floor`, opened by `by` (a floor manager, never the Master).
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

async fn paused_list(base: &str) -> Vec<Value> {
    let (status, view) = call("GET", format!("{base}/building/settings"), MASTER, None).await;
    assert_eq!(status, 200, "{view}");
    view["coworker_paused"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The default case: the agent's coworker is the Master (none recorded),
/// and a Smaster, not the Master, put it on the floor.
#[tokio::test]
async fn the_switch_turns_on_and_pauses_an_agent_without_its_coworker_on_the_floor() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cp1", "agent").await;
    let human = member(base, "wren-cp1", "user").await;
    let deputy = smaster(base, "kite-cp1").await;
    let loft = floor(base, deputy.h(), "Loft cp1").await;
    floor_loca(base, deputy.h(), "attic-cp1", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    assert_eq!(read(base, "attic-cp1", agent.h()).await, 200);

    let (status, said) = switch(base, true).await;
    assert_eq!(status, 200, "the switch turns on: {said}");
    assert_eq!(said["coworker_rules"], true, "{said}");

    // Paused: neither read nor write there, and still on the floor.
    assert!(read(base, "attic-cp1", agent.h()).await >= 400);
    let (status, said) = say(base, "attic-cp1", agent.h(), "tern-cp1", "hello").await;
    assert!(
        status >= 400,
        "a paused agent does not write: {status} {said}"
    );
    assert!(floor_members(base, &loft).await.contains(&agent.id));

    // The Master sees the floor and the agent, with the floor's humans to
    // choose from (whoever put it there first), and nothing more.
    let paused = paused_list(base).await;
    assert_eq!(paused.len(), 1, "{paused:?}");
    assert_eq!(paused[0]["agent"]["id"], agent.id.as_str());
    assert_eq!(paused[0]["agent"]["name"], "tern-cp1");
    assert_eq!(paused[0]["floor"]["id"], loft.as_str());
    assert_eq!(paused[0]["floor"]["name"], "Loft cp1");
    assert_eq!(paused[0]["reason"], "not_placed_by_master");
    assert_eq!(paused[0]["coworker"], Value::Null);
    let humans: Vec<&str> = paused[0]["humans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["id"].as_str().unwrap())
        .collect();
    assert_eq!(humans, vec![deputy.id.as_str(), human.id.as_str()]);

    // Told once each: the floor's founder, the agent (with its kit's
    // command) and the Master; another person on the floor is not.
    let paused_title = "@tern-cp1 is paused on the floor Loft cp1";
    let own_title = "You are paused on the floor Loft cp1";
    assert_eq!(count(base, deputy.h(), paused_title).await, 1);
    assert_eq!(count(base, MASTER, paused_title).await, 1);
    assert_eq!(count(base, agent.h(), own_title).await, 1);
    assert_eq!(count(base, human.h(), "paused").await, 0);
    let (_, page) = call("GET", format!("{base}/notifications"), agent.h(), None).await;
    let told = page["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        told.iter().any(|n| {
            let body = n["body"].as_str().unwrap_or_default();
            body.contains("connect.sh coworker-set <server> tern-cp1 <human>")
                && body.contains("the Master approves")
        }),
        "{page}"
    );

    // The Master is never taken into the floor.
    let (_, profile) = call("GET", format!("{base}/profile"), MASTER, None).await;
    let master_id = profile["principal"]["id"].as_str().unwrap_or("master");
    let master_name = profile["principal"]["display_name"]
        .as_str()
        .unwrap_or("Master");
    assert!(!floor_members(base, &loft)
        .await
        .contains(&master_id.to_string()));
    assert!(!invite_names(base, "attic-cp1")
        .await
        .iter()
        .any(|n| n == master_name));

    // Off, it works there; on again, the door still refuses (no prior
    // record was taken for it at either turn), and that pause, a new one,
    // is told again (the 0.31.9 review, LOW: it was told only once).
    assert_eq!(switch(base, false).await.0, 200);
    assert_eq!(read(base, "attic-cp1", agent.h()).await, 200);
    assert_eq!(switch(base, true).await.0, 200);
    assert!(read(base, "attic-cp1", agent.h()).await >= 400);
    assert_eq!(count(base, deputy.h(), paused_title).await, 2);
    assert_eq!(count(base, MASTER, paused_title).await, 2);
    assert_eq!(count(base, agent.h(), own_title).await, 2);

    // The Master sets a coworker who is on the floor: the agent works
    // again by itself, and it and its coworker are told, once.
    make_coworker(base, &agent, &human).await;
    assert_eq!(read(base, "attic-cp1", agent.h()).await, 200);
    let (status, said) = say(base, "attic-cp1", agent.h(), "tern-cp1", "back").await;
    assert!(status < 300, "{status} {said}");
    assert!(paused_list(base).await.is_empty());
    let lifted = "works on the floor Loft cp1 again";
    assert_eq!(count(base, agent.h(), lifted).await, 1);
    assert_eq!(count(base, human.h(), lifted).await, 1);
    assert_eq!(count(base, deputy.h(), lifted).await, 1);
    assert!(!floor_members(base, &loft)
        .await
        .contains(&master_id.to_string()));
}

/// An agent whose recorded coworker is not on the floor: the switch no
/// longer refuses, the agent is paused (not removed), and its coworker is
/// told too. Its coworker joining the floor lifts the pause.
#[tokio::test]
async fn an_agent_whose_coworker_is_off_the_floor_is_paused_not_removed() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cp2", "agent").await;
    let human = member(base, "wren-cp2", "user").await;
    let deputy = smaster(base, "kite-cp2").await;
    make_coworker(base, &agent, &human).await;
    let loft = floor(base, deputy.h(), "Loft cp2").await;
    floor_loca(base, deputy.h(), "attic-cp2", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);

    let (status, said) = switch(base, true).await;
    assert_eq!(status, 200, "{said}");
    assert!(floor_members(base, &loft).await.contains(&agent.id));
    assert!(read(base, "attic-cp2", agent.h()).await >= 400);
    let paused = paused_list(base).await;
    assert_eq!(paused[0]["reason"], "no_coworker_on_floor", "{paused:?}");
    assert_eq!(paused[0]["coworker"]["id"], human.id.as_str());
    let paused_title = "@tern-cp2 is paused on the floor Loft cp2";
    for who in [human.h(), deputy.h(), MASTER] {
        assert_eq!(count(base, who, paused_title).await, 1, "{who:?}");
    }
    assert_eq!(
        count(base, agent.h(), "You are paused on the floor Loft cp2").await,
        1
    );

    assert_eq!(on_floor(base, deputy.h(), &loft, &human).await.0, 200);
    assert_eq!(read(base, "attic-cp2", agent.h()).await, 200);
    assert!(paused_list(base).await.is_empty());
    let lifted = "works on the floor Loft cp2 again";
    assert_eq!(count(base, agent.h(), lifted).await, 1);
    assert_eq!(count(base, human.h(), lifted).await, 1);
}

/// While the switch is off nothing is paused and nobody is told.
#[tokio::test]
async fn nothing_is_paused_while_the_switch_is_off() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cp3", "agent").await;
    let deputy = smaster(base, "kite-cp3").await;
    let loft = floor(base, deputy.h(), "Loft cp3").await;
    floor_loca(base, deputy.h(), "attic-cp3", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    assert_eq!(read(base, "attic-cp3", agent.h()).await, 200);
    assert!(paused_list(base).await.is_empty());
    assert_eq!(count(base, deputy.h(), "is paused").await, 0);
    assert_eq!(count(base, MASTER, "is paused").await, 0);
}

/// "Let it stay": the Master records its hand on the floor for an agent
/// held for want of it, without entering the floor or naming a coworker.
/// Only the Master, only such a hold.
#[tokio::test]
async fn the_master_lets_a_held_agent_stay_without_entering_the_floor() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cp4", "agent").await;
    let deputy = smaster(base, "kite-cp4").await;
    let loft = floor(base, deputy.h(), "Loft cp4").await;
    floor_loca(base, deputy.h(), "attic-cp4", &loft).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    let stay = |who: (&'static str, &'static str), floor: String| {
        let url = format!("{base}/coworker/agents/{}/stay", agent.id);
        async move { call("POST", url, who, Some(json!({ "floor": floor }))).await }
    };
    // Off: nothing is held, nothing to let stay.
    assert_eq!(stay(MASTER, loft.clone()).await.0, 409);
    assert_eq!(switch(base, true).await.0, 200);
    assert!(read(base, "attic-cp4", agent.h()).await >= 400);
    let (status, _) = call(
        "POST",
        format!("{base}/coworker/agents/{}/stay", agent.id),
        deputy.h(),
        Some(json!({ "floor": loft })),
    )
    .await;
    assert_eq!(status, 403, "only the Master");
    let (status, said) = stay(MASTER, loft.clone()).await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(read(base, "attic-cp4", agent.h()).await, 200);
    assert!(paused_list(base).await.is_empty());
    let lifted = "@tern-cp4 works on the floor Loft cp4 again";
    assert_eq!(count(base, agent.h(), lifted).await, 1);
    assert_eq!(count(base, deputy.h(), lifted).await, 1);
    // Its coworker is still the Master, and the Master is on no floor.
    let (_, view) = call(
        "GET",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(view["coworker"]["master"], true, "{view}");
    let members = floor_members(base, &loft).await;
    assert_eq!(
        members.len(),
        2,
        "only its founder and the agent: {members:?}"
    );
    // Not held any more: a second stay is refused.
    assert_eq!(stay(MASTER, loft.clone()).await.0, 409);
}

/// The Master hears of every hold that starts at once, in one notice; each
/// floor's founder hears of its own floor only.
#[tokio::test]
async fn the_master_gets_one_notice_for_all_the_holds_that_start_together() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let one = member(base, "tern-cp5", "agent").await;
    let two = member(base, "gull-cp5", "agent").await;
    let east = smaster(base, "kite-cp5").await;
    let west = smaster(base, "wren-cp5").await;
    let loft = floor(base, east.h(), "Loft cp5").await;
    let deck = floor(base, west.h(), "Deck cp5").await;
    assert_eq!(on_floor(base, east.h(), &loft, &one).await.0, 200);
    assert_eq!(on_floor(base, west.h(), &deck, &two).await.0, 200);
    assert_eq!(switch(base, true).await.0, 200);
    assert_eq!(
        count(base, MASTER, "2 agents are paused on floors").await,
        1
    );
    assert_eq!(count(base, MASTER, "is paused on the floor").await, 0);
    assert_eq!(
        count(base, east.h(), "@tern-cp5 is paused on the floor Loft cp5").await,
        1
    );
    assert_eq!(count(base, east.h(), "gull-cp5").await, 0);
    assert_eq!(
        count(base, west.h(), "@gull-cp5 is paused on the floor Deck cp5").await,
        1
    );
    assert_eq!(paused_list(base).await.len(), 2);
}

/// D10: an agent a Master Agent admitted onto its floor sits there by the
/// Master's hand (the Master Agent acts on the Master's delegation): it is
/// not held, even after the switch went off (which ends every grant) and
/// on again.
#[tokio::test]
async fn an_agent_a_master_agent_put_on_a_floor_is_not_held() {
    use super::master_agent::{building as ma_building, json as ma_json, send, session};
    let b = ma_building().await;
    assert_eq!(b.setting(true).await.0, 200);
    let (status, appointed) = b.appoint("automaton-cp6").await;
    assert_eq!(status, 201, "{appointed}");
    let ma = session(
        &b.base,
        ("x-admin-token", appointed["code"].as_str().unwrap()),
        "automaton-cp6",
        "agent",
    )
    .await;
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/rooms"),
        Some(("x-session-token", &ma)),
        Some(json!({ "name": "bench-cp6", "group": b.floor })),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/rooms/bench-cp6/admissions"),
        Some(("x-session-token", &ma)),
        Some(json!({ "name": "tern-cp6", "claim_id": format!("cl_{:0>40}", 6) })),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    let key = ma_json(&text)["key"].as_str().unwrap().to_string();
    let agent = session(&b.base, ("x-room-token", &key), "tern-cp6", "agent").await;
    let rules = |on: bool| {
        b.as_master(
            reqwest::Method::PUT,
            "/building/settings",
            Some(json!({ "coworker_rules": on })),
        )
    };
    for on in [true, false, true] {
        assert_eq!(rules(on).await.0, 200);
    }
    let (status, _) = send(
        reqwest::Method::GET,
        b.url("/rooms/bench-cp6/messages"),
        Some(("x-session-token", &agent)),
        None,
    )
    .await;
    assert_eq!(status, 200, "not held: a Master Agent put it there");
    let (_, text) = b
        .as_master(reqwest::Method::GET, "/building/settings", None)
        .await;
    assert_eq!(ma_json(&text)["coworker_paused"], json!([]), "{text}");
}
