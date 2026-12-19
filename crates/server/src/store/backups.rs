//! The Building's backups in the database: the Master's settings for them, and one row for each backup taken or tried.
//!
//! The settings are one `building_settings` row. A backup's row is written
//! `running` before its work begins and ends as `done` or `failed`; an index
//! allows one `running` row, so one backup is taken at a time whoever asks.
//! Rows are in the order of `seq`, never of the clock, which may move. The
//! zips are in the folder beside the database (`hub/backups.rs`).

use std::path::PathBuf;

use rusqlite::{OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use super::notifications::{insert_master_notice, MasterNotice, NotificationRow};
use super::{params, Store};

pub(crate) mod copy;
pub(crate) mod file_uses;

/// New table only: an older database opens with no backup taken yet.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS building_backups (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        id TEXT NOT NULL UNIQUE,
        file TEXT NOT NULL UNIQUE,
        kind TEXT NOT NULL,          -- 'nightly' or 'hand'
        night INTEGER,               -- the set time a nightly one is for
        asked_by TEXT,
        started_at INTEGER NOT NULL,
        finished_at INTEGER,
        bytes INTEGER NOT NULL DEFAULT 0,
        state TEXT NOT NULL,         -- 'running', 'done' or 'failed'
        reason TEXT,
        found INTEGER NOT NULL DEFAULT 0  -- 1: not taken here, only its name is known
    );
    CREATE UNIQUE INDEX IF NOT EXISTS building_backups_one_runs
        ON building_backups(state) WHERE state = 'running';
"#;

/// The backups' folder is the database file's name with this after it.
const FOLDER_SUFFIX: &str = "-backups";
const SETTINGS_KEY: &str = "backups";

/// What the Master set. Off, with these, until the Master changes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BackupSettings {
    pub on: bool,
    /// The minute of the day, in UTC.
    pub minute: u32,
    /// How many nights are kept.
    pub keep: u32,
    /// Only a set time after this is due: when it was turned on, when its
    /// time last changed, or the last night that was taken.
    pub since: u64,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            on: false,
            minute: 4 * 60,
            keep: 14,
            since: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupKind {
    Nightly,
    Hand,
}

