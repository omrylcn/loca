//! Each agent's Outbox per loca on disk: the level its approver chose, or that it keeps the default there; a deleted loca takes both.
//!
//! A row outlives the agent leaving the loca and its coworker changing; only
//! a deleted loca drops it, sealed (`drop_levels_of`) or its records deleted
//! (`ROOM_KEYED_TABLES`), and an archive never
//! carries it (`NOT_ARCHIVED`): it is the approver's setting, not the loca's.
//! No row is the agent's default (`outbox_policies`, `outbox_checks`). That
//! the approver was asked and keeps the default there is a record of its own
//! (`outbox_loca_kept`): it names no level, so what holds follows the default
//! as it changes. A loca has a level or that record, never both: each write
//! of one takes the other in its transaction. A
//! write meets the Building's bound inside its own transaction, as every
//! other Outbox choice does.

use protocol::OutboxLevel;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::super::notifications::NotificationRow;
use super::super::Store;
use super::model::{log, settings_in, ChoiceRefused, Stored};
use super::no_database;

/// A new table only: a database from before opens with it empty.
pub(in crate::store) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS outbox_loca_levels (
        agent_principal TEXT NOT NULL,
        room TEXT NOT NULL,
        level TEXT NOT NULL CHECK (level IN ('free','me','advise','send')),
        set_by TEXT NOT NULL,
        set_at INTEGER NOT NULL,
        PRIMARY KEY (agent_principal, room)
    );
    CREATE TABLE IF NOT EXISTS outbox_loca_kept (
        agent_principal TEXT NOT NULL,
        room TEXT NOT NULL,
        set_by TEXT NOT NULL,
        set_at INTEGER NOT NULL,
        PRIMARY KEY (agent_principal, room)
    );
"#;

/// Does any loca hold any agent's messages by its own level: a row that is
/// not free?
pub(super) fn any_held(c: &Connection) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT EXISTS(SELECT 1 FROM outbox_loca_levels WHERE level != 'free')")?
        .query_row([], |r| r.get(0))
}

/// The levels chosen per loca for one agent, as they stand beside its own
/// setting. None while the coworker rules are off: no level holds then.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OwnLevels {
    /// How many locas keep one, free included.
    pub count: u32,
    /// One of them holds its messages: it is not free.
    pub held: bool,
}

/// `agent`'s own levels, read on `c`: the one read behind every view, notice
/// and rule that asks.
pub(in crate::store) fn own_levels(c: &Connection, agent: &str) -> rusqlite::Result<OwnLevels> {
    if !crate::store::building_settings::coworker_rules_in(c)? {
        return Ok(OwnLevels::default());
    }
    c.prepare_cached(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE level != 'free') > 0
           FROM outbox_loca_levels WHERE agent_principal = ?1",
    )?
    .query_row(params![agent], |r| {
        Ok(OwnLevels {
            count: r.get(0)?,
            held: r.get(1)?,
        })
    })
}

/// Every agent's level and kept default in `room` go: the loca is sealed in
/// the caller's transaction, and none is written there after (`write_level`).
pub(in crate::store) fn drop_levels_of(tx: &Transaction<'_>, room: &str) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM outbox_loca_levels WHERE room = ?1",
        params![room],
    )?;
    tx.execute(
        "DELETE FROM outbox_loca_kept WHERE room = ?1",
        params![room],
    )
    .map(|_| ())
}

/// The locas whose own level for `agent` is free, read on `c`.
pub(super) fn free_locas(c: &Connection, agent: &str) -> rusqlite::Result<Vec<String>> {
    c.prepare_cached(
        "SELECT room FROM outbox_loca_levels
          WHERE agent_principal = ?1 AND level = 'free' ORDER BY room",
    )?
    .query_map(params![agent], |r| r.get(0))?
    .collect()
}

fn stored_from(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Stored<OutboxLevel>> {
    Ok(Stored {
        value: OutboxLevel::from_word(&r.get::<_, String>(at)?),
        set_by: r.get(at + 1)?,
        set_at: r.get::<_, i64>(at + 2)?.max(0) as u64,
    })
}

/// A personal notice from Loca to `agent`'s approver: it came into locas
/// to choose. Its audience names the agent, which is how a page opens its
/// Locas (`outbox_locas_agent`).
pub struct ChooseNotice<'a> {
    pub to: &'a str,
    pub agent: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub at: u64,
}

/// The agent a stored to-choose notice is about.
pub fn outbox_locas_agent(audience: &str) -> Option<String> {
    let stored: serde_json::Value = serde_json::from_str(audience).ok()?;
    stored.get("outbox_locas")?.as_str().map(str::to_string)
}

/// What one loca held for an agent before a write: its level, or the record
/// of a kept default, or neither.
struct Before {
    room: String,
    level: Option<Stored<OutboxLevel>>,
    kept: Option<Stored<()>>,
}

/// What an Accept's level replaced, loca by loca, to put back when the
/// accept does not stand (`undo_outbox_entry_level`).
pub struct EntryLevelWritten {
    agent: String,
    set_by: String,
    set_at: u64,
    before: Vec<Before>,
}

