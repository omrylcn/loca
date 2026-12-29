//! Leaderboards on disk: each defined piece of work of a loca with its rules, and every attempt at it with its values.
//!
//! A board is defined by the loca's Operator or a rank, never by words in the
//! chat; an attempt is written only by its submitter's request and removed
//! only by a withdrawal. Both tables carry the loca's name, so a renamed loca
//! keeps them and a deleted one loses them (`ROOM_KEYED_TABLES`); they are
//! archived with the loca.
//!
//! A board's `rev` rises with every change, an attempt included. A rules
//! change and an attempt are each checked against the board as it stands
//! inside their own transaction (what it measures and whether it has
//! attempts; open, one value per metric, the participant's limit), so none
//! is lost to another at the same moment. A board and its attempts are read
//! together, so its table is always the one of its revision.

use protocol::{LeaderboardMetric, SenderType, Takers};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};

use super::Store;

/// New tables only: a database from before opens unchanged.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS leaderboards (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        room TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT,
        metrics TEXT NOT NULL,
        takers TEXT NOT NULL,
        named TEXT NOT NULL DEFAULT '[]',
        attempt_limit INTEGER,
        open INTEGER NOT NULL DEFAULT 1,
        created_by TEXT NOT NULL,
        created_principal TEXT,
        created_at INTEGER NOT NULL,
        rev INTEGER NOT NULL DEFAULT 1
    );
    CREATE INDEX IF NOT EXISTS leaderboards_by_room ON leaderboards (room, id);
    CREATE TABLE IF NOT EXISTS leaderboard_attempts (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        room TEXT NOT NULL,
        board_id INTEGER NOT NULL,
        principal TEXT NOT NULL,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        vals TEXT NOT NULL,
        note TEXT,
        at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS leaderboard_attempts_by_board
        ON leaderboard_attempts (board_id, principal);
    CREATE INDEX IF NOT EXISTS leaderboard_attempts_by_room ON leaderboard_attempts (room);
"#;

const COLUMNS: &str = "id, room, title, description, metrics, takers, named, attempt_limit, \
     open, created_by, created_principal, created_at, rev";

/// A board as kept.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LeaderboardRecord {
    pub id: u64,
    pub room: String,
    /// The name the server verified for whoever defined it, and their
    /// principal when they have one.
    pub created_by: String,
    pub created_principal: Option<String>,
    pub created_at: u64,
    /// Rises by one with every change, an attempt included.
    pub rev: u64,
    pub title: String,
    pub description: Option<String>,
    pub metrics: Vec<LeaderboardMetric>,
    pub takers: Takers,
    /// The principals who may take part when `takers` is `Named`.
    pub named: Vec<String>,
    pub attempt_limit: Option<u32>,
    pub open: bool,
}

/// An attempt as kept.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AttemptRecord {
    pub id: u64,
    pub board: u64,
    pub principal: String,
    /// Written as the submitter's name then; read as the name they have now.
    pub name: String,
    pub kind: SenderType,
    pub values: Vec<f64>,
    pub note: Option<String>,
    pub at: u64,
}

/// What `insert_leaderboard` came to.
#[derive(Debug, PartialEq)]
pub(crate) enum BoardInsert {
    /// Kept, under this id.
    Kept(u64),
    /// The loca holds `max` boards already.
    Full,
    NoStorage,
}

/// What `change_leaderboard` came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BoardChange<E> {
    Kept,
    NoBoard,
    /// Nothing was written: the change's own refusal.
    Refused(E),
}

/// What `insert_attempt` came to.
#[derive(Debug, PartialEq)]
pub(crate) enum AttemptInsert {
    Kept,
    NoBoard,
    Closed,
    /// Not one value per metric of the board as it stands.
    Shape,
    /// The participant has made the board's limit of attempts.
    OverLimit(u32),
    /// The board holds `max` attempts already.
    Full,
    NoStorage,
}

/// What `delete_attempt` came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AttemptDelete {
    Gone,
    NotFound,
    /// Another participant's, and the caller may remove only their own.
    NotYours,
}

fn kind_word(kind: SenderType) -> &'static str {
    match kind {
        SenderType::Agent => "agent",
        SenderType::User => "user",
    }
}

fn json_column<T: serde::de::DeserializeOwned>(row: &Row<'_>, at: usize) -> rusqlite::Result<T> {
    let text: String = row.get(at)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, error.into())
    })
}

fn json_text<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn record_from(row: &Row<'_>) -> rusqlite::Result<LeaderboardRecord> {
    let takers: String = row.get(5)?;
    Ok(LeaderboardRecord {
        id: row.get(0)?,
        room: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        metrics: json_column(row, 4)?,
        takers: serde_json::from_value(serde_json::Value::String(takers)).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, error.into())
        })?,
        named: json_column(row, 6)?,
        attempt_limit: row.get(7)?,
        open: row.get(8)?,
        created_by: row.get(9)?,
        created_principal: row.get(10)?,
        created_at: row.get(11)?,
        rev: row.get(12)?,
    })
}

