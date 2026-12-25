//! Polls on disk: a poll with its message, one ballot per voter, the close with its result line, and the reads by loca and by time.
//!
//! A poll's id is its message's id. A ballot is kept under the voter's
//! operation key (`OperationScope`), so each voter has one, in a named poll
//! and an anonymous one alike; so is an option added after the poll opened,
//! one per person. Who voted for what, and who added what, leave the store
//! only as the hub's views allow. The tables move with a renamed loca and go
//! with a deleted one (`ROOM_KEYED_TABLES`); ballots and adders are left out
//! of a loca's archive (`NOT_ARCHIVED`), so an anonymous poll stays
//! anonymous there too.

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{Message, Store};

/// New tables only: a database from before opens unchanged.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS polls (
        id INTEGER PRIMARY KEY,
        room TEXT NOT NULL,
        question TEXT NOT NULL,
        options TEXT NOT NULL,
        multiple INTEGER NOT NULL,
        anonymous INTEGER NOT NULL,
        opened_by TEXT NOT NULL,
        opener_key TEXT NOT NULL,
        opened_at INTEGER NOT NULL,
        closes_at INTEGER,
        closed_at INTEGER,
        closed_by TEXT
    );
    CREATE INDEX IF NOT EXISTS polls_by_room ON polls (room, id);
    CREATE INDEX IF NOT EXISTS polls_open ON polls (closed_at, closes_at);
    CREATE TABLE IF NOT EXISTS poll_ballots (
        room TEXT NOT NULL,
        poll_id INTEGER NOT NULL,
        voter_key TEXT NOT NULL,
        voter TEXT NOT NULL,
        choices TEXT NOT NULL,
        voted_at INTEGER NOT NULL,
        PRIMARY KEY (poll_id, voter_key)
    );
    CREATE TABLE IF NOT EXISTS poll_added_options (
        room TEXT NOT NULL,
        poll_id INTEGER NOT NULL,
        option INTEGER NOT NULL,
        adder_key TEXT NOT NULL,
        adder TEXT NOT NULL,
        added_at INTEGER NOT NULL,
        PRIMARY KEY (poll_id, adder_key)
    );
"#;

const COLUMNS: &str = "id, room, question, options, multiple, anonymous, opened_by, opener_key, \
     opened_at, closes_at, closed_at, closed_by";

/// A poll as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PollRecord {
    pub id: u64,
    pub room: String,
    pub question: String,
    pub options: Vec<String>,
    pub multiple: bool,
    pub anonymous: bool,
    pub opened_by: String,
    /// The opener's operation key: the opener may close it.
    pub opener_key: String,
    pub opened_at: u64,
    pub closes_at: Option<u64>,
    pub closed_at: Option<u64>,
    pub closed_by: Option<String>,
}

/// One voter's ballot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ballot {
    pub voter_key: String,
    /// The voter's name when they voted.
    pub voter: String,
    pub choices: Vec<u32>,
}

/// An option to add to a poll: who adds it (operation key, name), its words, when.
pub(crate) struct OptionAdded<'a> {
    pub adder_key: &'a str,
    pub adder: &'a str,
    pub text: &'a str,
    pub at: u64,
}

/// An option added after the poll opened, and by whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AddedOption {
    /// Its index among the poll's options (from 0).
    pub option: u32,
    pub adder_key: String,
    /// The adder's name when they added it; empty in an anonymous poll.
    pub adder: String,
}

/// A poll with every ballot in it, in the order they were cast, and the
/// options added to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredPoll {
    pub record: PollRecord,
    pub ballots: Vec<Ballot>,
    pub added: Vec<AddedOption>,
}

fn record_from(row: &Row<'_>) -> rusqlite::Result<PollRecord> {
    let options: String = row.get(3)?;
    Ok(PollRecord {
        id: row.get(0)?,
        room: row.get(1)?,
        question: row.get(2)?,
        options: serde_json::from_str(&options).unwrap_or_default(),
        multiple: row.get::<_, i64>(4)? != 0,
        anonymous: row.get::<_, i64>(5)? != 0,
        opened_by: row.get(6)?,
        opener_key: row.get(7)?,
        opened_at: row.get(8)?,
        closes_at: row.get(9)?,
        closed_at: row.get(10)?,
        closed_by: row.get(11)?,
    })
}

fn choices_json(choices: &[u32]) -> String {
    serde_json::to_string(choices).unwrap_or_else(|_| "[]".into())
}

/// The poll `id` of `room` and its ballots, read in `c`.
fn read_poll(c: &Connection, room: &str, id: u64) -> rusqlite::Result<Option<StoredPoll>> {
    let record = c
        .query_row(
            &format!("SELECT {COLUMNS} FROM polls WHERE room = ?1 AND id = ?2"),
            params![room, id],
            record_from,
        )
        .optional()?;
    let Some(record) = record else {
        return Ok(None);
    };
    let ballots = read_ballots(c, id)?;
    let added = read_added(c, id)?;
    Ok(Some(StoredPoll {
        record,
        ballots,
        added,
    }))
}

