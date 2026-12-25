//! Locas to choose: where an agent is now and its approver has not chosen
//! its Outbox, and the one personal notice the approver gets when the agent
//! is brought into such a loca. The approver's own places, the Lobby and a
//! level chosen at the Accept never ask. Names are invented per test.
use super::coworker_door::{open_dm, say};
use super::coworker_rules::{
    agents, building, call, call_in, entry, floor, loca, make_coworker, master_session, member,
    on_floor, smaster, switch, Building, Who, MASTER,
};
use super::*;
use serde_json::json;

const CHOOSE: &str = "Outbox there";

/// The row of `room` in a list of levels.
fn row<'a>(view: &'a Value, room: &str) -> &'a Value {
    view["locas"]
        .as_array()
        .unwrap_or_else(|| panic!("no list: {view}"))
        .iter()
        .find(|l| l["loca"] == room)
        .unwrap_or_else(|| panic!("{room} is not listed: {view}"))
}

/// How many rows `table` keeps for `room`.
pub(super) fn rows_in(b: &Building, table: &str, room: &str) -> i64 {
    rusqlite::Connection::open(b.db())
        .unwrap()
        .query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE room = ?1"),
            [room],
            |r| r.get(0),
        )
        .unwrap()
}

async fn archive(base: &str, room: &str, archived: bool) {
    let (status, v) = call(
        "PUT",
        format!("{base}/rooms/{room}/settings"),
        MASTER,
        Some(json!({ "archived": archived })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
}

/// The to-choose notices `who` has, newest first.
async fn notices(base: &str, who: (&str, &str)) -> Vec<Value> {
    let (status, page) = call("GET", format!("{base}/notifications"), who, None).await;
    assert_eq!(status, 200, "{page}");
    page["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n["title"].as_str().is_some_and(|t| t.contains(CHOOSE)))
        .collect()
}

pub(super) async fn told(base: &str, who: (&str, &str)) -> Vec<String> {
    notices(base, who)
        .await
        .iter()
        .map(|n| n["title"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// `agent`'s count of locas to choose in `view` (its own or the Master's list).
fn to_choose(view: &Value, agent: &str) -> u64 {
    ["agents", "unclaimed"]
        .iter()
        .filter_map(|list| view[*list].as_array())
        .flatten()
        .find(|a| a["id"] == agent)
        .unwrap_or_else(|| panic!("{agent} is not listed: {view}"))["to_choose"]
        .as_u64()
        .unwrap_or_else(|| panic!("no to_choose: {view}"))
}

pub(super) async fn levels(base: &str, who: (&str, &str), agent: &str) -> Value {
    let (status, view) = call(
        "GET",
        format!("{base}/coworker/agents/{agent}/outbox/locas"),
        who,
        None,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    view
}

/// The rows of `levels` still to choose.
pub(super) fn choosing(view: &Value) -> Vec<Value> {
    view["locas"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|l| l["to_choose"] == true)
        .collect()
}

async fn keep_default(
    base: &str,
    who: (&str, &str),
    agent: &str,
    floor: Option<&str>,
) -> (u16, Value) {
    let query = floor.map_or_else(String::new, |f| format!("?floor={f}"));
    call(
        "POST",
        format!("{base}/coworker/agents/{agent}/outbox/locas/keep-default{query}"),
        who,
        None,
    )
    .await
}

pub(super) async fn accept_with(
    base: &str,
    who: (&str, &str),
    id: &str,
    body: Value,
) -> (u16, Value) {
    call(
        "POST",
        format!("{base}/coworker/entry-requests/{id}/accept"),
        who,
        Some(body),
    )
    .await
}

/// A person and its agent, paired.
pub(super) async fn pair(base: &str, tag: &str) -> (Who, Who) {
    let tern = member(base, &format!("tern-{tag}"), "agent").await;
    let wren = member(base, &format!("wren-{tag}"), "user").await;
    make_coworker(base, &tern, &wren).await;
    (tern, wren)
}

/// A Ground loca the person sits in, made with the rules off.
async fn ground_with(base: &str, room: &str, person: &str) {
    loca(base, room, None).await;
    let (status, v) = call_in(base, MASTER, room, person).await;
    assert!(status < 300, "seat {person}: {status} {v}");
}

#[tokio::test]
async fn a_call_makes_the_loca_to_choose_and_tells_the_coworker_once() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc1").await;
    ground_with(base, "atelier-oc1", "wren-oc1").await;
    switch(base, true).await;
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 0);

    // The Master calls it where its coworker sits: nobody is asked.
    let (status, v) = call_in(base, MASTER, "atelier-oc1", "tern-oc1").await;
    assert!(status < 300 && status != 202, "{status} {v}");
    let said = notices(base, wren.h()).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(
        said[0]["title"],
        "@tern-oc1 came into atelier-oc1 — choose its Outbox there"
    );
    let detail = said[0]["body"].as_str().unwrap();
    assert!(
        detail.starts_with("Until you choose, its default holds there: free"),
        "{detail}"
    );
    assert!(
        detail.contains("Building › Coworker, on @tern-oc1's card"),
        "{detail}"
    );
    assert_eq!(said[0]["action"], "outbox-locas", "{:?}", said[0]);
    assert_eq!(said[0]["outbox_locas"]["agent"]["id"], tern.id.as_str());
    assert_eq!(said[0]["from"], "Loca", "a personal notice from Loca");

    let view = agents(base, &wren).await;
    assert_eq!(to_choose(&view, &tern.id), 1, "{view}");
    assert_eq!(view["to_choose"], 1, "the person's total: {view}");
    let rows = choosing(&levels(base, wren.h(), &tern.id).await);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["loca"], "atelier-oc1", "not the Lobby: {rows:?}");

    // Called again, it came into nothing new.
    let _ = call_in(base, MASTER, "atelier-oc1", "tern-oc1").await;
    assert_eq!(told(base, wren.h()).await.len(), 1);
    // Chosen, it is no longer to choose.
    let (status, v) = call(
        "PUT",
        format!(
            "{base}/coworker/agents/{}/outbox/locas/atelier-oc1",
            tern.id
        ),
        wren.h(),
        Some(json!({ "level": "me" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 0);
}

#[tokio::test]
async fn a_floor_add_sends_one_notice_for_all_its_locas() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc2").await;
    let deck = floor(base, MASTER, "Deck oc2").await;
    for room in ["bow-oc2", "mid-oc2", "aft-oc2"] {
        loca(base, room, Some(&deck)).await;
    }
    assert_eq!(on_floor(base, MASTER, &deck, &wren).await.0, 200);
    switch(base, true).await;

    let (status, v) = on_floor(base, MASTER, &deck, &tern).await;
    assert_eq!(status, 200, "its coworker is on the floor: {v}");
    let said = told(base, wren.h()).await;
    assert_eq!(
        said,
        vec!["@tern-oc2 came into 3 locas on the floor Deck oc2 — choose its Outbox there"]
    );
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 3);
}

#[tokio::test]
async fn the_approvers_own_places_and_the_lobby_are_never_to_choose() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc3").await;
    // A Birebir opens only with someone at a shared table.
    ground_with(base, "studio-oc3", "tern-oc3").await;
    let (status, v) = call_in(base, MASTER, "studio-oc3", "wren-oc3").await;
    assert!(status < 300, "{v}");
    switch(base, true).await;
    let (status, v) = keep_default(base, wren.h(), &tern.id, None).await;
    assert_eq!(
        (status, &v["written"]),
        (200, &json!(1)),
        "the shared one: {v}"
    );
    let ours = open_dm(base, wren.h(), "tern-oc3").await;
    let (status, v) = call(
        "GET",
        format!("{base}/profile/my-loca/agents"),
        wren.h(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let view = levels(base, wren.h(), &tern.id).await;
    assert!(
        view["locas"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["loca"] == ours.as_str() && l["to_choose"] == false),
        "their Birebir is listed, not to choose: {view}"
    );
    // Named to its reader as theirs, never by an id.
    let name = &row(&view, &ours)["loca_name"];
    assert_eq!(name, "your Birebir with @tern-oc3", "{view}");
    assert!(choosing(&view).is_empty(), "{view}");
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 0);
    assert!(told(base, wren.h()).await.is_empty());
}

#[tokio::test]
async fn a_level_chosen_at_the_accept_is_written_and_nothing_asks_again() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc4").await;
    let deputy = smaster(base, "kite-oc4").await;
    loca(base, "atelier-oc4", None).await;
    loca(base, "studio-oc4", None).await;
    let loft = floor(base, deputy.h(), "Loft oc4").await;
    for room in ["east-oc4", "west-oc4"] {
        loca(base, room, Some(&loft)).await;
    }
    switch(base, true).await;

    let (status, said) = call_in(base, deputy.h(), "atelier-oc4", "tern-oc4").await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let view = agents(base, &wren).await;
    assert_eq!(view["requests"][0]["can_choose_outbox"], true, "{view}");
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
    let view = levels(base, wren.h(), &tern.id).await;
    let row = view["locas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["loca"] == "atelier-oc4")
        .cloned()
        .unwrap_or_else(|| panic!("{view}"));
    assert_eq!(
        (&row["level"], &row["to_choose"]),
        (&json!("me"), &json!(false))
    );
    assert!(
        told(base, wren.h()).await.is_empty(),
        "chosen: nothing asks"
    );

    // A floor: the level is each of its locas'.
    let (status, said) = on_floor(base, deputy.h(), &loft, &tern).await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
    let view = levels(base, wren.h(), &tern.id).await;
    for room in ["east-oc4", "west-oc4"] {
        assert!(
            view["locas"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["loca"] == room && l["level"] == "me"),
            "{room}: {view}"
        );
    }
    assert!(told(base, wren.h()).await.is_empty());

    // Accepted without one, it is to choose and the coworker is told.
    let (_, said) = call_in(base, deputy.h(), "studio-oc4", "tern-oc4").await;
    let id = said["request"].as_str().unwrap().to_string();
    assert_eq!(entry(base, wren.h(), &id, "accept").await.0, 200);
    assert_eq!(
        told(base, wren.h()).await,
        vec!["@tern-oc4 came into studio-oc4 — choose its Outbox there"]
    );
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 1);
}

#[tokio::test]
async fn an_accept_below_the_least_is_refused_and_the_request_waits() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc5").await;
    let deputy = smaster(base, "kite-oc5").await;
    loca(base, "atelier-oc5", None).await;
    switch(base, true).await;
    let (status, v) = call(
        "PUT",
        format!("{base}/building/outbox"),
        MASTER,
        Some(json!({ "least_policy": "always" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (_, said) = call_in(base, deputy.h(), "atelier-oc5", "tern-oc5").await;
    let id = said["request"].as_str().unwrap().to_string();

    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "free" })).await;
    assert_eq!(status, 409, "below the least: {v}");
    assert!(v.to_string().contains("least"), "{v}");
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "sometimes" })).await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "send" })).await;
    assert_eq!(status, 409, "send while the Master does not allow it: {v}");
    let view = agents(base, &wren).await;
    assert_eq!(
        view["requests"][0]["id"],
        id.as_str(),
        "it still waits: {view}"
    );
    assert!(levels(base, wren.h(), &tern.id).await["locas"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| l["loca"] != "atelier-oc5"));
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn keep_default_answers_every_loca_to_choose_or_one_floors() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc6").await;
    let stranger = member(base, "heron-oc6", "user").await;
    ground_with(base, "atelier-oc6", "wren-oc6").await;
    let deck = floor(base, MASTER, "Deck oc6").await;
    for room in ["bow-oc6", "aft-oc6"] {
        loca(base, room, Some(&deck)).await;
    }
    assert_eq!(on_floor(base, MASTER, &deck, &wren).await.0, 200);
    switch(base, true).await;
    let (status, v) = call(
        "PUT",
        format!("{base}/people/{}/outbox-policy", tern.id),
        wren.h(),
        Some(json!({ "policy": "outside" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let _ = call_in(base, MASTER, "atelier-oc6", "tern-oc6").await;
    assert_eq!(on_floor(base, MASTER, &deck, &tern).await.0, 200);
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 3);

    let (status, v) = keep_default(base, stranger.h(), &tern.id, None).await;
    assert_eq!(status, 403, "only its approver: {v}");
    let (status, v) = keep_default(base, wren.h(), &tern.id, Some(&deck)).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["written"], 2, "{v}");
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 1);
    let (status, v) = keep_default(base, wren.h(), &tern.id, None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["written"], 1, "{v}");
    let view = agents(base, &wren).await;
    assert_eq!(to_choose(&view, &tern.id), 0);
    assert_eq!(view["to_choose"], 0);
    // Asked again, at once or later, there is nothing left to answer.
    let (status, v) = keep_default(base, wren.h(), &tern.id, None).await;
    assert_eq!((status, &v["written"]), (200, &json!(0)), "{v}");
    // Answered, and no level: the default holds, with who kept it when.
    let view = levels(base, wren.h(), &tern.id).await;
    for room in ["atelier-oc6", "bow-oc6", "aft-oc6"] {
        let row = row(&view, room);
        assert_eq!(
            (&row["kept_default"], &row["chosen"], &row["to_choose"]),
            (&json!(true), &json!(false), &json!(false)),
            "{room}: {view}"
        );
        assert!(row["level"].is_null(), "{view}");
        assert_eq!(row["in_force"], "me", "held outside: {view}");
        assert_eq!(row["set_by"], "wren-oc6", "{view}");
        assert!(row["set_at"].as_u64().unwrap() > 0, "{view}");
    }
    // Which floor it is on, by id and name; none on the Ground floor.
    let on = |room| (&row(&view, room)["floor"], &row(&view, room)["floor_name"]);
    assert_eq!(on("bow-oc6"), (&json!(deck), &json!("Deck oc6")), "{view}");
    assert_eq!(on("atelier-oc6"), (&Value::Null, &Value::Null), "{view}");
    let own = agents(base, &wren).await["agents"][0]["outbox"].clone();
    assert_eq!(own["own_levels"], 0, "a kept default is no level: {own}");
    // Another floor's id, one the approver is not on and none are one answer.
    let loft = floor(base, MASTER, "Loft oc6").await;
    let unseen = keep_default(base, wren.h(), &tern.id, Some(&loft)).await;
    let none = keep_default(base, wren.h(), &tern.id, Some("grp_none")).await;
    assert_eq!(unseen.0, 404, "{unseen:?}");
    assert!(
        unseen
            .1
            .to_string()
            .contains("no such loca, floor or agent"),
        "it speaks of locas, not of messages: {unseen:?}"
    );
    assert_eq!(unseen, none);
}

