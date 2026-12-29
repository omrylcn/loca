//! Leaderboards: the loca's Operator, the Master and Smasters define and change them; whoever the rules let take part
//! submits attempts that enter the table at once, ranked by the board's metrics; a submitter withdraws their own.

use super::lead_tasks::{answer, Loca, Seat, ROOT};
use super::routines::{principal_named, seat_person, with, As};
use super::*;

fn boards_url(loca: &Loca) -> String {
    format!("{}/rooms/proj/leaderboards", loca.base)
}

async fn define(loca: &Loca, who: As<'_>, body: Value) -> (u16, Value) {
    answer(with(&who, loca.client.post(boards_url(loca)).json(&body))).await
}

async fn edit(loca: &Loca, who: As<'_>, id: u64, body: Value) -> (u16, Value) {
    let url = format!("{}/{id}", boards_url(loca));
    answer(with(&who, loca.client.patch(url).json(&body))).await
}

async fn remove(loca: &Loca, who: As<'_>, id: u64) -> (u16, Value) {
    let url = format!("{}/{id}", boards_url(loca));
    answer(with(&who, loca.client.delete(url))).await
}

async fn list(loca: &Loca, who: As<'_>) -> (u16, Value) {
    answer(with(&who, loca.client.get(boards_url(loca)))).await
}

async fn read(loca: &Loca, who: As<'_>, id: u64) -> (u16, Value) {
    let url = format!("{}/{id}", boards_url(loca));
    answer(with(&who, loca.client.get(url))).await
}

async fn submit(loca: &Loca, who: As<'_>, id: u64, values: Value) -> (u16, Value) {
    let url = format!("{}/{id}/attempts", boards_url(loca));
    let body = serde_json::json!({ "values": values, "note": "cargo test -q" });
    answer(with(&who, loca.client.post(url).json(&body))).await
}

async fn withdraw(loca: &Loca, who: As<'_>, id: u64, attempt: u64) -> (u16, Value) {
    let url = format!("{}/{id}/attempts/{attempt}", boards_url(loca));
    answer(with(&who, loca.client.delete(url))).await
}

/// Accuracy (higher is better, in %) ranks; runtime (lower is better)
/// breaks a tie.
fn accuracy_board(title: &str) -> Value {
    serde_json::json!({
        "title": title,
        "description": "Fund return calculation against the reference set.",
        "metrics": [
            {"name": "accuracy", "unit": "%", "better": "higher"},
            {"name": "runtime", "unit": "ms", "better": "lower"},
        ],
    })
}

/// A Building with `proj`, Leaderboard on, an appointed Operator, a Lead
/// (an agent), another agent, a member and a Smaster; and someone admitted
/// to the Building with no seat in `proj`.
struct Cast {
    loca: Loca,
    operator: Seat,
    lead: Seat,
    agent: Seat,
    member: Seat,
    smaster: String,
    lead_id: String,
    agent_id: String,
    member_id: String,
    outsider_id: String,
}

