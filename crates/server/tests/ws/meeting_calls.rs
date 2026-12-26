//! Calling a person into a Meeting over the real channel (MEET-11): the ring, the seat it gives, a person outside the Floor, and a restart in the middle.
use super::meeting_kit::*;
use super::moderation_kit::{master, none_within, post, take_session};
use super::*;

/// A loca `atelier` with Meeting on, on a Floor of its own; the Floor's id.
async fn floor_loca(base: &str, boss: &str) -> String {
    let auth = ("x-session-token", boss);
    let floor: Value = post(
        base,
        "/groups",
        auth,
        serde_json::json!({"name": "workshop"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let id = floor["id"].as_str().unwrap().to_string();
    let loca = serde_json::json!({"name": "atelier", "group": id, "extensions": ["meeting"]});
    assert_eq!(post(base, "/rooms", auth, loca).await.status(), 201);
    id
}

/// A member of the Building, on the Floor when one is given: their key,
/// session and principal.
async fn person(
    base: &str,
    boss: &str,
    floor: Option<&str>,
    name: &str,
) -> (String, String, String) {
    let admitted: Value = post(
        base,
        "/members",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name, "kind": "user"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let key = admitted["token"].as_str().unwrap().to_string();
    let session = take_session(base, ("x-room-token", &key), name).await;
    let id = principal(base, &session).await;
    if let Some(floor) = floor {
        let added = reqwest::Client::new()
            .put(format!("{base}/groups/{floor}/members/{id}"))
            .header("x-session-token", boss)
            .send()
            .await
            .unwrap();
        assert!(added.status().is_success(), "{name}: {}", added.status());
    }
    (key, session, id)
}

/// Who holds an invite to `atelier`, and at whose word.
async fn seats(base: &str) -> Vec<(String, String)> {
    let rows: Value = reqwest::Client::new()
        .get(format!("{base}/rooms/atelier/invites"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let said = |row: &Value, key: &str| row[key].as_str().unwrap().to_string();
    let rows = rows.as_array().unwrap().iter();
    rows.map(|row| (said(row, "name"), said(row, "issued_by")))
        .collect()
}

fn call_frame(principal: &str) -> Value {
    serde_json::json!({"t": "meeting_call", "room": "atelier", "principal": principal})
}

fn accept_frame(ring: &Value) -> Value {
    serde_json::json!({"t": "meeting_call_accept", "ring": ring})
}

#[tokio::test]
async fn a_floor_member_called_into_the_meeting_takes_a_seat_and_joins_on_the_device_that_answered()
{
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let floor = floor_loca(&base, &boss).await;
    let (_, deniz, deniz_id) = person(&base, &boss, Some(&floor), "deniz").await;
    let (_, ada, ada_id) = person(&base, &boss, Some(&floor), "ada").await;
    let (_, _, lale_id) = person(&base, &boss, None, "lale").await;
    super::moderation_kit::invite(&base, "atelier", "deniz").await;
    let _table = super::moderation_kit::seat(port, "atelier", &deniz).await;
    let (mut caller, _) = audio(port, &deniz).await;
    join(&mut caller, "atelier", "page-deniz").await;

    // The list: ada, whom the Floor lets in; not lale, who is not on it.
    send(
        &mut caller,
        serde_json::json!({"t": "meeting_callable", "room": "atelier"}),
    )
    .await;
    let list = frame(&mut caller, "meeting_callable").await;
    assert_eq!(
        list["people"],
        serde_json::json!([{"principal_id": ada_id, "name": "ada", "seated": false, "calling": false}])
    );
    // Someone outside the Floor is refused as someone who is not there.
    let outside = answer(&mut caller, call_frame(&lale_id)).await;
    let nobody = answer(&mut caller, call_frame("pr_nobody")).await;
    assert_eq!(
        (outside.as_str(), nobody.as_str()),
        ("forbidden", "forbidden")
    );

    let (mut desk, _) = audio(port, &ada).await;
    let (mut phone, _) = audio(port, &ada).await;
    send(&mut caller, call_frame(&ada_id)).await;
    let ring = frame(&mut desk, "meeting_ring").await;
    assert_eq!(ring["caller"]["principal_id"], deniz_id.as_str());
    assert_eq!(ring["loca"], "atelier");
    assert!(ring["left_ms"].as_u64().unwrap() <= 45_000);
    assert_eq!(
        frame(&mut phone, "meeting_ring").await["ring"],
        ring["ring"]
    );
    let ringing = frame(&mut caller, "meeting_call_state").await;
    assert_eq!(ringing["state"], "ringing");
    assert_eq!(seats(&base).await.len(), 1, "a ring gives no seat");

    send(&mut phone, accept_frame(&ring["ring"])).await;
    let accepted = frame(&mut phone, "meeting_call_accepted").await;
    assert_eq!(accepted["room"], "atelier");
    let over = frame(&mut desk, "meeting_ring_ended").await;
    assert_eq!(over["reason"], "answered_elsewhere");
    let given = seats(&base).await;
    assert!(
        given.contains(&("ada".into(), format!("operator:{deniz_id}"))),
        "{given:?}"
    );
    let line = &meeting_lines(&base, "atelier").await[0];
    assert_eq!(
        line["text"],
        "Meeting · @ada has a seat, called in by @deniz"
    );
    assert!(line.get("sender_principal").is_none(), "{line}");

    // The page opens the loca, then joins.
    let _ada_table = super::moderation_kit::seat(port, "atelier", &ada).await;
    send(
        &mut phone,
        serde_json::json!({"t": "meeting_join", "room": "atelier", "conn": "page-ada", "rejoin": true}),
    )
    .await;
    frame(&mut phone, "meeting_joined").await;
    connect(&mut phone, "atelier").await;
    roster_of(&mut caller, "atelier", &[&deniz_id, &ada_id], "connected").await;
}

#[tokio::test]
async fn a_restart_forgets_a_ring_and_keeps_a_seat_already_given() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let floor = floor_loca(&base, &boss).await;
    let (_, deniz, _) = person(&base, &boss, Some(&floor), "deniz").await;
    let (ada_key, ada, ada_id) = person(&base, &boss, Some(&floor), "ada").await;
    let (kerem_key, kerem, kerem_id) = person(&base, &boss, Some(&floor), "kerem").await;
    super::moderation_kit::invite(&base, "atelier", "deniz").await;
    let table = super::moderation_kit::seat(port, "atelier", &deniz).await;
    let (mut caller, _) = audio(port, &deniz).await;
    join(&mut caller, "atelier", "page-deniz").await;
    let (mut to_ada, _) = audio(port, &ada).await;
    let (mut to_kerem, _) = audio(port, &kerem).await;
    // ada rings; kerem took the call, and their page has not joined yet.
    send(&mut caller, call_frame(&ada_id)).await;
    let ringing = frame(&mut to_ada, "meeting_ring").await["ring"].clone();
    send(&mut caller, call_frame(&kerem_id)).await;
    let taken = frame(&mut to_kerem, "meeting_ring").await["ring"].clone();
    send(&mut to_kerem, accept_frame(&taken)).await;
    frame(&mut to_kerem, "meeting_call_accepted").await;

    drop((caller, to_ada, to_kerem, table, guard));
    wait_for_server_shutdown(port).await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    media
        .until("the new server's hello", |held| held.hellos >= 2)
        .await;

    let ada = take_session(&base, ("x-room-token", &ada_key), "ada").await;
    let (mut to_ada, _) = audio(port, &ada).await;
    send(&mut to_ada, accept_frame(&ringing)).await;
    let gone = frame(&mut to_ada, "meeting_ring_ended").await;
    assert_eq!(gone["reason"], "gone");
    none_within(&mut to_ada, 300, |v| v["t"] == "meeting_call_accepted").await;
    let names: Vec<String> = seats(&base).await.into_iter().map(|(n, _)| n).collect();
    assert!(!names.contains(&"ada".to_string()), "{names:?}");
    // The seat given before the restart stands, with its line, and its
    // person may join the meeting that media kept.
    assert!(names.contains(&"kerem".to_string()), "{names:?}");
    assert_eq!(meeting_lines(&base, "atelier").await.len(), 1);
    let kerem = take_session(&base, ("x-room-token", &kerem_key), "kerem").await;
    let _table = super::moderation_kit::seat(port, "atelier", &kerem).await;
    let (mut to_kerem, _) = audio(port, &kerem).await;
    join(&mut to_kerem, "atelier", "page-kerem").await;
}
