//! Attentions and Care on disk: the Care queue, claiming and resolving an
//! attention, and acknowledging a Care delivery. Deliveries from before
//! attentions had a ledger get theirs here, once per database.

use super::{params, Attention, AttentionStatus, Connection, OptionalExtension, Store, WaitState};

/// The deliveries nobody has acknowledged, found in an index. A row of
/// `care_outbox` carries whole messages and is kept after its answer, so
/// the table grows past a hundred megabytes; a statement that looks for its
/// few open rows in the table itself reads all of it, and every message
/// waited for that.
macro_rules! end_deliveries {
    ($which:literal) => {
        concat!(
            "UPDATE care_outbox SET acked_at = ?2
              WHERE rowid IN (SELECT rowid FROM care_outbox INDEXED BY care_outbox_delivery
                               WHERE acked_at IS NULL)
                AND ",
            $which
        )
    };
}

/// End what is open of a condition: its attention `id`, the repetitions
/// filed under it (`id:...`; `;` is the character after `:`), and their
/// deliveries.
const END_CONDITION: [&str; 2] = [
    "UPDATE attentions INDEXED BY attentions_open SET resolved_at = ?2
      WHERE resolved_at IS NULL AND id >= ?1 AND id < ?1 || ';'
        AND (id = ?1 OR id >= ?1 || ':')",
    end_deliveries!(
        "(attention_id = ?1 OR (attention_id >= ?1 || ':' AND attention_id < ?1 || ';'))"
    ),
];
const END_ONE: &str = end_deliveries!("attention_id = ?1");
const END_ROOM: &str =
    end_deliveries!("attention_id IN (SELECT id FROM attentions WHERE room = ?1)");
/// What is open among the repetitions filed under `?1`.
const OPEN_UNDER: &str = "SELECT id, signal FROM attentions INDEXED BY attentions_open
      WHERE id >= ?1 || ':' AND id < ?1 || ';' AND resolved_at IS NULL";

pub(super) fn end_condition(c: &Connection, id: &str, at: u64) -> rusqlite::Result<()> {
    for statement in END_CONDITION {
        c.execute(statement, params![id, at])?;
    }
    Ok(())
}

/// Acknowledge every open delivery filed under `room`'s attentions.
pub(super) fn end_room_deliveries(c: &Connection, room: &str, at: u64) -> rusqlite::Result<()> {
    c.execute(END_ROOM, params![room, at]).map(|_| ())
}

/// The statements above, for the test that asks how SQLite runs them.
#[cfg(test)]
pub(super) fn statements() -> impl Iterator<Item = &'static str> {
    END_CONDITION
        .into_iter()
        .chain([END_ONE, END_ROOM, OPEN_UNDER])
}

/// The `building_settings` row that says `promote_deliveries_once` ran.
const DELIVERIES_PROMOTED: &str = "care_deliveries_promoted";

