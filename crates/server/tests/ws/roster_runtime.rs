//! An agent whose runtime reported and then went quiet is marked `runtime_stale` in the hello roster of a socket that connects later, on the real binary.
//!
//! The rule and its transitions are proved on a test clock in
//! `crates/server/src/hub/tests/roster_runtime.rs`. This test runs the real
//! server's 15 s sweep against the real 60 s margin, so it waits for about a
//! minute and a quarter: it is the one check that the sweep is wired and that
//! the roster a new connection is first sent (`ws.rs`) carries the mark.
use super::*;

const MASTER: &str = "roster-runtime-master-key";
const ROOM: &str = "quiet-table";
const AGENT: &str = "quiet-agent";
/// The 60 s margin, the 15 s sweep and room for a slow machine.
const STALE_WITHIN: Duration = Duration::from_secs(120);

fn stale(members: &Value, name: &str) -> Option<bool> {
    members
        .as_array()?
        .iter()
        .find(|m| m["name"] == name)
        .map(|m| {
            m.get("runtime_stale")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
}

#[tokio::test]
async fn a_new_connections_first_roster_marks_an_agent_whose_runtime_went_quiet() {
    let (port, _server) = spawn_server_env(MASTER, &[]).await;
    create_test_room(port, MASTER, ROOM).await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let member: Value = client
        .post(format!("{base}/members"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": AGENT, "kind": "agent" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = member["token"].as_str().unwrap().to_string();
    keep_member_key(&base, AGENT, &key);
    let mut agent = connect_ws(port, ROOM, AGENT, "agent").await;
    let _ = wait_for(&mut agent, |frame| frame["t"] == "history").await;
    wait_for_member(&client, &base, ROOM, AGENT, None).await;

    // One report, then nothing: the session behind the socket has ended.
    client
        .post(format!("{base}/runtime/health"))
        .header("x-room-token", &key)
        .json(&serde_json::json!({ "wake": "IDLE", "ack": "IDLE" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let members_url = format!("{base}/rooms/{ROOM}/members");
    let rest = || async {
        let members: Value = client
            .get(&members_url)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        stale(&members, AGENT)
    };
    assert_eq!(rest().await, Some(false), "a fresh report is at the table");
    tokio::time::timeout(STALE_WITHIN, async {
        while rest().await != Some(true) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await
    .expect("the sweep marks the quiet runtime within its margin and one tick");

    // A watcher takes no seat, so the only roster it is sent is the hello.
    let (mut watcher, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{port}/ws?room={ROOM}&name=quiet-watch&type=user&watch=1"
    ))
    .await
    .unwrap();
    let hello = wait_for(&mut watcher, |frame| frame["t"] == "members").await;
    assert_eq!(stale(&hello["members"], AGENT), Some(true));
    // The seat is still held and its socket still open.
    agent
        .send(WsMessage::Text(
            serde_json::json!({ "t": "typing", "on": false })
                .to_string()
                .into(),
        ))
        .await
        .expect("the agent's socket is still open");
}
