//! Emptying the write-ahead log into the database file, on a thread and a connection of its own, beside the requests that write.
//!
//! A commit only appends to the log (`synchronous = NORMAL`). The copy into
//! the database file (a checkpoint) is what waits for the disk, and SQLite
//! lets the commit that fills the log do it: that commit holds the store's
//! one connection, and mostly the hub's `rooms`, so on a busy disk everybody
//! waited behind it (ARCHITECTURE DATA-17). Here the commit only says that
//! the log is due. A passive checkpoint on another connection stands in no
//! writer's and no reader's way.
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};

use rusqlite::{hooks::Wal, wal::CheckpointMode, Connection, ErrorCode, OpenFlags};

use super::Store;
use crate::sync::RecoverMutex;

/// Pages in the log (4 KiB each) from which it is emptied, as in SQLite.
const DUE: i32 = 1_000;
/// Pages from which the commit empties it itself: the thread is gone or
/// cannot keep up, and the log must not grow without end (64 MiB).
const OVERDUE: i32 = 16_000;
/// How often one turn tries again for what was written while it copied.
const ROUNDS: usize = 5;

impl Store {
    /// Open the store the server runs on: as `open`, its checkpoints apart.
    /// Where that cannot be (a database without a log, `:memory:`), SQLite's
    /// own checkpoints stay, and the server serves.
    pub fn open_to_serve(path: Option<&str>) -> rusqlite::Result<Self> {
        let store = Self::open(path)?;
        if let Some(Err(error)) = path.map(|path| store.checkpoint_apart(path)) {
            tracing::warn!(%error, "a commit empties the write-ahead log itself: no thread does it");
        }
        Ok(store)
    }
    /// Take the checkpoints off the store's connection, for as long as the
    /// store lives. `path` is the database this store has open.
    fn checkpoint_apart(&self, path: &str) -> rusqlite::Result<()> {
        let Some(conn) = &self.conn else {
            return Ok(());
        };
        let own = beside(path)?;
        let (due, asked) = sync_channel(1);
        std::thread::Builder::new()
            .name("loca-checkpoint".into())
            .spawn(move || empty_when_asked(&own, &asked))
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        // Replaces SQLite's own checkpoint at 1000 pages.
        conn.lock_or_recover()
            .wal_hook(Some(after_commit(due, DUE, OVERDUE)))
    }
}

/// A connection of its own to a database in WAL mode. SQLite opens the log
/// with the first read; until then a checkpoint answers that all is well
/// and copies nothing.
fn beside(path: &str) -> rusqlite::Result<Connection> {
    let own = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    own.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
    match copy(&own) {
        // Another connection copies it just now: this one has the log open.
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {}
        copied => {
            copied?;
        }
    }
    Ok(own)
}

/// One passive checkpoint: the log's pages, and how many of them are copied.
fn copy(own: &Connection) -> rusqlite::Result<(i32, i32)> {
    let (pages, copied) = own.wal_checkpoint_v2(None::<&str>, CheckpointMode::PASSIVE)?;
    if pages < 0 {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
            Some("this connection has no write-ahead log open".into()),
        ));
    }
    Ok((pages, copied))
}

/// What a commit does about the log, told how many pages it holds now.
fn after_commit(
    due: SyncSender<()>,
    from: i32,
    overdue: i32,
) -> impl FnMut(&mut Wal, i32) -> rusqlite::Result<()> + Send + 'static {
    let mut told = false;
    move |wal, pages| {
        if pages >= from {
            // Full: it is asked already.
            let _ = due.try_send(());
        }
        let first = pages >= overdue && !told;
        told = pages >= overdue;
        if first {
            tracing::warn!(pages, "the write-ahead log is overdue: commits empty it");
        }
        if told {
            // The commit stands whatever comes of it; the next one tries again.
            if let Err(error) = wal.checkpoint() {
                tracing::warn!(%error, "the write-ahead log was not emptied");
            }
        }
        // An error here would report the commit, which is done, as failed.
        Ok(())
    }
}

/// Until the store is gone: empty the log each time a commit asks.
fn empty_when_asked(own: &Connection, asked: &Receiver<()>) {
    while asked.recv().is_ok() {
        if let Err(error) = empty(own) {
            tracing::warn!(%error, "the write-ahead log was not emptied; the next commit asks again");
        }
    }
}

