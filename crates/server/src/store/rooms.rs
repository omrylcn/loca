//! A loca's own rows on disk: saving and loading its state, renaming and
//! sealing it, and the records an old Lobby left in it.

use super::attention::end_room_deliveries;
use super::messages::{message_from_row, MESSAGE_COLUMNS};
use super::{
    current_time_ms, params, ChatMode, Connection, Note, OptionalExtension, RoomSettings,
    RoomSnapshot, Store,
};

/// The quiet window every loca was created with before turn detection counted
/// typing (0.29.2 and earlier). `Store::adopt_turn_idle_default` retires it.
pub(super) const RETIRED_TURN_IDLE_MS: u32 = 5_000;

/// `PRAGMA user_version` once `adopt_turn_idle_default` has run. The first
/// use of that header field: a later one-time data change takes the next
/// number.
const TURN_IDLE_DEFAULT_ADOPTED: i64 = 1;

/// Every table whose rows belong to a loca by its name, in a `room` column.
/// `rename_room` moves all of them together. A test reads the schema and
/// fails when a table with a `room` column is in neither this list nor
/// `ROOM_TABLES_NEVER_RENAMED`, so a new loca table cannot be left behind the
/// way `group_rooms`, the Wiki, attachments and operator appointments were.
pub(super) const ROOM_KEYED_TABLES: &[&str] = &[
    "messages",
    "message_reactions",
    "attachment_pending",
    "attachment_refs",
    "notes",
    "note_revisions",
    "tasks",
    "task_reviews",
    "goals",
    "waits",
    "care_marks",
    "attentions",
    "rooms",
    "room_operator_assignments",
    "invites",
    "journal",
    "bans",
    "group_rooms",
    "loca_memory",
    "loca_memory_entries",
    "loca_wiki",
    "loca_wiki_pages",
    "loca_wiki_history",
    "loca_wiki_batches",
    "loca_wiki_receipts",
    "loca_vault",
    // Lessons proposed for the Vault follow it.
    "loca_lessons",
    // A renamed mentat room stays one, with its line.
    "loca_mentat",
    "mentat_requests",
    "wiki_context_selection",
    "wiki_context_receipts",
    "wiki_native_runtime",
    // A renamed loca stays the Master Agent's that opened it.
    "master_agent_locas",
    // Its admission claims follow the loca they seated into.
    "master_agent_admissions",
    // Who sits at its table follows the loca's name.
    "principal_seats",
    // A coworker pass seat stays the pass's under the new name, so the
    // switch going off still ends it.
    "coworker_pass_seats",
    // A waiting entry request for a loca asks for it under its new name.
    "coworker_entry_requests",
    // What the door admits an agent to follows the loca's name.
    "coworker_grants",
    "coworker_prior_access",
    // A held message waits in the loca under its new name, with its files.
    "outbox_holds",
    "outbox_pins",
    // An approver's level for an agent in the loca follows its name, and so
    // does the record that they keep its default there.
    "outbox_loca_levels",
    "outbox_loca_kept",
    // A Meeting's transcript stays the loca's under its new name.
    "meeting_lines",
    // A poll, its ballots and who added its options stay the loca's under its new name.
    "polls",
    "poll_ballots",
    "poll_added_options",
    // A routine, who it reminds and its periods stay the loca's under its new name.
    "routines",
    "routine_watchers",
    "routine_periods",
    // A leaderboard and its attempts stay the loca's under its new name.
    "leaderboards",
    "leaderboard_attempts",
    // The loca's pin stays its own under its new name.
    "loca_pins",
];

/// Tables with a `room` column that a rename must not carry. A direct message's id
/// is derived from its two people and its `bb-` id space is reserved, so a
/// direct message is never renamed and no loca is renamed into that space.
/// A deleted loca's kept copy names the sealed address it was deleted under.
pub(super) const ROOM_TABLES_NEVER_RENAMED: &[&str] =
    &["birebirs", "my_locas", "deleted_loca_copies"];

/// `attention:{from}:…` → `attention:{to}:…`; `None` when `id` does not name
/// `from`. Callers apply it only to a signal whose origin loca is `from`, so a
/// loca whose name merely starts the same way is never touched.
fn renamed_attention_ref(id: &str, from: &str, to: &str) -> Option<String> {
    id.strip_prefix(&format!("attention:{from}:"))
        .map(|suffix| format!("attention:{to}:{suffix}"))
}

