//! The Master makes an agent already in the Building its Master Agent: the
//! same principal and the same name, now with the Master Agent rank. A
//! Master Agent enters only the locas it opened, so the agent leaves every
//! loca it sat in, and its old keys, invites and sessions end. The new key
//! is shown once. Before this an agent that had joined could not be
//! appointed at all: the appointment made a new principal, and the agent's
//! own name was refused as worn.
use super::master_agent::{building, json, send, session, Building, MASTER};
use super::*;

async fn profile(b: &Building, name: &str) -> Vec<Value> {
    let (status, text) = b.as_master(reqwest::Method::GET, "/profiles", None).await;
    assert_eq!(status, 200, "{text}");
    json(&text)
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["display_name"] == name)
        .cloned()
        .collect()
}

async fn promote(b: &Building, member: &str) -> (u16, String) {
    b.as_master(
        reqwest::Method::POST,
        "/keys",
        Some(serde_json::json!({ "kind": "master_agent", "member": member })),
    )
    .await
}

#[tokio::test]
async fn the_master_makes_a_joined_agent_its_master_agent_under_the_same_name() {
    let b = building().await;
    let root = ("x-admin-token", MASTER);
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/members"),
        Some(root),
        Some(serde_json::json!({ "name": "scout", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    let old_key = json(&text)["token"].as_str().unwrap().to_string();
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/rooms/ground/call"),
        Some(root),
        Some(serde_json::json!({ "name": "scout" })),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    let old_session = session(&b.base, ("x-room-token", &old_key), "scout", "agent").await;
    let before = profile(&b, "scout").await;
    assert_eq!(before.len(), 1, "{before:?}");

    // Only while the switch is on.
    assert_eq!(promote(&b, "scout").await.0, 403);
    assert_eq!(b.setting(true).await.0, 200);
    // Only the Master.
    let (status, _) = send(
        reqwest::Method::POST,
        b.url("/keys"),
        Some(("x-session-token", &b.smaster)),
        Some(serde_json::json!({ "kind": "master_agent", "member": "scout" })),
    )
    .await;
    assert_eq!(status, 403, "a Smaster does not appoint");
    // Only a live agent member: not a person, not a Smaster, not a stranger.
    assert_eq!(
        promote(&b, "opal").await.0,
        400,
        "a person is not made an automation"
    );
    assert_eq!(
        promote(&b, "deputy").await.0,
        404,
        "a Smaster is no agent member"
    );
    assert_eq!(promote(&b, "nobody").await.0, 404);

    let (status, text) = promote(&b, "scout").await;
    assert_eq!(status, 201, "{text}");
    let v = json(&text);
    let key = v["code"].as_str().unwrap().to_string();
    assert!(key.starts_with("ma_"), "{key}");
    assert_eq!(v["name"], "scout");

    // The same principal, under the same name, now a Master Agent.
    let after = profile(&b, "scout").await;
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0]["id"], before[0]["id"]);
    assert_eq!(after[0]["role"], "master_agent", "{after:?}");
    let (_, text) = b
        .as_master(reqwest::Method::GET, "/master-agents", None)
        .await;
    let row = &json(&text)[0];
    assert_eq!(row["name"], "scout");
    assert_eq!(row["principal_id"], before[0]["id"]);

    // Its old key, its seat's session and its seat are gone.
    for header in [
        ("x-room-token", old_key.as_str()),
        ("x-session-token", old_session.as_str()),
    ] {
        let (status, _) = send(
            reqwest::Method::GET,
            b.url("/rooms/ground/messages"),
            Some(header),
            None,
        )
        .await;
        assert_eq!(status, 401, "{} after the promotion", header.0);
    }
    let (_, text) = send(
        reqwest::Method::GET,
        b.url("/rooms/ground/members"),
        Some(("x-session-token", &b.master)),
        None,
    )
    .await;
    assert!(
        !text.contains("\"scout\""),
        "it left the loca it sat in: {text}"
    );

    // The new key works as any Master Agent's: no loca it did not open, a
    // loca of its own on the floor it was given.
    let ma = session(&b.base, ("x-admin-token", &key), "scout", "agent").await;
    let (status, _) = send(
        reqwest::Method::GET,
        b.url("/rooms/ground/messages"),
        Some(("x-session-token", &ma)),
        None,
    )
    .await;
    assert_ne!(status, 200, "a loca it did not open stays shut");
    let (status, text) = send(
        reqwest::Method::POST,
        b.url("/rooms"),
        Some(("x-session-token", &ma)),
        Some(serde_json::json!({ "name": "scout-work", "group": b.floor })),
    )
    .await;
    assert_eq!(status, 201, "{text}");

    // The name stays its own, and it is not made twice.
    let (status, _) = send(
        reqwest::Method::POST,
        b.url("/members"),
        Some(root),
        Some(serde_json::json!({ "name": "scout", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, 409, "the name is still worn");
    assert_eq!(promote(&b, "scout").await.0, 404, "already a Master Agent");
}
