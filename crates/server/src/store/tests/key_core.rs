//! The one path a key of an existing principal is written through
//! (`credentials::insert_credential`), as an invite's set-up meets it.

use rusqlite::params;

use super::super::Store;

const AT: u64 = 1_800_000_000_000;

/// A set-up claiming a key for a member whose principal is no longer live
/// is refused as "no such principal", not failed as storage.
#[test]
fn a_claim_for_a_disabled_principal_is_refused_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("claim.db").to_str()).unwrap();
    let member = store
        .add_member("mb_claim-core-0001", "gone", "agent", AT, "master")
        .unwrap();
    let principal = member.principal_id.clone().unwrap();
    store
        .conn()
        .unwrap()
        .execute(
            "UPDATE principals SET disabled_at = ?2 WHERE id = ?1",
            params![principal, AT + 1],
        )
        .unwrap();
    let refused = store.claim_member_key(
        "ivid_core",
        Some("claim-hash"),
        &principal,
        "Membership key",
        "mb_claimed-core-0002",
        AT + 2,
    );
    assert!(
        matches!(refused, Err(rusqlite::Error::QueryReturnedNoRows)),
        "{refused:?}"
    );
    assert!(store.principal_holding("mb_claimed-core-0002").is_none());
}
