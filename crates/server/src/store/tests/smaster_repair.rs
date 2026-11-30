//! Up to 0.28, revoking a Smaster's first key under Profile → Keys also
//! closed their registry row while they went on as a Smaster with a backup
//! key: the Master could no longer remove them. Opening the store reopens
//! such a row, once, and leaves a Smaster the Master removed alone.

use rusqlite::{params, Connection};

use super::super::{secret_hash, Store};

const AT: u64 = 1_800_000_000_000;

/// A database as 0.28 left it: `stranded` revoked its first key and kept a
/// backup; `removed` was removed by the Master.
fn stranded_database(path: &std::path::Path) {
    let store = Store::open(path.to_str()).unwrap();
    let stranded = store
        .add_smaster("sm_stranded-code", "stranded", AT)
        .unwrap();
    store
        .create_credential(
            &stranded.principal_id,
            "backup",
            "ak_stranded-backup",
            AT + 1,
        )
        .unwrap();
    let removed = store.add_smaster("sm_removed-code", "removed", AT).unwrap();
    store.remove_smaster(&removed.principal_id, AT + 2).unwrap();
    drop(store);
    // Exactly the rows 0.28's `revoke_credential` wrote for a Smaster's
    // first key.
    let conn = Connection::open(path).unwrap();
    let hash = secret_hash("sm_stranded-code");
    conn.execute(
        "UPDATE credentials SET revoked_at = ?2 WHERE secret_hash = ?1",
        params![hash, AT + 3],
    )
    .unwrap();
    conn.execute(
        "UPDATE smasters SET revoked_at = ?2 WHERE secret_hash = ?1",
        params![hash, AT + 3],
    )
    .unwrap();
}

fn live_names(store: &Store) -> Vec<String> {
    let mut names: Vec<String> = store
        .load_smasters()
        .unwrap()
        .into_iter()
        .map(|record| record.name)
        .collect();
    names.sort();
    names
}

#[test]
fn the_repair_reopens_a_stranded_rank_once_and_counts_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stranded.db");
    stranded_database(&path);
    let conn = Connection::open(&path).unwrap();
    assert_eq!(
        super::super::smasters::reopen_stranded_ranks(&conn).unwrap(),
        1
    );
    assert_eq!(
        super::super::smasters::reopen_stranded_ranks(&conn).unwrap(),
        0,
        "a second run changes nothing"
    );
}

#[test]
fn opening_the_store_reopens_a_stranded_rank_and_not_a_removed_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("open.db");
    stranded_database(&path);
    let store = Store::open(path.to_str()).unwrap();
    assert_eq!(live_names(&store), ["stranded"]);
    // The backup key still proves the same Smaster; the first key does not.
    let principal = store
        .principal_for_credential("ak_stranded-backup")
        .unwrap();
    assert_eq!(principal.role, super::super::BuildingRole::Smaster);
    assert!(store.principal_for_credential("sm_stranded-code").is_none());
    // And now the Master can end them: every key, the rank, the person.
    let ended = store
        .remove_smaster(&principal.id, AT + 10)
        .unwrap()
        .expect("a live rank");
    assert_eq!(ended.credential_ids.len(), 1);
    assert!(store
        .principal_for_credential("ak_stranded-backup")
        .is_none());
    assert!(live_names(&store).is_empty());
    drop(store);
    let store = Store::open(path.to_str()).unwrap();
    assert!(
        live_names(&store).is_empty(),
        "a removed rank stays removed"
    );
}

/// A Smaster who revoked their only key under 0.28 is reopened too: they
/// have no live key, and the Master can now remove them (or give a key).
#[test]
fn a_stranded_rank_with_no_live_key_is_reopened_and_removable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyless.db");
    {
        let store = Store::open(path.to_str()).unwrap();
        store.add_smaster("sm_keyless-code", "keyless", AT).unwrap();
    }
    let conn = Connection::open(&path).unwrap();
    let hash = secret_hash("sm_keyless-code");
    for table in ["credentials", "smasters"] {
        conn.execute(
            &format!("UPDATE {table} SET revoked_at = ?2 WHERE secret_hash = ?1"),
            params![hash, AT + 1],
        )
        .unwrap();
    }
    assert_eq!(
        super::super::smasters::reopen_stranded_ranks(&conn).unwrap(),
        1
    );
    drop(conn);
    let store = Store::open(path.to_str()).unwrap();
    assert_eq!(live_names(&store), ["keyless"]);
    let principal = store.load_smasters().unwrap()[0].principal_id.clone();
    let ended = store.remove_smaster(&principal, AT + 2).unwrap().unwrap();
    assert!(ended.credential_ids.is_empty());
    assert!(store.active_principal(&principal).is_none());
}
