//! How hard the store's database connection waits for the disk: the
//! `synchronous` level it opens with.

use super::super::Store;

/// A store on a file database commits in WAL mode at `synchronous = NORMAL`
/// (1). At SQLite's default, FULL (2), every commit waits for the disk to
/// flush the WAL, and on a slow disk each message, join and seat write held
/// the store for hundreds of milliseconds, long enough that the whole server
/// stopped answering and its sockets timed out. NORMAL flushes only at a
/// checkpoint; in WAL mode the database cannot be corrupted by a crash or a
/// power loss, which can only take the last commits before it.
#[test]
fn file_store_commits_at_synchronous_normal_in_wal() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("durability.db");
    let store = Store::open(Some(path.to_str().unwrap())).unwrap();
    let conn = store.conn().unwrap();
    let journal: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    let synchronous: i64 = conn
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .unwrap();
    assert_eq!(journal.to_lowercase(), "wal");
    assert_eq!(synchronous, 1, "synchronous should be NORMAL (1)");
}
