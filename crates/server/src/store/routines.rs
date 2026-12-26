//! Routines on disk: each recurring job of a loca with its owner and watchers, and one record per period, done or not.
//!
//! A routine is declared by the loca's Operator or a rank, never by words in
//! the chat. Its periods live in `routine_periods`, one row per week or month
//! (keyed by its name, `2026-W52` or `2026-12`), never as a Loca Board task.
//! Every table carries the loca's name, so a renamed loca keeps its routines
//! and a deleted one loses them (`ROOM_KEYED_TABLES`); they are archived with
//! the loca.
//!
//! Every change goes through `commit_routine`: the routine, its periods, the
//! Journal line and the reminders it sends are one transaction, taken only
//! while the routine is still at the revision the caller read.

use protocol::{CadenceKind, CareSignal, JournalEntry};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};

use super::notifications::{insert_notification, NewNotification, NotificationRow};
use super::{PrincipalIdentity, Store};

/// New tables only: a database from before opens unchanged.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS routines (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        room TEXT NOT NULL,
        title TEXT NOT NULL,
        owner_principal TEXT NOT NULL,
        cadence_kind TEXT NOT NULL,
        cadence_day INTEGER NOT NULL,
        due_minute INTEGER NOT NULL,
        utc_offset_min INTEGER NOT NULL,
        created_by TEXT NOT NULL,
        created_principal TEXT,
        paused INTEGER NOT NULL DEFAULT 0,
        owner_left INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        rev INTEGER NOT NULL DEFAULT 1,
        next_due_at INTEGER,
        held INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS routines_by_room ON routines (room, id);
    CREATE TABLE IF NOT EXISTS routine_watchers (
        room TEXT NOT NULL,
        routine_id INTEGER NOT NULL,
        principal TEXT NOT NULL,
        PRIMARY KEY (routine_id, principal)
    );
    CREATE TABLE IF NOT EXISTS routine_periods (
        room TEXT NOT NULL,
        routine_id INTEGER NOT NULL,
        period TEXT NOT NULL,
        due_at INTEGER NOT NULL,
        done_by TEXT,
        done_at INTEGER,
        note TEXT,
        reminded_at INTEGER,
        attempts INTEGER NOT NULL DEFAULT 0,
        remind_at INTEGER,
        watchers_told INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (routine_id, period)
    );
    CREATE INDEX IF NOT EXISTS routine_periods_remind
        ON routine_periods (routine_id, remind_at) WHERE remind_at IS NOT NULL;
"#;

const COLUMNS: &str = "id, room, title, owner_principal, cadence_kind, cadence_day, due_minute, \
     utc_offset_min, created_by, paused, created_at, created_principal, owner_left, rev, \
     next_due_at, held";

/// How many of a routine's latest periods are read: what it shows and the
/// one to do now.
const PERIODS_READ: u32 = 10;

/// A routine as kept, with the principals it reminds besides its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoutineRecord {
    pub id: u64,
    pub room: String,
    pub title: String,
    /// The one principal who does it.
    pub owner_principal: String,
    pub cadence_kind: CadenceKind,
    /// 1 (Monday) … 7 for a weekly routine; 1 … 31 for a monthly one.
    pub cadence_day: u8,
    /// Minutes after local midnight.
    pub due_minute: u16,
    /// Local time minus UTC, in minutes, fixed when it was set.
    pub utc_offset_min: i16,
    /// Who else is reminded, by principal, in the order given.
    pub watchers: Vec<String>,
    /// The name the server verified for whoever declared it, and their
    /// principal when they have one.
    pub created_by: String,
    pub created_principal: Option<String>,
    pub paused: bool,
    /// The server paused it because its owner left the loca.
    pub owner_left: bool,
    pub created_at: u64,
    /// Rises by one with every commit.
    pub rev: u64,
    /// When the first period with no row yet is due; `None` while paused.
    pub next_due_at: Option<u64>,
    /// Something came due while the loca was closed or the extension off.
    pub held: bool,
}

/// One week or month of a routine as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PeriodRecord {
    /// `2026-W52` or `2026-12`.
    pub key: String,
    pub due_at: u64,
    /// The principal who marked it done.
    pub done_by: Option<String>,
    pub done_at: Option<u64>,
    pub note: Option<String>,
    pub reminded_at: Option<u64>,
    /// The last reminder step taken; 0 before the first.
    pub attempts: u32,
    /// When the next step is; `None` when there is none to come.
    pub remind_at: Option<u64>,
    pub watchers_told: bool,
}