fn read_added(c: &Connection, id: u64) -> rusqlite::Result<Vec<AddedOption>> {
    let mut statement = c.prepare_cached(
        "SELECT option, adder_key, adder FROM poll_added_options WHERE poll_id = ?1
          ORDER BY option",
    )?;
    let rows = statement.query_map(params![id], |row| {
        Ok(AddedOption {
            option: row.get(0)?,
            adder_key: row.get(1)?,
            adder: row.get(2)?,
        })
    })?;
    rows.collect()
}

fn read_ballots(c: &Connection, id: u64) -> rusqlite::Result<Vec<Ballot>> {
    let mut statement = c.prepare_cached(
        "SELECT voter_key, voter, choices FROM poll_ballots WHERE poll_id = ?1
          ORDER BY voted_at, voter_key",
    )?;
    let rows = statement.query_map(params![id], |row| {
        let choices: String = row.get(2)?;
        Ok(Ballot {
            voter_key: row.get(0)?,
            voter: row.get(1)?,
            choices: serde_json::from_str(&choices).unwrap_or_default(),
        })
    })?;
    rows.collect()
}

fn read_polls(
    c: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
) -> rusqlite::Result<Vec<StoredPoll>> {
    let records: Vec<PollRecord> = {
        let mut statement = c.prepare(sql)?;
        let rows = statement.query_map(args, record_from)?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    records
        .into_iter()
        .map(|record| {
            let ballots = read_ballots(c, record.id)?;
            let added = read_added(c, record.id)?;
            Ok(StoredPoll {
                record,
                ballots,
                added,
            })
        })
        .collect()
}

impl Store {
    /// Write a poll's message and the poll as one commit.
    pub(crate) fn insert_poll(&self, message: &Message, poll: &PollRecord) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, &message.room)?;
        Self::write_message_row(&tx, message, None)?;
        tx.execute(
            "INSERT INTO polls (id, room, question, options, multiple, anonymous, opened_by,
                 opener_key, opened_at, closes_at, closed_at, closed_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL)",
            params![
                poll.id,
                poll.room,
                poll.question,
                serde_json::to_string(&poll.options).unwrap_or_else(|_| "[]".into()),
                poll.multiple,
                poll.anonymous,
                poll.opened_by,
                poll.opener_key,
                poll.opened_at,
                poll.closes_at,
            ],
        )?;
        tx.commit()
    }

    /// The poll `id` of `room`, with its ballots.
    pub(crate) fn poll(&self, room: &str, id: u64) -> rusqlite::Result<Option<StoredPoll>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        read_poll(&c, room, id)
    }

    /// The polls of `room` that are open, or that closed at or after `since`, oldest first.
    pub(crate) fn room_polls(&self, room: &str, since: u64) -> rusqlite::Result<Vec<StoredPoll>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        read_polls(
            &c,
            &format!(
                "SELECT {COLUMNS} FROM polls
                  WHERE room = ?1 AND (closed_at IS NULL OR closed_at >= ?2)
                  ORDER BY id"
            ),
            params![room, since],
        )
    }

    /// Every poll not closed yet whose time has not passed at `now`, in every loca.
    pub(crate) fn open_polls(&self, now: u64) -> rusqlite::Result<Vec<PollRecord>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut statement = c.prepare(&format!(
            "SELECT {COLUMNS} FROM polls
              WHERE closed_at IS NULL AND (closes_at IS NULL OR closes_at > ?1)
              ORDER BY room, id"
        ))?;
        let rows = statement.query_map(params![now], record_from)?;
        rows.collect()
    }

    /// How many polls of `room` are open at `now`.
    pub(crate) fn open_poll_count(&self, room: &str, now: u64) -> rusqlite::Result<usize> {
        let Some(c) = self.conn() else {
            return Ok(0);
        };
        c.query_row(
            "SELECT COUNT(*) FROM polls
              WHERE room = ?1 AND closed_at IS NULL AND (closes_at IS NULL OR closes_at > ?2)",
            params![room, now],
            |row| row.get(0),
        )
    }

    /// The polls not closed yet whose time passed at `now`: (loca, id).
    pub(crate) fn polls_due(&self, now: u64) -> rusqlite::Result<Vec<(String, u64)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut statement = c.prepare(
            "SELECT room, id FROM polls
              WHERE closed_at IS NULL AND closes_at IS NOT NULL AND closes_at <= ?1
              ORDER BY closes_at, id",
        )?;
        let rows = statement.query_map(params![now], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// Whether `voter_key` has a ballot in poll `id`.
    pub(crate) fn has_ballot(&self, id: u64, voter_key: &str) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let found = c
            .prepare_cached("SELECT 1 FROM poll_ballots WHERE poll_id = ?1 AND voter_key = ?2")?
            .exists(params![id, voter_key]);
        found
    }

    /// Replace `voter_key`'s ballot in poll `id` of `room` with `choices`
    /// (none takes it back), after `check` accepts the poll as it stands
    /// inside the same transaction. `Ok(None)`: no such poll;
    /// `Ok(Some(Err(_)))`: `check` refused and nothing changed.
    pub(crate) fn cast_ballot<E>(
        &self,
        room: &str,
        id: u64,
        voter: (&str, &str),
        choices: &[u32],
        at: u64,
        check: impl FnOnce(&PollRecord) -> Result<(), E>,
    ) -> rusqlite::Result<Option<Result<StoredPoll, E>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let (voter_key, voter_name) = voter;
        let tx = c.transaction()?;
        let Some(found) = read_poll(&tx, room, id)? else {
            return Ok(None);
        };
        if let Err(refused) = check(&found.record) {
            return Ok(Some(Err(refused)));
        }
        // An anonymous poll keeps no name with a ballot: its key alone holds
        // the one ballot a voter has.
        let voter_name = if found.record.anonymous {
            ""
        } else {
            voter_name
        };
        if choices.is_empty() {
            tx.execute(
                "DELETE FROM poll_ballots WHERE poll_id = ?1 AND voter_key = ?2",
                params![id, voter_key],
            )?;
        } else {
            tx.execute(
                "INSERT INTO poll_ballots (room, poll_id, voter_key, voter, choices, voted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (poll_id, voter_key) DO UPDATE
                    SET voter = excluded.voter, choices = excluded.choices,
                        voted_at = excluded.voted_at",
                params![room, id, voter_key, voter_name, choices_json(choices), at],
            )?;
        }
        let changed = read_poll(&tx, room, id)?;
        tx.commit()?;
        Ok(changed.map(Ok))
    }

    /// Add an option at the end of poll `id` of `room`, after `check` accepts
    /// the poll as it stands inside the same transaction, and write the line
    /// `line` makes of it (the poll and the new option's index), as one
    /// commit. `Ok(None)`: no such poll; `Ok(Some(Err(_)))`: `check` refused
    /// and nothing changed.
    pub(crate) fn add_poll_option<E>(
        &self,
        room: &str,
        id: u64,
        added: &OptionAdded<'_>,
        check: impl FnOnce(&StoredPoll) -> Result<(), E>,
        line: impl FnOnce(&StoredPoll, u32) -> Message,
    ) -> rusqlite::Result<Option<Result<(StoredPoll, Message), E>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, room)?;
        let Some(mut found) = read_poll(&tx, room, id)? else {
            return Ok(None);
        };
        if let Err(refused) = check(&found) {
            return Ok(Some(Err(refused)));
        }
        // An anonymous poll keeps no name with an added option, as with a ballot.
        let adder = if found.record.anonymous {
            ""
        } else {
            added.adder
        };
        found.record.options.push(added.text.to_string());
        let index = (found.record.options.len() - 1) as u32;
        // Appended only: a ballot's indexes keep naming the options they chose.
        tx.execute(
            "UPDATE polls SET options = ?3 WHERE room = ?1 AND id = ?2",
            params![
                room,
                id,
                serde_json::to_string(&found.record.options).unwrap_or_else(|_| "[]".into())
            ],
        )?;
        tx.execute(
            "INSERT INTO poll_added_options (room, poll_id, option, adder_key, adder, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![room, id, index, added.adder_key, adder, added.at],
        )?;
        let Some(poll) = read_poll(&tx, room, id)? else {
            return Ok(None);
        };
        let message = line(&poll, index);
        Self::write_message_row(&tx, &message, None)?;
        tx.commit()?;
        Ok(Some(Ok((poll, message))))
    }

    /// Close poll `id` of `room` at `at` (by `by`, or by its time when
    /// `None`) and write the line `line` makes of the closed poll, as one
    /// commit. `Ok(None)`: no such poll, or it was closed already.
    pub(crate) fn close_poll(
        &self,
        room: &str,
        id: u64,
        at: u64,
        by: Option<&str>,
        line: impl FnOnce(&StoredPoll) -> Message,
    ) -> rusqlite::Result<Option<(StoredPoll, Message)>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, room)?;
        let closed = tx.execute(
            "UPDATE polls SET closed_at = ?3, closed_by = ?4
              WHERE room = ?1 AND id = ?2 AND closed_at IS NULL",
            params![room, id, at, by],
        )?;
        if closed == 0 {
            return Ok(None);
        }
        let Some(poll) = read_poll(&tx, room, id)? else {
            return Ok(None);
        };
        let message = line(&poll);
        Self::write_message_row(&tx, &message, None)?;
        tx.commit()?;
        Ok(Some((poll, message)))
    }
}