/// An Accept's level: `agent`'s in each of `rooms`, all outside its
/// approver's own places (an entry request never asks for one of those).
pub struct EntryLevel<'a> {
    pub agent: &'a str,
    pub rooms: &'a [String],
    pub level: OutboxLevel,
}

/// The level of `agent` in `room`, read on `c`.
fn level_in(
    c: &Connection,
    agent: &str,
    room: &str,
) -> rusqlite::Result<Option<Stored<OutboxLevel>>> {
    c.prepare_cached(
        "SELECT level, set_by, set_at FROM outbox_loca_levels
          WHERE agent_principal = ?1 AND room = ?2",
    )?
    .query_row(params![agent, room], |r| stored_from(r, 0))
    .optional()
}

fn kept_from(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Stored<()>> {
    Ok(Stored {
        value: (),
        set_by: r.get(at)?,
        set_at: r.get::<_, i64>(at + 1)?.max(0) as u64,
    })
}

/// Write `level` for `agent` in `room`, and end a kept default there.
fn put_level(
    tx: &Transaction<'_>,
    (agent, room): (&str, &str),
    level: OutboxLevel,
    (by, at): (&str, u64),
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO outbox_loca_levels (agent_principal, room, level, set_by, set_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(agent_principal, room) DO UPDATE
            SET level = excluded.level, set_by = excluded.set_by, set_at = excluded.set_at",
        params![agent, room, level.word(), by, at as i64],
    )?;
    tx.execute(
        "DELETE FROM outbox_loca_kept WHERE agent_principal = ?1 AND room = ?2",
        params![agent, room],
    )
    .map(|_| ())
}

/// Record that `by` keeps the default for `agent` in `room`, where no level
/// is chosen. Whether it was recorded now.
fn keep_default(
    tx: &Transaction<'_>,
    (agent, room): (&str, &str),
    (by, at): (&str, u64),
) -> rusqlite::Result<bool> {
    tx.execute(
        "INSERT INTO outbox_loca_kept (agent_principal, room, set_by, set_at)
         SELECT ?1, ?2, ?3, ?4
          WHERE NOT EXISTS (SELECT 1 FROM outbox_loca_levels
                             WHERE agent_principal = ?1 AND room = ?2)
         ON CONFLICT(agent_principal, room) DO NOTHING",
        params![agent, room, by, at as i64],
    )
    .map(|written| written > 0)
}

/// A level to write for one agent in one loca: `None` goes back to the default.
pub struct LevelChange<'a> {
    pub agent: &'a str,
    pub room: &'a str,
    pub level: Option<OutboxLevel>,
    /// Does the Building's least `outside` hold in this loca (not one of
    /// the agent's and its approver's own places)? The hub's answer.
    pub outside: bool,
}

impl Store {
    /// The level chosen for `agent` in `room`, and who chose it when;
    /// `None`: nobody chose, the default holds.
    pub fn outbox_loca_level(
        &self,
        agent: &str,
        room: &str,
    ) -> rusqlite::Result<Option<Stored<OutboxLevel>>> {
        match self.conn() {
            Some(c) => level_in(&c, agent, room),
            None => Ok(None),
        }
    }