/// A kept default follows the default as it changes, also under a least and
/// once that is lowered.
#[tokio::test]
async fn a_kept_default_follows_the_default_as_it_changes() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc10").await;
    ground_with(base, "atelier-oc10", "wren-oc10").await;
    switch(base, true).await;
    let _ = call_in(base, MASTER, "atelier-oc10", "tern-oc10").await;
    let least = async |least: &str| {
        let (status, v) = call(
            "PUT",
            format!("{base}/building/outbox"),
            MASTER,
            Some(json!({ "least_policy": least })),
        )
        .await;
        assert_eq!(status, 200, "{v}");
    };
    let default = async |policy: &str| {
        let (status, v) = call(
            "PUT",
            format!("{base}/people/{}/outbox-policy", tern.id),
            wren.h(),
            Some(json!({ "policy": policy })),
        )
        .await;
        assert_eq!(status, 200, "{v}");
    };
    // What a word there meets, and what the list says of it.
    let holds = async |held: bool, why: &str| {
        let view = levels(base, wren.h(), &tern.id).await;
        let row = row(&view, "atelier-oc10");
        assert_eq!(row["kept_default"], true, "{why}: {view}");
        assert_eq!(row["in_force"], if held { "me" } else { "free" }, "{why}");
        let (status, v) = say(base, "atelier-oc10", tern.h(), "tern-oc10", why).await;
        assert_eq!(status, if held { 202 } else { 201 }, "{why}: {v}");
    };
    least("always").await;
    let (status, v) = keep_default(base, wren.h(), &tern.id, None).await;
    assert_eq!((status, &v["written"]), (200, &json!(1)), "{v}");
    // The raise raised the agent's own policy, its default, too: the least
    // lowered, that default still holds, until its coworker lowers it.
    least("free").await;
    let view = levels(base, wren.h(), &tern.id).await;
    assert_eq!(view["default"]["policy"], "always", "{view}");
    assert_eq!(row(&view, "atelier-oc10")["in_force"], "me", "{view}");
    default("free").await;
    holds(false, "kept under a least, then both lowered").await;
    default("outside").await;
    holds(true, "the default was raised").await;
}