/// Copy the log into the database file. Only a log copied to its last page
/// is begun again by the next commit, so what came meanwhile is copied too.
fn empty(own: &Connection) -> rusqlite::Result<()> {
    for _ in 0..ROUNDS {
        let (pages, copied) = copy(own)?;
        if copied >= pages {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    fn store() -> (tempfile::TempDir, PathBuf, Store) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("loca.db");
        let store = Store::open(path.to_str()).unwrap();
        // The log of the opening is out of the count.
        beside(path.to_str().unwrap()).unwrap();
        (dir, path, store)
    }
    /// Commits of about `pages` pages in all, each small enough for
    /// SQLite's cache: a larger one writes pages to the log twice.
    fn write(store: &Store, pages: usize) {
        fill(&store.conn.as_ref().unwrap().lock_or_recover(), pages);
    }
    fn fill(conn: &Connection, pages: usize) {
        conn.execute_batch("CREATE TABLE IF NOT EXISTS filler (b BLOB)")
            .unwrap();
        for _ in 0..pages.div_ceil(100) {
            conn.execute("INSERT INTO filler VALUES (zeroblob(400000))", [])
                .unwrap();
        }
    }
    /// The database file grows only by a checkpoint.
    fn size(path: &Path) -> u64 {
        std::fs::metadata(path).unwrap().len()
    }

    /// From how many pages SQLite empties the log in the commit itself; 0
    /// where that is off.
    fn by_a_commit(store: &Store) -> i32 {
        let conn = store.conn.as_ref().unwrap().lock_or_recover();
        conn.query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))
            .unwrap()
    }
    /// How often the log was begun again: the count in its head.
    fn begun(path: &Path) -> [u8; 4] {
        let log = std::fs::read(path.with_extension("db-wal")).unwrap();
        log[12..16].try_into().unwrap()
    }

    #[test]
    fn a_commit_that_fills_the_log_asks_and_copies_nothing() {
        let (_dir, path, store) = store();
        let (due, asked) = sync_channel(1);
        store
            .conn
            .as_ref()
            .unwrap()
            .lock_or_recover()
            .wal_hook(Some(after_commit(due, 1_200, 3_000)))
            .unwrap();
        let before = size(&path);
        // Past SQLite's own 1000, short of ours: nobody is asked.
        write(&store, 1_100);
        assert!(asked.try_recv().is_err(), "asked before it was due");
        write(&store, 300);
        assert!(asked.try_recv().is_ok(), "nobody was asked");
        assert_eq!(size(&path), before, "a commit copied the log itself");
        // Nobody comes: at the bound the commit does it.
        write(&store, 2_000);
        assert!(size(&path) > before, "the log grows without end");
    }

    #[test]
    fn the_log_is_emptied_while_a_request_holds_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("loca.db");
        let store = Store::open_to_serve(path.to_str()).unwrap();
        assert_eq!(by_a_commit(&store), 0, "a commit copies the log as well");
        // The opening may have asked already: begin with an empty log.
        beside(path.to_str().unwrap()).unwrap();
        write(&store, 100);
        let first = begun(&path);
        {
            // One request holds the store from before the log is due.
            let request = store.conn.as_ref().unwrap().lock_or_recover();
            let before = size(&path);
            fill(&request, DUE as usize + 200);
            let until = Instant::now() + Duration::from_secs(60);
            while size(&path) <= before {
                assert!(Instant::now() < until, "the log was never emptied");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // Copied whole, it is begun again instead of growing on: by the
        // first commit after the copy, so each one leaves it more time.
        let until = Instant::now() + Duration::from_secs(60);
        let mut pause = Duration::from_millis(5);
        while begun(&path) == first {
            assert!(Instant::now() < until, "the log was never begun again");
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(1));
            write(&store, 1);
        }
        let conn = store.conn.as_ref().unwrap().lock_or_recover();
        let whole: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(whole, "ok");
    }

    #[test]
    fn a_database_without_a_log_is_served_as_it_is() {
        assert!(!Store::open_to_serve(None).unwrap().is_persistent());
        let store = Store::open_to_serve(Some(":memory:")).unwrap();
        assert_eq!(by_a_commit(&store), 1_000, "nobody would empty a log");
    }

    #[test]
    fn a_copy_that_runs_already_does_not_stop_the_opening() {
        let (_dir, path, store) = store();
        let path = path.to_str().unwrap();
        // It holds the lock of the checkpoints when it waits for a reader.
        let mut other = beside(path).unwrap();
        let (waits, waiting) = sync_channel(1);
        other
            .busy_handler(Some(move |_| {
                let _ = waits.try_send(());
                std::thread::sleep(Duration::from_millis(1));
                true
            }))
            .unwrap();
        write(&store, 100);
        let reader = Connection::open(path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema")
            .unwrap();
        write(&store, 100);
        let copies = std::thread::spawn(move || {
            other.wal_checkpoint_v2(None::<&str>, CheckpointMode::RESTART)
        });
        waiting.recv().expect("the other copy did not wait");
        store.checkpoint_apart(path).unwrap();
        assert_eq!(by_a_commit(&store), 0, "a commit copies the log as well");
        reader.execute_batch("COMMIT").unwrap();
        copies.join().unwrap().unwrap();
    }
}