    /// Every level chosen for `agent`, by loca.
    pub fn outbox_loca_levels(
        &self,
        agent: &str,
    ) -> rusqlite::Result<Vec<(String, Stored<OutboxLevel>)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare_cached(
            "SELECT room, level, set_by, set_at FROM outbox_loca_levels
              WHERE agent_principal = ?1 ORDER BY room",
        )?;
        let rows = st.query_map(params![agent], |r| Ok((r.get(0)?, stored_from(r, 1)?)))?;
        rows.collect()
    }

    /// The locas where `agent`'s approver keeps the default, who said so when.
    pub fn outbox_loca_kept(&self, agent: &str) -> rusqlite::Result<Vec<(String, Stored<()>)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare_cached(
            "SELECT room, set_by, set_at FROM outbox_loca_kept
              WHERE agent_principal = ?1 ORDER BY room",
        )?;
        let rows = st.query_map(params![agent], |r| Ok((r.get(0)?, kept_from(r, 1)?)))?;
        rows.collect()
    }

    /// The levels chosen per loca for `agent`, counted (`own_levels`).
    pub fn outbox_own_levels(&self, agent: &str) -> rusqlite::Result<OwnLevels> {
        match self.conn() {
            Some(c) => own_levels(&c, agent),
            None => Ok(OwnLevels::default()),
        }
    }

    /// Write (or remove: the default is kept there) one level by `actor`,
    /// logged; the Building's bound
    /// (`OutboxSettings::allows_level`), read in the same transaction,
    /// refuses a level that is not free where the Outbox cannot work, `send`
    /// while the Master does not allow it, and free where the least holds; a
    /// loca deleted meanwhile takes no level (nothing is written then).
    pub fn set_outbox_loca_level(
        &self,
        change: &LevelChange<'_>,
        actor: &str,
        (at, available): (u64, bool),
    ) -> rusqlite::Result<Result<(), ChoiceRefused>> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(level) = change.level {
            if Self::room_sealed(&tx, change.room)? {
                return Ok(Err(ChoiceRefused::NoSuchLoca));
            }
            let settings = settings_in(&tx, available)?;
            if let Err(refused) = settings.allows_level(level, change.outside) {
                return Ok(Err(refused));
            }
        }
        let place = (change.agent, change.room);
        match change.level {
            Some(level) => put_level(&tx, place, level, (actor, at))?,
            None => {
                tx.execute(
                    "DELETE FROM outbox_loca_levels WHERE agent_principal = ?1 AND room = ?2",
                    params![change.agent, change.room],
                )?;
                if !Self::room_sealed(&tx, change.room)? {
                    keep_default(&tx, place, (actor, at))?;
                }
            }
        }
        let detail = format!(
            "loca={} level={}",
            change.room,
            change.level.map_or("default", OutboxLevel::word)
        );
        log(&tx, (actor, "loca"), Some(change.agent), &detail, at)?;
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Record that `actor` keeps `agent`'s default in each of `rooms`, in one
    /// transaction, logged. One with a level, one kept already and one
    /// sealed meanwhile are passed over. How many were recorded.
    pub fn keep_outbox_default(
        &self,
        agent: &str,
        rooms: impl IntoIterator<Item = String>,
        (actor, at): (&str, u64),
    ) -> rusqlite::Result<usize> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut kept = 0;
        for room in rooms {
            if Self::room_sealed(&tx, &room)? || !keep_default(&tx, (agent, &room), (actor, at))? {
                continue;
            }
            let detail = format!("loca={room} level=default");
            log(&tx, (actor, "loca"), Some(agent), &detail, at)?;
            kept += 1;
        }
        tx.commit()?;
        Ok(kept)
    }

    /// Write an Accept's level by `actor` in every loca it opens, chosen
    /// before or not, in one transaction, logged; the Building's bound as
    /// `set_outbox_loca_level` meets it, and a loca sealed meanwhile passed
    /// over. What it replaced, to put back if the accept does not stand.
    pub fn set_outbox_entry_level(
        &self,
        entry: &EntryLevel<'_>,
        actor: &str,
        (at, available): (u64, bool),
    ) -> rusqlite::Result<Result<EntryLevelWritten, ChoiceRefused>> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Err(refused) = settings_in(&tx, available)?.allows_level(entry.level, true) {
            return Ok(Err(refused));
        }
        let mut before = Vec::new();
        for room in entry.rooms {
            if Self::room_sealed(&tx, room)? {
                continue;
            }
            let kept = tx
                .prepare_cached(
                    "SELECT set_by, set_at FROM outbox_loca_kept
                      WHERE agent_principal = ?1 AND room = ?2",
                )?
                .query_row(params![entry.agent, room], |r| kept_from(r, 0))
                .optional()?;
            before.push(Before {
                room: room.clone(),
                level: level_in(&tx, entry.agent, room)?,
                kept,
            });
            put_level(&tx, (entry.agent, room), entry.level, (actor, at))?;
            let detail = format!("loca={room} level={}", entry.level.word());
            log(&tx, (actor, "loca"), Some(entry.agent), &detail, at)?;
        }
        tx.commit()?;
        Ok(Ok(EntryLevelWritten {
            agent: entry.agent.to_string(),
            set_by: actor.to_string(),
            set_at: at,
            before,
        }))
    }

    /// The accept that wrote `written` does not stand: each loca whose level
    /// is still that write's has again what it had before it, logged.
    pub fn undo_outbox_entry_level(
        &self,
        written: &EntryLevelWritten,
        at: u64,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let agent = written.agent.as_str();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for was in &written.before {
            let room = was.room.as_str();
            let ours = tx.execute(
                "DELETE FROM outbox_loca_levels
                  WHERE agent_principal = ?1 AND room = ?2 AND set_by = ?3 AND set_at = ?4",
                params![agent, room, written.set_by, written.set_at as i64],
            )?;
            if ours == 0 {
                continue;
            }
            if let Some(level) = &was.level {
                put_level(
                    &tx,
                    (agent, room),
                    level.value,
                    (&level.set_by, level.set_at),
                )?;
            } else if let Some(kept) = &was.kept {
                keep_default(&tx, (agent, room), (&kept.set_by, kept.set_at))?;
            }
            let detail = format!("loca={room} level=as before: not accepted");
            log(&tx, (&written.set_by, "loca"), Some(agent), &detail, at)?;
        }
        tx.commit()
    }

    /// Write a to-choose notice (`ChooseNotice`) to its one recipient.
    pub fn outbox_choose_notice(
        &self,
        notice: &ChooseNotice<'_>,
    ) -> rusqlite::Result<NotificationRow> {
        let audience = serde_json::json!({ "person": true, "outbox_locas": notice.agent });
        self.outbox_loca_notice(notice.to, &audience, (notice.title, notice.body), notice.at)
    }
}
