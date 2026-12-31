//! A loca's pin for everyone: its Operator, the Master and Smasters pin and unpin one of its messages; the Lead, members
//! and agents only see it; a new pin replaces the old; another loca's message is refused; open pages hear it live.

use super::lead_tasks::{answer, Loca, ROOT};
use super::routines::{cast, with, As};
use super::*;

fn pin_url(loca: &Loca, room: &str) -> String {
    format!("{}/rooms/{room}/pin", loca.base)
}

async fn pin(loca: &Loca, who: As<'_>, message_id: u64) -> (u16, Value) {
    let body = serde_json::json!({ "message_id": message_id });
    answer(with(
        &who,
        loca.client.put(pin_url(loca, "proj")).json(&body),
    ))
    .await
}

async fn unpin(loca: &Loca, who: As<'_>) -> (u16, Value) {
    answer(with(&who, loca.client.delete(pin_url(loca, "proj")))).await
}

async fn read(loca: &Loca, who: As<'_>) -> Value {
    let (status, v) = answer(with(&who, loca.client.get(pin_url(loca, "proj")))).await;
    assert_eq!(status, 200, "{v}");
    v
}

/// Post `text` in `room` as the Master; its message id.
async fn say(loca: &Loca, room: &str, text: &str) -> u64 {
    let (status, v) = answer(
        loca.client
            .post(format!("{}/rooms/{room}/messages", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({"sender": "master", "sender_type": "user", "text": text})),
    )
    .await;
    assert!(status < 300, "post in {room}: {status} {v}");
    v["id"].as_u64().expect("a message id")
}

fn refused_for_rank(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|why| why.contains("operator, the Master or a Smaster pins"))
}

#[tokio::test]
async fn the_operator_and_the_ranks_pin_for_everyone_and_the_lead_and_members_only_see_it() {
    let c = cast().await;
    let loca = &c.loca;
    let plan = say(loca, "proj", "Release plan:\n1. tag\n2. notes").await;
    let freeze = say(loca, "proj", "Freeze starts Friday").await;

    // Nobody below the Operator pins, and nothing is pinned by trying.
    for seat in [&c.lead, &c.member] {
        let (status, v) = pin(loca, As::Seat(seat), plan).await;
        assert_eq!(status, 403, "{v}");
        assert!(refused_for_rank(&v), "{v}");
        let (status, v) = unpin(loca, As::Seat(seat)).await;
        assert_eq!(status, 403, "{v}");
    }
    let seen = read(loca, As::Seat(&c.member)).await;
    assert_eq!(seen["pin"], Value::Null);
    assert_eq!(seen["can_manage"], false);
    assert_eq!(read(loca, As::Seat(&c.lead)).await["can_manage"], false);

    // The Operator pins; everyone reads it, with who pinned it.
    let (status, v) = pin(loca, As::Seat(&c.operator), plan).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["message"]["id"], plan);
    assert_eq!(v["by"], "routine-oper");
    let seen = read(loca, As::Seat(&c.member)).await;
    assert_eq!(seen["pin"]["message"]["id"], plan);
    assert_eq!(
        seen["pin"]["message"]["text"],
        "Release plan:\n1. tag\n2. notes"
    );
    assert_eq!(seen["pin"]["by"], "routine-oper");
    assert_eq!(read(loca, As::Seat(&c.operator)).await["can_manage"], true);

    // A Smaster replaces it: one pin per loca.
    let (status, v) = pin(loca, As::Key(&c.smaster), freeze).await;
    assert_eq!(status, 200, "{v}");
    let seen = read(loca, As::Seat(&c.lead)).await;
    assert_eq!(seen["pin"]["message"]["id"], freeze);

    // The Master takes it down; taking down nothing is no error.
    let (status, v) = unpin(loca, As::Master).await;
    assert_eq!(status, 204, "{v}");
    assert_eq!(read(loca, As::Seat(&c.member)).await["pin"], Value::Null);
    let (status, v) = unpin(loca, As::Seat(&c.operator)).await;
    assert_eq!(status, 204, "{v}");
}

#[tokio::test]
async fn a_pin_names_only_a_message_of_its_own_loca() {
    let c = cast().await;
    let loca = &c.loca;
    let port: u16 = loca.base.rsplit(':').next().unwrap().parse().unwrap();
    create_test_room(port, ROOT, "side").await;
    let ours = say(loca, "proj", "ours").await;
    let theirs = say(loca, "side", "theirs").await;
    let (status, v) = pin(loca, As::Seat(&c.operator), ours).await;
    assert_eq!(status, 200, "{v}");

    for id in [theirs, theirs + 1000] {
        let (status, v) = pin(loca, As::Seat(&c.operator), id).await;
        assert_eq!(status, 404, "{v}");
        assert_eq!(v, "no such message in this loca");
    }
    assert_eq!(
        read(loca, As::Master).await["pin"]["message"]["id"],
        ours,
        "a refused pin changes nothing"
    );
}

#[tokio::test]
async fn a_member_with_the_loca_open_sees_the_pin_change_live() {
    let c = cast().await;
    let loca = &c.loca;
    let id = say(loca, "proj", "Read the Vault first").await;
    let messages_url = format!("{}/rooms/proj/messages", loca.base);
    let before = get_json(&loca.client, messages_url.clone()).await.len();
    let mut page =
        super::routine_flow::socket(loca, &c.member, "routine-member", "&type=user").await;
    wait_for(&mut page, |v| v["t"] == "history").await;

    let (status, v) = pin(loca, As::Seat(&c.operator), id).await;
    assert_eq!(status, 200, "{v}");
    let frame = wait_for(&mut page, |v| v["t"] == "pin").await;
    assert_eq!(frame["pin"]["message"]["id"], id);
    assert_eq!(frame["pin"]["by"], "routine-oper");
    assert!(
        frame["pin"].get("can_manage").is_none(),
        "a frame for everyone says nothing of one reader's rights: {frame}"
    );

    let (status, v) = unpin(loca, As::Seat(&c.operator)).await;
    assert_eq!(status, 204, "{v}");
    let frame = wait_for(&mut page, |v| v["t"] == "pin").await;
    assert_eq!(frame["pin"], Value::Null);

    // A pin says nothing in the chat: no line was written for it.
    let messages: Vec<Value> = get_json(&loca.client, messages_url).await;
    assert_eq!(messages.len(), before, "{messages:?}");
}

#[tokio::test]
async fn a_closed_loca_keeps_its_pin_on_show_and_takes_no_change() {
    let c = cast().await;
    let loca = &c.loca;
    let id = say(loca, "proj", "Final numbers").await;
    let (status, v) = pin(loca, As::Seat(&c.operator), id).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = answer(
        loca.client
            .put(format!("{}/rooms/proj/settings", loca.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({"archived": true})),
    )
    .await;
    assert!(status < 300, "close the loca: {status} {v}");

    assert_eq!(
        read(loca, As::Seat(&c.member)).await["pin"]["message"]["id"],
        id,
        "a closed loca is read-only, and its pin is read with it"
    );
    let (status, v) = pin(loca, As::Master, id).await;
    assert_eq!(status, 409, "{v}");
    let (status, v) = unpin(loca, As::Master).await;
    assert_eq!(status, 409, "{v}");
    assert_eq!(read(loca, As::Master).await["pin"]["message"]["id"], id);
}
