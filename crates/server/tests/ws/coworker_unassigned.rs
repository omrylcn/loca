//! The coworker rules for an unassigned agent (it has no coworker now, so
//! the Master is its coworker by default), the 202 a page
//! reads, and a human's accept that waits for the Master: the coverage
//! analysis's D2, D3, D4, D14 and D18. Names are invented per test.
use super::coworker_door::{open_dm, read, say};
use super::coworker_rules::{
    building, call, call_in, floor, loca, make_coworker, member, on_floor, pass, smaster, switch,
    titles, Who, MASTER,
};
use super::my_loca::while_rules_on;
use super::*;
use serde_json::json;

async fn open(base: &str, who: (&str, &str), name: &str) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/birebirs"),
        who,
        Some(json!({ "name": name })),
    )
    .await
}

/// D2: with the rules on, an unassigned agent's birebirs stay as with the
/// switch off: anyone opens one and the agent writes in each. An agent with
/// a recorded coworker keeps the birebir rule.
#[tokio::test]
async fn d2_an_unassigned_agents_birebir_stays_writable_with_the_rules_on() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let lone = member(base, "tern-cu2", "agent").await;
    let paired = member(base, "dove-cu2", "agent").await;
    let human = member(base, "wren-cu2", "user").await;
    let stranger = member(base, "heron-cu2", "user").await;
    let deputy = smaster(base, "kite-cu2").await;
    make_coworker(base, &paired, &human).await;
    loca(base, "yard-cu2", None).await;
    for name in ["tern-cu2", "dove-cu2", "heron-cu2", "wren-cu2"] {
        assert_eq!(call_in(base, MASTER, "yard-cu2", name).await.0, 201);
    }
    let theirs = open_dm(base, deputy.h(), "tern-cu2").await;
    switch(base, true).await;

    // A new birebir with the unassigned agent, by a person who is neither
    // its coworker nor the Master: opened.
    let (status, said) = open(base, stranger.h(), "tern-cu2").await;
    assert!(status < 300, "{status} {said}");
    let fresh = said["birebir"]["room"].as_str().unwrap().to_string();
    // The agent writes in both, and in the one opened before the switch.
    for room in [&theirs, &fresh] {
        let (status, said) = say(base, room, lone.h(), "tern-cu2", "here").await;
        assert!(status < 300, "{room}: {status} {said}");
    }
    // An agent with a recorded coworker: the rule stands.
    let (status, said) = open(base, stranger.h(), "dove-cu2").await;
    assert_eq!(status, 403, "{said}");
    assert!(open(base, human.h(), "dove-cu2").await.0 < 300);

    // Off: as before.
    switch(base, false).await;
    let (status, _) = say(base, &fresh, lone.h(), "tern-cu2", "off").await;
    assert!(status < 300);
}

/// D3 and D4: with the rules on, a rank's call of an unassigned agent into
/// a Ground loca goes through as with the switch off, and the Master hears
/// it once per agent. A floor loca still asks the Master, and an agent with
/// a recorded coworker still asks it; a 202 names whom it waits for.
#[tokio::test]
async fn d3_a_ranks_ground_call_of_an_unassigned_agent_goes_through_and_tells_the_master_once() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let lone = member(base, "tern-cu3", "agent").await;
    let paired = member(base, "dove-cu3", "agent").await;
    let human = member(base, "wren-cu3", "user").await;
    let deputy = smaster(base, "kite-cu3").await;
    make_coworker(base, &paired, &human).await;
    let deck = floor(base, MASTER, "Deck cu3").await;
    for who in [&lone, &deputy] {
        let (status, said) = on_floor(base, MASTER, &deck, who).await;
        assert_eq!(status, 200, "{said}");
    }
    loca(base, "yard-cu3", None).await;
    loca(base, "court-cu3", None).await;
    loca(base, "deck-cu3", Some(&deck)).await;
    switch(base, true).await;

    let (status, said) = call_in(base, deputy.h(), "yard-cu3", "tern-cu3").await;
    assert_eq!(status, 201, "goes through: {said}");
    assert_eq!(
        read(base, "yard-cu3", lone.h()).await,
        200,
        "and the door opens"
    );
    let (status, said) = call_in(base, deputy.h(), "court-cu3", "tern-cu3").await;
    assert_eq!(status, 201, "{said}");
    assert_eq!(read(base, "court-cu3", lone.h()).await, 200);
    let told: Vec<String> = titles(base, MASTER)
        .await
        .into_iter()
        .filter(|t| t.starts_with("@tern-cu3 has no coworker"))
        .collect();
    assert_eq!(
        told,
        vec!["@tern-cu3 has no coworker; it was called into yard-cu3 by @kite-cu3".to_string()],
        "one notice per agent"
    );

    // A floor loca: unchanged, the Master is asked (D4: and named).
    let (status, said) = call_in(base, deputy.h(), "deck-cu3", "tern-cu3").await;
    assert_eq!(status, 202, "{said}");
    assert_eq!(said["waits_for"], "the Master");
    // A recorded coworker: its request flow is unchanged.
    let (status, said) = call_in(base, deputy.h(), "yard-cu3", "dove-cu3").await;
    assert_eq!(status, 202, "{said}");
    assert_eq!(said["waits_for"], "@wren-cu3");
    switch(base, false).await;
}

