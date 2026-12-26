//! Messages on disk: saving a message (and the wait it wakes), reactions,
//! and finding one by its operation id.

// A Meeting's evictions on disk; declared here because `store.rs` is at
// its size ceiling.
#[path = "meeting.rs"]
pub(super) mod meeting;
// A Meeting's transcript on disk, beside it.
#[path = "meeting_text.rs"]
pub(crate) mod meeting_text;
// Polls on disk: a poll is a message, written with it.
#[path = "polls.rs"]
pub(crate) mod polls;

use super::{
    attachments_from_json, attachments_to_json, kind_str, params, parse_kind, parse_sender_type,
    sender_type_str, ChatMode, Connection, Message, MessageReaction, OptionalExtension,
    RoomSettings, Store, WaitState,
};

/// The columns every read of whole messages selects, in the order
/// `message_from_row` reads them.
pub(super) const MESSAGE_COLUMNS: &str =
    "id, room, sender, sender_type, target, text, reply_to, ts, kind, \
     attachments, sender_principal, voice, more, checked_by, checked_edited, meeting, summarize, \
     checked_model, checked_advised";

/// One stored message, from a row that selected `MESSAGE_COLUMNS`. The
/// author it replies to is the hub's to resolve, never stored.
pub(super) fn message_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: r.get(0)?,
        room: r.get(1)?,
        sender: r.get(2)?,
        sender_type: parse_sender_type(&r.get::<_, String>(3)?),
        target: r.get(4)?,
        text: r.get(5)?,
        reply_to: r.get(6)?,
        reply_to_sender: None,
        ts: r.get(7)?,
        kind: parse_kind(&r.get::<_, String>(8)?),
        attachments: attachments_from_json(r.get::<_, Option<String>>(9)?),
        sender_principal: r.get(10)?,
        voice: r.get::<_, Option<i64>>(11)?.is_some_and(|v| v != 0),
        more: r.get::<_, Option<i64>>(12)?.is_some_and(|v| v != 0),
        checked: protocol::CheckedMarks {
            checked_by: r.get(13)?,
            checked_edited: r.get::<_, Option<i64>>(14)?.is_some_and(|v| v != 0),
            checked_model: r.get(17)?,
            checked_advised: r.get::<_, Option<i64>>(18)?.is_some_and(|v| v != 0),
        },
        meeting: r.get(15)?,
        summarize: r.get::<_, Option<i64>>(16)?.is_some_and(|v| v != 0),
    })
}

