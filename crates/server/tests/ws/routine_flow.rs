//! What a routine's people do and receive: marking it done, deleting it, whom the list names, and the reminder that wakes an agent.

use super::lead_tasks::{answer, Loca, Seat, ROOT};
use super::routines::{cast, declare, edit, list, seat_person, weekly, with, As};
use super::*;

async fn finish(loca: &Loca, who: As<'_>, id: u64, body: Value) -> (u16, Value) {
    let url = format!("{}/rooms/proj/routines/{id}/done", loca.base);
    answer(with(&who, loca.client.post(url).json(&body))).await
}

async fn delete(loca: &Loca, who: As<'_>, id: u64) -> (u16, Value) {
    let url = format!("{}/rooms/proj/routines/{id}", loca.base);
    answer(with(&who, loca.client.delete(url))).await
}

async fn declared(loca: &Loca, body: Value) -> u64 {
    let (status, v) = declare(loca, As::Master, body).await;
    assert_eq!(status, 201, "{v}");
    v["id"].as_u64().unwrap()
}

fn port_of(loca: &Loca) -> u16 {
    loca.base.rsplit(':').next().unwrap().parse().unwrap()
}

pub(super) type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// `name`'s socket in `proj`; `query` adds the runtime's own filter.
pub(super) async fn socket(loca: &Loca, seat: &Seat, name: &str, query: &str) -> Ws {
    connect_ws_protocols(
        format!(
            "ws://127.0.0.1:{}/ws?room=proj&name={name}{query}",
            port_of(loca)
        ),
        &["loca.v1".into(), format!("loca.session.{}", seat.session())],
    )
    .await
}

/// The Journal's lines that speak of a routine.
async fn journal(loca: &Loca) -> Vec<String> {
    let url = format!("{}/rooms/proj/journal", loca.base);
    let (status, v) = answer(loca.client.get(url).header("x-admin-token", ROOT)).await;
    assert_eq!(status, 200, "{v}");
    let lines = v.as_array().unwrap().iter();
    lines
        .map(|line| line["text"].as_str().unwrap().to_string())
        .filter(|text| text.contains("Weekly report"))
        .collect()
}

#[tokio::test]
async fn the_owner_and_those_who_manage_mark_it_done_and_nobody_else() {
    let c = cast().await;
    let loca = &c.loca;
    let id = declared(loca, weekly("Weekly report", &c.member_id, &[&c.lead_id])).await;

    // A watcher, who is the Lead too, does not; and an id that is not there
    // answers the same to one who manages nothing.
    let nothing = || serde_json::json!({});
    assert_eq!(
        finish(loca, As::Seat(&c.lead), id, nothing()).await.0,
        403,
        "a watcher"
    );
    assert_eq!(
        finish(loca, As::Seat(&c.lead), id + 9, nothing()).await.0,
        403
    );
    assert_eq!(finish(loca, As::Master, id + 9, nothing()).await.0, 404);
    let (_, seen) = list(loca, As::Seat(&c.lead)).await;
    assert_eq!(seen["routines"][0]["can_finish"], false);
    let (_, seen) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(seen["routines"][0]["can_finish"], true);
    let key = seen["routines"][0]["period"]["key"].clone();

    // A period nobody was shown, and a note past the limit, change nothing.
    let refused = |body| finish(loca, As::Seat(&c.member), id, body);
    for body in [
        serde_json::json!({"period": "1999-W01"}),
        serde_json::json!({"period": key, "note": "n".repeat(201)}),
        serde_json::json!({"period": key, "note": "two\nlines"}),
    ] {
        let (status, v) = refused(body).await;
        assert_eq!(status, 400, "{v}");
    }
    assert!(journal(loca).await.is_empty());

    // The owner, and once: the second press answers the same period, writes
    // no second line and leaves the first one's name.
    let body = serde_json::json!({"period": key, "note": "sent"});
    let (status, done) = finish(loca, As::Seat(&c.member), id, body).await;
    assert_eq!(status, 200, "{done}");
    let period = |v: &Value| {
        let shown = v["history"].as_array().unwrap().iter();
        let mut shown = shown.chain([&v["period"]]);
        shown.find(|p| p["key"] == key).unwrap().clone()
    };
    assert_eq!(period(&done)["state"], "done");
    assert_eq!(period(&done)["done_by"], c.member_id.as_str());
    assert_eq!(period(&done)["note"], "sent");
    let (status, again) = finish(loca, As::Master, id, serde_json::json!({"period": key})).await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(period(&again), period(&done));
    assert_eq!(journal(loca).await.len(), 1);

    // It is taken back by those who may mark it, whoever marked it: with a
    // line more in the Journal, which loses none. A second time is no change.
    let undo = |who: As<'_>, id: u64, body: Value| {
        let url = format!("{}/rooms/proj/routines/{id}/undone", loca.base);
        answer(with(&who, loca.client.post(url).json(&body)))
    };
    assert_eq!(undo(As::Seat(&c.lead), id, nothing()).await.0, 403);
    assert_eq!(undo(As::Seat(&c.lead), id + 9, nothing()).await.0, 403);
    assert_eq!(undo(As::Master, id + 9, nothing()).await.0, 404);
    let past = serde_json::json!({"period": "1999-W01"});
    assert_eq!(undo(As::Seat(&c.member), id, past).await.0, 409);
    for _ in 0..2 {
        let body = serde_json::json!({"period": key});
        let (status, open) = undo(As::Seat(&c.operator), id, body).await;
        assert_eq!(status, 200, "{open}");
        assert_ne!(period(&open)["state"], "done");
        assert!(period(&open).get("note").is_none(), "{open}");
        assert_eq!(journal(loca).await.len(), 2);
    }

    // The Operator and a Smaster may too.
    for who in [As::Seat(&c.operator), As::Key(&c.smaster)] {
        let other = declared(loca, weekly("Backup", &c.member_id, &[])).await;
        let (status, v) = finish(loca, who, other, nothing()).await;
        assert_eq!(status, 200, "{v}");
    }
}

