//! A copy of the live database for a backup, and what it names: the one place besides the store that opens the database, and only to read it.
//!
//! The copy is made with `VACUUM INTO` on a read-only connection of its own
//! (ARCHITECTURE DATA-4, DATA-12): the store's one connection and its lock
//! are never taken, so everything goes on being written meanwhile, and the
//! copy is one moment of the database.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

/// The index of attachments: each file's SHA-256 and its size.
pub(crate) type Attachments = BTreeMap<String, i64>;

/// What a copied database names outside itself.
pub(crate) struct Contents {
    pub attachments: Attachments,
    /// The file of each kept copy of a deleted loca.
    pub deleted_locas: Vec<String>,
}

/// Why a copy is not one.
#[derive(Debug)]
pub(crate) enum CopyFault {
    Sqlite(rusqlite::Error),
    /// SQLite's own check found this.
    Unsound(String),
}

impl From<rusqlite::Error> for CopyFault {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

fn read_only(database: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.busy_timeout(Duration::from_secs(10))?;
    Ok(c)
}

/// The attachments the live database names now.
pub(crate) fn live_attachments(database: &Path) -> rusqlite::Result<Attachments> {
    attachments(&read_only(database)?)
}

/// Copy `database` into `into`, which is there and empty.
pub(crate) fn copy_database(database: &Path, into: &str) -> rusqlite::Result<()> {
    read_only(database)?.execute("VACUUM INTO ?1", [into])?;
    Ok(())
}

/// Check the copy and read what it names. The rows of the backups themselves
/// are taken out of it: the folder says which there are (`hub/backups.rs`),
/// and a restored Building must not believe an old list.
pub(crate) fn check_copy(copy: &Path) -> Result<Contents, CopyFault> {
    let c = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // Not a WAL database: it is read where nothing beside it can be written.
    // Its journal stays in memory: a copy half changed is thrown away whole.
    c.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;
    c.query_row("PRAGMA journal_mode = MEMORY", [], |_| Ok(()))?;
    c.execute("DELETE FROM building_backups", [])?;
    let said: String = c.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    if said != "ok" {
        return Err(CopyFault::Unsound(said));
    }
    let mut st = c.prepare("SELECT file FROM deleted_loca_copies ORDER BY file")?;
    let deleted_locas = st
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Contents {
        attachments: attachments(&c)?,
        deleted_locas,
    })
}

fn attachments(c: &Connection) -> rusqlite::Result<Attachments> {
    let mut st = c.prepare("SELECT sha, size FROM attachment_blobs")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}
