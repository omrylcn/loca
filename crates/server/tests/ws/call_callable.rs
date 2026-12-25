//! Who "+ call" may offer: `GET /rooms/{id}/callable` runs the call's own checks for every
//! member without calling anyone. Names are invented per test.
use super::coworker_door::{read, suspend};
use super::coworker_rules::{
    agents, building, call, call_in, entry, floor, loca, make_coworker, member, on_floor, smaster,
    switch, MASTER,
};
use serde_json::{json, Value};

/// The callable answer for `room`, by the caller's header.
async fn callable(base: &str, who: (&str, &str), room: &str) -> (u16, Value) {
    call("GET", format!("{base}/rooms/{room}/callable"), who, None).await
}

/// The row of `name` in a callable answer.
fn row<'a>(rows: &'a Value, name: &str) -> &'a Value {
    rows.as_array()
        .and_then(|rows| rows.iter().find(|r| r["name"] == name))
        .unwrap_or_else(|| panic!("no row for {name}: {rows}"))
}

/// The names a callable answer marks callable, sorted.
fn callable_names(rows: &Value) -> Vec<String> {
    let mut names: Vec<String> = rows
        .as_array()
        .expect("a list")
        .iter()
        .filter(|r| r["callable"] == true)
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

/// The Building's İye, reserved: only its caretaker can be called in;
/// anyone else is marked with the refusal the call itself would give.
#[tokio::test]
async fn iye_offers_only_its_caretaker() {
    let b = building(&[
        ("LOCA_AGENT_ROOM", "iye".into()),
        ("RESERVED_LOCA", "iye".into()),
        ("LOCA_CARETAKERS", "loca-care".into()),
    ])
    .await;
    let base = b.base.as_str();
    member(base, "loca-care", "agent").await;
    member(base, "tern-cc1", "agent").await;
    member(base, "wren-cc1", "user").await;

    let (status, rows) = callable(base, MASTER, "iye").await;
    assert_eq!(status, 200, "{rows}");
    assert_eq!(callable_names(&rows), ["loca-care"], "{rows}");
    for name in ["tern-cc1", "wren-cc1"] {
        let refused = row(&rows, name);
        assert_eq!(refused["callable"], false, "{refused}");
        assert!(
            refused["why"].as_str().unwrap_or("").contains("reserved"),
            "{refused}"
        );
    }
    // And the list told the truth: the caretaker's call goes through, the
    // agent's is refused as the list said.
    assert_eq!(call_in(base, MASTER, "iye", "loca-care").await.0, 201);
    assert_eq!(call_in(base, MASTER, "iye", "tern-cc1").await.0, 403);
}

/// An ordinary loca offers everyone; a floor loca only its floor's people;
/// a seat already held is no call; nothing here is ever minted.
#[tokio::test]
async fn an_ordinary_loca_offers_everyone_and_a_floor_loca_its_floor() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let tern = member(base, "tern-cc2", "agent").await;
    member(base, "dove-cc2", "agent").await;
    member(base, "wren-cc2", "user").await;
    loca(base, "yard-cc2", None).await;
    let deck = floor(base, MASTER, "deck-cc2").await;
    loca(base, "cabin-cc2", Some(&deck)).await;
    assert_eq!(on_floor(base, MASTER, &deck, &tern).await.0, 200);

    let (status, rows) = callable(base, MASTER, "yard-cc2").await;
    assert_eq!(status, 200, "{rows}");
    assert_eq!(
        callable_names(&rows),
        ["dove-cc2", "tern-cc2", "wren-cc2"],
        "{rows}"
    );
    assert_eq!(row(&rows, "tern-cc2")["kind"], "agent");
    assert_eq!(row(&rows, "tern-cc2")["asks"], false);

    let (_, rows) = callable(base, MASTER, "cabin-cc2").await;
    assert_eq!(row(&rows, "tern-cc2")["callable"], true, "{rows}");
    let off = row(&rows, "dove-cc2");
    assert_eq!(off["callable"], false, "{off}");
    assert!(off["why"].as_str().unwrap_or("").contains("group"), "{off}");

    // Asking wrote nothing: the yard has no invite yet.
    let (_, invites) = call(
        "GET",
        format!("{base}/rooms/yard-cc2/invites"),
        MASTER,
        None,
    )
    .await;
    assert_eq!(invites, json!([]));
    assert_eq!(call_in(base, MASTER, "yard-cc2", "dove-cc2").await.0, 201);
    let (_, rows) = callable(base, MASTER, "yard-cc2").await;
    let seated = row(&rows, "dove-cc2");
    assert_eq!(seated["callable"], false, "{seated}");
    assert!(
        seated["why"].as_str().unwrap_or("").contains("seat"),
        "{seated}"
    );
}

