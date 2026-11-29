//! `live_people_idle_secs` through `PUT /rooms/:id/settings`: the same
//! authority and the same bounds as `live_timeout_secs`, beside which it sits.

use super::*;

async fn put(base: &str, room: &str, auth: (&str, &str), body: Value) -> reqwest::Response {
    reqwest::Client::new()
        .put(format!("{base}/rooms/{room}/settings"))
        .header(auth.0, auth.1)
        .json(&body)
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn live_people_idle_is_set_like_the_live_timeout() {
    let (port, _g) = spawn_server_env("MASTER", &[("REQUIRE_SESSIONS", "1".into())]).await;
    create_test_room(port, "MASTER", "parlor1").await;
    create_test_room(port, "MASTER", "parlor2").await;
    let base = format!("http://127.0.0.1:{port}");
    let master = ("x-admin-token", "MASTER");
    put(
        &base,
        "parlor1",
        master,
        serde_json::json!({ "operators": ["op"] }),
    )
    .await;
    let op_key = invite_for(&base, "MASTER", "parlor1", "op").await;
    let op = session_with(&base, ("x-room-token", &op_key), "op", None).await;
    let guest_key = invite_for(&base, "MASTER", "parlor1", "guest").await;
    let guest = session_with(&base, ("x-room-token", &guest_key), "guest", None).await;

    let shown: Value = reqwest::Client::new()
        .get(format!("{base}/rooms/parlor1/settings"))
        .header("x-admin-token", "MASTER")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        shown["live_people_idle_secs"], 600,
        "ten minutes by default"
    );
    assert_eq!(shown["live_timeout_secs"], 120);

    // The loca's operator sets it, as they set the timeout.
    let own = put(
        &base,
        "parlor1",
        ("x-session-token", &op),
        serde_json::json!({ "live_people_idle_secs": 900 }),
    )
    .await;
    assert_eq!(own.status(), 200);
    let saved: Value = own.json().await.unwrap();
    assert_eq!(saved["live_people_idle_secs"], 900);

    // Whoever may not set the timeout may not set this either.
    for (room, who) in [("parlor2", &op), ("parlor1", &guest)] {
        for field in ["live_timeout_secs", "live_people_idle_secs"] {
            let refused = put(
                &base,
                room,
                ("x-session-token", who),
                serde_json::json!({ field: 300 }),
            )
            .await;
            assert_eq!(refused.status(), 401, "{field} in {room}");
        }
    }

    // The same bounds: any u32 is kept as sent (0 turns the rule off), and
    // anything else is refused the same way.
    for value in [serde_json::json!(0), serde_json::json!(u32::MAX)] {
        for field in ["live_timeout_secs", "live_people_idle_secs"] {
            let accepted = put(
                &base,
                "parlor1",
                master,
                serde_json::json!({ field: value }),
            )
            .await;
            assert_eq!(accepted.status(), 200, "{field} = {value}");
            let saved: Value = accepted.json().await.unwrap();
            assert_eq!(saved[field], value, "{field} kept as sent");
        }
    }
    for value in [
        serde_json::json!(-1),
        serde_json::json!(u64::from(u32::MAX) + 1),
        serde_json::json!("ten"),
    ] {
        let timeout = put(
            &base,
            "parlor1",
            master,
            serde_json::json!({ "live_timeout_secs": value }),
        )
        .await
        .status();
        let people = put(
            &base,
            "parlor1",
            master,
            serde_json::json!({ "live_people_idle_secs": value }),
        )
        .await
        .status();
        assert!(timeout.is_client_error(), "live_timeout_secs = {value}");
        assert_eq!(people, timeout, "live_people_idle_secs = {value}");
    }
}
