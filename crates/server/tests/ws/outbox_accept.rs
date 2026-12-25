//! The Outbox level an entry request's Accept carries: it holds before the
//! agent is let in, for every loca the accept opens to it (paused there or
//! not, chosen before or not), it is its approver's own word from their own
//! session, and an accept whose level or seat cannot be written changes
//! nothing; one that gave the floor and not the seat keeps the level, for the
//! agent is on the floor. Names are invented per test.
use super::coworker_door::say;
use super::coworker_rules::{
    agents, building, call, call_in, entry, floor, invite_names, loca, make_coworker,
    master_session, member, on_floor, smaster, switch, Building, Who, MASTER,
};
use super::outbox_choose::{accept_with, choosing, levels, pair, rows_in, told};
use super::*;
use serde_json::json;

/// `agent`'s row for `room` as `who` reads it.
async fn level_of(base: &str, who: (&str, &str), agent: &Who, room: &str) -> Value {
    levels(base, who, &agent.id).await["locas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["loca"] == room)
        .cloned()
        .unwrap_or(Value::Null)
}

async fn set_level(base: &str, who: &Who, agent: &Who, room: &str, level: &str) -> (u16, Value) {
    call(
        "PUT",
        format!("{base}/coworker/agents/{}/outbox/locas/{room}", agent.id),
        who.h(),
        Some(json!({ "level": level })),
    )
    .await
}

/// `who` calls `name` into `room`: the entry request that waits.
async fn asked(base: &str, who: &Who, room: &str, name: &str) -> String {
    let (status, said) = call_in(base, who.h(), room, name).await;
    assert_eq!(status, 202, "a request waits: {said}");
    said["request"].as_str().unwrap().to_string()
}

/// The ids of the requests waiting for `who`.
async fn waiting(base: &str, who: &Who) -> Vec<String> {
    agents(base, who).await["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect()
}

/// Run `sql` on the server's database, as a disk that refuses a write.
fn on_disk(b: &Building, sql: &str) {
    let conn = rusqlite::Connection::open(b.db()).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    conn.execute_batch(sql).unwrap();
}

/// On the Ground floor: a former coworker let the agent in, so with a new
/// one it is paused there. The call asks the new coworker, whose Accept with
/// `me` holds its first word, though the former one chose `free` there.
#[tokio::test]
async fn an_accept_holds_a_paused_agent_by_its_level_from_the_first_word() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, heron) = pair(base, "oa1").await;
    let wren = member(base, "finch-oa1", "user").await;
    let deputy = smaster(base, "kite-oa1").await;
    for room in ["atelier-oa1", "studio-oa1"] {
        loca(base, room, None).await;
    }
    switch(base, true).await;
    for room in ["atelier-oa1", "studio-oa1"] {
        let id = asked(base, &deputy, room, "tern-oa1").await;
        assert_eq!(entry(base, heron.h(), &id, "accept").await.0, 200);
    }
    let (status, v) = set_level(base, &heron, &tern, "atelier-oa1", "free").await;
    assert_eq!(status, 200, "{v}");
    make_coworker(base, &tern, &wren).await;
    let (status, _) = say(base, "atelier-oa1", tern.h(), "tern-oa1", "paused").await;
    assert!(status >= 400, "paused: {status}");
    // Paused in both, it is in neither: nothing is to choose.
    assert!(choosing(&levels(base, wren.h(), &tern.id).await).is_empty());

    for room in ["atelier-oa1", "studio-oa1"] {
        let id = asked(base, &deputy, room, "tern-oa1").await;
        let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
        assert_eq!(status, 200, "{room}: {v}");
        assert_eq!(
            level_of(base, wren.h(), &tern, room).await["level"],
            "me",
            "{room}"
        );
        let (status, v) = say(base, room, tern.h(), "tern-oa1", "the first word").await;
        assert_eq!(status, 202, "{room}: it waits for its coworker: {v}");
    }
    assert!(
        told(base, wren.h()).await.is_empty(),
        "chosen: nothing asks"
    );
}

