//! The Master's weekly notice while an agent has had no coworker for a week,
//! on a clock the test moves: not before the week, once per week, and not
//! again after a restart.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::hub::coworkers::manage::UNCLAIMED_WEEK_MS;
use crate::hub::tests::{
    critical_restart_hub, test_now_ms, turn_coworker_rules, TEST_CLOCK_LOCK, TEST_NOW,
};
use crate::hub::Hub;
use crate::store::Store;

const ROOT: &str = "weekly-fixture-root";
const T0: u64 = 1_800_000_000_000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

fn hub_on(db: &std::path::Path) -> Hub {
    let store = Arc::new(Store::open(db.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    hub
}

fn at(ms: u64) {
    TEST_NOW.store(T0 + ms, Ordering::Relaxed);
}

fn told(db: &std::path::Path) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM notifications WHERE title LIKE '%no coworker for a week'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn the_weekly_notice_goes_once_a_week_and_survives_a_restart() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("weekly.db");
    at(0);
    let hub = hub_on(&db);
    let master = hub.resolve_authority(Some(ROOT), None);
    assert!(master.principal_id.is_some() || hub.master_principal_id().is_some());
    hub.admit_member("drift-wk", "agent", "master").unwrap();
    at(DAY_MS);
    hub.weekly_unclaimed_notice();
    assert_eq!(told(&db), 0, "not before a week");
    at(UNCLAIMED_WEEK_MS + 1);
    hub.weekly_unclaimed_notice();
    assert_eq!(told(&db), 0, "never while the coworker rules are off");
    turn_coworker_rules(&hub, ROOT, true);
    hub.weekly_unclaimed_notice();
    assert_eq!(told(&db), 1, "once the agent has waited a week");
    at(UNCLAIMED_WEEK_MS + DAY_MS);
    hub.weekly_unclaimed_notice();
    assert_eq!(told(&db), 1, "once per week");
    drop(hub);
    let hub = hub_on(&db);
    hub.weekly_unclaimed_notice();
    assert_eq!(told(&db), 1, "a restart does not send it again");
    at(2 * UNCLAIMED_WEEK_MS + 2);
    hub.weekly_unclaimed_notice();
    assert_eq!(told(&db), 2, "the next week it goes again");
}