impl BackupKind {
    fn text(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Hand => "hand",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupState {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupRow {
    /// Random; the only handle a route takes. The file is found by this row.
    pub id: String,
    /// The zip's file name inside the backups' folder.
    pub file: String,
    pub kind: BackupKind,
    pub night: Option<u64>,
    pub asked_by: Option<String>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub bytes: u64,
    pub state: BackupState,
    pub reason: Option<String>,
    /// A zip that no row named, found in the folder at a start. Its name is
    /// all this server knows of it: it never reads one.
    pub found: bool,
}

const COLUMNS: &str =
    "id, file, kind, night, asked_by, started_at, finished_at, bytes, state, reason, found";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BackupRow> {
    let ms = |value: i64| value.max(0) as u64;
    Ok(BackupRow {
        id: r.get(0)?,
        file: r.get(1)?,
        kind: match r.get::<_, String>(2)?.as_str() {
            "nightly" => BackupKind::Nightly,
            _ => BackupKind::Hand,
        },
        night: r.get::<_, Option<i64>>(3)?.map(ms),
        asked_by: r.get(4)?,
        started_at: ms(r.get(5)?),
        finished_at: r.get::<_, Option<i64>>(6)?.map(ms),
        bytes: ms(r.get(7)?),
        state: match r.get::<_, String>(8)?.as_str() {
            "running" => BackupState::Running,
            "done" => BackupState::Done,
            _ => BackupState::Failed,
        },
        reason: r.get(9)?,
        found: r.get(10)?,
    })
}

impl Store {
    /// `<database file>-backups`; `None` for a memory-only store.
    pub(crate) fn backups_dir(&self) -> Option<PathBuf> {
        self.folder_beside(FOLDER_SUFFIX)
    }

    /// The settings as saved; `None` while the Master never saved any.
    pub(crate) fn backup_settings(&self) -> rusqlite::Result<Option<BackupSettings>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        read_settings(&c)
    }

    /// Change the settings in one transaction: `change` gets what is saved
    /// then, so two changes at once both hold.
    pub(crate) fn change_backup_settings(
        &self,
        by_principal: Option<&str>,
        at: u64,
        change: impl FnOnce(Option<BackupSettings>) -> BackupSettings,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let settings = change(read_settings(&tx)?);
        tx.execute(
            super::building_settings::UPSERT,
            params![
                SETTINGS_KEY,
                settings_text(&settings)?,
                by_principal,
                at as i64
            ],
        )?;
        tx.commit()
    }

    /// Write a backup's `running` row; false when another one is running.
    pub(crate) fn begin_backup(&self, backup: &BackupRow) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        if c.query_row(
            "SELECT 1 FROM building_backups WHERE state = 'running'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some()
        {
            return Ok(false);
        }
        insert(&c, backup)?;
        Ok(true)
    }

    /// Record a finished zip that no row names (`hub/backups.rs` says when).
    pub(crate) fn adopt_backup(&self, backup: &BackupRow) -> rusqlite::Result<()> {
        match self.conn() {
            Some(c) => insert(&c, backup),
            None => Ok(()),
        }
    }

    /// Every row, the last written first.
    pub(crate) fn backups(&self) -> rusqlite::Result<Vec<BackupRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM building_backups ORDER BY seq DESC"
        ))?;
        let rows = st.query_map([], row)?;
        rows.collect()
    }

    /// The running backup is done. What failed before it is settled, of its
    /// kind, and its rows go. A night is done for good: deleting its backup
    /// later does not make it due again, nor does a time moved while it was
    /// taken (the later `since` stays).
    pub(crate) fn finish_backup(&self, id: &str, bytes: u64, at: u64) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM building_backups WHERE state = 'failed'
                AND kind = (SELECT kind FROM building_backups WHERE id = ?1)",
            params![id],
        )?;
        tx.execute(
            "UPDATE building_backups SET state = 'done', bytes = ?2, finished_at = ?3, reason = NULL
              WHERE id = ?1",
            params![id, bytes as i64, at as i64],
        )?;
        let night: Option<i64> = tx.query_row(
            "SELECT night FROM building_backups WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        if let (Some(night), Some(mut settings)) = (night, read_settings(&tx)?) {
            settings.since = settings.since.max(night.max(0) as u64);
            tx.execute(
                "UPDATE building_settings SET value = ?2 WHERE key = ?1",
                params![SETTINGS_KEY, settings_text(&settings)?],
            )?;
        }
        tx.commit()
    }

    /// The running backup failed, for `reason`; the Master is told in the
    /// same transaction when `notice` is given. Older failures go, but not
    /// those of the same night: they count its tries.
    pub(crate) fn fail_backup(
        &self,
        id: &str,
        reason: &str,
        at: u64,
        notice: Option<&MasterNotice>,
    ) -> rusqlite::Result<Option<NotificationRow>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM building_backups WHERE state = 'failed'
                AND kind = (SELECT kind FROM building_backups WHERE id = ?1)
                AND (night IS NULL OR night IS NOT (SELECT night FROM building_backups WHERE id = ?1))",
            params![id],
        )?;
        tx.execute(
            "UPDATE building_backups SET state = 'failed', finished_at = ?3, reason = ?2
              WHERE id = ?1",
            params![id, reason, at as i64],
        )?;
        let told = notice
            .map(|notice| insert_master_notice(&tx, notice, at))
            .transpose()?;
        tx.commit()?;
        Ok(told)
    }

    /// Forget a backup's row, once its file is gone; a running one stays.
    pub(crate) fn forget_backup(&self, id: &str) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        c.execute(
            "DELETE FROM building_backups WHERE id = ?1 AND state <> 'running'",
            params![id],
        )?;
        Ok(())
    }
}

fn read_settings(c: &rusqlite::Connection) -> rusqlite::Result<Option<BackupSettings>> {
    let text: Option<String> = c
        .prepare_cached("SELECT value FROM building_settings WHERE key = ?1")?
        .query_row(params![SETTINGS_KEY], |r| r.get(0))
        .optional()?;
    text.map(|text| {
        serde_json::from_str(&text).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
    })
    .transpose()
}

fn settings_text(settings: &BackupSettings) -> rusqlite::Result<String> {
    serde_json::to_string(settings)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

fn insert(c: &rusqlite::Connection, b: &BackupRow) -> rusqlite::Result<()> {
    c.execute(
        &format!(
            "INSERT INTO building_backups ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        ),
        params![
            b.id,
            b.file,
            b.kind.text(),
            b.night.map(|n| n as i64),
            b.asked_by,
            b.started_at as i64,
            b.finished_at.map(|n| n as i64),
            b.bytes as i64,
            match b.state {
                BackupState::Running => "running",
                BackupState::Done => "done",
                BackupState::Failed => "failed",
            },
            b.reason,
            b.found
        ],
    )?;
    Ok(())
}