#[tokio::test]
async fn deleting_is_for_those_who_manage_and_reaches_the_open_page() {
    let c = cast().await;
    let loca = &c.loca;
    let mut page = socket(loca, &c.member, "routine-member", "&type=user").await;
    wait_for(&mut page, |v| v["t"] == "history").await;

    let id = declared(loca, weekly("Weekly report", &c.member_id, &[])).await;
    let frame = wait_for(&mut page, |v| v["t"] == "routine").await;
    assert_eq!(frame["routine"]["id"], id);
    assert!(
        frame["routine"].get("can_finish").is_none(),
        "a frame for everyone says nothing of one reader's rights: {frame}"
    );

    // Its owner does not delete it.
    for who in [As::Seat(&c.member), As::Seat(&c.lead)] {
        assert_eq!(delete(loca, who, id).await.0, 403);
    }
    let (status, v) = delete(loca, As::Seat(&c.operator), id).await;
    assert_eq!(status, 204, "{v}");
    let frame = wait_for(&mut page, |v| v["t"] == "routine_removed").await;
    assert_eq!(frame["id"], id);
    assert_eq!(delete(loca, As::Seat(&c.operator), id).await.0, 404);
    let done = finish(loca, As::Master, id, serde_json::json!({})).await;
    assert_eq!(done.0, 404, "nothing is left to mark: {}", done.1);
}

#[tokio::test]
async fn a_member_learns_only_the_names_routines_carry_and_a_manager_all_who_may_own_one() {
    let c = cast().await;
    let loca = &c.loca;
    seat_person(loca, "routine-bystander").await;
    declared(loca, weekly("Weekly report", &c.member_id, &[&c.lead_id])).await;

    let names = |v: &Value| -> Vec<String> {
        let people = v["people"].as_array().unwrap().iter();
        people
            .map(|p| {
                let mut fields: Vec<&str> =
                    p.as_object().unwrap().keys().map(String::as_str).collect();
                fields.sort_unstable();
                assert_eq!(fields, ["kind", "name", "principal_id", "seated"]);
                p["name"].as_str().unwrap().to_string()
            })
            .collect()
    };
    let (_, seen) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(names(&seen), ["routine-lead", "routine-member"]);
    for who in [As::Seat(&c.operator), As::Master] {
        let (_, seen) = list(loca, who).await;
        let all = names(&seen);
        for name in ["routine-bystander", "routine-oper", "routine-lead"] {
            assert!(all.iter().any(|n| n == name), "{name} may own one: {all:?}");
        }
        assert!(
            !all.iter().any(|n| n == "routine-outsider"),
            "someone with no seat here may own none: {all:?}"
        );
    }
}