/// A routine with its latest periods, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoutineState {
    pub record: RoutineRecord,
    pub periods: Vec<PeriodRecord>,
}

/// What `insert_routine` came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RoutineInsert {
    Kept(RoutineRecord),
    /// The loca holds `max` routines already.
    Full,
    NoStorage,
}

/// What is written together with a routine's next state.
#[derive(Default)]
pub(crate) struct RoutineEffects<'a> {
    /// A period that no longer exists.
    pub dropped: Option<&'a str>,
    /// Attention keys (`routine:3:2026-W52`) whose reminders are over, each
    /// with everything under it.
    pub settled: &'a [String],
    pub journal: Option<&'a JournalEntry>,
    pub reminders: &'a [CareSignal],
    pub notices: &'a [RoutineNotice],
    pub at: u64,
}

/// A Building notification to a person a reminder would not reach: they
/// have no connection in the loca.
pub(crate) struct RoutineNotice {
    pub principal: String,
    /// The attention key of its reminder (`routine:3:2026-W52:pr_x`): what
    /// ends the reminder marks this read.
    pub key: String,
    pub title: String,
    pub body: &'static str,
}

/// A running routine as the sweep first looks at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunningRoutine {
    pub room: String,
    pub id: u64,
    pub owner: String,
    pub held: bool,
    /// A period or a reminder has come due.
    pub due: bool,
}

fn record_from(row: &Row<'_>) -> rusqlite::Result<RoutineRecord> {
    let kind: String = row.get(4)?;
    Ok(RoutineRecord {
        id: row.get(0)?,
        room: row.get(1)?,
        title: row.get(2)?,
        owner_principal: row.get(3)?,
        cadence_kind: CadenceKind::parse(&kind).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                format!("unknown cadence {kind}").into(),
            )
        })?,
        cadence_day: row.get(5)?,
        due_minute: row.get(6)?,
        utc_offset_min: row.get(7)?,
        watchers: Vec::new(),
        created_by: row.get(8)?,
        paused: row.get::<_, i64>(9)? != 0,
        created_at: row.get(10)?,
        created_principal: row.get(11)?,
        owner_left: row.get(12)?,
        rev: row.get(13)?,
        next_due_at: row.get(14)?,
        held: row.get(15)?,
    })
}

fn read_periods(c: &Connection, id: u64) -> rusqlite::Result<Vec<PeriodRecord>> {
    let mut statement = c.prepare_cached(
        "SELECT period, due_at, done_by, done_at, note, reminded_at, attempts, remind_at,
                watchers_told
           FROM routine_periods WHERE routine_id = ?1
          ORDER BY due_at DESC, period DESC LIMIT ?2",
    )?;
    let rows = statement.query_map(params![id, PERIODS_READ], |row| {
        Ok(PeriodRecord {
            key: row.get(0)?,
            due_at: row.get(1)?,
            done_by: row.get(2)?,
            done_at: row.get(3)?,
            note: row.get(4)?,
            reminded_at: row.get(5)?,
            attempts: row.get(6)?,
            remind_at: row.get(7)?,
            watchers_told: row.get(8)?,
        })
    })?;
    rows.collect()
}