/// On a floor its coworker is not on, the agent is paused in every loca; the
/// Accept opens them all, and the level holds in each.
#[tokio::test]
async fn an_accept_holds_an_agent_paused_on_a_floor_in_each_of_its_locas() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa2").await;
    let deputy = smaster(base, "kite-oa2").await;
    let loft = floor(base, deputy.h(), "Loft oa2").await;
    for room in ["east-oa2", "west-oa2"] {
        loca(base, room, Some(&loft)).await;
    }
    assert_eq!(on_floor(base, deputy.h(), &loft, &tern).await.0, 200);
    switch(base, true).await;
    let (status, _) = say(base, "east-oa2", tern.h(), "tern-oa2", "paused").await;
    assert!(status >= 400, "paused: {status}");

    let id = asked(base, &deputy, "east-oa2", "tern-oa2").await;
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
    for room in ["east-oa2", "west-oa2"] {
        let (status, v) = say(base, room, tern.h(), "tern-oa2", "the first word").await;
        assert_eq!(status, 202, "{room}: {v}");
    }
    assert!(told(base, wren.h()).await.is_empty());
}

/// A pause that a call or an accept lifts brings the agent in: with no level
/// chosen, its coworker is told as for any entry.
#[tokio::test]
async fn a_lifted_pause_tells_the_coworker_as_an_entry_does() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, heron) = pair(base, "oa3").await;
    let wren = member(base, "finch-oa3", "user").await;
    let deputy = smaster(base, "kite-oa3").await;
    let loft = floor(base, deputy.h(), "Loft oa3").await;
    for room in ["east-oa3", "west-oa3"] {
        loca(base, room, Some(&loft)).await;
    }
    loca(base, "atelier-oa3", None).await;
    assert_eq!(on_floor(base, deputy.h(), &loft, &tern).await.0, 200);
    switch(base, true).await;
    let id = asked(base, &deputy, "atelier-oa3", "tern-oa3").await;
    assert_eq!(entry(base, heron.h(), &id, "accept").await.0, 200);
    let (status, v) = call_in(base, MASTER, "atelier-oa3", "finch-oa3").await;
    assert!(status < 300, "{v}");
    make_coworker(base, &tern, &wren).await;
    assert!(told(base, wren.h()).await.is_empty());

    // The Master calls it where its coworker sits: a grant, no request.
    let (status, v) = call_in(base, MASTER, "atelier-oa3", "tern-oa3").await;
    assert!(status < 300 && status != 202, "{status} {v}");
    let ground = "@tern-oa3 came into atelier-oa3 — choose its Outbox there";
    assert_eq!(told(base, wren.h()).await, vec![ground]);
    let id = asked(base, &deputy, "west-oa3", "tern-oa3").await;
    assert_eq!(entry(base, wren.h(), &id, "accept").await.0, 200);
    assert_eq!(
        told(base, wren.h()).await,
        vec![
            "@tern-oa3 came into 2 locas on the floor Loft oa3 — choose its Outbox there",
            ground
        ]
    );
}

/// The level was not written: the answer is an error, the request waits
/// again and the agent is seated nowhere. The same accept goes through once
/// the disk takes it.
#[tokio::test]
async fn an_accept_whose_level_is_not_written_seats_nobody_and_waits() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa4").await;
    let deputy = smaster(base, "kite-oa4").await;
    loca(base, "atelier-oa4", None).await;
    switch(base, true).await;
    let id = asked(base, &deputy, "atelier-oa4", "tern-oa4").await;
    on_disk(
        &b,
        "CREATE TRIGGER no_level BEFORE INSERT ON outbox_loca_levels
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    );
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 503, "{v}");
    assert_eq!(waiting(base, &wren).await, vec![id.clone()]);
    assert!(!invite_names(base, "atelier-oa4")
        .await
        .contains(&"tern-oa4".to_string()));
    assert!(level_of(base, wren.h(), &tern, "atelier-oa4")
        .await
        .is_null());

    on_disk(&b, "DROP TRIGGER no_level");
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = say(base, "atelier-oa4", tern.h(), "tern-oa4", "hello").await;
    assert_eq!(status, 202, "{v}");
}