#[tokio::test]
async fn someone_who_left_is_shown_as_gone_and_may_be_kept_but_not_named_again() {
    let c = cast().await;
    let loca = &c.loca;
    let id = declared(loca, weekly("Weekly report", &c.member_id, &[&c.lead_id])).await;
    let owned = declared(loca, weekly("Backup", &c.lead_id, &[])).await;
    let paused = serde_json::json!({"paused": true});
    assert_eq!(edit(loca, As::Master, owned, paused).await.0, 200);

    let url = format!(
        "{}/rooms/proj/invites/{}",
        loca.base,
        invite_ref(c.lead.invite())
    );
    let (status, v) = answer(loca.client.delete(url).header("x-admin-token", ROOT)).await;
    assert!(status < 300, "take the seat away: {status} {v}");

    let (_, seen) = list(loca, As::Seat(&c.member)).await;
    let people = seen["people"].as_array().unwrap();
    let gone = people
        .iter()
        .find(|p| p["principal_id"] == c.lead_id.as_str());
    assert_eq!(gone.unwrap()["seated"], false);

    // A change of something else keeps the watcher who left; naming them
    // where they were not is refused, and so is resuming a routine they own.
    let kept = serde_json::json!({"title": "Report", "watchers": [c.lead_id]});
    let (status, v) = edit(loca, As::Master, id, kept).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["watchers"], serde_json::json!([c.lead_id]));
    let named = serde_json::json!({"owner": c.lead_id});
    assert_eq!(edit(loca, As::Master, id, named).await.0, 400);
    let resumed = serde_json::json!({"paused": false});
    let (status, v) = edit(loca, As::Master, owned, resumed).await;
    assert_eq!(status, 400, "{v}");
    let replaced = serde_json::json!({"paused": false, "owner": c.member_id});
    let (status, v) = edit(loca, As::Master, owned, replaced).await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn titles_watchers_and_a_day_without_its_cadence_are_held_to_their_limits() {
    let c = cast().await;
    let loca = &c.loca;
    let titled = |n: usize| weekly(&"ş".repeat(n), &c.member_id, &[]);
    assert_eq!(declare(loca, As::Master, titled(201)).await.0, 400);
    let id = declared(loca, titled(200)).await;
    let crowd: Vec<String> = (0..21).map(|n| format!("pr_{n}")).collect();
    let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
    let (status, v) = declare(loca, As::Master, weekly("Crowd", &c.member_id, &crowd)).await;
    assert_eq!(status, 400);
    assert!(v.as_str().unwrap().contains("20"), "{v}");
    // Day 5 is a Friday or the fifth: one without the other is not guessed.
    for half in [
        serde_json::json!({"day": 5}),
        serde_json::json!({"cadence": "monthly"}),
    ] {
        assert_eq!(edit(loca, As::Master, id, half).await.0, 400);
    }
}

