//! One person holds one seat in a loca, however many devices or credentials
//! they came with (AUTH-7), on the real binary with a stored Building: there
//! a session taken with a member's own key is bound to the principal, not to
//! the membership. A page signed in as an agent leaves the agent's kit alone.

use super::*;

const ROOT: &str = "one-seat-fixture-root";
const ROOM: &str = "north-field";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn stored_building(dir: &tempfile::TempDir) -> (String, ServerGuard) {
    let db = dir.path().join("one-seat.db");
    let (port, guard) = spawn_server_env(
        ROOT,
        &[
            ("DB_PATH", db.to_string_lossy().into_owned()),
            ("REQUIRE_INVITE", "1".into()),
        ],
    )
    .await;
    create_test_room(port, ROOT, ROOM).await;
    (format!("http://127.0.0.1:{port}"), guard)
}

/// A session taken with `credential` (a member's own key or an invite), as
/// each device takes its own.
async fn session_with(base: &str, credential: &str, name: &str, kind: &str) -> String {
    let response = reqwest::Client::new()
        .post(format!("{base}/sessions"))
        .header("x-room-token", credential)
        .json(&serde_json::json!({ "name": name, "kind": kind }))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success(), "{}", response.status());
    let body: Value = response.json().await.unwrap();
    body["session_token"].as_str().unwrap().to_string()
}

async fn sit(base: &str, session: &str, name: &str, kind: &str) -> Socket {
    let url = format!(
        "{}/ws?room={ROOM}&name={name}&type={kind}",
        base.replacen("http", "ws", 1)
    );
    let protocols = ["loca.v1".into(), format!("loca.session.{session}")];
    let mut ws = connect_ws_protocols(url, &protocols).await;
    let _ = wait_for(&mut ws, |v| v["t"] == "history").await;
    ws
}

async fn seated(base: &str) -> Vec<String> {
    let members: Vec<Value> = reqwest::Client::new()
        .get(format!("{base}/rooms/{ROOM}/members"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    members
        .iter()
        .map(|m| m["name"].as_str().unwrap().to_string())
        .collect()
}

async fn say(base: &str, text: &str) {
    let response = reqwest::Client::new()
        .post(format!("{base}/rooms/{ROOM}/messages"))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({ "sender": "master", "sender_type": "user", "text": text }))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success(), "{}", response.status());
}

#[tokio::test]
async fn a_person_on_two_devices_is_one_seat_and_both_go_on_reading() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _guard) = stored_building(&dir).await;
    admit(&base, ROOT, "ayse", "user").await;
    let key = kept_member_key(&base, "ayse");
    let invite = invite_for(&base, ROOT, ROOM, "ayse").await;

    let laptop_session = session_with(&base, &key, "ayse", "user").await;
    let phone_session = session_with(&base, &key, "ayse", "user").await;
    let tablet_session = session_with(&base, &invite, "ayse", "user").await;
    let mut laptop = sit(&base, &laptop_session, "ayse", "user").await;
    let mut phone = sit(&base, &phone_session, "ayse", "user").await;
    assert_eq!(seated(&base).await, ["ayse"], "two devices, one person");
    let mut tablet = sit(&base, &tablet_session, "ayse", "user").await;
    assert_eq!(seated(&base).await, ["ayse"], "her invite is the same seat");

    say(&base, "bread at noon").await;
    for device in [&mut laptop, &mut phone, &mut tablet] {
        let told = wait_for(device, |v| v["t"] == "msg" || v["t"] == "evicted").await;
        assert_eq!(told["message"]["text"], "bread at noon", "{told}");
    }

    // One device goes: the seat is still held by the others.
    phone.close(None).await.unwrap();
    while phone.next().await.is_some() {}
    tablet.close(None).await.unwrap();
    while tablet.next().await.is_some() {}
    say(&base, "soup at one").await;
    let told = wait_for(&mut laptop, |v| v["t"] == "msg" || v["t"] == "evicted").await;
    assert_eq!(told["message"]["text"], "soup at one", "{told}");
    assert_eq!(seated(&base).await, ["ayse"]);
    laptop.close(None).await.unwrap();
    tokio::time::timeout(ASYNC_STATE_HANG_GUARD, async {
        while !seated(&base).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the seat is free once the last device has gone");
}

/// The kit exits when its seat is taken and does not start again by itself:
/// a look at the web page with the agent's key must not end it.
#[tokio::test]
async fn a_page_signed_in_as_an_agent_leaves_its_kit_seated() {
    let dir = tempfile::tempdir().unwrap();
    let (base, _guard) = stored_building(&dir).await;
    let invite = invite_for(&base, ROOT, ROOM, "tern").await;
    let key = kept_member_key(&base, "tern");
    let url = format!(
        "{}/ws?room={ROOM}&name=tern&type=agent",
        base.replacen("http", "ws", 1)
    );
    let mut kit =
        connect_ws_protocols(url, &["loca.v1".into(), format!("loca.room.{invite}")]).await;
    let _ = wait_for(&mut kit, |v| v["t"] == "history").await;

    let page_session = session_with(&base, &key, "tern", "agent").await;
    let mut page = sit(&base, &page_session, "tern", "agent").await;
    say(&base, "bread at noon").await;
    for reader in [&mut kit, &mut page] {
        let told = wait_for(reader, |v| v["t"] == "msg" || v["t"] == "evicted").await;
        assert_eq!(told["message"]["text"], "bread at noon", "{told}");
    }
}