/// The level was written and the seat was not: the request waits, and what
/// the level replaced holds as it did.
#[tokio::test]
async fn an_accept_that_seats_nobody_leaves_the_levels_as_they_were() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa5").await;
    let deputy = smaster(base, "kite-oa5").await;
    for room in ["atelier-oa5", "studio-oa5"] {
        loca(base, room, None).await;
        let (status, v) = call_in(base, MASTER, room, "wren-oa5").await;
        assert!(status < 300, "{v}");
    }
    switch(base, true).await;
    let (status, v) = set_level(base, &wren, &tern, "atelier-oa5", "free").await;
    assert_eq!(status, 200, "{v}");
    let before = level_of(base, wren.h(), &tern, "atelier-oa5").await;
    assert_eq!(before["level"], "free");
    let first = asked(base, &deputy, "atelier-oa5", "tern-oa5").await;
    let second = asked(base, &deputy, "studio-oa5", "tern-oa5").await;
    on_disk(
        &b,
        "CREATE TRIGGER no_seat BEFORE INSERT ON invites
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    );
    for id in [&first, &second] {
        let (status, v) = accept_with(base, wren.h(), id, json!({ "outbox": "me" })).await;
        assert_eq!(status, 503, "{v}");
    }
    let mut still = waiting(base, &wren).await;
    still.sort();
    let mut both = vec![first.clone(), second.clone()];
    both.sort();
    assert_eq!(still, both);
    assert_eq!(level_of(base, wren.h(), &tern, "atelier-oa5").await, before);
    assert!(level_of(base, wren.h(), &tern, "studio-oa5")
        .await
        .is_null());
    on_disk(&b, "DROP TRIGGER no_seat");
    let (status, v) = accept_with(base, wren.h(), &first, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "over the older level: {v}");
    assert_eq!(
        level_of(base, wren.h(), &tern, "atelier-oa5").await["level"],
        "me"
    );
}

/// A call onto a floor its coworker is not on: the Accept puts both on the
/// floor, then seats the agent in the called loca. The seat refused after the
/// floor was given, the agent speaks in the floor's locas already, so the
/// level stays with it there, and the request waits for the seat.
#[tokio::test]
async fn a_floor_given_without_the_seat_keeps_the_level_chosen() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa8").await;
    let deputy = smaster(base, "kite-oa8").await;
    let loft = floor(base, deputy.h(), "Loft oa8").await;
    for room in ["east-oa8", "west-oa8"] {
        loca(base, room, Some(&loft)).await;
    }
    assert_eq!(on_floor(base, deputy.h(), &loft, &tern).await.0, 200);
    switch(base, true).await;
    let id = asked(base, &deputy, "east-oa8", "tern-oa8").await;
    let (status, _) = say(base, "west-oa8", tern.h(), "tern-oa8", "paused").await;
    assert!(status >= 400, "paused: {status}");
    on_disk(
        &b,
        "CREATE TRIGGER no_seat BEFORE INSERT ON invites
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    );
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 503, "{v}");
    assert_eq!(waiting(base, &wren).await, vec![id.clone()]);
    for room in ["east-oa8", "west-oa8"] {
        assert_eq!(
            level_of(base, wren.h(), &tern, room).await["level"],
            "me",
            "{room}"
        );
        let (status, v) = say(base, room, tern.h(), "tern-oa8", "the first word").await;
        assert_eq!(status, 202, "{room}: never sent unheld: {v}");
    }
    // On the floor already, an accept that fails again gave it nothing: the
    // level it carried goes back to the one that held.
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "free" })).await;
    assert_eq!(status, 503, "{v}");
    for room in ["east-oa8", "west-oa8"] {
        let level = level_of(base, wren.h(), &tern, room).await;
        assert_eq!(level["level"], "me", "{room}");
    }
    on_disk(&b, "DROP TRIGGER no_seat");
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
}

/// The floor itself not written, nobody is on it: each of its locas keeps the
/// level it had, and the request waits.
#[tokio::test]
async fn a_floor_not_given_leaves_the_levels_as_they_were() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa9").await;
    let deputy = smaster(base, "kite-oa9").await;
    let loft = floor(base, deputy.h(), "Loft oa9").await;
    for room in ["east-oa9", "west-oa9"] {
        loca(base, room, Some(&loft)).await;
    }
    assert_eq!(on_floor(base, deputy.h(), &loft, &tern).await.0, 200);
    switch(base, true).await;
    let id = asked(base, &deputy, "east-oa9", "tern-oa9").await;
    on_disk(
        &b,
        "CREATE TRIGGER no_floor BEFORE INSERT ON group_members
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    );
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 503, "{v}");
    assert_eq!(waiting(base, &wren).await, vec![id.clone()]);
    // Paused there, the agent's locas are not listed: read what is stored.
    for room in ["east-oa9", "west-oa9"] {
        assert_eq!(rows_in(&b, "outbox_loca_levels", room), 0, "{room}");
    }
    on_disk(&b, "DROP TRIGGER no_floor");
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        level_of(base, wren.h(), &tern, "west-oa9").await["level"],
        "me"
    );
}