fn attempt_from(row: &Row<'_>) -> rusqlite::Result<AttemptRecord> {
    let kind: String = row.get(4)?;
    Ok(AttemptRecord {
        id: row.get(0)?,
        board: row.get(1)?,
        principal: row.get(2)?,
        name: row.get(3)?,
        kind: if kind == "agent" {
            SenderType::Agent
        } else {
            SenderType::User
        },
        values: json_column(row, 5)?,
        note: row.get(6)?,
        at: row.get(7)?,
    })
}

fn takers_word(takers: Takers) -> String {
    match serde_json::to_value(takers) {
        Ok(serde_json::Value::String(word)) => word,
        _ => "everyone".into(),
    }
}

fn read_board(c: &Connection, room: &str, id: u64) -> rusqlite::Result<Option<LeaderboardRecord>> {
    c.query_row(
        &format!("SELECT {COLUMNS} FROM leaderboards WHERE room = ?1 AND id = ?2"),
        params![room, id],
        record_from,
    )
    .optional()
}

fn count(c: &Connection, sql: &str, values: impl rusqlite::Params) -> rusqlite::Result<u64> {
    c.query_row(sql, values, |row| row.get(0))
}

impl Store {
    /// Keep a new board unless the loca holds `max` already; `record.id` is
    /// ignored and the id it was given returned.
    pub(crate) fn insert_leaderboard(
        &self,
        record: &LeaderboardRecord,
        max: usize,
    ) -> rusqlite::Result<BoardInsert> {
        let Some(mut c) = self.conn() else {
            return Ok(BoardInsert::NoStorage);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_unsealed_room(&tx, &record.room)?;
        let held = count(
            &tx,
            "SELECT COUNT(*) FROM leaderboards WHERE room = ?1",
            params![record.room],
        )?;
        if held >= max as u64 {
            return Ok(BoardInsert::Full);
        }
        tx.execute(
            "INSERT INTO leaderboards (room, title, description, metrics, takers, named,
                 attempt_limit, open, created_by, created_principal, created_at, rev)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                record.room,
                record.title,
                record.description,
                json_text(&record.metrics),
                takers_word(record.takers),
                json_text(&record.named),
                record.attempt_limit,
                record.open,
                record.created_by,
                record.created_principal,
                record.created_at,
                record.rev,
            ],
        )?;
        let id = u64::try_from(tx.last_insert_rowid()).unwrap_or_default();
        tx.commit()?;
        Ok(BoardInsert::Kept(id))
    }

    /// Change board `id` of `room`. `change` is given the board as it stands
    /// and whether it has attempts, inside the transaction that writes what
    /// it answers; it asks nothing of the store, whose connection is held.
    /// Its id, loca, who defined it and when stay; its revision rises.
    pub(crate) fn change_leaderboard<E>(
        &self,
        room: &str,
        id: u64,
        change: impl FnOnce(&LeaderboardRecord, bool) -> Result<LeaderboardRecord, E>,
    ) -> rusqlite::Result<BoardChange<E>> {
        let Some(mut c) = self.conn() else {
            return Ok(BoardChange::NoBoard);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_unsealed_room(&tx, room)?;
        let Some(before) = read_board(&tx, room, id)? else {
            return Ok(BoardChange::NoBoard);
        };
        let attempts = count(
            &tx,
            "SELECT COUNT(*) FROM leaderboard_attempts WHERE board_id = ?1",
            params![id],
        )?;
        let next = match change(&before, attempts > 0) {
            Ok(next) => next,
            Err(why) => return Ok(BoardChange::Refused(why)),
        };
        tx.execute(
            "UPDATE leaderboards SET title = ?2, description = ?3, metrics = ?4, takers = ?5,
                 named = ?6, attempt_limit = ?7, open = ?8, rev = rev + 1
              WHERE id = ?1",
            params![
                id,
                next.title,
                next.description,
                json_text(&next.metrics),
                takers_word(next.takers),
                json_text(&next.named),
                next.attempt_limit,
                next.open,
            ],
        )?;
        tx.commit()?;
        Ok(BoardChange::Kept)
    }

    /// Delete board `id` of `room` with its attempts. `Ok(false)`: no such board.
    pub(crate) fn delete_leaderboard(&self, room: &str, id: u64) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(false);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = tx.execute(
            "DELETE FROM leaderboards WHERE room = ?1 AND id = ?2",
            params![room, id],
        )?;
        if deleted == 0 {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM leaderboard_attempts WHERE board_id = ?1",
            params![id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Board `id` of `room`.
    pub(crate) fn leaderboard(
        &self,
        room: &str,
        id: u64,
    ) -> rusqlite::Result<Option<LeaderboardRecord>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        read_board(&c, room, id)
    }

    /// The revision board `id` of `room` stands at; `None`: no such board.
    pub(crate) fn leaderboard_rev(&self, room: &str, id: u64) -> rusqlite::Result<Option<u64>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT rev FROM leaderboards WHERE room = ?1 AND id = ?2",
            params![room, id],
            |row| row.get(0),
        )
        .optional()
    }

    /// The ids of every board of `room`, oldest first.
    pub(crate) fn room_leaderboards(&self, room: &str) -> rusqlite::Result<Vec<u64>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut statement = c.prepare("SELECT id FROM leaderboards WHERE room = ?1 ORDER BY id")?;
        let rows = statement.query_map(params![room], |row| row.get(0))?;
        rows.collect()
    }

    /// Board `id` of `room` with every attempt at it, oldest first, each
    /// under the name its submitter has now. Their notes only with `notes`:
    /// a table has no use for them, and they are most of what is kept.
    pub(crate) fn leaderboard_table(
        &self,
        room: &str,
        id: u64,
        notes: bool,
    ) -> rusqlite::Result<Option<(LeaderboardRecord, Vec<AttemptRecord>)>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let Some(board) = read_board(&c, room, id)? else {
            return Ok(None);
        };
        let mut statement = c.prepare_cached(
            "SELECT a.id, a.board_id, a.principal, COALESCE(p.display_name, a.name), a.kind,
                    a.vals, CASE WHEN ?2 THEN a.note END, a.at
               FROM leaderboard_attempts a LEFT JOIN principals p ON p.id = a.principal
              WHERE a.board_id = ?1 ORDER BY a.id",
        )?;
        let rows = statement.query_map(params![id, notes], attempt_from)?;
        let attempts = rows.collect::<rusqlite::Result<_>>()?;
        Ok(Some((board, attempts)))
    }

    /// Keep `attempt` at board `attempt.board` of `room` if the board, as it
    /// stands now, takes it: open, one value per metric, under the
    /// participant's limit and `max` in all. The board's revision rises.
    pub(crate) fn insert_attempt(
        &self,
        room: &str,
        attempt: &AttemptRecord,
        max: usize,
    ) -> rusqlite::Result<AttemptInsert> {
        let Some(mut c) = self.conn() else {
            return Ok(AttemptInsert::NoStorage);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_unsealed_room(&tx, room)?;
        let Some(board) = read_board(&tx, room, attempt.board)? else {
            return Ok(AttemptInsert::NoBoard);
        };
        if !board.open {
            return Ok(AttemptInsert::Closed);
        }
        if board.metrics.len() != attempt.values.len() {
            return Ok(AttemptInsert::Shape);
        }
        if let Some(limit) = board.attempt_limit {
            let made = count(
                &tx,
                "SELECT COUNT(*) FROM leaderboard_attempts WHERE board_id = ?1 AND principal = ?2",
                params![board.id, attempt.principal],
            )?;
            if made >= u64::from(limit) {
                return Ok(AttemptInsert::OverLimit(limit));
            }
        }
        let held = count(
            &tx,
            "SELECT COUNT(*) FROM leaderboard_attempts WHERE board_id = ?1",
            params![board.id],
        )?;
        if held >= max as u64 {
            return Ok(AttemptInsert::Full);
        }
        tx.execute(
            "INSERT INTO leaderboard_attempts (room, board_id, principal, name, kind, vals, note, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                room,
                board.id,
                attempt.principal,
                attempt.name,
                kind_word(attempt.kind),
                json_text(&attempt.values),
                attempt.note,
                attempt.at,
            ],
        )?;
        tx.execute(
            "UPDATE leaderboards SET rev = rev + 1 WHERE id = ?1",
            params![board.id],
        )?;
        tx.commit()?;
        Ok(AttemptInsert::Kept)
    }

    /// Remove attempt `id` of board `board` in `room`: anyone's when `only_by`
    /// is `None`, else only that principal's own. The board's revision rises.
    pub(crate) fn delete_attempt(
        &self,
        room: &str,
        board: u64,
        id: u64,
        only_by: Option<&str>,
    ) -> rusqlite::Result<AttemptDelete> {
        let Some(mut c) = self.conn() else {
            return Ok(AttemptDelete::NotFound);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_unsealed_room(&tx, room)?;
        let by: Option<String> = tx
            .query_row(
                "SELECT principal FROM leaderboard_attempts
                  WHERE room = ?1 AND board_id = ?2 AND id = ?3",
                params![room, board, id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(by) = by else {
            return Ok(AttemptDelete::NotFound);
        };
        if only_by.is_some_and(|only| only != by) {
            return Ok(AttemptDelete::NotYours);
        }
        tx.execute(
            "DELETE FROM leaderboard_attempts WHERE id = ?1",
            params![id],
        )?;
        tx.execute(
            "UPDATE leaderboards SET rev = rev + 1 WHERE id = ?1",
            params![board],
        )?;
        tx.commit()?;
        Ok(AttemptDelete::Gone)
    }
}
