//! Locas saved with the retired 5-second quiet window take the new default,
//! once per database file; a value an operator chose, a loca with nothing
//! stored and a sealed loca keep what they have.

use protocol::RoomSettings;
use rusqlite::params;

use super::super::rooms::RETIRED_TURN_IDLE_MS;
use super::super::Store;

/// The settings record a 0.29 server stored for a loca nobody tuned: the whole
/// record, defaults included.
fn record(idle: u32) -> String {
    format!(
        r#"{{"rate_limit":10,"rate_window_secs":30,"live":false,"archived":false,"live_timeout_secs":120,"operators":[],"turn_max_messages":4,"turn_idle_ms":{idle},"turn_max_wait_ms":15000,"care_wait_secs":120,"care_cooldown_secs":300,"care_max_attempts":2,"care_context_messages":8,"care_recipient":{{"kind":"lead"}},"care_goal_secs":0,"care_task_secs":0,"care_silence_secs":0,"extensions":["notes","focus"]}}"#
    )
}

fn stored(store: &Store, room: &str) -> String {
    store
        .conn()
        .unwrap()
        .query_row(
            "SELECT settings FROM rooms WHERE room = ?1",
            params![room],
            |row| row.get(0),
        )
        .unwrap()
}

fn idle(store: &Store, room: &str) -> Option<u32> {
    let settings: serde_json::Value = serde_json::from_str(&stored(store, room)).unwrap();
    settings["turn_idle_ms"].as_u64().map(|v| v as u32)
}

fn insert(store: &Store, room: &str, settings: &str, sealed_at: Option<i64>) {
    store
        .conn()
        .unwrap()
        .execute(
            "INSERT INTO rooms (room, mode, settings, sealed_at) VALUES (?1, '{\"mode\":\"free\"}', ?2, ?3)",
            params![room, settings, sealed_at],
        )
        .unwrap();
}

#[test]
fn the_old_default_is_rewritten_once_and_nothing_else_is() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("loca.db");
    let store = Store::open(path.to_str()).unwrap();
    insert(&store, "untuned", &record(RETIRED_TURN_IDLE_MS), None);
    insert(&store, "tuned", &record(3_000), None);
    insert(&store, "slow", &record(8_000), None);
    insert(&store, "nothing-stored", "{}", None);
    insert(&store, "sealed", &record(RETIRED_TURN_IDLE_MS), Some(1));

    assert_eq!(store.adopt_turn_idle_default(1_500).unwrap(), 1);
    assert_eq!(idle(&store, "untuned"), Some(1_500));
    // Only that field changed, and the record still reads as settings.
    assert_eq!(stored(&store, "untuned"), record(1_500));
    let settings: RoomSettings = serde_json::from_str(&stored(&store, "untuned")).unwrap();
    assert_eq!(settings.turn_idle_ms, 1_500);
    assert_eq!(settings.turn_max_wait_ms, 15_000);
    assert_eq!(settings.turn_max_messages, 4);
    assert_eq!(stored(&store, "tuned"), record(3_000));
    assert_eq!(stored(&store, "slow"), record(8_000));
    assert_eq!(stored(&store, "nothing-stored"), "{}");
    assert_eq!(stored(&store, "sealed"), record(RETIRED_TURN_IDLE_MS));

    // Safe to run twice.
    assert_eq!(store.adopt_turn_idle_default(1_500).unwrap(), 0);
    assert_eq!(idle(&store, "untuned"), Some(1_500));

    // A 5,000 an operator sets afterwards is a choice: no later start-up
    // rewrites it.
    store
        .conn()
        .unwrap()
        .execute(
            "UPDATE rooms SET settings = ?2 WHERE room = ?1",
            params!["tuned", record(RETIRED_TURN_IDLE_MS)],
        )
        .unwrap();
    drop(store);
    let store = Store::open(path.to_str()).unwrap();
    assert_eq!(store.adopt_turn_idle_default(1_500).unwrap(), 0);
    assert_eq!(idle(&store, "tuned"), Some(RETIRED_TURN_IDLE_MS));
}

#[test]
fn a_building_that_keeps_five_seconds_as_its_default_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("loca.db");
    let store = Store::open(path.to_str()).unwrap();
    insert(&store, "untuned", &record(RETIRED_TURN_IDLE_MS), None);
    // TURN_IDLE_MS=5000 in the environment: the operator's default.
    assert_eq!(
        store.adopt_turn_idle_default(RETIRED_TURN_IDLE_MS).unwrap(),
        0
    );
    assert_eq!(stored(&store, "untuned"), record(RETIRED_TURN_IDLE_MS));
}

#[test]
fn a_memory_only_building_has_nothing_to_rewrite() {
    let store = Store::open(None).unwrap();
    assert_eq!(store.adopt_turn_idle_default(1_500).unwrap(), 0);
}