/// Before 0.6.10 a Care delivery had no attention to claim or resolve. Each
/// one gets its row here, once per database: every delivery written since
/// names its attention and is stored with it. Going through the table at
/// every start read and rewrote more than a hundred megabytes while nobody
/// could connect.
pub(super) fn promote_deliveries_once(conn: &mut Connection, now: u64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let first = tx.execute(
        "INSERT OR IGNORE INTO building_settings (key, value, updated_by_principal, updated_at)
         VALUES (?1, 'done', NULL, ?2)",
        params![DELIVERIES_PROMOTED, now as i64],
    )?;
    if first == 0 {
        return Ok(());
    }
    tx.execute(
        "UPDATE care_outbox SET attention_id = id WHERE attention_id = ''",
        [],
    )?;
    let without_attention = {
        let mut stmt = tx.prepare(
            "SELECT id, attention_id, signal, owner, created_at, acked_at FROM care_outbox o
              WHERE NOT EXISTS (SELECT 1 FROM attentions a WHERE a.id = o.attention_id)",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, u64>(4)?,
                row.get::<_, Option<u64>>(5)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let promoted = without_attention.len();
    for (delivery_id, attention_id, old_json, owner, created_at, acked_at) in without_attention {
        let mut signal: protocol::CareSignal =
            serde_json::from_str(&old_json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?;
        if signal.attention_id.is_empty() {
            signal.attention_id = attention_id.clone();
        }
        let signal_json = serde_json::to_string(&signal)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        tx.execute(
            "UPDATE care_outbox SET signal = ?2 WHERE id = ?1",
            params![delivery_id, signal_json],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO attentions
             (id, room, signal, owner, created_at, delivered_at, claimed_by, claimed_at, resolved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL)",
            params![attention_id, signal.room, signal_json, owner, created_at, acked_at],
        )?;
    }
    tx.commit()?;
    if promoted > 0 {
        tracing::info!(promoted, "older Care deliveries now have an attention");
    }
    Ok(())
}

impl Store {
    pub(in crate::store) fn resolve_wait_attentions(
        c: &Connection,
        room: &str,
        waiter: &str,
        at: u64,
    ) -> rusqlite::Result<()> {
        let overdue_prefix = format!("attention:{room}:wait:{waiter}");
        let cycle_ids = {
            let mut stmt = c.prepare(OPEN_UNDER)?;
            let cycles = format!("attention:{room}:wait-cycle");
            let rows = stmt.query_map(params![cycles], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut ids = Vec::new();
            for row in rows {
                let (id, json) = row?;
                let signal: protocol::CareSignal =
                    serde_json::from_str(&json).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            1,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?;
                if signal.reason == protocol::CareReason::WaitCycle
                    && signal.participants.iter().any(|name| name == waiter)
                {
                    ids.push(id);
                }
            }
            ids
        };
        end_condition(c, &overdue_prefix, at)?;
        for id in cycle_ids {
            if let Some(signal_key) = id.strip_prefix(&format!("attention:{room}:")) {
                c.execute(
                    "DELETE FROM care_marks WHERE room = ?1 AND signal_key = ?2",
                    params![room, signal_key],
                )?;
            }
            c.execute(
                "UPDATE attentions SET resolved_at = COALESCE(resolved_at, ?2) WHERE id = ?1",
                params![id, at],
            )?;
            c.execute(END_ONE, params![id, at])?;
        }
        Ok(())
    }
    pub fn load_care_marks(&self, room: &str) -> Vec<(String, u64, u32)> {
        let Some(c) = self.conn() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(mut stmt) = c.prepare(
            "SELECT signal_key, last_signal_at, signal_count
             FROM care_marks WHERE room = ?1",
        ) {
            if let Ok(rows) = stmt.query_map(params![room], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            }) {
                out.extend(rows.flatten());
            }
        }
        out
    }
    pub fn enqueue_care(
        &self,
        delivery_room: &str,
        signal: &protocol::CareSignal,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        Self::write_care(&tx, delivery_room, signal)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "enqueue attention failed"))
    }
    pub fn enqueue_care_with_mark(
        &self,
        room: &str,
        signal_key: &str,
        last_signal_at: u64,
        signal_count: u32,
        delivery_room: &str,
        signal: &protocol::CareSignal,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO care_marks
             (room, signal_key, last_signal_at, signal_count)
             VALUES (?1, ?2, ?3, ?4)",
            params![room, signal_key, last_signal_at, signal_count],
        )?;
        Self::write_care(&tx, delivery_room, signal)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "care mark + attention commit failed"))
    }
    /// Atomic fan-out for an `Everyone` reminder: advance the single per-key
    /// care mark AND write every per-member attention + outbox row in ONE
    /// transaction. All or nothing — if any write fails the whole generation
    /// rolls back, so a roster that cannot be fully materialised never leaves a
    /// partial "Everyone" that looks complete, and the unadvanced mark lets the
    /// scheduler retry. Each signal is delivered in its own room (never a shared
    /// override), matching the single-signal path.
    pub fn enqueue_everyone_care(
        &self,
        room: &str,
        signal_key: &str,
        last_signal_at: u64,
        signal_count: u32,
        signals: &[protocol::CareSignal],
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO care_marks
             (room, signal_key, last_signal_at, signal_count)
             VALUES (?1, ?2, ?3, ?4)",
            params![room, signal_key, last_signal_at, signal_count],
        )?;
        for signal in signals {
            Self::write_care(&tx, signal.room.as_str(), signal)?;
        }
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "everyone care batch commit failed"))
    }
    pub fn enqueue_care_with_waits(
        &self,
        waits: &[WaitState],
        delivery_room: &str,
        signal: &protocol::CareSignal,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        for wait in waits {
            Self::write_wait(&tx, wait)?;
        }
        Self::write_care(&tx, delivery_room, signal)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "wait + attention commit failed"))
    }
    pub(in crate::store) fn write_care(
        c: &Connection,
        delivery_room: &str,
        signal: &protocol::CareSignal,
    ) -> rusqlite::Result<()> {
        let json = serde_json::to_string(signal)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let attention_id = if signal.attention_id.is_empty() {
            signal.id.as_str()
        } else {
            signal.attention_id.as_str()
        };
        let writable = c.execute(
            "INSERT INTO attentions
             (id, room, signal, owner, created_at, delivered_at, claimed_by, claimed_at, resolved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL)
             ON CONFLICT(id) DO UPDATE SET
                signal = excluded.signal,
                owner = excluded.owner
              WHERE attentions.claimed_at IS NULL AND attentions.resolved_at IS NULL",
            // The attention ledger is keyed to the origin loca; a re-homed
            // caretaker envelope (room == home loca) still files its work under
            // the source loca so GET /rooms/{source}/attentions finds it.
            params![attention_id, signal.origin_room(), json, signal.owner, signal.at],
        )?;
        if writable == 0 {
            // A claim freezes accountability. A later retry may choose another
            // currently healthy runtime, but it must never reassign work that
            // somebody has already accepted (nor enqueue that false delivery).
            return Ok(());
        }
        if let Some(owner) = signal.owner.as_deref() {
            c.execute(
                "INSERT OR IGNORE INTO care_outbox
                 (id, attention_id, delivery_room, owner, owner_principal_id, signal, created_at, acked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
                params![
                    signal.id,
                    attention_id,
                    delivery_room,
                    owner,
                    signal.owner_principal_id,
                    json,
                    signal.at
                ],
            )?;
        }
        Ok(())
    }
    fn attention_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Attention> {
        let json: String = row.get(0)?;
        let signal: protocol::CareSignal = serde_json::from_str(&json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
        let delivered_at: Option<u64> = row.get(1)?;
        let claimed_by: Option<String> = row.get(2)?;
        let claimed_at: Option<u64> = row.get(3)?;
        let resolved_at: Option<u64> = row.get(4)?;
        let created_at: u64 = row.get(5)?;
        let status = if resolved_at.is_some() {
            AttentionStatus::Resolved
        } else if claimed_at.is_some() {
            AttentionStatus::Claimed
        } else {
            AttentionStatus::Open
        };
        // The attention belongs to the origin loca even when the envelope was
        // re-homed for cross-loca delivery.
        let origin_room = signal.origin_room().to_string();
        Ok(Attention {
            id: if signal.attention_id.is_empty() {
                signal.id
            } else {
                signal.attention_id
            },
            room: origin_room,
            reason: signal.reason,
            subject: signal.subject,
            audience: signal.audience,
            owner: signal.owner,
            group: signal.group,
            participants: signal.participants,
            created_by: signal.created_by,
            created_at,
            attempt: signal.attempt,
            escalated: signal.escalated,
            status,
            delivered_at,
            claimed_by,
            claimed_at,
            resolved_at,
        })
    }
    pub fn attentions(&self, room: &str) -> Vec<Attention> {
        let Some(c) = self.conn() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(mut stmt) = c.prepare(
            "SELECT signal, delivered_at, claimed_by, claimed_at, resolved_at, created_at
             FROM attentions WHERE room = ?1 ORDER BY created_at, id",
        ) {
            if let Ok(rows) = stmt.query_map(params![room], Self::attention_from_row) {
                out.extend(rows.flatten());
            }
        }
        out
    }
    pub fn attention(&self, id: &str) -> Option<Attention> {
        let c = self.conn()?;
        c.query_row(
            "SELECT signal, delivered_at, claimed_by, claimed_at, resolved_at, created_at
             FROM attentions WHERE id = ?1",
            params![id],
            Self::attention_from_row,
        )
        .optional()
        .ok()
        .flatten()
    }
    /// Canonical delivery owner recorded inside a Care signal. `None` is the
    /// intentional legacy Lead/Person case, which remains display-name scoped.
    pub fn attention_owner_principal_id(
        &self,
        id: &str,
    ) -> rusqlite::Result<Option<Option<String>>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT signal FROM attentions WHERE id = ?1",
            params![id],
            |row| {
                let raw: String = row.get(0)?;
                let signal: protocol::CareSignal = serde_json::from_str(&raw).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?;
                Ok(signal.owner_principal_id)
            },
        )
        .optional()
    }
    pub fn claim_attention(&self, id: &str, by: &str, at: u64) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(true);
        };
        c.execute(
            "UPDATE attentions SET claimed_by = ?2, claimed_at = ?3
             WHERE id = ?1 AND claimed_at IS NULL AND resolved_at IS NULL",
            params![id, by, at],
        )
        .map(|changed| changed > 0)
    }
    pub fn resolve_attention(&self, id: &str, at: u64) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(true);
        };
        let tx = c.transaction()?;
        let changed = tx.execute(
            "UPDATE attentions SET resolved_at = ?2
             WHERE id = ?1 AND resolved_at IS NULL",
            params![id, at],
        )?;
        if changed > 0 {
            tx.execute(END_ONE, params![id, at])?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }
    #[cfg(test)]
    pub fn pending_care(&self, delivery_room: &str, owner: &str) -> Vec<protocol::CareSignal> {
        let Some(c) = self.conn() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // Never replay a wake whose backing attention is already Resolved: the
        // condition is settled, so re-delivering it on reconnect would be a
        // stale nudge. A missing attention row (legacy/no-op writes) still
        // replays — its receipt is the only durable state.
        if let Ok(mut stmt) = c.prepare(
            "SELECT o.signal FROM care_outbox o
             LEFT JOIN attentions a ON a.id = o.attention_id
             WHERE o.delivery_room = ?1 AND o.owner = ?2 AND o.acked_at IS NULL
               AND (a.id IS NULL OR a.resolved_at IS NULL)
             ORDER BY o.created_at, o.id",
        ) {
            if let Ok(rows) = stmt.query_map(params![delivery_room, owner], |row| {
                let json: String = row.get(0)?;
                serde_json::from_str::<protocol::CareSignal>(&json).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            }) {
                // Invariant belt-and-suspenders: a socket bound to
                // `delivery_room` must only ever receive envelopes homed to that
                // room. delivery_room is derived from signal.room on write, but
                // refuse any legacy/divergent row here too.
                out.extend(rows.flatten().filter(|signal| signal.room == delivery_room));
            }
        }
        out
    }
    /// Reconnect replay scoped by canonical principal: a principal-required row
    /// (an Everyone per-member reminder) matches ONLY the session's authenticated
    /// `principal_id`, so a shared display name never crosses wires and a
    /// principal-less/legacy socket never receives one. Legacy rows
    /// (owner_principal_id NULL) keep matching by display name.
    pub fn pending_care_scoped(
        &self,
        delivery_room: &str,
        owner: &str,
        principal_id: Option<&str>,
    ) -> Vec<protocol::CareSignal> {
        let Some(c) = self.conn() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(mut stmt) = c.prepare(
            "SELECT o.signal FROM care_outbox o
             LEFT JOIN attentions a ON a.id = o.attention_id
             WHERE o.delivery_room = ?1 AND o.acked_at IS NULL
               AND (a.id IS NULL OR a.resolved_at IS NULL)
               AND (
                    (o.owner_principal_id IS NULL AND o.owner = ?2)
                 OR (o.owner_principal_id IS NOT NULL AND o.owner_principal_id = ?3)
               )
             ORDER BY o.created_at, o.id",
        ) {
            if let Ok(rows) = stmt.query_map(params![delivery_room, owner, principal_id], |row| {
                let json: String = row.get(0)?;
                serde_json::from_str::<protocol::CareSignal>(&json).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            }) {
                out.extend(rows.flatten().filter(|signal| signal.room == delivery_room));
            }
        }
        out
    }
    /// The owner principal one delivery's own outbox row records, if any.
    /// Each delivery of an attention keeps the principal it was written
    /// with; the attention's row follows its latest retry.
    pub fn delivery_owner_principal(&self, delivery_id: &str) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT owner_principal_id FROM care_outbox WHERE id = ?1",
            params![delivery_id],
            |row| row.get(0),
        )
        .optional()
        .map(Option::flatten)
    }
    pub fn attention_id_for_delivery(&self, delivery_id: &str) -> Option<String> {
        let c = self.conn()?;
        c.query_row(
            "SELECT attention_id FROM care_outbox WHERE id = ?1",
            params![delivery_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }
    /// Acknowledge a delivered care signal, scoped by canonical principal. A
    /// principal-required row (owner_principal_id set — an Everyone per-member
    /// reminder) is ACK'd ONLY by its authenticated `principal_id`, so a shared
    /// display name can never ACK another principal's delivery. Legacy rows
    /// (owner_principal_id NULL) keep matching by display name. This atomic
    /// UPDATE is the single authority for whether an ACK lands; the Hub's
    /// name pre-check only shortcuts the legacy/hot path and can never
    /// over-approve, since a principal mismatch returns `changed == 0`.
    pub fn ack_care_scoped(
        &self,
        id: &str,
        owner: &str,
        principal_id: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            // The Hub validates and records hot delivery receipts in
            // memory-only mode. A no-op store must never authenticate an
            // arbitrary receipt by itself.
            return Ok(false);
        };
        let tx = c.transaction()?;
        let attention_id: Option<String> = tx
            .query_row(
                "SELECT attention_id FROM care_outbox
                 WHERE id = ?1 AND acked_at IS NULL
                   AND ((owner_principal_id IS NULL AND owner = ?2)
                     OR (owner_principal_id IS NOT NULL AND owner_principal_id = ?3))",
                params![id, owner, principal_id],
                |row| row.get(0),
            )
            .optional()?;
        let changed = tx.execute(
            "UPDATE care_outbox SET acked_at = ?4
             WHERE id = ?1 AND acked_at IS NULL
               AND ((owner_principal_id IS NULL AND owner = ?2)
                 OR (owner_principal_id IS NOT NULL AND owner_principal_id = ?3))",
            params![id, owner, principal_id, at],
        )?;
        if changed > 0 {
            tx.execute(
                "UPDATE attentions SET delivered_at = COALESCE(delivered_at, ?2)
                 WHERE id = ?1",
                params![attention_id.as_deref().unwrap_or(id), at],
            )?;
        }
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "ack_care_scoped failed"))?;
        Ok(changed > 0)
    }
}