async fn cast() -> Cast {
    let loca = Loca::open().await;
    let (status, v) = answer(
        loca.client
            .put(format!("{}/rooms/proj/extensions/leaderboard", loca.base))
            .header("x-admin-token", ROOT),
    )
    .await;
    assert_eq!(status, 200, "turn Leaderboard on: {v}");
    let operator = seat_person(&loca, "board-oper").await;
    let member = seat_person(&loca, "board-member").await;
    let lead = loca.seat("board-lead").await;
    let agent = loca.seat("board-agent").await;
    loca.name_lead("board-lead").await;
    let operator_id = principal_named(&loca, "board-oper").await;
    let (status, v) = answer(
        loca.client
            .delete(format!("{}/rooms/proj/operators", loca.base))
            .header("x-admin-token", ROOT),
    )
    .await;
    assert!(status < 300, "clear the operator: {status} {v}");
    let (status, v) = answer(
        loca.client
            .post(format!("{}/rooms/proj/operators", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({ "principal_id": operator_id })),
    )
    .await;
    assert!(status < 300, "appoint the operator: {status} {v}");
    let (status, v) = answer(
        loca.client
            .post(format!("{}/members", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({ "name": "board-outsider", "kind": "user" })),
    )
    .await;
    assert!(status < 300, "admit the outsider: {status} {v}");
    let (status, v) = answer(
        loca.client
            .post(format!("{}/smasters", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({ "name": "board-deputy" })),
    )
    .await;
    assert!(status < 300, "mint a Smaster: {status} {v}");
    let smaster = v["token"].as_str().unwrap().to_string();
    Cast {
        lead_id: loca.principal_of(&lead).await,
        agent_id: loca.principal_of(&agent).await,
        member_id: principal_named(&loca, "board-member").await,
        outsider_id: principal_named(&loca, "board-outsider").await,
        loca,
        operator,
        lead,
        agent,
        member,
        smaster,
    }
}

fn id_of(board: &Value) -> u64 {
    board["id"].as_u64().unwrap()
}

/// The table as (rank, principal, first value, attempts).
fn table(board: &Value) -> Vec<(u64, String, f64, u64)> {
    board["standings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["rank"].as_u64().unwrap(),
                s["best"]["by"].as_str().unwrap().to_string(),
                s["best"]["values"][0].as_f64().unwrap(),
                s["attempts"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_operator_and_the_ranks_define_boards_and_the_lead_and_members_only_read_them() {
    let c = cast().await;
    let loca = &c.loca;

    // The Lead declares tasks, not leaderboards; a member neither.
    for who in [As::Seat(&c.lead), As::Seat(&c.member)] {
        let (status, v) = define(loca, who, accuracy_board("Returns")).await;
        assert_eq!(status, 403, "{v}");
    }
    let (status, by_operator) =
        define(loca, As::Seat(&c.operator), accuracy_board("Returns")).await;
    assert_eq!(status, 201, "{by_operator}");
    assert_eq!(by_operator["created_by"], "board-oper");
    assert_eq!(by_operator["open"], true);
    assert_eq!(by_operator["takers"], "everyone");
    assert_eq!(by_operator["metrics"][1]["better"], "lower");
    assert_eq!(by_operator["standings"], serde_json::json!([]));
    assert_eq!(
        define(loca, As::Master, accuracy_board("Parser")).await.0,
        201
    );
    assert_eq!(
        define(loca, As::Key(&c.smaster), accuracy_board("Cache"))
            .await
            .0,
        201
    );

    // Everyone seated reads them, and is told who may change them.
    let (status, seen) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(status, 200, "{seen}");
    let titles: Vec<&str> = seen["leaderboards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Returns", "Parser", "Cache"]);
    assert_eq!(seen["can_manage"], false);
    assert_eq!(seen["leaderboards"][0]["can_take"], true);
    assert_eq!(list(loca, As::Seat(&c.lead)).await.1["can_manage"], false);
    assert_eq!(
        list(loca, As::Seat(&c.operator)).await.1["can_manage"],
        true
    );

    // Changing, closing and deleting are theirs too, and only theirs; a
    // caller who may not learns nothing of which ids exist.
    let id = id_of(&by_operator);
    for who in [As::Seat(&c.lead), As::Seat(&c.member)] {
        assert_eq!(
            edit(loca, who, id, serde_json::json!({"open": false}))
                .await
                .0,
            403
        );
    }
    assert_eq!(remove(loca, As::Seat(&c.member), id).await.0, 403);
    let absent = serde_json::json!({"open": false});
    assert_eq!(
        edit(loca, As::Seat(&c.member), id + 100, absent.clone())
            .await
            .0,
        403
    );
    assert_eq!(
        edit(loca, As::Seat(&c.operator), id + 100, absent).await.0,
        404
    );
    let (status, closed) = edit(
        loca,
        As::Key(&c.smaster),
        id,
        serde_json::json!({"open": false, "title": "Fund returns", "attempt_limit": 3}),
    )
    .await;
    assert_eq!(status, 200, "{closed}");
    assert_eq!(closed["open"], false);
    assert_eq!(closed["title"], "Fund returns");
    assert_eq!(closed["attempt_limit"], 3);
    assert_eq!(closed["can_take"], false, "a closed board takes nothing");
    assert!(closed["rev"].as_u64().unwrap() > by_operator["rev"].as_u64().unwrap());
}

#[tokio::test]
async fn the_rules_are_checked_and_named_takers_hold_a_seat() {
    let c = cast().await;
    let loca = &c.loca;
    let refused = |body: Value| define(loca, As::Master, body);
    let metric = |better: &str| serde_json::json!({"name": "score", "better": better});
    for (field, value) in [
        ("title", serde_json::json!("   ")),
        ("title", serde_json::json!("two\nlines")),
        ("title", serde_json::json!("x".repeat(81))),
        ("description", serde_json::json!("x".repeat(501))),
        ("metrics", serde_json::json!([])),
        ("metrics", Value::Array(vec![metric("higher"); 6])),
        (
            "metrics",
            serde_json::json!([metric("higher"), metric("lower")]),
        ),
        (
            "metrics",
            serde_json::json!([{"name": "x".repeat(41), "better": "higher"}]),
        ),
        (
            "metrics",
            serde_json::json!([{"name": "a", "unit": "x".repeat(13), "better": "higher"}]),
        ),
        ("attempt_limit", serde_json::json!(1001)),
    ] {
        let mut body = accuracy_board("Returns");
        body[field] = value;
        let (status, v) = refused(body).await;
        assert_eq!(status, 400, "{field}: {v}");
    }
    let mut sideways = accuracy_board("Returns");
    sideways["metrics"][0]["better"] = serde_json::json!("sideways");
    assert_eq!(refused(sideways).await.0, 422);

    // Named takers sit in the loca: someone only admitted to the Building
    // does not, nor does a name that is nobody; a list is not empty.
    for named in [
        serde_json::json!([c.outsider_id]),
        serde_json::json!(["pr_nobody"]),
        serde_json::json!([]),
    ] {
        let mut body = accuracy_board("Returns");
        body["takers"] = serde_json::json!("named");
        body["named"] = named.clone();
        let (status, v) = refused(body).await;
        assert_eq!(status, 400, "{named}: {v}");
        let said = v.as_str().unwrap();
        assert!(!said.contains("pr_"), "a name, never an id: {said}");
        let outsider = named == serde_json::json!([c.outsider_id]);
        assert_eq!(said.contains("board-outsider"), outsider, "{said}");
    }
    let mut body = accuracy_board("Returns");
    body["takers"] = serde_json::json!("named");
    body["named"] = serde_json::json!([c.member_id, c.member_id, c.agent_id]);
    let (status, v) = refused(body).await;
    assert_eq!(status, 201, "{v}");
    assert_eq!(v["named"], serde_json::json!([c.member_id, c.agent_id]));
    // Named members are listed by name for whoever reads the boards.
    let people = list(loca, As::Seat(&c.member)).await.1["people"].clone();
    assert!(
        people
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "board-agent"),
        "{people}"
    );
    assert!(
        list(loca, As::Master).await.1["leaderboards"]
            .as_array()
            .unwrap()
            .len()
            == 1
    );
}

#[tokio::test]
async fn attempts_enter_at_once_ranked_by_the_metrics_and_reach_the_open_page() {
    let c = cast().await;
    let loca = &c.loca;
    let mut page = super::routine_flow::socket(loca, &c.member, "board-member", "&type=user").await;
    wait_for(&mut page, |v| v["t"] == "history").await;
    let (_, board) = define(loca, As::Seat(&c.operator), accuracy_board("Returns")).await;
    let id = id_of(&board);
    let frame = wait_for(&mut page, |v| v["t"] == "leaderboard").await;
    assert_eq!(frame["leaderboard"]["id"], id);
    assert!(
        frame["leaderboard"].get("can_take").is_none(),
        "a frame for everyone says nothing of one reader's rights: {frame}"
    );

    // Each submitter writes their own values; nobody approves them.
    let (status, v) = submit(
        loca,
        As::Seat(&c.member),
        id,
        serde_json::json!([91.0, 400]),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    assert_eq!(table(&v), [(1, c.member_id.clone(), 91.0, 1)]);
    let frame = wait_for(&mut page, |v| v["t"] == "leaderboard").await;
    assert_eq!(
        table(&frame["leaderboard"]),
        [(1, c.member_id.clone(), 91.0, 1)]
    );
    let (status, v) = submit(loca, As::Seat(&c.agent), id, serde_json::json!([95.5, 900])).await;
    assert_eq!(status, 201, "{v}");
    // A tie on accuracy goes to the faster run.
    let (status, v) = submit(loca, As::Seat(&c.lead), id, serde_json::json!([95.5, 300])).await;
    assert_eq!(status, 201, "{v}");
    // A worse attempt of the member does not lower their place.
    let (status, v) = submit(loca, As::Seat(&c.member), id, serde_json::json!([60, 10])).await;
    assert_eq!(status, 201, "{v}");
    assert_eq!(
        table(&v),
        [
            (1, c.lead_id.clone(), 95.5, 1),
            (2, c.agent_id.clone(), 95.5, 1),
            (3, c.member_id.clone(), 91.0, 2),
        ]
    );
    assert_eq!(v["standings"][0]["best"]["name"], "board-lead");
    assert_eq!(v["standings"][0]["best"]["kind"], "agent");

    // The board with every attempt, newest first, each with its note, which
    // the table and the list leave out; and who is asking.
    assert!(v["standings"][0]["best"].get("note").is_none(), "{v}");
    let (status, full) = read(loca, As::Seat(&c.member), id).await;
    assert_eq!(status, 200, "{full}");
    assert_eq!(full["attempts"][0]["note"], "cargo test -q");
    assert_eq!(full["you"], serde_json::json!(c.member_id));
    let master = read(loca, As::Master, id).await.1["you"].clone();
    assert!(master.is_string() && master != full["you"], "{master}");
    let values: Vec<f64> = full["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["values"][0].as_f64().unwrap())
        .collect();
    assert_eq!(values, [60.0, 95.5, 95.5, 91.0]);
    assert!(list(loca, As::Seat(&c.member)).await.1["leaderboards"][0]
        .get("attempts")
        .is_none());

    // One value per metric, each a number; the note is bounded.
    for values in [serde_json::json!([1]), serde_json::json!([1, 2, 3])] {
        let (status, v) = submit(loca, As::Seat(&c.member), id, values).await;
        assert_eq!(status, 400, "{v}");
    }
    let url = format!("{}/{id}/attempts", boards_url(loca));
    let long = serde_json::json!({"values": [1, 2], "note": "x".repeat(501)});
    let (status, _) = answer(c.member.on(loca.client.post(url.clone()).json(&long))).await;
    assert_eq!(status, 400);
    let text = serde_json::json!({"values": ["ninety", 2]});
    let (status, _) = answer(c.member.on(loca.client.post(url).json(&text))).await;
    assert_eq!(status, 422);
    assert_eq!(
        submit(
            loca,
            As::Seat(&c.member),
            id + 100,
            serde_json::json!([1, 2])
        )
        .await
        .0,
        404
    );
}

#[tokio::test]
async fn the_rules_decide_who_takes_part_how_often_and_while_it_is_open() {
    let c = cast().await;
    let loca = &c.loca;
    let two = serde_json::json!([90, 100]);

    // Agents only: a person is refused, and told so on the list.
    let mut agents = accuracy_board("Agents only");
    agents["takers"] = serde_json::json!("agents");
    let id = id_of(&define(loca, As::Master, agents).await.1);
    let (status, v) = submit(loca, As::Seat(&c.member), id, two.clone()).await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(
        list(loca, As::Seat(&c.member)).await.1["leaderboards"][0]["can_take"],
        false
    );
    assert_eq!(
        submit(loca, As::Seat(&c.agent), id, two.clone()).await.0,
        201
    );

    // People only: an agent is refused.
    let mut people = accuracy_board("People only");
    people["takers"] = serde_json::json!("people");
    let id = id_of(&define(loca, As::Master, people).await.1);
    assert_eq!(
        submit(loca, As::Seat(&c.agent), id, two.clone()).await.0,
        403
    );
    assert_eq!(
        submit(loca, As::Seat(&c.member), id, two.clone()).await.0,
        201
    );

    // Named members only, at most two attempts each.
    let mut named = accuracy_board("Named");
    named["takers"] = serde_json::json!("named");
    named["named"] = serde_json::json!([c.agent_id]);
    named["attempt_limit"] = serde_json::json!(2);
    let id = id_of(&define(loca, As::Master, named).await.1);
    assert_eq!(
        submit(loca, As::Seat(&c.lead), id, two.clone()).await.0,
        403
    );
    for _ in 0..2 {
        assert_eq!(
            submit(loca, As::Seat(&c.agent), id, two.clone()).await.0,
            201
        );
    }
    let (status, v) = submit(loca, As::Seat(&c.agent), id, two.clone()).await;
    assert_eq!(status, 409, "{v}");
    assert!(v.as_str().unwrap().contains("limit of 2"), "{v}");
    // A lifted limit takes it again; a closed board takes nothing.
    let lifted = edit(
        loca,
        As::Master,
        id,
        serde_json::json!({"attempt_limit": 0}),
    )
    .await;
    assert_eq!(lifted.0, 200, "{}", lifted.1);
    assert!(lifted.1.get("attempt_limit").is_none(), "{}", lifted.1);
    assert_eq!(
        submit(loca, As::Seat(&c.agent), id, two.clone()).await.0,
        201
    );
    edit(loca, As::Master, id, serde_json::json!({"open": false})).await;
    let (status, v) = submit(loca, As::Seat(&c.agent), id, two.clone()).await;
    assert_eq!(status, 409, "{v}");
    assert!(v.as_str().unwrap().contains("closed"), "{v}");
    edit(loca, As::Master, id, serde_json::json!({"open": true})).await;
    assert_eq!(submit(loca, As::Seat(&c.agent), id, two).await.0, 201);
}

#[tokio::test]
async fn a_submitter_withdraws_their_own_and_those_who_manage_remove_any() {
    let c = cast().await;
    let loca = &c.loca;
    let id = id_of(&define(loca, As::Master, accuracy_board("Returns")).await.1);
    let (_, v) = submit(loca, As::Seat(&c.member), id, serde_json::json!([80, 1])).await;
    let mine = v["standings"][0]["best"]["id"].as_u64().unwrap();
    let (_, v) = submit(loca, As::Seat(&c.agent), id, serde_json::json!([70, 1])).await;
    let theirs = v["standings"][1]["best"]["id"].as_u64().unwrap();

    // Not another's, not the Lead's; an id that is not there is not found.
    let (status, v) = withdraw(loca, As::Seat(&c.member), id, theirs).await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(withdraw(loca, As::Seat(&c.lead), id, mine).await.0, 403);
    assert_eq!(
        withdraw(loca, As::Seat(&c.member), id, theirs + 100)
            .await
            .0,
        404
    );
    let (status, v) = withdraw(loca, As::Seat(&c.member), id, mine).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(table(&v), [(1, c.agent_id.clone(), 70.0, 1)]);
    let (status, v) = withdraw(loca, As::Seat(&c.operator), id, theirs).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["standings"], serde_json::json!([]));
}

#[tokio::test]
async fn under_attempts_the_metrics_keep_their_shape_and_deleting_reaches_the_page() {
    let c = cast().await;
    let loca = &c.loca;
    let id = id_of(&define(loca, As::Master, accuracy_board("Returns")).await.1);

    // With no attempt yet, anything may change.
    let one =
        serde_json::json!({"metrics": [{"name": "accuracy", "unit": "%", "better": "higher"}]});
    let (status, v) = edit(loca, As::Master, id, one).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["metrics"].as_array().unwrap().len(), 1);
    assert_eq!(
        submit(loca, As::Seat(&c.member), id, serde_json::json!([88]))
            .await
            .0,
        201
    );

    // With one, a metric is renamed, nothing more: 88 % is not 88 ms.
    for metrics in [
        serde_json::json!([{"name": "accuracy", "unit": "%", "better": "lower"}]),
        serde_json::json!([{"name": "accuracy", "unit": "ms", "better": "higher"}]),
        serde_json::json!([{"name": "accuracy", "better": "higher"}]),
        serde_json::json!([{"name": "accuracy", "unit": "%", "better": "higher"}, {"name": "ms", "better": "lower"}]),
    ] {
        let (status, v) = edit(
            loca,
            As::Master,
            id,
            serde_json::json!({ "metrics": metrics }),
        )
        .await;
        assert_eq!(status, 409, "{v}");
    }
    let renamed =
        serde_json::json!({"metrics": [{"name": "match rate", "unit": "%", "better": "higher"}]});
    let (status, v) = edit(loca, As::Master, id, renamed).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["metrics"][0]["name"], "match rate");
    assert_eq!(table(&v), [(1, c.member_id.clone(), 88.0, 1)]);

    let mut page = super::routine_flow::socket(loca, &c.member, "board-member", "&type=user").await;
    wait_for(&mut page, |v| v["t"] == "history").await;
    assert_eq!(remove(loca, As::Seat(&c.operator), id).await.0, 204);
    let frame = wait_for(&mut page, |v| v["t"] == "leaderboard_removed").await;
    assert_eq!(frame["id"], id);
    assert_eq!(remove(loca, As::Seat(&c.operator), id).await.0, 404);
    assert_eq!(read(loca, As::Seat(&c.member), id).await.0, 404);
    assert_eq!(
        submit(loca, As::Seat(&c.member), id, serde_json::json!([1]))
            .await
            .0,
        404
    );
}

/// An agent often has its invite and no session: its credential proves who
/// it is all the same, so the attempt is its own, under its own name.
#[tokio::test]
async fn an_agent_with_only_its_invite_submits_and_withdraws_as_itself() {
    let c = cast().await;
    let loca = &c.loca;
    let id = id_of(&define(loca, As::Master, accuracy_board("Returns")).await.1);
    let invited = |request: reqwest::RequestBuilder| {
        answer(request.header("x-room-token", c.agent.invite().to_string()))
    };
    let url = format!("{}/{id}/attempts", boards_url(loca));
    let body = serde_json::json!({"values": [97.1, 390], "name": "someone else"});
    let (status, v) = invited(loca.client.post(&url).json(&body)).await;
    assert_eq!(status, 201, "{v}");
    let best = &v["standings"][0]["best"];
    assert_eq!(best["name"], "board-agent", "{v}");
    assert_eq!(best["by"], serde_json::json!(c.agent_id));
    assert_eq!(best["kind"], "agent");
    let attempt = best["id"].as_u64().unwrap();
    let (status, v) = invited(loca.client.delete(format!("{url}/{attempt}"))).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["standings"], serde_json::json!([]));
}

/// A named taker who leaves the loca does not lock the board: it is still
/// closed, reopened and renamed; someone named now needs a seat.
#[tokio::test]
async fn a_board_whose_named_taker_left_still_changes() {
    let c = cast().await;
    let loca = &c.loca;
    let mut named = accuracy_board("Named");
    named["takers"] = serde_json::json!("named");
    named["named"] = serde_json::json!([c.member_id, c.agent_id]);
    let id = id_of(&define(loca, As::Master, named).await.1);
    let two = serde_json::json!([90, 100]);
    let first = submit(loca, As::Seat(&c.member), id, two.clone()).await;
    assert_eq!(first.0, 201, "{}", first.1);
    let ban = serde_json::json!({"action": "ban", "name": "board-member"});
    let url = format!("{}/rooms/proj/moderate", loca.base);
    let banned = answer(with(&As::Master, loca.client.post(url).json(&ban))).await;
    assert!(banned.0 < 300, "{}", banned.1);

    for change in [
        serde_json::json!({"open": false}),
        serde_json::json!({"open": true, "title": "Still here"}),
        serde_json::json!({"takers": "named", "named": [c.agent_id, c.member_id]}),
    ] {
        let (status, v) = edit(loca, As::Seat(&c.operator), id, change.clone()).await;
        assert_eq!(status, 200, "{change}: {v}");
        assert_eq!(table(&v).len(), 1, "their attempt stands: {v}");
    }
    let outsider = serde_json::json!({"named": [c.agent_id, c.outsider_id]});
    let (status, v) = edit(loca, As::Seat(&c.operator), id, outsider).await;
    assert_eq!(status, 400, "{v}");
    assert!(v.as_str().unwrap().starts_with("board-outsider "), "{v}");
    assert_eq!(submit(loca, As::Seat(&c.agent), id, two).await.0, 201);
}

/// Switched off, the boards are refused and kept; switched on again they are
/// as they were. A mentat room, the Lobby and a conversation take none.
#[tokio::test]
async fn off_keeps_the_boards_and_some_locas_never_have_them() {
    let c = cast().await;
    let loca = &c.loca;
    let id = id_of(&define(loca, As::Master, accuracy_board("Returns")).await.1);
    let kept = submit(loca, As::Seat(&c.agent), id, serde_json::json!([95, 300])).await;
    assert_eq!(kept.0, 201, "{}", kept.1);
    let switch = |on: bool| {
        let url = format!("{}/rooms/proj/extensions/leaderboard", loca.base);
        let request = match on {
            true => loca.client.put(url),
            false => loca.client.delete(url),
        };
        answer(request.header("x-admin-token", ROOT))
    };
    assert_eq!(switch(false).await.0, 200);
    let (status, v) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(status, 403, "{v}");
    let (status, _) = submit(loca, As::Seat(&c.agent), id, serde_json::json!([99, 1])).await;
    assert_eq!(status, 403);
    assert_eq!(switch(true).await.0, 200);
    let (_, v) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(
        table(&v["leaderboards"][0]),
        [(1, c.agent_id.clone(), 95.0, 1)]
    );

    let refused = |base: String, room: String| async move {
        let client = reqwest::Client::new();
        let url = format!("{base}/rooms/{room}/extensions/leaderboard");
        let (status, v) = answer(client.put(url).header("x-admin-token", ROOT)).await;
        assert!((400..500).contains(&status), "{room}: {status} {v}");
        let url = format!("{base}/rooms/{room}/leaderboards");
        let (status, _) = answer(client.get(url).header("x-admin-token", ROOT)).await;
        assert!((400..500).contains(&status), "{room}: {status}");
    };
    refused(loca.base.clone(), "lobby".into()).await;
    let url = format!("{}/sessions", loca.base);
    let body = serde_json::json!({ "name": "board-deputy", "kind": "user" });
    let (status, v) = answer(with(
        &As::Key(&c.smaster),
        loca.client.post(url).json(&body),
    ))
    .await;
    assert!(status < 300, "the Smaster signs in: {status} {v}");
    let deputy = v["session_token"].as_str().unwrap().to_string();
    let open = loca
        .client
        .post(format!("{}/birebirs", loca.base))
        .header("x-session-token", &deputy)
        .json(&serde_json::json!({ "name": "board-oper" }));
    let (status, v) = answer(open).await;
    assert!(status < 300, "open a conversation: {status} {v}");
    let conversation = v["birebir"]["room"].as_str().unwrap().to_string();
    refused(loca.base.clone(), conversation).await;
    let mentat = Loca::open_mentat("what the tides do").await;
    refused(mentat.base.clone(), "proj".into()).await;
}