async fn ask(base: &str, agent: &Who, human: &str) -> String {
    let asking = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": human })),
    );
    let (status, asked) = while_rules_on(base, MASTER.1, asking).await;
    assert_eq!(status, 202, "{asked}");
    asked["pending"]["id"].to_string()
}

async fn answer(base: &str, who: (&str, &str), id: &str, verb: &str) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/coworker-requests/{id}/{verb}"),
        who,
        None,
    )
    .await
}

/// D14: an accept that waits for the Master is in the Master's list with
/// its 72 hours; the switch going off records the relation, and a stale
/// button answers with a sentence, not a 404.
#[tokio::test]
async fn d14_an_accept_waiting_for_the_master_is_listed_and_recorded_when_the_switch_goes_off() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cu14", "agent").await;
    let human = member(base, "wren-cu14", "user").await;
    let stranger = member(base, "heron-cu14", "user").await;
    let id = ask(base, &agent, "wren-cu14").await;
    switch(base, true).await;
    let (status, said) = answer(base, human.h(), &id, "accept").await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["state"], "awaiting_master");

    let (status, view) = call("GET", format!("{base}/coworker/agents"), MASTER, None).await;
    assert_eq!(status, 200, "{view}");
    let listed = &view["approvals"][0];
    assert_eq!(listed["id"], id.as_str(), "{view}");
    assert_eq!(listed["agent"]["name"], "tern-cu14");
    assert_eq!(listed["human"]["name"], "wren-cu14");
    assert_eq!(listed["asked"], false, "an accept, not a person's ask");
    assert_eq!(
        listed["expires_at"].as_u64().unwrap() - listed["accepted_at"].as_u64().unwrap(),
        72 * 60 * 60 * 1000
    );
    let (_, theirs) = call("GET", format!("{base}/coworker/agents"), human.h(), None).await;
    assert!(theirs.get("approvals").is_none(), "the Master's list only");

    // Off: nothing waits for approval any more; the relation is recorded.
    switch(base, false).await;
    let (status, view) = call(
        "GET",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["coworker"]["name"], "wren-cu14", "{view}");
    let told = titles(base, human.h()).await;
    let now = "You are @tern-cu14's coworker now";
    assert_eq!(told.iter().filter(|t| *t == now).count(), 1, "{told:?}");
    // The notices' buttons are stale: a sentence for both sides.
    for who in [MASTER, human.h()] {
        let (status, said) = answer(base, who, &id, "accept").await;
        assert_eq!(status, 409, "{said}");
        assert_eq!(
            said,
            "This coworker request no longer waits: it was accepted."
        );
    }
    // Anyone else learns nothing of it.
    assert_eq!(answer(base, stranger.h(), &id, "decline").await.0, 404);
}