/// A level is its approver's alone, from their own person session: not the
/// Master's who answers in the coworker's place, nor a key's; refused,
/// nothing is accepted. Without a level each accepts as before.
#[tokio::test]
async fn a_level_at_an_accept_is_its_approvers_own_word() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa6").await;
    let lone = member(base, "lone-oa6", "agent").await;
    let deputy = smaster(base, "kite-oa6").await;
    let loft = floor(base, deputy.h(), "Loft oa6").await;
    loca(base, "atelier-oa6", None).await;
    loca(base, "east-oa6", Some(&loft)).await;
    switch(base, true).await;
    let master = master_session(base).await;
    let master = ("x-session-token", master.as_str());
    let me = || json!({ "outbox": "me" });

    let id = asked(base, &deputy, "atelier-oa6", "tern-oa6").await;
    assert_eq!(entry(base, deputy.h(), &id, "ask-master").await.0, 200);
    for (who, why) in [
        (master, "the Master in the coworker's place"),
        (MASTER, "the root key"),
        (("x-room-token", wren.key.as_str()), "the coworker's key"),
        (tern.h(), "the agent"),
    ] {
        let (status, v) = accept_with(base, who, &id, me()).await;
        assert_eq!(status, 403, "{why}: {v}");
    }
    assert_eq!(accept_with(base, deputy.h(), &id, me()).await.0, 404);
    assert_eq!(waiting(base, &wren).await, vec![id.clone()]);
    assert!(!invite_names(base, "atelier-oa6")
        .await
        .contains(&"tern-oa6".to_string()));
    assert!(level_of(base, wren.h(), &tern, "atelier-oa6")
        .await
        .is_null());
    assert_eq!(entry(base, MASTER, &id, "accept").await.0, 200);

    // An agent with no coworker: the Master is its approver, by a session.
    let (status, said) = on_floor(base, deputy.h(), &loft, &lone).await;
    assert_eq!(status, 202, "{said}");
    let id = said["request"].as_str().unwrap().to_string();
    let (status, v) = accept_with(base, MASTER, &id, me()).await;
    assert_eq!(status, 403, "a key is no person's session: {v}");
    let (status, v) = accept_with(base, master, &id, me()).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        level_of(base, master, &lone, "east-oa6").await["level"],
        "me"
    );
}

/// The levels a request offers are the ones its Accept takes; none while
/// the viewer is not the approver, and with the rules off an Accept with a
/// level accepts nothing.
#[tokio::test]
async fn a_request_offers_only_the_levels_its_accept_takes() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (_tern, wren) = pair(base, "oa7").await;
    let deputy = smaster(base, "kite-oa7").await;
    loca(base, "atelier-oa7", None).await;
    switch(base, true).await;
    let id = asked(base, &deputy, "atelier-oa7", "tern-oa7").await;
    let offered = async |who: &Who| agents(base, who).await["requests"][0].clone();
    let mine = offered(&wren).await;
    assert_eq!(
        (&mine["can_choose_outbox"], &mine["outbox_levels"]),
        (&json!(true), &json!(["free", "me", "advise"]))
    );
    let theirs = offered(&deputy).await;
    assert_eq!(
        (&theirs["can_choose_outbox"], &theirs["outbox_levels"]),
        (&json!(false), &json!([])),
        "its asker chooses nothing"
    );
    let (status, v) = call(
        "PUT",
        format!("{base}/building/outbox"),
        MASTER,
        Some(json!({ "least_policy": "outside" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        offered(&wren).await["outbox_levels"],
        json!(["me", "advise"])
    );
    switch(base, false).await;
    let (status, v) = accept_with(base, wren.h(), &id, json!({ "outbox": "me" })).await;
    assert!(status == 404 || status == 409, "{status} {v}");
    assert!(!invite_names(base, "atelier-oa7")
        .await
        .contains(&"tern-oa7".to_string()));
}

/// Two Accepts of one request with different levels, at once: one wins, and
/// the level is the winner's.
#[tokio::test]
async fn of_two_accepts_at_once_the_level_is_the_winners() {
    let b = building(&[]).await;
    let base = b.base.as_str();
    let (tern, wren) = pair(base, "oa8").await;
    let deputy = smaster(base, "kite-oa8").await;
    switch(base, true).await;
    for round in 0..5 {
        let room = format!("atelier-oa8-{round}");
        loca(base, &room, None).await;
        let id = asked(base, &deputy, &room, "tern-oa8").await;
        let (me, free) = tokio::join!(
            accept_with(base, wren.h(), &id, json!({ "outbox": "me" })),
            accept_with(base, wren.h(), &id, json!({ "outbox": "free" })),
        );
        let level = match (me.0, free.0) {
            (200, 404) => "me",
            (404, 200) => "free",
            other => panic!("one wins: {other:?} {me:?} {free:?}"),
        };
        assert_eq!(level_of(base, wren.h(), &tern, &room).await["level"], level);
    }
}