/// Move every reference to the loca `from` inside one care signal to `to`:
/// delivery room, source room, the attention id and group that embed the
/// origin loca, and the context messages. Returns whether anything changed.
fn rename_in_care_signal(signal: &mut protocol::CareSignal, from: &str, to: &str) -> bool {
    let from_origin = signal.origin_room() == from;
    let mut changed = false;
    if signal.room == from {
        signal.room = to.to_string();
        changed = true;
    }
    if signal.source_room == from {
        signal.source_room = to.to_string();
        changed = true;
    }
    if from_origin {
        if let Some(next) = renamed_attention_ref(&signal.attention_id, from, to) {
            signal.attention_id = next;
            changed = true;
        }
        if let Some(next) = signal
            .group
            .as_deref()
            .and_then(|group| renamed_attention_ref(group, from, to))
        {
            signal.group = Some(next);
            changed = true;
        }
    }
    for message in &mut signal.context {
        if message.room == from {
            message.room = to.to_string();
            changed = true;
        }
    }
    changed
}

/// Records the Lobby room can never hold (it takes no invitations, no
/// Operator, no group and carries no extensions). One of them under the id
/// `lobby` is a loca of that name from before the Lobby existed.
const LEGACY_LOBBY_EVIDENCE: &[&str] = &[
    "invites",
    "room_operator_assignments",
    "group_rooms",
    "notes",
    "tasks",
    "goals",
    "loca_vault",
    "loca_wiki_pages",
];