/// With the rules off there is nothing to answer, so nothing is recorded,
/// and it is still to choose once they are on.
#[tokio::test]
async fn keep_default_with_the_rules_off_records_nothing() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc11").await;
    ground_with(base, "atelier-oc11", "wren-oc11").await;
    let (status, v) = call_in(base, MASTER, "atelier-oc11", "tern-oc11").await;
    assert!(status < 300, "{v}");
    let (status, v) = keep_default(base, wren.h(), &tern.id, None).await;
    assert_eq!((status, &v["written"]), (200, &json!(0)), "{v}");
    assert_eq!(rows_in(&b, "outbox_loca_kept", "atelier-oc11"), 0);
    switch(base, true).await;
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 1);
}

/// A loca has a level or a kept default, never both: choosing ends the
/// record, going back to the default writes it, and a sealed loca takes it.
#[tokio::test]
async fn a_level_and_a_kept_default_replace_each_other_and_go_with_the_loca() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc12").await;
    ground_with(base, "atelier-oc12", "wren-oc12").await;
    switch(base, true).await;
    let _ = call_in(base, MASTER, "atelier-oc12", "tern-oc12").await;
    let url = format!(
        "{base}/coworker/agents/{}/outbox/locas/atelier-oc12",
        tern.id
    );
    let rows = || {
        (
            rows_in(&b, "outbox_loca_levels", "atelier-oc12"),
            rows_in(&b, "outbox_loca_kept", "atelier-oc12"),
        )
    };
    assert_eq!(rows(), (0, 0));
    assert_eq!(keep_default(base, wren.h(), &tern.id, None).await.0, 200);
    assert_eq!(rows(), (0, 1));
    let level = json!({ "level": "me" });
    let (status, v) = call("PUT", url.clone(), wren.h(), Some(level)).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(rows(), (1, 0));
    let (status, v) = call("DELETE", url, wren.h(), None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(rows(), (0, 1));
    assert_eq!(row(&v, "atelier-oc12")["kept_default"], true, "{v}");
    assert_eq!(row(&v, "atelier-oc12")["to_choose"], false, "{v}");
    // Archived it stays; sealed it goes.
    archive(base, "atelier-oc12", true).await;
    assert_eq!(rows(), (0, 1));
    let (status, v) = call("DELETE", format!("{base}/rooms/atelier-oc12"), MASTER, None).await;
    assert!(status < 300, "{status} {v}");
    assert_eq!(rows(), (0, 0));
    // Nor is the agent listed as sitting there any more.
    let view = agents(base, &wren).await;
    assert_eq!(view["agents"][0]["seats"], json!([]), "{view}");
}

