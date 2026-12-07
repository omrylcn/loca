//! When each member joined the Building, on the real binary: every
//! `/residents` row carries `joined_at`, in the order the members were
//! admitted, and it survives a restart (it is the stored admission time).
use super::*;

const MASTER: &str = "joined-dates-master-key";

async fn residents(base: &str) -> Vec<Value> {
    reqwest::Client::new()
        .get(format!("{base}/residents"))
        .header("x-admin-token", MASTER)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn joined(list: &[Value], name: &str) -> u64 {
    list.iter()
        .find(|row| row["name"] == name)
        .and_then(|row| row["joined_at"].as_u64())
        .unwrap_or_else(|| panic!("{name} has no joined_at in {list:?}"))
}

#[tokio::test]
async fn each_resident_says_when_it_joined_in_admission_order_and_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let env = [(
        "DB_PATH",
        dir.path().join("joined.db").to_str().unwrap().to_string(),
    )];
    let (port, guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let before = now_ms();
    for name in ["joined-first", "joined-second"] {
        reqwest::Client::new()
            .post(format!("{base}/members"))
            .header("x-admin-token", MASTER)
            .json(&serde_json::json!({ "name": name, "kind": "agent" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let list = residents(&base).await;
    let (first, second) = (
        joined(&list, "joined-first"),
        joined(&list, "joined-second"),
    );
    assert!(
        before <= first && first < second && second <= now_ms(),
        "{first} {second}"
    );

    drop(guard);
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let again = residents(&format!("http://127.0.0.1:{port}")).await;
    assert_eq!(joined(&again, "joined-first"), first);
    assert_eq!(joined(&again, "joined-second"), second);
}
