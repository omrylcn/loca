//! The copies the server keeps of deleted locas: one row per zip in the `<database>-deleted-locas` folder beside the database.
//!
//! A row is written in the transaction that deletes the loca's records
//! (`delete_loca_records`), with the Master's notification beside it, so
//! "records deleted" and "copy recorded" happen together or not at all. The
//! zip itself is written before that transaction (`hub/loca_removal/copies.rs`):
//! a zip no row names is the trace of a delete that never committed, and the
//! records it copies are still in the database.

use std::path::PathBuf;

use rusqlite::OptionalExtension;

use super::super::notifications::{insert_master_notice, MasterNotice, NotificationRow};
use super::super::{params, Store};

/// New table only: an older database opens with no copy kept yet.
pub(in crate::store) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS deleted_loca_copies (
        id TEXT PRIMARY KEY,
        room TEXT NOT NULL,
        title TEXT NOT NULL,
        file TEXT NOT NULL UNIQUE,
        bytes INTEGER NOT NULL,
        deleted_by TEXT NOT NULL,
        deleted_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    );
"#;

/// The copies' folder is the database file's name with this after it.
pub(crate) const FOLDER_SUFFIX: &str = "-deleted-locas";

/// One kept copy of a deleted loca.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeletedLocaCopy {
    /// Random; the only handle a route takes. The file is found by this row.
    pub id: String,
    /// The loca's address (its id), sealed.
    pub room: String,
    /// The name people saw: its title, or its address when it had none.
    pub title: String,
    /// The zip's file name inside the copies' folder.
    pub file: String,
    pub bytes: u64,
    pub deleted_by: String,
    pub deleted_at: u64,
    pub expires_at: u64,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DeletedLocaCopy> {
    Ok(DeletedLocaCopy {
        id: r.get(0)?,
        room: r.get(1)?,
        title: r.get(2)?,
        file: r.get(3)?,
        bytes: r.get::<_, i64>(4)?.max(0) as u64,
        deleted_by: r.get(5)?,
        deleted_at: r.get::<_, i64>(6)?.max(0) as u64,
        expires_at: r.get::<_, i64>(7)?.max(0) as u64,
    })
}

const COLUMNS: &str = "id, room, title, file, bytes, deleted_by, deleted_at, expires_at";

/// Record `copy` (and tell the Master) inside the delete's transaction.
pub(super) fn record_copy(
    tx: &rusqlite::Transaction<'_>,
    copy: &DeletedLocaCopy,
    notice: Option<&MasterNotice>,
) -> rusqlite::Result<Option<NotificationRow>> {
    tx.execute(
        &format!(
            "INSERT INTO deleted_loca_copies ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
        ),
        params![
            copy.id,
            copy.room,
            copy.title,
            copy.file,
            copy.bytes as i64,
            copy.deleted_by,
            copy.deleted_at as i64,
            copy.expires_at as i64
        ],
    )?;
    notice
        .map(|notice| insert_master_notice(tx, notice, copy.deleted_at))
        .transpose()
}

impl Store {
    /// `<database file>-deleted-locas`; `None` for a memory-only store.
    pub(crate) fn deleted_copies_dir(&self) -> Option<PathBuf> {
        self.folder_beside(FOLDER_SUFFIX)
    }

    /// Every kept copy, the newest delete first.
    pub(crate) fn deleted_loca_copies(&self) -> rusqlite::Result<Vec<DeletedLocaCopy>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(&format!(
            "SELECT {COLUMNS} FROM deleted_loca_copies ORDER BY deleted_at DESC, id"
        ))?;
        let rows = st.query_map([], row)?;
        rows.collect()
    }

    pub(crate) fn deleted_loca_copy(&self, id: &str) -> rusqlite::Result<Option<DeletedLocaCopy>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            &format!("SELECT {COLUMNS} FROM deleted_loca_copies WHERE id = ?1"),
            params![id],
            row,
        )
        .optional()
    }

    /// Move a copy's end to `expires_at`; false when there is no such copy.
    pub(crate) fn keep_deleted_loca_copy(
        &self,
        id: &str,
        expires_at: u64,
    ) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let n = c.execute(
            "UPDATE deleted_loca_copies SET expires_at = ?2 WHERE id = ?1",
            params![id, expires_at as i64],
        )?;
        Ok(n > 0)
    }

    /// Forget a copy's row only if its time is still up at `now`: a keep
    /// committed after the sweep read its list wins. False when it stays.
    pub(crate) fn forget_expired_copy(&self, id: &str, now: u64) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let n = c.execute(
            "DELETE FROM deleted_loca_copies WHERE id = ?1 AND expires_at <= ?2",
            params![id, now as i64],
        )?;
        Ok(n > 0)
    }

    /// Forget a copy's row; false when there was none.
    pub(crate) fn forget_deleted_loca_copy(&self, id: &str) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let n = c.execute("DELETE FROM deleted_loca_copies WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }
}