/// Nothing is said in an archived loca: it is not to choose until it opens
/// again.
#[tokio::test]
async fn an_archived_loca_is_not_to_choose() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc13").await;
    ground_with(base, "atelier-oc13", "wren-oc13").await;
    switch(base, true).await;
    let _ = call_in(base, MASTER, "atelier-oc13", "tern-oc13").await;
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 1);
    archive(base, "atelier-oc13", true).await;
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 0);
    assert!(choosing(&levels(base, wren.h(), &tern.id).await).is_empty());
    let (status, v) = keep_default(base, wren.h(), &tern.id, None).await;
    assert_eq!((status, &v["written"]), (200, &json!(0)), "{v}");
    archive(base, "atelier-oc13", false).await;
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 1);
}

/// An unnamed Birebir whose default asks the model reads after "keep the
/// default" as it did before: nothing in it says that it is a Birebir.
#[tokio::test]
async fn a_hidden_birebir_does_not_tell_its_kind_by_a_kept_default() {
    let c = super::outbox_model::cast("oc14").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let master = ("x-session-token", c.master.as_str());
    open_dm(&c.base, master, &c.tern_name).await;
    let wren = ("x-session-token", c.wren.as_str());
    let hidden = async || {
        let view = levels(&c.base, wren, &c.tern_id).await;
        let all: Vec<Value> = view["locas"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["hidden"] == true)
            .cloned()
            .collect();
        assert_eq!(all.len(), 1, "{view}");
        all[0].clone()
    };
    let before = hidden().await;
    assert_eq!(before["to_choose"], true, "{before}");
    assert_eq!(before["in_force"], "advise", "{before}");
    let (status, v) = keep_default(&c.base, wren, &c.tern_id, None).await;
    assert_eq!(status, 200, "{v}");
    let after = hidden().await;
    assert_eq!(after["kept_default"], true, "{after}");
    assert!(after["floor"].is_null() && after["floor_name"].is_null());
    for part in ["in_force", "levels", "level", "loca", "loca_name"] {
        assert_eq!(after[part], before[part], "{part}: {after}");
    }
}