impl Store {
    /// Who wrote `message_id` in `room`, and its kind: `Ok(None)` when the
    /// message is unknown.
    pub fn message_owner_kind(
        &self,
        room: &str,
        message_id: u64,
    ) -> rusqlite::Result<Option<(String, protocol::MessageKind)>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT sender, kind FROM messages WHERE room = ?1 AND id = ?2",
            params![room, message_id],
            |row| Ok((row.get(0)?, parse_kind(&row.get::<_, String>(1)?))),
        )
        .optional()
    }

    /// The texts of the `call` lines in `room` written at or after `since`
    /// (at most 64, newest first): a Meeting's end line among them tells a
    /// restart that the meeting it finds has ended.
    pub fn call_lines_since(&self, room: &str, since: u64) -> rusqlite::Result<Vec<String>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut statement = c.prepare_cached(
            "SELECT text FROM messages WHERE room = ?1 AND kind = 'call' AND ts >= ?2
              ORDER BY ts DESC LIMIT 64",
        )?;
        let texts = statement.query_map(params![room, since], |row| row.get(0))?;
        texts.collect()
    }

    /// The verified principal that wrote `message_id` in `room`: `Ok(None)`
    /// when the message is unknown or nobody was recorded as its writer.
    pub fn message_sender_principal(
        &self,
        room: &str,
        message_id: u64,
    ) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT sender_principal FROM messages WHERE room = ?1 AND id = ?2",
            params![room, message_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map(Option::flatten)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_message_reaction(
        &self,
        room: &str,
        message_id: u64,
        principal: &str,
        reactor: &str,
        emoji: &str,
        active: bool,
        at: u64,
    ) -> rusqlite::Result<Vec<MessageReaction>> {
        let Some(mut c) = self.conn() else {
            return Ok(Vec::new());
        };
        let tx = c.transaction()?;
        if active {
            tx.execute(
                "INSERT OR IGNORE INTO message_reactions
                 (room, message_id, principal, reactor, emoji, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![room, message_id, principal, reactor, emoji, at],
            )?;
        } else {
            tx.execute(
                "DELETE FROM message_reactions
                 WHERE room = ?1 AND message_id = ?2 AND principal = ?3 AND emoji = ?4",
                params![room, message_id, principal, emoji],
            )?;
        }
        let result = Self::read_message_reactions(&tx, room, Some(message_id))?;
        tx.commit()?;
        Ok(result)
    }

    pub fn message_reactions(&self, room: &str) -> rusqlite::Result<Vec<MessageReaction>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        Self::read_message_reactions(&c, room, None)
    }

    fn read_message_reactions(
        c: &Connection,
        room: &str,
        message_id: Option<u64>,
    ) -> rusqlite::Result<Vec<MessageReaction>> {
        let mut stmt = c.prepare(
            "SELECT message_id, emoji, reactor FROM message_reactions
             WHERE room = ?1 AND (?2 IS NULL OR message_id = ?2)
             ORDER BY message_id, emoji, created_at, reactor",
        )?;
        let rows = stmt.query_map(params![room, message_id], |row| {
            Ok((
                row.get::<_, u64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut grouped: Vec<MessageReaction> = Vec::new();
        for row in rows {
            let (mid, emoji, actor) = row?;
            if let Some(last) = grouped
                .last_mut()
                .filter(|r| r.message_id == mid && r.emoji == emoji)
            {
                last.actors.push(actor);
            } else {
                grouped.push(MessageReaction {
                    message_id: mid,
                    emoji,
                    actors: vec![actor],
                });
            }
        }
        Ok(grouped)
    }

    /// Global durable high-water mark, including permanently sealed rooms.
    pub fn max_message_id(&self) -> rusqlite::Result<u64> {
        let Some(c) = self.conn() else { return Ok(0) };
        c.query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |row| {
            row.get(0)
        })
    }

    /// Persist a message. Returns the DB result so the caller can refuse to
    /// broadcast something that never landed on disk (PRINCIPLES: "Messages
    /// are not lost"). Memory-only mode (no connection) is NOT a failure — there
    /// is deliberately no disk, so it returns Ok.
    pub fn insert_message(
        &self,
        m: &Message,
        operation: Option<(&str, &str)>,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, &m.room)?;
        Self::write_message_row(&tx, m, operation)?;
        Self::reset_silence_care(&tx, &m.room, m.ts)?;
        // Attachment refs land in the SAME transaction as the message row, so a
        // message and its pending→referenced flip commit atomically — a crash
        // can never leave a durable message whose cited blob has no reference.
        Self::write_attachment_refs(&tx, m)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "message + silence reset failed"))
    }
    /// Persist a line the server writes about something that was not said
    /// (a call nobody answered). Unlike `insert_message` it is no progress
    /// for room-silence care, and it carries no operation or attachment.
    pub fn insert_server_record(&self, m: &Message) -> rusqlite::Result<()> {
        self.insert_server_record_among(m, &[]).map(|_| ())
    }

    /// `insert_server_record`, only while each of `people` is an active
    /// principal, asked inside the write's own transaction: one store access
    /// (the call line runs under the `audio` lock, DATA-10). `Ok(false)`: one
    /// of them is gone, and nothing was written.
    pub fn insert_server_record_among(
        &self,
        m: &Message,
        people: &[&str],
    ) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(true);
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, &m.room)?;
        for person in people {
            let active = tx
                .prepare_cached("SELECT 1 FROM principals WHERE id = ?1 AND disabled_at IS NULL")?
                .exists(params![person])?;
            if !active {
                return Ok(false);
            }
        }
        Self::write_message_row(&tx, m, None)?;
        let written = tx.commit().map(|()| true);
        #[cfg(test)]
        let written = crate::sync::fault::reported(written);
        written
    }
    /// The one INSERT of a message row, with the operation that posted it
    /// (its principal and op id), inside the caller's transaction.
    pub(super) fn write_message_row(
        tx: &rusqlite::Transaction<'_>,
        m: &Message,
        operation: Option<(&str, &str)>,
    ) -> rusqlite::Result<()> {
        let (principal, op_id) = operation.unzip();
        tx.execute(
            "INSERT INTO messages
             (id, room, sender, sender_type, target, text, reply_to, ts, kind, principal, op_id,
              attachments, sender_principal, voice, more, checked_by, checked_edited, meeting,
              summarize, checked_model, checked_advised)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                     ?18, ?19, ?20, ?21)",
            params![
                m.id,
                m.room,
                m.sender,
                sender_type_str(m.sender_type),
                m.target,
                m.text,
                m.reply_to,
                m.ts,
                kind_str(m.kind),
                principal,
                op_id,
                attachments_to_json(&m.attachments),
                m.sender_principal,
                m.voice.then_some(1),
                m.more.then_some(1),
                m.checked.checked_by,
                m.checked.checked_edited.then_some(1),
                m.meeting,
                m.summarize.then_some(1),
                m.checked.checked_model,
                m.checked.checked_advised.then_some(1)
            ],
        )?;
        Ok(())
    }
    /// Persist a message and the room state it advances as one commit. Used by
    /// round-robin chat, where accepting a message also moves the turn: a
    /// crash or failed INSERT must not save only one half of that event.
    pub fn insert_message_with_room(
        &self,
        m: &Message,
        mode: &ChatMode,
        settings: &RoomSettings,
        operation: Option<(&str, &str)>,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::write_room_state(&tx, &m.room, mode, settings)?;
        Self::write_message_row(&tx, m, operation)?;
        Self::reset_silence_care(&tx, &m.room, m.ts)?;
        // Attachment refs land in the SAME transaction as the message row, so a
        // message and its pending→referenced flip commit atomically — a crash
        // can never leave a durable message whose cited blob has no reference.
        Self::write_attachment_refs(&tx, m)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "message + room state commit failed"))
    }
    /// A direct caretaker summon is part of accepting the message, not a
    /// best-effort side effect. The message, optional room-state transition,
    /// Attention ledger and every outbox delivery commit together.
    pub fn insert_message_with_care(
        &self,
        m: &Message,
        room_state: Option<(&ChatMode, &RoomSettings)>,
        operation: Option<(&str, &str)>,
        delivery_room: &str,
        signals: &[protocol::CareSignal],
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, &m.room)?;
        if let Some((mode, settings)) = room_state {
            Self::write_room_state(&tx, &m.room, mode, settings)?;
        }
        Self::write_message_row(&tx, m, operation)?;
        Self::reset_silence_care(&tx, &m.room, m.ts)?;
        // Attachment refs land in the SAME transaction as the message row, so a
        // message and its pending→referenced flip commit atomically — a crash
        // can never leave a durable message whose cited blob has no reference.
        Self::write_attachment_refs(&tx, m)?;
        for signal in signals {
            Self::write_care(&tx, delivery_room, signal)?;
        }
        tx.commit().inspect_err(
            |e| tracing::error!(error = %e, "message + caretaker attention commit failed"),
        )
    }
    /// Re-waking a waiter whose dependency just replied is part of accepting
    /// that reply, not a best-effort side effect. In one transaction: insert
    /// the message (+ optional room-state transition), suppress the wait's
    /// current-generation overdue (and ack its outbox row), advance the wait to
    /// a fresh generation (the wait row STAYS — a reply is progress, not
    /// completion), and persist the durable wake delivery. On any failure the
    /// whole thing rolls back, so the message never lands without the wake nor
    /// the wake without the message.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_message_with_wait_wake(
        &self,
        m: &Message,
        room_state: Option<(&ChatMode, &RoomSettings)>,
        operation: Option<(&str, &str)>,
        delivery_room: &str,
        waiter: &str,
        at: u64,
        wait: &WaitState,
        wake: &protocol::CareSignal,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::require_unsealed_room(&tx, &m.room)?;
        if let Some((mode, settings)) = room_state {
            Self::write_room_state(&tx, &m.room, mode, settings)?;
        }
        Self::write_message_row(&tx, m, operation)?;
        Self::reset_silence_care(&tx, &m.room, m.ts)?;
        // Attachment refs land in the SAME transaction as the message row, so a
        // message and its pending→referenced flip commit atomically — a crash
        // can never leave a durable message whose cited blob has no reference.
        Self::write_attachment_refs(&tx, m)?;
        Self::resolve_wait_attentions(&tx, &m.room, waiter, at)?;
        Self::write_wait(&tx, wait)?;
        Self::write_care(&tx, delivery_room, wake)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "message + wait-reply wake commit failed"))
    }
    fn reset_silence_care(c: &Connection, room: &str, at: u64) -> rusqlite::Result<()> {
        let prefix = format!("attention:{room}:silence");
        c.execute(
            "DELETE FROM care_marks WHERE room = ?1 AND signal_key = 'silence'",
            params![room],
        )?;
        c.execute(
            "UPDATE attentions SET resolved_at = COALESCE(resolved_at, ?2)
             WHERE id = ?1 OR substr(id, 1, length(?1) + 1) = ?1 || ':'",
            params![prefix, at],
        )?;
        c.execute(
            "UPDATE care_outbox SET acked_at = COALESCE(acked_at, ?2)
             WHERE attention_id = ?1
                OR substr(attention_id, 1, length(?1) + 1) = ?1 || ':'",
            params![prefix, at],
        )?;
        Ok(())
    }
    pub fn message_by_operation(
        &self,
        room: &str,
        principal: &str,
        op_id: &str,
    ) -> rusqlite::Result<Option<Message>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            &format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages
                 WHERE room = ?1 AND principal = ?2 AND op_id = ?3"
            ),
            params![room, principal, op_id],
            message_from_row,
        )
        .optional()
        .inspect_err(|e| tracing::error!(error = %e, "message_by_operation failed"))
    }
    /// Read one ordered page from the durable message archive.
    ///
    /// `None` means this Store is intentionally memory-only. Callers may then
    /// fall back to the Hub's bounded hot tail; a persistent Store always
    /// answers from SQLite so reconnect recovery is not capped by that tail.
    ///
    /// `from_ts` leaves out everything said before it (`0` for no floor). It is
    /// applied in SQLite so a page is short only when the archive is exhausted.
    pub fn messages_after(
        &self,
        room: &str,
        after_id: u64,
        from_ts: u64,
        through_id: u64,
        limit: usize,
    ) -> rusqlite::Result<Option<Vec<Message>>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let mut stmt = c.prepare(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages
             WHERE room = ?1 AND id > ?2 AND ts >= ?3 AND id <= ?4
             ORDER BY id
             LIMIT ?5"
        ))?;
        // SQLite integers are signed: "no ceiling" is the largest id it holds.
        let through_id = through_id.min(i64::MAX as u64);
        let rows = stmt.query_map(
            params![room, after_id, from_ts, through_id, limit as u64],
            message_from_row,
        )?;
        let messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(messages))
    }
}
