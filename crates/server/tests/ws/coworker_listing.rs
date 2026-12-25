//! Which agents show a coworker, and the People list's coworker column: a
//! caretaker and a Master Agent stand outside the coworker rules, so they
//! show none (their card, the People list, the Master's agents) and get
//! none (their own ask, the Master's set); every other agent shows its
//! human, or null while the Master is its coworker. The Master's None on
//! an agent with no human, and its Set with the human it already has, keep
//! its waiting request. Names are invented
//! per test.
use super::coworker_rules::{building, call, make_coworker, member, titles, MASTER};
use super::my_loca::while_rules_on;
use super::*;
use serde_json::json;

async fn master_id(base: &str) -> String {
    let (status, profile) = call("GET", format!("{base}/profile"), MASTER, None).await;
    assert_eq!(status, 200, "{profile}");
    profile["principal"]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_caretaker_shows_no_coworker_and_the_people_list_names_each_agents_coworker() {
    let b = building(&[("LOCA_CARETAKERS", "keeper-cl1".into())]).await;
    let base = b.base.as_str();
    let keeper = member(base, "keeper-cl1", "agent").await;
    let lone = member(base, "tern-cl1", "agent").await;
    let paired = member(base, "dove-cl1", "agent").await;
    let human = member(base, "wren-cl1", "user").await;
    make_coworker(base, &paired, &human).await;

    // The caretaker's card: no coworker, and said why.
    let (status, card) = call(
        "GET",
        format!("{base}/people/{}/coworker", keeper.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{card}");
    assert_eq!(card["exempt"], true, "{card}");
    assert!(card["coworker"].is_null(), "{card}");
    // An agent without a human: the Master, as before.
    let (_, card) = call(
        "GET",
        format!("{base}/people/{}/coworker", lone.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(card["coworker"]["master"], true, "{card}");
    assert!(card.get("exempt").is_none(), "{card}");
    // Whether the rules are on rides along, for the card to show it only then.
    assert_eq!(card["rules_on"], false, "{card}");

    // The Master's agents: the one with no human, never the caretaker.
    let master = master_id(base).await;
    let (_, mine) = call(
        "GET",
        format!("{base}/people/{master}/coworker"),
        MASTER,
        None,
    )
    .await;
    let names: Vec<&str> = mine["agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["name"].as_str())
        .collect();
    assert_eq!(names, ["tern-cl1"], "{mine}");

    // The People list: each agent's coworker in its row.
    let (status, rows) = call("GET", format!("{base}/residents"), MASTER, None).await;
    assert_eq!(status, 200, "{rows}");
    let row = |name: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name} in {rows}"))
    };
    assert_eq!(row("dove-cl1")["coworker"], "wren-cl1");
    let tern = row("tern-cl1");
    assert!(tern.get("coworker").is_some_and(Value::is_null), "{tern}");
    let keeper_row = row("keeper-cl1");
    assert!(keeper_row.get("coworker").is_none(), "{keeper_row}");
    assert!(row("wren-cl1").get("coworker").is_none());
}

#[tokio::test]
async fn none_on_an_agent_with_no_human_keeps_its_waiting_request() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cl2", "agent").await;
    let human = member(base, "wren-cl2", "user").await;
    let asking = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": "wren-cl2" })),
    );
    let (status, asked) = while_rules_on(base, MASTER.1, asking).await;
    assert_eq!(status, 202, "{asked}");

    // The card's None, chosen while the Master is its coworker: nothing to
    // clear, so nothing changes, and the request still waits.
    let (status, view) = call(
        "PUT",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        Some(json!({ "principal_id": null })),
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["coworker"]["master"], true, "{view}");
    assert_eq!(view["pending"]["principal_id"], human.id.as_str(), "{view}");
    let (_, card) = call(
        "GET",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(card["pending"]["principal_id"], human.id.as_str(), "{card}");
    // The human's notice still offers the answer.
    let (status, page) = call("GET", format!("{base}/notifications"), human.h(), None).await;
    assert_eq!(status, 200, "{page}");
    let request = page["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["action"] == "coworker-request")
        .map(|n| n["coworker_request"].clone())
        .unwrap_or_else(|| panic!("no request in {page}"));
    assert_eq!(request["state"], "pending", "{page}");

    // The human accepts it: it was the request that stood.
    let id = request["id"].as_i64().unwrap();
    let (status, answer) = call(
        "POST",
        format!("{base}/coworker-requests/{id}/accept"),
        human.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "accepted", "{answer}");
}

#[tokio::test]
async fn a_caretaker_names_no_coworker_and_the_master_gives_it_none() {
    let b = building(&[("LOCA_CARETAKERS", "keeper-cl3".into())]).await;
    let base = b.base.as_str();
    let keeper = member(base, "keeper-cl3", "agent").await;
    let human = member(base, "wren-cl3", "user").await;

    let (status, said) = call(
        "PUT",
        format!("{base}/profile/coworker"),
        keeper.h(),
        Some(json!({ "name": "wren-cl3" })),
    )
    .await;
    assert_eq!(status, 403, "{said}");
    assert_eq!(
        said,
        "a caretaker or a Master Agent has no coworker: the coworker rules do not bind it"
    );
    let (status, said) = call(
        "PUT",
        format!("{base}/people/{}/coworker", keeper.id),
        MASTER,
        Some(json!({ "principal_id": human.id })),
    )
    .await;
    assert_eq!(status, 403, "{said}");
    // Nothing was asked or set: the human heard nothing of it.
    let heard = titles(base, human.h()).await;
    assert!(!heard.iter().any(|t| t.contains("keeper-cl3")), "{heard:?}");
    let (_, card) = call(
        "GET",
        format!("{base}/people/{}/coworker", keeper.id),
        MASTER,
        None,
    )
    .await;
    assert_eq!(card["exempt"], true, "{card}");
    assert!(card.get("pending").is_none(), "{card}");
}

#[tokio::test]
async fn a_master_agent_shows_no_coworker_and_the_master_gives_it_none() {
    use super::master_agent::{building as ma_building, json as ma_json};
    let b = ma_building().await;
    assert_eq!(b.setting(true).await.0, 200);
    let (status, appointed) = b.appoint("automaton-cl4").await;
    assert_eq!(status, 201, "{appointed}");
    let (_, text) = b
        .as_master(reqwest::Method::GET, "/master-agents", None)
        .await;
    let automaton = ma_json(&text)
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "automaton-cl4")
        .map(|row| row["principal_id"].as_str().unwrap().to_string())
        .unwrap_or_else(|| panic!("no automaton-cl4 in {text}"));

    // Its card: no coworker, and said why.
    let (status, text) = b
        .as_master(
            reqwest::Method::GET,
            &format!("/people/{automaton}/coworker"),
            None,
        )
        .await;
    assert_eq!(status, 200, "{text}");
    let card = ma_json(&text);
    assert_eq!(card["exempt"], true, "{card}");
    assert!(card["coworker"].is_null(), "{card}");
    assert!(card.get("rules_on").is_some(), "{card}");

    // The Master names no human for it.
    let (_, text) = b.as_master(reqwest::Method::GET, "/profiles", None).await;
    let opal = ma_json(&text)
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == "opal")
        .map(|p| p["id"].as_str().unwrap().to_string())
        .unwrap();
    let (status, text) = b
        .as_master(
            reqwest::Method::PUT,
            &format!("/people/{automaton}/coworker"),
            Some(json!({ "principal_id": opal })),
        )
        .await;
    assert_eq!(status, 403, "{text}");

    // Not among the Master's agents, and no coworker in its People row.
    let (_, text) = b.as_master(reqwest::Method::GET, "/profile", None).await;
    let master = ma_json(&text)["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, text) = b
        .as_master(
            reqwest::Method::GET,
            &format!("/people/{master}/coworker"),
            None,
        )
        .await;
    let mine = ma_json(&text);
    let names: Vec<&str> = mine["agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["name"].as_str())
        .collect();
    assert!(!names.contains(&"automaton-cl4"), "{mine}");
    assert!(names.contains(&"envoy"), "{mine}");
    let (_, text) = b.as_master(reqwest::Method::GET, "/residents", None).await;
    let rows = ma_json(&text);
    for row in rows.as_array().unwrap() {
        if row["name"] == "automaton-cl4" {
            assert!(row.get("coworker").is_none(), "{row}");
        }
    }
}

#[tokio::test]
async fn set_with_the_human_it_already_has_keeps_a_waiting_request() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cl5", "agent").await;
    let first = member(base, "wren-cl5", "user").await;
    let second = member(base, "heron-cl5", "user").await;
    make_coworker(base, &agent, &first).await;
    let asking = call(
        "PUT",
        format!("{base}/profile/coworker"),
        agent.h(),
        Some(json!({ "name": "heron-cl5" })),
    );
    let (status, asked) = while_rules_on(base, MASTER.1, asking).await;
    assert_eq!(status, 202, "{asked}");

    // The card opens with its human chosen; Set as it opened changes
    // nothing, and the waiting request to the other human stays.
    let (status, view) = call(
        "PUT",
        format!("{base}/people/{}/coworker", agent.id),
        MASTER,
        Some(json!({ "principal_id": first.id })),
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(
        view["coworker"]["principal_id"],
        first.id.as_str(),
        "{view}"
    );
    assert_eq!(
        view["pending"]["principal_id"],
        second.id.as_str(),
        "{view}"
    );
}