/// A loca opened on a floor, and one moved onto it, tells each approver once
/// for all their agents it let in; an agent that was in it already is not
/// told of, nor is anyone when it moves to the Ground floor, nor while the
/// rules are off.
#[tokio::test]
async fn a_loca_that_comes_to_a_floor_tells_each_approver_once() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc15").await;
    let kestrel = member(base, "kestrel-oc15", "agent").await;
    make_coworker(base, &kestrel, &wren).await;
    let merlin = member(base, "merlin-oc15", "agent").await;
    let heron = member(base, "heron-oc15", "user").await;
    make_coworker(base, &merlin, &heron).await;
    let deck = floor(base, MASTER, "Deck oc15").await;
    for who in [&wren, &heron, &tern, &kestrel, &merlin] {
        assert_eq!(on_floor(base, MASTER, &deck, who).await.0, 200);
    }
    // Off, nothing is said.
    loca(base, "stern-oc15", Some(&deck)).await;
    ground_with(base, "atelier-oc15", "wren-oc15").await;
    assert!(told(base, wren.h()).await.is_empty());
    switch(base, true).await;
    let _ = call_in(base, MASTER, "atelier-oc15", "tern-oc15").await;
    let came = "@tern-oc15 came into atelier-oc15 — choose its Outbox there";
    assert_eq!(told(base, wren.h()).await, vec![came]);

    loca(base, "bow-oc15", Some(&deck)).await;
    let opened = "@kestrel-oc15 and @tern-oc15 came into bow-oc15 — choose their Outbox there";
    assert_eq!(told(base, wren.h()).await, vec![opened, came]);
    assert_eq!(
        told(base, heron.h()).await,
        vec!["@merlin-oc15 came into bow-oc15 — choose its Outbox there"]
    );
    let card = &notices(base, wren.h()).await[0]["outbox_locas"]["agent"]["id"];
    assert_eq!(
        card,
        kestrel.id.as_str(),
        "its button opens the first's card"
    );

    let moved_to = async |floor: Value| {
        let (status, v) = call(
            "PUT",
            format!("{base}/rooms/atelier-oc15/group"),
            MASTER,
            Some(json!({ "group": floor })),
        )
        .await;
        assert_eq!(status, 200, "{v}");
    };
    moved_to(json!(deck)).await;
    let moved = "@kestrel-oc15 came into atelier-oc15 — choose its Outbox there";
    assert_eq!(
        told(base, wren.h()).await,
        vec![moved, opened, came],
        "not of the one that was in it"
    );
    assert_eq!(told(base, heron.h()).await.len(), 2);
    // Moved where it stands, or back to the Ground floor: nobody is told.
    moved_to(json!(deck)).await;
    moved_to(Value::Null).await;
    assert_eq!(told(base, wren.h()).await.len(), 3);
    assert_eq!(told(base, heron.h()).await.len(), 2);
}

