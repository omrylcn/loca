//! Routines: the loca's Operator, the Master and Smasters declare, change and pause them; the Lead and other members only
//! read them; a routine's owner and watchers hold a seat in the loca; the schedule is checked.

use super::lead_tasks::{answer, Loca, Seat, ROOT};
use super::*;

/// Admit a person, seat them in `proj` and open their session there.
pub(super) async fn seat_person(loca: &Loca, name: &str) -> Seat {
    let admitted = loca
        .client
        .post(format!("{}/members", loca.base))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({ "name": name, "kind": "user" }))
        .send()
        .await
        .unwrap();
    assert!(admitted.status().is_success(), "admit {name}");
    let (status, issued) = answer(
        loca.client
            .post(format!("{}/rooms/proj/invites", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "invite {name}: {status} {issued}");
    let invite = issued["token"]
        .as_str()
        .expect("a person's invite")
        .to_string();
    let (status, session) = answer(
        loca.client
            .post(format!("{}/sessions", loca.base))
            .header("x-room-token", &invite)
            .json(&serde_json::json!({ "name": name, "kind": "user", "loca": "proj" })),
    )
    .await;
    assert!(status < 300, "session {name}: {status} {session}");
    Seat::of(
        invite,
        session["session_token"].as_str().unwrap().to_string(),
    )
}

/// The principal of a profile, by its display name (the Master's view).
pub(super) async fn principal_named(loca: &Loca, name: &str) -> String {
    let (_, profiles) = answer(
        loca.client
            .get(format!("{}/profiles", loca.base))
            .header("x-admin-token", ROOT),
    )
    .await;
    profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display_name"] == name)
        .and_then(|p| p["id"].as_str())
        .unwrap_or_else(|| panic!("no profile {name}: {profiles}"))
        .to_string()
}

/// Who asks: a seat, a rank's key, or the Master's (None).
pub(super) enum As<'a> {
    Seat(&'a Seat),
    Key(&'a str),
    Master,
}

pub(super) fn with(who: &As<'_>, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    match who {
        As::Seat(seat) => seat.on(request),
        As::Key(key) => request.header("x-admin-token", *key),
        As::Master => request.header("x-admin-token", ROOT),
    }
}

pub(super) async fn declare(loca: &Loca, who: As<'_>, body: Value) -> (u16, Value) {
    answer(with(
        &who,
        loca.client
            .post(format!("{}/rooms/proj/routines", loca.base))
            .json(&body),
    ))
    .await
}

pub(super) async fn edit(loca: &Loca, who: As<'_>, id: u64, body: Value) -> (u16, Value) {
    answer(with(
        &who,
        loca.client
            .patch(format!("{}/rooms/proj/routines/{id}", loca.base))
            .json(&body),
    ))
    .await
}

pub(super) async fn list(loca: &Loca, who: As<'_>) -> (u16, Value) {
    answer(with(
        &who,
        loca.client
            .get(format!("{}/rooms/proj/routines", loca.base)),
    ))
    .await
}

pub(super) fn weekly(title: &str, owner: &str, watchers: &[&str]) -> Value {
    serde_json::json!({
        "title": title, "owner": owner, "cadence": "weekly", "day": 1,
        "due_minute": 540, "utc_offset_min": 180, "watchers": watchers,
    })
}

/// A Building with `proj`, Routines on, an appointed Operator, a Lead, a
/// member and a Smaster; and someone admitted to the Building with no seat
/// in `proj`.
pub(super) struct Cast {
    pub(super) loca: Loca,
    pub(super) operator: Seat,
    pub(super) lead: Seat,
    pub(super) member: Seat,
    pub(super) smaster: String,
    pub(super) operator_id: String,
    pub(super) lead_id: String,
    pub(super) member_id: String,
    pub(super) outsider_id: String,
}

pub(super) async fn cast() -> Cast {
    let loca = Loca::open().await;
    let (status, v) = answer(
        loca.client
            .put(format!("{}/rooms/proj/extensions/routines", loca.base))
            .header("x-admin-token", ROOT),
    )
    .await;
    assert_eq!(status, 200, "turn Routines on: {v}");
    let operator = seat_person(&loca, "routine-oper").await;
    let member = seat_person(&loca, "routine-member").await;
    let lead = loca.seat("routine-lead").await;
    loca.name_lead("routine-lead").await;
    let operator_id = principal_named(&loca, "routine-oper").await;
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
            .json(&serde_json::json!({ "name": "routine-outsider", "kind": "user" })),
    )
    .await;
    assert!(status < 300, "admit the outsider: {status} {v}");
    let (status, v) = answer(
        loca.client
            .post(format!("{}/smasters", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({ "name": "routine-deputy" })),
    )
    .await;
    assert!(status < 300, "mint a Smaster: {status} {v}");
    let smaster = v["token"].as_str().unwrap().to_string();
    Cast {
        lead_id: loca.principal_of(&lead).await,
        member_id: principal_named(&loca, "routine-member").await,
        outsider_id: principal_named(&loca, "routine-outsider").await,
        loca,
        operator,
        lead,
        member,
        smaster,
        operator_id,
    }
}

#[tokio::test]
async fn the_operator_and_the_ranks_declare_routines_and_the_lead_and_members_only_read_them() {
    let c = cast().await;
    let loca = &c.loca;

    // The Lead declares tasks, not routines; a member neither.
    let body = weekly("Weekly report", &c.member_id, &[]);
    for who in [As::Seat(&c.lead), As::Seat(&c.member)] {
        let (status, v) = declare(loca, who, body.clone()).await;
        assert_eq!(status, 403, "{v}");
    }
    assert!(list(loca, As::Master).await.1["routines"]
        .as_array()
        .unwrap()
        .is_empty());

    // The Operator, the Master and a Smaster do.
    let (status, by_operator) = declare(
        loca,
        As::Seat(&c.operator),
        weekly("Weekly report", &c.member_id, &[&c.lead_id]),
    )
    .await;
    assert_eq!(status, 201, "{by_operator}");
    assert_eq!(by_operator["owner"], c.member_id.as_str());
    assert_eq!(by_operator["watchers"], serde_json::json!([c.lead_id]));
    assert_eq!(by_operator["created_by"], "routine-oper");
    assert_eq!(by_operator["paused"], false);
    assert!(by_operator["next_due_at"].as_u64().is_some());
    let (status, v) = declare(loca, As::Master, weekly("Backup check", &c.lead_id, &[])).await;
    assert_eq!(status, 201, "{v}");
    let (status, v) = declare(
        loca,
        As::Key(&c.smaster),
        serde_json::json!({
            "title": "Invoice", "owner": c.operator_id, "cadence": "monthly", "day": 31,
            "due_minute": 600, "utc_offset_min": -300,
        }),
    )
    .await;
    assert_eq!(status, 201, "{v}");

    // Everyone seated reads them, and is told who may change them.
    let (status, seen) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(status, 200, "{seen}");
    let titles: Vec<&str> = seen["routines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Weekly report", "Backup check", "Invoice"]);
    assert_eq!(seen["can_manage"], false);
    assert_eq!(list(loca, As::Seat(&c.lead)).await.1["can_manage"], false);
    assert_eq!(
        list(loca, As::Seat(&c.operator)).await.1["can_manage"],
        true
    );

    // Changing and pausing are theirs too, and only theirs.
    let id = by_operator["id"].as_u64().unwrap();
    for who in [As::Seat(&c.lead), As::Seat(&c.member)] {
        let (status, v) = edit(loca, who, id, serde_json::json!({"paused": true})).await;
        assert_eq!(status, 403, "{v}");
    }
    // A caller who may not change routines learns nothing of which exist.
    let (status, _) = edit(
        loca,
        As::Seat(&c.member),
        id + 100,
        serde_json::json!({"paused": true}),
    )
    .await;
    assert_eq!(status, 403);
    let (status, v) = edit(
        loca,
        As::Seat(&c.operator),
        id + 100,
        serde_json::json!({"paused": true}),
    )
    .await;
    assert_eq!(status, 404, "{v}");
    let (status, paused) = edit(
        loca,
        As::Key(&c.smaster),
        id,
        serde_json::json!({"paused": true, "title": "Friday report", "cadence": "weekly", "day": 5}),
    )
    .await;
    assert_eq!(status, 200, "{paused}");
    assert_eq!(paused["paused"], true);
    assert_eq!(paused["title"], "Friday report");
    assert_eq!(paused["day"], 5);
    assert!(paused.get("next_due_at").is_none(), "{paused}");
    assert_eq!(paused["owner"], c.member_id.as_str());
    let (status, resumed) = edit(
        loca,
        As::Seat(&c.operator),
        id,
        serde_json::json!({"paused": false}),
    )
    .await;
    assert_eq!(status, 200, "{resumed}");
    assert!(resumed["next_due_at"].as_u64().is_some());
}