/// A full loca: nobody more can be called, and each row says why.
#[tokio::test]
async fn a_full_loca_offers_nobody_and_says_why() {
    let b = building(&[("LOCA_CAPACITY", "2".into())]).await;
    let base = b.base.as_str();
    for (name, kind) in [
        ("tern-cc3", "agent"),
        ("dove-cc3", "agent"),
        ("heron-cc3", "agent"),
        ("wren-cc3", "user"),
    ] {
        member(base, name, kind).await;
    }
    loca(base, "booth-cc3", None).await;
    for name in ["tern-cc3", "dove-cc3"] {
        assert_eq!(call_in(base, MASTER, "booth-cc3", name).await.0, 201);
    }
    let (status, rows) = callable(base, MASTER, "booth-cc3").await;
    assert_eq!(status, 200, "{rows}");
    assert!(callable_names(&rows).is_empty(), "{rows}");
    for name in ["heron-cc3", "wren-cc3"] {
        let refused = row(&rows, name);
        assert!(
            refused["why"].as_str().unwrap_or("").contains("full"),
            "{refused}"
        );
    }
}

/// With the coworker rules on, a Smaster's call of somebody's agent into a
/// mentat room asks its coworker: the list says so and files nothing. The
/// Master's own call lets it in, so the Master's list does not ask.
#[tokio::test]
async fn a_call_the_coworker_rules_would_hold_is_marked_asks() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc4", "agent").await;
    let human = member(base, "wren-cc4", "user").await;
    let deputy = smaster(base, "kite-cc4").await;
    make_coworker(base, &agent, &human).await;
    let (status, made) = call(
        "POST",
        format!("{base}/rooms"),
        MASTER,
        Some(json!({ "name": "oracle-cc4", "mentat": { "topic": "tides and currents" } })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    switch(base, true).await;

    let (status, rows) = callable(base, deputy.h(), "oracle-cc4").await;
    assert_eq!(status, 200, "{rows}");
    let asks = row(&rows, "tern-cc4");
    assert_eq!(asks["callable"], true, "{asks}");
    assert_eq!(asks["asks"], true, "{asks}");
    assert_eq!(asks["waits_for"], "@wren-cc4", "{asks}");
    assert_eq!(
        row(&rows, "wren-cc4")["asks"],
        false,
        "a person is never asked for"
    );
    let view = agents(base, &human).await;
    assert_eq!(
        view["requests"],
        json!([]),
        "the list filed nothing: {view}"
    );

    let (_, rows) = callable(base, MASTER, "oracle-cc4").await;
    assert_eq!(row(&rows, "tern-cc4")["asks"], false, "{rows}");

    // The call itself does what the list said.
    let (status, asked) = call_in(base, deputy.h(), "oracle-cc4", "tern-cc4").await;
    assert_eq!(status, 202, "{asked}");
    assert_eq!(asked["waits_for"], "@wren-cc4", "{asked}");

    // The coworker hands the request on: calling again finds it waiting for
    // the Master, and so the list says.
    let id = asked["request"].as_str().unwrap();
    let (status, said) = entry(base, human.h(), id, "ask-master").await;
    assert!(status < 300, "{status} {said}");
    let (_, rows) = callable(base, deputy.h(), "oracle-cc4").await;
    assert_eq!(row(&rows, "tern-cc4")["waits_for"], "the Master", "{rows}");
    let (_, again) = call_in(base, deputy.h(), "oracle-cc4", "tern-cc4").await;
    assert_eq!(again["waits_for"], "the Master", "{again}");
}

/// An agent with no coworker of its own is asked for at the Master, and the
/// list says so: never "its coworker".
#[tokio::test]
async fn an_agent_with_no_coworker_asks_the_master() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc6", "agent").await;
    let deputy = smaster(base, "kite-cc6").await;
    let loft = floor(base, deputy.h(), "loft-cc6").await;
    loca(base, "attic-cc6", Some(&loft)).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &agent).await.0, 200);
    switch(base, true).await;
    let (status, rows) = callable(base, deputy.h(), "attic-cc6").await;
    assert_eq!(status, 200, "{rows}");
    let asks = row(&rows, "tern-cc6");
    assert_eq!(asks["asks"], true, "{asks}");
    assert_eq!(asks["waits_for"], "the Master", "{asks}");
    let (status, asked) = call_in(base, deputy.h(), "attic-cc6", "tern-cc6").await;
    assert_eq!(status, 202, "{asked}");
    assert_eq!(asked["waits_for"], "the Master", "{asked}");
    // The Master's own call asks nobody.
    let (_, rows) = callable(base, MASTER, "attic-cc6").await;
    let open = row(&rows, "tern-cc6");
    assert_eq!(
        (&open["asks"], &open["waits_for"]),
        (&json!(false), &Value::Null)
    );
}