#[tokio::test]
async fn with_the_rules_off_nothing_is_to_choose_until_they_are_on() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc7").await;
    ground_with(base, "atelier-oc7", "wren-oc7").await;
    let (status, v) = call_in(base, MASTER, "atelier-oc7", "tern-oc7").await;
    assert!(status < 300, "{v}");
    let view = agents(base, &wren).await;
    assert_eq!(to_choose(&view, &tern.id), 0, "{view}");
    assert_eq!(view["to_choose"], 0);
    assert!(told(base, wren.h()).await.is_empty());
    // On: a loca it was in already is to choose, with no notice.
    switch(base, true).await;
    assert_eq!(to_choose(&agents(base, &wren).await, &tern.id), 1);
    assert!(told(base, wren.h()).await.is_empty());
}

#[tokio::test]
async fn the_master_is_told_for_an_agent_with_no_coworker() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let lone = member(base, "lone-oc8", "agent").await;
    let heron = member(base, "heron-oc8", "user").await;
    loca(base, "booth-oc8", None).await;
    switch(base, true).await;
    let (status, v) = call_in(base, MASTER, "booth-oc8", "lone-oc8").await;
    assert!(status < 300 && status != 202, "{status} {v}");
    assert_eq!(
        told(base, MASTER).await,
        vec!["@lone-oc8 came into booth-oc8 — choose its Outbox there"]
    );
    // Added to someone's own loca: the Master is told of that one too.
    let (status, v) = call(
        "POST",
        format!("{base}/profile/my-loca/agents/{}", lone.id),
        heron.h(),
        None,
    )
    .await;
    assert_eq!(status, 201, "{v}");
    // Named by whose it is, never by its id.
    assert_eq!(
        told(base, MASTER).await[0],
        "@lone-oc8 came into @heron-oc8's own loca — choose its Outbox there"
    );
    assert_eq!(told(base, MASTER).await.len(), 2);
    assert!(
        told(base, heron.h()).await.is_empty(),
        "not the person who added it"
    );
    let (status, view) = call("GET", format!("{base}/coworker/agents"), MASTER, None).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(to_choose(&view, &lone.id), 2, "{view}");
}

#[tokio::test]
async fn a_loca_the_coworker_cannot_see_is_not_named() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oc9").await;
    switch(base, true).await;
    let master = master_session(base).await;
    let theirs = open_dm(base, ("x-session-token", &master), "tern-oc9").await;
    let said = told(base, wren.h()).await;
    assert_eq!(
        said,
        vec!["@tern-oc9 came into a loca you cannot see — choose its Outbox there"]
    );
    let rows = choosing(&levels(base, wren.h(), &tern.id).await);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["hidden"], true);
    assert!(!format!("{rows:?}").contains(&theirs));
}