#[tokio::test]
async fn an_owner_or_watcher_without_a_seat_and_a_wrong_schedule_are_refused() {
    let c = cast().await;
    let loca = &c.loca;
    let refused = |body: Value| declare(loca, As::Master, body);

    // Owner and watchers sit in the loca: someone only admitted to the
    // Building does not, nor does a name that is nobody.
    let (status, v) = refused(weekly("Report", &c.outsider_id, &[])).await;
    assert_eq!(status, 400, "{v}");
    assert!(v.as_str().unwrap().contains("no seat in this loca"), "{v}");
    let (status, v) = refused(weekly("Report", &c.member_id, &[&c.outsider_id])).await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = refused(weekly("Report", "pr_nobody", &[])).await;
    assert_eq!(status, 400, "{v}");
    // The schedule and the title are checked.
    for (field, value) in [
        ("day", serde_json::json!(8)),
        ("day", serde_json::json!(0)),
        ("due_minute", serde_json::json!(1440)),
        ("utc_offset_min", serde_json::json!(900)),
        ("title", serde_json::json!("   ")),
        ("title", serde_json::json!("two\nlines")),
    ] {
        let mut body = weekly("Report", &c.member_id, &[]);
        body[field] = value;
        let (status, v) = refused(body).await;
        assert_eq!(status, 400, "{field}: {v}");
    }
    let mut monthly = weekly("Report", &c.member_id, &[]);
    monthly["cadence"] = serde_json::json!("monthly");
    monthly["day"] = serde_json::json!(32);
    assert_eq!(refused(monthly).await.0, 400);
    assert!(list(loca, As::Master).await.1["routines"]
        .as_array()
        .unwrap()
        .is_empty());

    // The owner is never also a watcher, and a watcher named twice is one.
    let (status, v) = refused(weekly(
        "Report",
        &c.member_id,
        &[&c.member_id, &c.lead_id, &c.lead_id],
    ))
    .await;
    assert_eq!(status, 201, "{v}");
    assert_eq!(v["watchers"], serde_json::json!([c.lead_id]));
    let id = v["id"].as_u64().unwrap();

    // An edit is held to the same seats.
    let (status, v) = edit(
        loca,
        As::Master,
        id,
        serde_json::json!({"owner": c.outsider_id}),
    )
    .await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = edit(
        loca,
        As::Master,
        id,
        serde_json::json!({"watchers": [c.outsider_id]}),
    )
    .await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = edit(
        loca,
        As::Master,
        id,
        serde_json::json!({"owner": c.operator_id, "watchers": []}),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["owner"], c.operator_id.as_str());
    assert_eq!(v["watchers"], serde_json::json!([]));
}