/// A seat the coworker rules keep shut is callable: the call opens its door.
/// Once it is open, the seat is no call any more.
#[tokio::test]
async fn a_held_seat_whose_door_is_shut_is_callable_and_the_call_opens_it() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc7", "agent").await;
    let first = smaster(base, "kite-cc7").await;
    let second = member(base, "heron-cc7", "user").await;
    make_coworker(base, &agent, &first).await;
    let (status, made) = call(
        "POST",
        format!("{base}/rooms"),
        MASTER,
        Some(json!({ "name": "oracle-cc7", "mentat": { "topic": "winds and sails" } })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    switch(base, true).await;
    // Let in by its coworker's own call.
    let (status, said) = call_in(base, first.h(), "oracle-cc7", "tern-cc7").await;
    assert_eq!(status, 201, "{said}");
    assert_eq!(read(base, "oracle-cc7", agent.h()).await, 200);
    // Another coworker: the seat stays, and the first one's word ends.
    make_coworker(base, &agent, &second).await;
    assert!(read(base, "oracle-cc7", agent.h()).await >= 400, "shut");

    let (_, rows) = callable(base, MASTER, "oracle-cc7").await;
    let held = row(&rows, "tern-cc7");
    assert_eq!(held["seated"], true, "{held}");
    assert_eq!(held["callable"], true, "{held}");
    assert_eq!(held["asks"], false, "{held}");
    assert!(held["why"].is_null(), "{held}");
    let (status, said) = call_in(base, MASTER, "oracle-cc7", "tern-cc7").await;
    assert_eq!((status, &said["already"]), (200, &json!(true)), "{said}");
    assert_eq!(read(base, "oracle-cc7", agent.h()).await, 200, "open");

    let (_, rows) = callable(base, MASTER, "oracle-cc7").await;
    let open = row(&rows, "tern-cc7");
    assert_eq!(open["seated"], true, "{open}");
    assert_eq!(open["callable"], false, "{open}");
    assert!(
        open["why"].as_str().unwrap_or("").contains("seat"),
        "{open}"
    );
}

/// A suspended member is not callable, as its call is refused; resumed, it is.
#[tokio::test]
async fn a_suspended_member_is_not_callable() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let agent = member(base, "tern-cc8", "agent").await;
    loca(base, "yard-cc8", None).await;
    suspend(base, &agent, true).await;
    let (_, rows) = callable(base, MASTER, "yard-cc8").await;
    let away = row(&rows, "tern-cc8");
    assert_eq!(away["callable"], false, "{away}");
    assert!(away["why"].is_string(), "{away}");
    assert_eq!(call_in(base, MASTER, "yard-cc8", "tern-cc8").await.0, 404);
    suspend(base, &agent, false).await;
    let (_, rows) = callable(base, MASTER, "yard-cc8").await;
    assert_eq!(row(&rows, "tern-cc8")["callable"], true, "{rows}");
}

/// Only a rank asks: a member's own session is refused, as the call is.
#[tokio::test]
async fn only_a_rank_reads_who_is_callable() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let wren = member(base, "wren-cc5", "user").await;
    loca(base, "yard-cc5", None).await;
    let (status, _) = callable(base, wren.h(), "yard-cc5").await;
    assert!(matches!(status, 401 | 403), "{status}");
}