fn write_periods(c: &Connection, state: &RoutineState) -> rusqlite::Result<()> {
    let mut statement = c.prepare_cached(
        "INSERT OR REPLACE INTO routine_periods
             (room, routine_id, period, due_at, done_by, done_at, note, reminded_at, attempts,
              remind_at, watchers_told)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    for row in &state.periods {
        statement.execute(params![
            state.record.room,
            state.record.id,
            row.key,
            row.due_at,
            row.done_by,
            row.done_at,
            row.note,
            row.reminded_at,
            row.attempts,
            row.remind_at,
            row.watchers_told,
        ])?;
    }
    Ok(())
}

/// End every reminder filed under `key` in `room`, delivered or not.
fn settle_reminders(c: &Connection, room: &str, key: &str, at: u64) -> rusqlite::Result<()> {
    let attention = format!("attention:{room}:{key}");
    c.execute(
        "UPDATE attentions SET resolved_at = COALESCE(resolved_at, ?2)
          WHERE id = ?1 OR substr(id, 1, length(?1) + 1) = ?1 || ':'",
        params![attention, at],
    )?;
    c.execute(
        "UPDATE care_outbox SET acked_at = COALESCE(acked_at, ?2)
          WHERE attention_id = ?1 OR substr(attention_id, 1, length(?1) + 1) = ?1 || ':'",
        params![attention, at],
    )?;
    // The unread notices of the same reminders. The needles are whole JSON
    // values, or one up to the next part of the key.
    c.execute(
        "UPDATE notification_receipts SET read_at = ?3
          WHERE read_at IS NULL AND notification_id IN (
                SELECT id FROM notifications
                 WHERE sender_principal = 'loca'
                   AND (instr(audience, ?1) > 0 OR instr(audience, ?2) > 0))",
        params![
            format!("\"routine\":\"{key}\""),
            format!("\"routine\":\"{key}:"),
            at
        ],
    )?;
    Ok(())
}

fn write_notice(
    tx: &Transaction<'_>,
    notice: &RoutineNotice,
    at: u64,
) -> rusqlite::Result<NotificationRow> {
    insert_notification(
        tx,
        &NewNotification {
            sender_principal: "loca",
            sender_name: "Loca",
            audience: &serde_json::json!({ "person": true, "routine": notice.key }).to_string(),
            title: &notice.title,
            body: notice.body,
            created_at: at,
        },
        std::slice::from_ref(&notice.principal),
    )
}

fn read_watchers(c: &Connection, id: u64) -> rusqlite::Result<Vec<String>> {
    let mut statement = c.prepare_cached(
        "SELECT principal FROM routine_watchers WHERE routine_id = ?1 ORDER BY rowid",
    )?;
    let rows = statement.query_map(params![id], |row| row.get(0))?;
    rows.collect()
}

fn write_watchers(c: &Connection, record: &RoutineRecord) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM routine_watchers WHERE routine_id = ?1",
        params![record.id],
    )?;
    let mut statement = c.prepare_cached(
        "INSERT OR IGNORE INTO routine_watchers (room, routine_id, principal) VALUES (?1, ?2, ?3)",
    )?;
    for principal in &record.watchers {
        statement.execute(params![record.room, record.id, principal])?;
    }
    Ok(())
}

fn with_parts(c: &Connection, mut record: RoutineRecord) -> rusqlite::Result<RoutineState> {
    record.watchers = read_watchers(c, record.id)?;
    let periods = read_periods(c, record.id)?;
    Ok(RoutineState { record, periods })
}

impl Store {
    /// Keep a new routine and its watchers as one commit, unless the loca
    /// holds `max` already; `record.id` is ignored and the kept routine,
    /// with the id it was given, returned.
    pub(crate) fn insert_routine(
        &self,
        record: &RoutineRecord,
        max: usize,
    ) -> rusqlite::Result<RoutineInsert> {
        let Some(mut c) = self.conn() else {
            return Ok(RoutineInsert::NoStorage);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_unsealed_room(&tx, &record.room)?;
        let held: usize = tx.query_row(
            "SELECT COUNT(*) FROM routines WHERE room = ?1",
            params![record.room],
            |row| row.get(0),
        )?;
        if held >= max {
            return Ok(RoutineInsert::Full);
        }
        tx.execute(
            "INSERT INTO routines (room, title, owner_principal, cadence_kind, cadence_day,
                 due_minute, utc_offset_min, created_by, created_principal, paused, created_at,
                 rev, next_due_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                record.room,
                record.title,
                record.owner_principal,
                record.cadence_kind.as_str(),
                record.cadence_day,
                record.due_minute,
                record.utc_offset_min,
                record.created_by,
                record.created_principal,
                record.paused,
                record.created_at,
                record.rev,
                record.next_due_at,
            ],
        )?;
        let kept = RoutineRecord {
            id: u64::try_from(tx.last_insert_rowid()).unwrap_or_default(),
            ..record.clone()
        };
        write_watchers(&tx, &kept)?;
        tx.commit()?;
        Ok(RoutineInsert::Kept(kept))
    }

