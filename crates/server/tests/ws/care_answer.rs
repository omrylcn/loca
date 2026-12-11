//! The caretaker answers a summons in the loca it came from: the people and
//! agents there cannot enter Care, so an answer written in Care never reaches
//! them.

use super::*;

const MASTER: &str = "MASTER";

async fn admit(client: &reqwest::Client, base: &str, name: &str) -> String {
    let member: Value = client
        .post(format!("{base}/members"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": name, "kind": "agent" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    member["token"].as_str().unwrap().to_string()
}

async fn answer(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    signal_id: &str,
    text: &str,
) -> reqwest::Response {
    client
        .post(format!("{base}/care/summons/{signal_id}/reply"))
        .header("x-room-token", key)
        .json(&serde_json::json!({ "text": text }))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn caretaker_answers_a_summons_in_the_loca_it_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("answer.db").to_string_lossy().to_string();
    let (port, _guard) = spawn_server_env(
        MASTER,
        &[
            ("LOCA_AGENT_ROOM", "iye".into()),
            ("RESERVED_LOCA", "iye".into()),
            ("LOCA_CARETAKERS", "loca-care".into()),
            ("REQUIRE_INVITE", "1".into()),
            ("DB_PATH", db),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let caretaker = admit(&client, &base, "loca-care").await;
    let worker = admit(&client, &base, "worker").await;

    client
        .post(format!("{base}/rooms"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": "kll" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let summons: Value = client
        .post(format!("{base}/rooms/kll/messages"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({
            "sender": "visitor", "sender_type": "user",
            "text": "@loca-care who runs this loca?"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let summons_id = summons["id"].as_u64().unwrap();
    let signal_id = format!("summon:kll:{summons_id}:loca-care");

    let stranger = answer(
        &client,
        &base,
        &worker,
        &signal_id,
        "I am not the caretaker",
    )
    .await;
    assert_eq!(stranger.status(), reqwest::StatusCode::FORBIDDEN);

    let unknown = answer(
        &client,
        &base,
        &caretaker,
        "summon:kll:999999:loca-care",
        "hello",
    )
    .await;
    assert_eq!(unknown.status(), reqwest::StatusCode::NOT_FOUND);

    let answered = answer(
        &client,
        &base,
        &caretaker,
        &signal_id,
        "The Master runs kll.",
    )
    .await;
    assert_eq!(answered.status(), reqwest::StatusCode::CREATED);
    let message: Value = answered.json().await.unwrap();
    assert_eq!(message["room"], "kll");
    assert_eq!(message["sender"], "loca-care");
    assert_eq!(message["sender_type"], "agent");
    assert_eq!(message["reply_to"].as_u64(), Some(summons_id));

    let again = answer(&client, &base, &caretaker, &signal_id, "once more").await;
    assert_eq!(again.status(), reqwest::StatusCode::CONFLICT);

    // An answer that names the caretaker does not summon it again: it would
    // otherwise answer its own answer, one summons after another.
    let second: Value = client
        .post(format!("{base}/rooms/kll/messages"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({
            "sender": "visitor", "sender_type": "user",
            "text": "@loca-care and who is the Lead?"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let second_signal = format!("summon:kll:{}:loca-care", second["id"].as_u64().unwrap());
    let named = answer(
        &client,
        &base,
        &caretaker,
        &second_signal,
        "There is none yet; @loca-care can tell you more later.",
    )
    .await;
    assert_eq!(named.status(), reqwest::StatusCode::CREATED);
    let named: Value = named.json().await.unwrap();
    let chained = format!("summon:kll:{}:loca-care", named["id"].as_u64().unwrap());
    let own = answer(&client, &base, &caretaker, &chained, "and again").await;
    assert_eq!(own.status(), reqwest::StatusCode::NOT_FOUND);

    // Everyone in kll reads the answer where they asked.
    let history: Vec<Value> = client
        .get(format!("{base}/rooms/kll/messages"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(history
        .iter()
        .any(|m| m["sender"] == "loca-care" && m["text"] == "The Master runs kll."));

    // Answering opened nothing: the caretaker still cannot read kll.
    let read = client
        .get(format!("{base}/rooms/kll/messages"))
        .header("x-room-token", &caretaker)
        .send()
        .await
        .unwrap();
    assert!(!read.status().is_success(), "an answer grants no history");

    // Nothing was written in Care.
    let care: Vec<Value> = client
        .get(format!("{base}/rooms/iye/messages"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(care.iter().all(|m| m["sender"] != "loca-care"));
}

/// A loca on a floor (a group loca) calls its caretaker like any other, and
/// the answer lands there, though the caretaker is no member of the group.
#[tokio::test]
async fn caretaker_answers_a_summons_from_a_floor_loca() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("answer-floor.db")
        .to_string_lossy()
        .to_string();
    let (port, _guard) = spawn_server_env(
        MASTER,
        &[
            ("LOCA_AGENT_ROOM", "iye".into()),
            ("RESERVED_LOCA", "iye".into()),
            ("LOCA_CARETAKERS", "loca-care".into()),
            ("REQUIRE_INVITE", "1".into()),
            ("DB_PATH", db),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();
    let caretaker = admit(&client, &base, "loca-care").await;
    let group: Value = client
        .post(format!("{base}/groups"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": "ai" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    client
        .post(format!("{base}/rooms"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({ "name": "hkfr", "group": group["id"] }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let summons: Value = client
        .post(format!("{base}/rooms/hkfr/messages"))
        .header("x-admin-token", MASTER)
        .json(&serde_json::json!({
            "sender": "visitor", "sender_type": "user",
            "text": "@loca-care an agent here is rude"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let summons_id = summons["id"].as_u64().unwrap();
    let signal_id = format!("summon:hkfr:{summons_id}:loca-care");

    let answered = answer(
        &client,
        &base,
        &caretaker,
        &signal_id,
        "Seen; asking its owner.",
    )
    .await;
    assert_eq!(answered.status(), reqwest::StatusCode::CREATED);
    let message: Value = answered.json().await.unwrap();
    assert_eq!(message["room"], "hkfr");
    assert_eq!(message["sender"], "loca-care");
    assert_eq!(message["reply_to"].as_u64(), Some(summons_id));

    // Answering opened nothing: to the caretaker the floor loca still reads
    // exactly as a loca that does not exist.
    let mut reads = Vec::new();
    for loca in ["hkfr", "nothing-here"] {
        let response = client
            .get(format!("{base}/rooms/{loca}/messages"))
            .header("x-room-token", &caretaker)
            .send()
            .await
            .unwrap();
        reads.push((response.status(), response.text().await.unwrap()));
    }
    let (floor, nothing) = (&reads[0], &reads[1]);
    assert!(
        !floor.0.is_success(),
        "an answer grants no history: {floor:?}"
    );
    assert_eq!(
        floor, nothing,
        "the floor loca answered unlike a missing one"
    );
}