impl Store {
    /// The tables that show a loca was once opened under `room` as an
    /// ordinary loca (see [`LEGACY_LOBBY_EVIDENCE`]); empty in memory mode.
    pub fn legacy_loca_records(&self, room: &str) -> rusqlite::Result<Vec<&'static str>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for table in LEGACY_LOBBY_EVIDENCE {
            let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room = ?1)");
            if c.query_row(&sql, params![room], |row| row.get::<_, bool>(0))? {
                found.push(*table);
            }
        }
        Ok(found)
    }

    /// Atomically move every durable record from one loca name to another.
    /// Re-running after a successful migration is a no-op; merging two
    /// existing locas is refused because their histories must never blur.
    pub fn rename_room(&self, from: &str, to: &str) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(false);
        };
        const TABLES: &[&str] = ROOM_KEYED_TABLES;
        // A loca recorded in a never-renamed table (a direct message) is neither the
        // source nor the target of a rename, and its id space is reserved.
        let mut never = from.starts_with("bb-") || to.starts_with("bb-");
        for table in ROOM_TABLES_NEVER_RENAMED {
            let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room = ?1 OR room = ?2)");
            never |= c.query_row(&sql, params![from, to], |row| row.get::<_, bool>(0))?;
        }
        if never {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "cannot rename '{from}' to '{to}': a birebir is never renamed and its id space is reserved"
            )));
        }
        let exists = |conn: &Connection, room: &str| -> rusqlite::Result<bool> {
            for table in TABLES {
                let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room = ?1)");
                if conn.query_row(&sql, params![room], |row| row.get(0))? {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        if !exists(&c, from)? {
            return Ok(false);
        }
        if exists(&c, to)? {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "cannot rename loca '{from}' to existing loca '{to}'"
            )));
        }
        let tx = c.transaction()?;
        for table in TABLES {
            let sql = format!("UPDATE {table} SET room = ?2 WHERE room = ?1");
            tx.execute(&sql, params![from, to])?;
        }
        // A care signal names locas in several places: where its owner
        // receives it (`room`), where it came from when it was re-homed
        // (`source_room`), the attention id and group that embed the origin
        // loca, and the context messages it carries. The outbox row repeats
        // the delivery room and the attention id beside the JSON. All of them
        // move together and independently — a relay delivered in Care about
        // the renamed loca, and a relay delivered in the renamed loca about
        // another one, both stay whole. The delivery id is never changed, so
        // a late ACK remains valid.
        let parse = |column: usize, json: &str| -> rusqlite::Result<protocol::CareSignal> {
            serde_json::from_str(json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    column,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })
        };
        let render = |signal: &protocol::CareSignal| -> rusqlite::Result<String> {
            serde_json::to_string(signal)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
        };
        let outbox_updates = {
            let mut stmt =
                tx.prepare("SELECT id, attention_id, delivery_room, signal FROM care_outbox")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            let mut updates = Vec::new();
            for row in rows {
                let (id, attention_id, delivery_room, json) = row?;
                let mut signal = parse(3, &json)?;
                let from_origin = signal.origin_room() == from;
                let mut changed = rename_in_care_signal(&mut signal, from, to);
                let next_attention_id = if from_origin {
                    renamed_attention_ref(&attention_id, from, to).unwrap_or(attention_id.clone())
                } else {
                    attention_id.clone()
                };
                changed |= next_attention_id != attention_id;
                let next_delivery = if delivery_room == from {
                    changed = true;
                    to.to_string()
                } else {
                    delivery_room
                };
                if changed {
                    updates.push((id, next_attention_id, next_delivery, render(&signal)?));
                }
            }
            updates
        };
        for (id, attention_id, delivery_room, signal) in outbox_updates {
            tx.execute(
                "UPDATE care_outbox
                 SET attention_id = ?2, delivery_room = ?3, signal = ?4
                 WHERE id = ?1",
                params![id, attention_id, delivery_room, signal],
            )?;
        }
        // The ledger files a signal under its origin loca (the `room` column,
        // already moved above) while its JSON may name the renamed loca as
        // the delivery room instead, so every row is read, not only the
        // renamed loca's own.
        let attention_updates = {
            let mut stmt = tx.prepare("SELECT id, signal FROM attentions")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut updates = Vec::new();
            for row in rows {
                let (id, json) = row?;
                let mut signal = parse(1, &json)?;
                let from_origin = signal.origin_room() == from;
                let changed = rename_in_care_signal(&mut signal, from, to);
                let next_id = if from_origin {
                    renamed_attention_ref(&id, from, to).unwrap_or(id.clone())
                } else {
                    id.clone()
                };
                if changed || next_id != id {
                    updates.push((id, next_id, render(&signal)?));
                }
            }
            updates
        };
        for (id, next_id, signal) in attention_updates {
            tx.execute(
                "UPDATE attentions SET id = ?2, signal = ?3 WHERE id = ?1",
                params![id, next_id, signal],
            )?;
        }
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, %from, %to, "rename_room failed"))?;
        Ok(true)
    }
    /// Seal a room: mark it closed-for-good WITHOUT destroying its record.
    /// Messages, notes, tasks, journal, invites all stay on disk so the history
    /// remains answerable (PRINCIPLES: "seal not destroy"; revoking is not
    /// forgetting). An approver's Outbox levels there go: they are settings,
    /// not the loca's record, and nobody writes in it again. The `sealed_at` marker is what keeps it from reopening
    /// across a restart — boot reads it and re-tombstones the loca.
    pub fn seal_room(&self, room: &str, at: u64) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        // A room may have been created only via a message/journal with no
        // `rooms` row yet; ensure a row exists to carry the seal marker.
        let tx = c.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO rooms (room, mode, settings) VALUES (?1, '{\"mode\":\"free\"}', '{}')",
            params![room],
        )?;
        tx.execute(
            "UPDATE rooms SET sealed_at = ?2 WHERE room = ?1",
            params![room, at as i64],
        )?;
        super::outbox::locas::drop_levels_of(&tx, room)?;
        Self::retire_room_attentions(&tx, room, at)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "seal_room failed"))
    }
    /// Rooms that were sealed — re-tombstoned at boot so a sealed loca never
    /// silently reopens (the tombstone set is otherwise memory-only).
    pub fn sealed_rooms(&self) -> rusqlite::Result<Vec<String>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare("SELECT room FROM rooms WHERE sealed_at IS NOT NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect()
    }
    pub fn save_room(
        &self,
        room: &str,
        mode: &ChatMode,
        settings: &RoomSettings,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::write_room_state(&tx, room, mode, settings)?;
        if settings.archived {
            Self::pause_room_attentions(&tx, room, current_time_ms())?;
        }
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "save_room failed"))
    }

    /// Save a loca's state together with the Journal line that records the
    /// change: both are written or neither is, so a change the loca's people
    /// are told about and the change that took effect cannot drift apart.
    pub fn save_room_with_journal(
        &self,
        room: &str,
        mode: &ChatMode,
        settings: &RoomSettings,
        entry: &protocol::JournalEntry,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::write_room_state(&tx, room, mode, settings)?;
        if settings.archived {
            Self::pause_room_attentions(&tx, room, current_time_ms())?;
        }
        Self::write_journal(&tx, entry)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "save_room_with_journal failed"))
    }

    /// Is `room` sealed (a deleted loca is), read on `c`?
    pub(super) fn room_sealed(c: &Connection, room: &str) -> rusqlite::Result<bool> {
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM rooms WHERE room = ?1 AND sealed_at IS NOT NULL)",
            params![room],
            |row| row.get(0),
        )
    }

    pub(super) fn require_unsealed_room(c: &Connection, room: &str) -> rusqlite::Result<()> {
        if Self::room_sealed(c, room)? {
            return Err(rusqlite::Error::InvalidParameterName(
                "room is permanently sealed".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn write_room_state(
        c: &Connection,
        room: &str,
        mode: &ChatMode,
        settings: &RoomSettings,
    ) -> rusqlite::Result<()> {
        let mode_j = serde_json::to_string(mode).unwrap_or_else(|_| "{\"mode\":\"free\"}".into());
        let set_j = serde_json::to_string(settings).unwrap_or_default();
        let changed = c.execute(
            "INSERT INTO rooms (room, mode, settings) VALUES (?1, ?2, ?3)
             ON CONFLICT(room) DO UPDATE SET mode = excluded.mode, settings = excluded.settings
             WHERE rooms.sealed_at IS NULL",
            params![room, mode_j, set_j],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::InvalidParameterName(
                "room is permanently sealed".into(),
            ));
        }
        Ok(())
    }
    /// Once per database file: a loca whose stored quiet window
    /// (`turn_idle_ms`) is exactly `RETIRED_TURN_IDLE_MS` takes `new_default`.
    /// Every saved loca stored the whole settings record, defaults included,
    /// so a stored 5,000 is the old default, not an operator's choice; any
    /// other value is one, and stays. Sealed locas keep their record as it
    /// was. Only that one field of the JSON changes. `PRAGMA user_version`
    /// records that it ran, in the same transaction, so a 5,000 an operator
    /// sets afterwards is never rewritten; a second run changes nothing.
    /// Returns how many locas changed.
    pub fn adopt_turn_idle_default(&self, new_default: u32) -> rusqlite::Result<usize> {
        let Some(mut c) = self.conn() else {
            return Ok(0);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let level: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if level >= TURN_IDLE_DEFAULT_ADOPTED {
            return Ok(0);
        }
        let changed = if new_default == RETIRED_TURN_IDLE_MS {
            0
        } else {
            tx.execute(
                "UPDATE rooms SET settings = json_set(settings, '$.turn_idle_ms', ?1)
                 WHERE sealed_at IS NULL AND json_valid(settings)
                   AND json_type(settings, '$.turn_idle_ms') = 'integer'
                   AND json_extract(settings, '$.turn_idle_ms') = ?2",
                params![new_default, RETIRED_TURN_IDLE_MS],
            )?
        };
        tx.execute_batch(&format!(
            "PRAGMA user_version = {TURN_IDLE_DEFAULT_ADOPTED}"
        ))?;
        tx.commit()?;
        if changed > 0 {
            tracing::info!(
                locas = changed,
                quiet_ms = new_default,
                "locas left on the old 5-second quiet window now use the default"
            );
        }
        Ok(changed)
    }
    fn retire_room_attentions(c: &Connection, room: &str, at: u64) -> rusqlite::Result<()> {
        Self::pause_room_attentions(c, room, at)?;
        c.execute(
            "UPDATE attentions SET resolved_at = COALESCE(resolved_at, ?2)
             WHERE room = ?1",
            params![room, at],
        )?;
        Ok(())
    }
    fn pause_room_attentions(c: &Connection, room: &str, at: u64) -> rusqlite::Result<()> {
        end_room_deliveries(c, room, at)?;
        c.execute("DELETE FROM care_marks WHERE room = ?1", params![room])?;
        Ok(())
    }
    pub fn load(&self) -> rusqlite::Result<Vec<RoomSnapshot>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };

        // A loca can begin with any durable room-scoped record. Discover the
        // union across every such table so a task-only or journal-only loca
        // does not disappear merely because nobody has spoken yet.
        let mut rooms: std::collections::BTreeSet<String> = Default::default();
        for tbl in [
            "messages",
            "notes",
            "tasks",
            "goals",
            "waits",
            "care_marks",
            "attentions",
            "journal",
            "rooms",
        ] {
            let sql = format!("SELECT DISTINCT room FROM {tbl}");
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for r in rows {
                rooms.insert(r?);
            }
        }

        // Older Buildings could issue an invite before any other room state was
        // written. Preserve those existing locas at boot; a new HTTP/WS entry
        // must still use explicit creation. This does not appoint an Operator.
        let mut stmt = c.prepare("SELECT DISTINCT room FROM invites WHERE revoked_at IS NULL")?;
        for room in stmt.query_map([], |row| row.get::<_, String>(0))? {
            rooms.insert(room?);
        }

        // Sealed locas keep their rows (history is preserved) but must NOT come
        // back as live rooms — they are re-tombstoned instead (see hub boot).
        // Query through the connection we already hold: calling `sealed_rooms()`
        // here would take the store lock a SECOND time and deadlock (`conn()`
        // returns a guard).
        let mut sealed: std::collections::HashSet<String> = Default::default();
        let mut stmt = c.prepare("SELECT room FROM rooms WHERE sealed_at IS NOT NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for room in rows {
            sealed.insert(room?);
        }

        rooms
            .into_iter()
            .filter(|room| !sealed.contains(room))
            .map(|room| self.load_room(&c, &room))
            .collect()
    }
    fn load_room(&self, c: &Connection, room: &str) -> rusqlite::Result<RoomSnapshot> {
        // messages
        let mut messages = Vec::new();
        let mut max_msg_id = 0u64;
        // Hot context only: the archive can be huge, memory holds the tail.
        {
            let mut stmt = c.prepare(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM
               (SELECT * FROM messages WHERE room = ?1 ORDER BY id DESC LIMIT 200)
             ORDER BY id"
            ))?;
            let rows = stmt.query_map(params![room], message_from_row)?;
            for m in rows {
                let m = m?;
                max_msg_id = max_msg_id.max(m.id);
                messages.push(m);
            }
        }

        // notes
        let mut notes = Vec::new();
        let mut max_rev = 0u64;
        {
            let mut stmt = c.prepare(
            "SELECT key, title, body, can_write, updated_by, updated_at, rev, id FROM notes WHERE room = ?1",
        )?;
            let rows = stmt.query_map(params![room], |r| {
                let cw: String = r.get(3)?;
                Ok(Note {
                    key: r.get(0)?,
                    title: r.get(1)?,
                    body: r.get(2)?,
                    can_write: serde_json::from_str(&cw).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            3,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    })?,
                    updated_by: r.get(4)?,
                    updated_at: r.get(5)?,
                    rev: r.get(6)?,
                    id: r.get(7)?,
                })
            })?;
            for n in rows {
                let n = n?;
                max_rev = max_rev.max(n.rev);
                notes.push(n);
            }
        }

        // The revision counter resumes past every stored revision too: an
        // older server left a deleted note's, and a number reused for a note
        // made again would meet it when that note is next archived.
        let revised = c.query_row(
            "SELECT COALESCE(MAX(rev), 0) FROM note_revisions WHERE room = ?1",
            params![room],
            |r| r.get::<_, u64>(0),
        )?;
        max_rev = max_rev.max(revised);

        // The id counter must resume past the ARCHIVE's max, not the tail's.
        let mx = c.query_row(
            "SELECT COALESCE(MAX(id), 0) FROM messages WHERE room = ?1",
            params![room],
            |r| r.get::<_, u64>(0),
        )?;
        max_msg_id = max_msg_id.max(mx);

        // mode + settings
        let (mode, settings) = c
            .query_row(
                "SELECT mode, settings FROM rooms WHERE room = ?1",
                params![room],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(m, s)| {
                let parse_error = |e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                };
                Ok::<_, rusqlite::Error>((
                    serde_json::from_str(&m).map_err(parse_error)?,
                    serde_json::from_str(&s).map_err(parse_error)?,
                ))
            })
            .transpose()?
            .unwrap_or((ChatMode::Free, RoomSettings::default()));

        Ok(RoomSnapshot {
            room: room.to_string(),
            messages,
            notes,
            mode,
            settings,
            max_msg_id,
            max_rev,
        })
    }
}