#[tokio::test]
async fn a_closed_loca_reads_its_routines_and_changes_none() {
    let c = cast().await;
    let loca = &c.loca;
    let id = declared(loca, weekly("Weekly report", &c.member_id, &[])).await;
    let (status, v) = answer(
        loca.client
            .put(format!("{}/rooms/proj/settings", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({"archived": true})),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let body = weekly("Another", &c.member_id, &[]);
    assert_eq!(declare(loca, As::Master, body).await.0, 409);
    let paused = serde_json::json!({"paused": true});
    assert_eq!(edit(loca, As::Master, id, paused).await.0, 409);
    let done = finish(loca, As::Seat(&c.member), id, serde_json::json!({})).await;
    assert_eq!(done.0, 409, "{}", done.1);
    assert_eq!(delete(loca, As::Master, id).await.0, 409);
    let (status, seen) = list(loca, As::Seat(&c.member)).await;
    assert_eq!(status, 200);
    assert!(seen["routines"][0].get("next_due_at").is_none(), "{seen}");
}

#[tokio::test]
async fn a_server_without_a_database_declares_none() {
    let (port, _guard) = spawn_server_env(ROOT, &[]).await;
    create_test_room(port, ROOT, "proj").await;
    let base = format!("http://127.0.0.1:{port}/rooms/proj");
    let client = reqwest::Client::new();
    let ask = |request: reqwest::RequestBuilder| answer(request.header("x-admin-token", ROOT));
    let (status, v) = ask(client.put(format!("{base}/extensions/routines"))).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) =
        ask(client
            .post(format!("{base}/routines"))
            .json(&weekly("Weekly report", "pr_x", &[])))
        .await;
    assert_eq!(status, 503, "{v}");
}

#[tokio::test]
async fn a_mentat_room_and_the_lobby_take_no_routines() {
    let mentat = Loca::open_mentat("what the tides do").await;
    for room in ["proj", "lobby"] {
        let url = format!("{}/rooms/{room}/extensions/routines", mentat.base);
        let (status, v) = answer(mentat.client.put(url).header("x-admin-token", ROOT)).await;
        assert!((400..500).contains(&status), "{room}: {status} {v}");
        let url = format!("{}/rooms/{room}/routines", mentat.base);
        let (status, _) = answer(mentat.client.get(url).header("x-admin-token", ROOT)).await;
        assert!((400..500).contains(&status), "{room}: {status}");
    }
}

/// The whole way of a reminder to an agent: its moment passes while the
/// server is stopped, the server starts, and the agent's own socket, which
/// hears only what is addressed to it, is woken once; the acknowledged
/// reminder is not sent again.
#[tokio::test]
async fn an_agent_is_woken_by_the_reminder_due_while_the_server_was_down() {
    let c = cast().await;
    let id = declared(
        &c.loca,
        weekly("Weekly report", &c.lead_id, &[&c.member_id]),
    )
    .await;
    let loca = c
        .loca
        .reopened(|db| {
            let moved = db.execute(
                "UPDATE routines SET next_due_at = next_due_at - 7 * 86400000 WHERE id = ?1",
                [id],
            );
            assert_eq!(moved.unwrap(), 1);
        })
        .await;
    let invite = c.lead.invite().to_string();
    let session = session_with(
        &loca.base,
        ("x-room-token", &invite),
        "routine-lead",
        Some("proj"),
    )
    .await;
    let seat = Seat::of(invite, session);
    let filter = "&type=agent&filter=mentions&turn_max=1";
    let mut agent = socket(&loca, &seat, "routine-lead", filter).await;
    let care = wait_for(&mut agent, |v| v["t"] == "care").await;
    let signal = &care["signal"];
    assert_eq!(signal["reason"], "routine_reminder");
    assert_eq!(signal["owner"], "routine-lead");
    let words = signal["subject"].as_str().unwrap();
    let (_, seen) = list(&loca, As::Master).await;
    let key = seen["routines"][0]["period"]["key"].as_str().unwrap();
    for part in [
        "\"Weekly report\"".to_string(),
        format!("routine-done SERVER ROOM NAME {id}@{key} "),
    ] {
        assert!(words.contains(&part), "{part} in {words}");
    }

    let url = format!(
        "{}/rooms/proj/care/{}/ack",
        loca.base,
        signal["id"].as_str().unwrap()
    );
    let ack = serde_json::json!({"by": "routine-lead"});
    let (status, v) = answer(seat.on(loca.client.post(url).json(&ack))).await;
    assert!(status < 300, "acknowledge: {status} {v}");
    // A later connection is owed nothing more.
    drop(agent);
    let mut agent = socket(&loca, &seat, "routine-lead", filter).await;
    assert!(!saw_care_within(&mut agent, 500, |_| true).await);

    // It marks the routine done with its own session.
    let (status, v) = finish(&loca, As::Seat(&seat), id, serde_json::json!({})).await;
    assert_eq!(status, 200, "{v}");
}