/// D18: the Master who acts only by the admin key (no session of its own)
/// still hears what is addressed to the Master: a floor loca's request for
/// its agent, the unassigned agent's call and a human's accept.
#[tokio::test]
async fn d18_what_is_addressed_to_the_master_reaches_it_by_the_admin_key_alone() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let lone = member(base, "tern-cu18", "agent").await;
    let asker = member(base, "dove-cu18", "agent").await;
    let human = member(base, "wren-cu18", "user").await;
    let deputy = smaster(base, "kite-cu18").await;
    let deck = floor(base, MASTER, "Deck cu18").await;
    for who in [&lone, &deputy] {
        assert_eq!(on_floor(base, MASTER, &deck, who).await.0, 200);
    }
    loca(base, "deck-cu18", Some(&deck)).await;
    loca(base, "yard-cu18", None).await;
    let id = ask(base, &asker, "wren-cu18").await;
    switch(base, true).await;
    assert_eq!(
        call_in(base, deputy.h(), "deck-cu18", "tern-cu18").await.0,
        202
    );
    assert_eq!(answer(base, human.h(), &id, "accept").await.0, 200);
    let told = titles(base, MASTER).await;
    for wanted in [
        "@kite-cu18 asks to bring @tern-cu18 into",
        "@wren-cu18 and @dove-cu18 ask to work together",
    ] {
        assert!(
            told.iter().any(|t| t.starts_with(wanted)),
            "{wanted}: {told:?}"
        );
    }
    assert_eq!(
        call_in(base, deputy.h(), "yard-cu18", "tern-cu18").await.0,
        201
    );
    let told = titles(base, MASTER).await;
    assert!(
        told.iter()
            .any(|t| t.starts_with("@tern-cu18 has no coworker")),
        "{told:?}"
    );
    switch(base, false).await;
}

/// Review of D3, item 1: what the unassigned rule let in holds only while
/// the agent has no coworker. Once a human becomes its coworker, the agent
/// is refused in that loca and the human's pass does not open it.
#[tokio::test]
async fn d3_a_grant_by_the_unassigned_rule_ends_when_the_agent_gets_a_coworker() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let lone = member(base, "tern-cu31", "agent").await;
    let human = member(base, "wren-cu31", "user").await;
    let deputy = smaster(base, "kite-cu31").await;
    loca(base, "yard-cu31", None).await;
    switch(base, true).await;
    assert_eq!(
        call_in(base, deputy.h(), "yard-cu31", "tern-cu31").await.0,
        201
    );
    assert_eq!(read(base, "yard-cu31", lone.h()).await, 200);

    make_coworker(base, &lone, &human).await;
    assert!(
        read(base, "yard-cu31", lone.h()).await >= 400,
        "its new coworker never let it in"
    );
    let (status, said) = pass(base, &human, &lone, "join", "yard-cu31").await;
    assert!(status >= 400, "the pass does not open it: {status} {said}");
    switch(base, false).await;
}

/// Review of D3, item 4: the Master's notice is sent once per agent; the
/// agent's own ask of a human changes nothing, so it is not sent again. A
/// call refused as full tells nobody.
#[tokio::test]
async fn d3_the_masters_notice_is_not_sent_again_after_the_agent_only_asks() {
    let b = building(&[("LOCA_CAPACITY", "2".to_string())]).await;
    let base = b.base.as_str();
    let lone = member(base, "tern-cu34", "agent").await;
    member(base, "dove-cu34", "agent").await;
    member(base, "heron-cu34", "user").await;
    member(base, "wren-cu34", "user").await;
    let deputy = smaster(base, "kite-cu34").await;
    for name in ["yard-cu34", "court-cu34", "booth-cu34"] {
        loca(base, name, None).await;
    }
    // Two seats per loca: the booth is full before the switch.
    for name in ["dove-cu34", "heron-cu34"] {
        assert_eq!(call_in(base, MASTER, "booth-cu34", name).await.0, 201);
    }
    switch(base, true).await;
    assert_eq!(
        call_in(base, deputy.h(), "yard-cu34", "tern-cu34").await.0,
        201
    );
    let (status, asked) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        lone.h(),
        Some(json!({ "name": "wren-cu34" })),
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    assert_eq!(
        call_in(base, deputy.h(), "court-cu34", "tern-cu34").await.0,
        201
    );
    let (status, said) = call_in(base, deputy.h(), "booth-cu34", "tern-cu34").await;
    assert!(status >= 400, "full: {status} {said}");
    let told: Vec<String> = titles(base, MASTER)
        .await
        .into_iter()
        .filter(|t| t.contains("has no coworker"))
        .collect();
    assert_eq!(
        told,
        vec!["@tern-cu34 has no coworker; it was called into yard-cu34 by @kite-cu34".to_string()]
    );
    switch(base, false).await;
}