    /// Write `next`, a routine's state one revision on, with its `effects`,
    /// as one commit; the notices as their people read them. `Ok(None)`, and
    /// nothing written: the routine has changed since it was read, or is
    /// gone. Who declared it and when stay.
    pub(crate) fn commit_routine(
        &self,
        next: &RoutineState,
        effects: &RoutineEffects<'_>,
    ) -> rusqlite::Result<Option<Vec<NotificationRow>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let record = &next.record;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_unsealed_room(&tx, &record.room)?;
        let changed = tx.execute(
            "UPDATE routines SET title = ?4, owner_principal = ?5, cadence_kind = ?6,
                 cadence_day = ?7, due_minute = ?8, utc_offset_min = ?9, paused = ?10,
                 owner_left = ?11, next_due_at = ?12, held = ?13, rev = ?3
              WHERE room = ?1 AND id = ?2 AND rev = ?3 - 1",
            params![
                record.room,
                record.id,
                record.rev,
                record.title,
                record.owner_principal,
                record.cadence_kind.as_str(),
                record.cadence_day,
                record.due_minute,
                record.utc_offset_min,
                record.paused,
                record.owner_left,
                record.next_due_at,
                record.held,
            ],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        write_watchers(&tx, record)?;
        if let Some(dropped) = effects.dropped {
            tx.execute(
                "DELETE FROM routine_periods WHERE routine_id = ?1 AND period = ?2",
                params![record.id, dropped],
            )?;
        }
        write_periods(&tx, next)?;
        for key in effects.settled {
            settle_reminders(&tx, &record.room, key, effects.at)?;
        }
        for signal in effects.reminders {
            Self::write_care(&tx, &signal.room, signal)?;
        }
        if let Some(entry) = effects.journal {
            Self::write_journal(&tx, entry)?;
        }
        let notices = effects
            .notices
            .iter()
            .map(|notice| write_notice(&tx, notice, effects.at))
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(Some(notices))
    }

    /// Delete routine `id` of `room` with its watchers, its periods and what
    /// is left of its reminders, as one commit. `Ok(false)`: no such routine.
    pub(crate) fn delete_routine(&self, room: &str, id: u64, at: u64) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(false);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = tx.execute(
            "DELETE FROM routines WHERE room = ?1 AND id = ?2",
            params![room, id],
        )?;
        if deleted == 0 {
            return Ok(false);
        }
        for table in ["routine_watchers", "routine_periods"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE routine_id = ?1"),
                params![id],
            )?;
        }
        settle_reminders(&tx, room, &format!("routine:{id}"), at)?;
        tx.commit()?;
        Ok(true)
    }

    /// Routine `id` of `room`, with its watchers and its latest periods.
    pub(crate) fn routine(&self, room: &str, id: u64) -> rusqlite::Result<Option<RoutineState>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let record = c
            .query_row(
                &format!("SELECT {COLUMNS} FROM routines WHERE room = ?1 AND id = ?2"),
                params![room, id],
                record_from,
            )
            .optional()?;
        record.map(|record| with_parts(&c, record)).transpose()
    }

    /// Every routine of `room`, paused ones included, oldest first.
    pub(crate) fn room_routines(&self, room: &str) -> rusqlite::Result<Vec<RoutineState>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let records: Vec<RoutineRecord> = {
            let mut statement = c.prepare(&format!(
                "SELECT {COLUMNS} FROM routines WHERE room = ?1 ORDER BY id"
            ))?;
            let rows = statement.query_map(params![room], record_from)?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        records
            .into_iter()
            .map(|record| with_parts(&c, record))
            .collect()
    }

    /// Every routine that is not paused, in every loca, and whether anything
    /// of it has come due by `now`.
    pub(crate) fn running_routines(&self, now: u64) -> rusqlite::Result<Vec<RunningRoutine>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut statement = c.prepare_cached(
            "SELECT room, id, owner_principal, held,
                    COALESCE(next_due_at <= ?1, 0) OR EXISTS(
                        SELECT 1 FROM routine_periods p
                         WHERE p.routine_id = routines.id AND p.remind_at <= ?1)
               FROM routines WHERE paused = 0 ORDER BY id",
        )?;
        let rows = statement.query_map(params![now], |row| {
            Ok(RunningRoutine {
                room: row.get(0)?,
                id: row.get(1)?,
                owner: row.get(2)?,
                held: row.get(3)?,
                due: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Who the principal `id` is or was: one that has been disabled too, so
    /// a record can still name them.
    pub(crate) fn principal_ever(&self, id: &str) -> rusqlite::Result<Option<PrincipalIdentity>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let mut statement = c.prepare_cached(
            "SELECT id, display_name, kind, building_role FROM principals WHERE id = ?1",
        )?;
        statement
            .query_row(params![id], super::identity::principal_from_row)
            .optional()
    }
}
