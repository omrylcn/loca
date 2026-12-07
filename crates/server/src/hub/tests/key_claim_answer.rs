//! The Master's answer to a free key's request, through the hub: a failed
//! read of the account the request names binds nothing and tells nobody.

use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use super::super::KeyClaimError;
use super::{critical_restart_hub, test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::{NewRequest, NotificationPage, Store};
use crate::sync::RecoverMutex;

const T0: u64 = 1_800_000_000_000;
const DAY: u64 = 86_400_000;

/// The read fails, and the database is whole again by the time the binding
/// transaction runs (a transient fault): the name lock, taken after the
/// read, is held while the table the read needs is away.
#[test]
fn an_approval_whose_account_cannot_be_read_binds_nothing_and_tells_nobody() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    TEST_NOW.store(T0, Ordering::Relaxed);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("key-claim-answer.db");
    let store = Arc::new(Store::open_at(path.to_str(), T0).unwrap());
    let mut hub = critical_restart_hub(store.clone(), "MASTER");
    hub.now_ms = test_now_ms;
    let master = hub.resolve_authority(Some("MASTER"), None);
    assert!(master.principal_id.is_some(), "a Master principal");
    let ada = store
        .add_member("mb_answer-ada", "ada", "user", T0, "master")
        .unwrap()
        .principal_id
        .unwrap();
    let key = store
        .add_free_key("mb_answer-free", "member", None, T0, T0 + 7 * DAY)
        .unwrap();
    store
        .file_key_request(&NewRequest {
            free_key_id: &key.id,
            email: "ada@example.test",
            account_id: &ada,
            username: None,
            matched_by: "username",
            at: T0,
            expires_at: T0 + 3 * DAY,
            notice: None,
        })
        .unwrap();
    let request = store.latest_key_request(&key.id, T0).unwrap().unwrap().id;
    TEST_NOW.store(T0 + 1_000, Ordering::Relaxed);

    let other = rusqlite::Connection::open(&path).unwrap();
    other
        .execute_batch("ALTER TABLE member_suspensions RENAME TO member_suspensions_away")
        .unwrap();
    let names = hub.name_claims.lock_or_recover();
    let answer = std::thread::scope(|scope| {
        let (sent, answered) = mpsc::channel();
        let (hub, master, request) = (&hub, &master, &request);
        scope.spawn(move || sent.send(hub.decide_key_claim(master, request, true)));
        let early = answered.recv_timeout(Duration::from_secs(5));
        other
            .execute_batch("ALTER TABLE member_suspensions_away RENAME TO member_suspensions")
            .unwrap();
        drop(names);
        early.unwrap_or_else(|_| answered.recv().unwrap())
    });
    assert_eq!(answer, Err(KeyClaimError::Storage));
    let key_now = store.free_key("mb_answer-free").unwrap().unwrap();
    assert_eq!(key_now.claimed_by, None, "nothing was bound");
    let stored: i64 = other
        .query_row("SELECT COUNT(*) FROM notifications", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, 0, "nobody was told");

    // Asked again with the database whole, the key binds and its account
    // hears it.
    let bound = hub.decide_key_claim(&master, &request, true).unwrap();
    assert!(bound.starts_with("The key is now @ada's"), "{bound}");
    let page = NotificationPage {
        limit: 10,
        ..NotificationPage::default()
    };
    let (told, _) = store.notifications_for(&ada, page).unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].title, "A key was matched to your account");
}
