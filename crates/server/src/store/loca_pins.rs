//! A loca's pin on disk: the one message pinned for everyone in a loca, who pinned it and when.
//!
//! One row per loca (`room` is the key), so a new pin replaces the old one.
//! A pin names a message of its own loca only: `set_loca_pin` reads the
//! message under the same `room` before it writes, inside one transaction.
//! The row goes with its message (`ON DELETE CASCADE`), moves with a renamed
//! loca and goes with a deleted one (`ROOM_KEYED_TABLES`). Written only by
//! the pin routes, never by speech.

use rusqlite::{params, OptionalExtension};

use super::{message_from_row, Message, Store, MESSAGE_COLUMNS};

/// New table only: a database from before opens unchanged.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS loca_pins (
        room TEXT PRIMARY KEY,
        message_id INTEGER NOT NULL,
        pinned_by TEXT NOT NULL,
        pinned_principal TEXT,
        pinned_at INTEGER NOT NULL,
        FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
    );
"#;

/// A loca's pin as kept, with the message it names.
#[derive(Debug, Clone)]
pub(crate) struct PinRecord {
    pub message: Message,
    pub by: String,
    pub at: u64,
}

impl Store {
    /// The pin of `room`, with its message: `None` when nothing is pinned or
    /// the message is no longer this loca's.
    pub(crate) fn loca_pin(&self, room: &str) -> rusqlite::Result<Option<PinRecord>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let columns = MESSAGE_COLUMNS
            .split(", ")
            .map(|column| format!("m.{}", column.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        c.query_row(
            &format!(
                "SELECT {columns}, p.pinned_by, p.pinned_at FROM loca_pins p
                   JOIN messages m ON m.id = p.message_id AND m.room = p.room
                  WHERE p.room = ?1"
            ),
            params![room],
            |row| {
                Ok(PinRecord {
                    message: message_from_row(row)?,
                    by: row.get("pinned_by")?,
                    at: row.get::<_, i64>("pinned_at")? as u64,
                })
            },
        )
        .optional()
    }

    /// Pin message `message_id` of `room` for everyone, in place of the pin
    /// before. `Ok(false)`: `room` holds no such message, and nothing changed.
    pub(crate) fn set_loca_pin(
        &self,
        room: &str,
        message_id: u64,
        by: &str,
        principal: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(false);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let here: Option<i64> = tx
            .query_row(
                "SELECT id FROM messages WHERE room = ?1 AND id = ?2",
                params![room, message_id as i64],
                |row| row.get(0),
            )
            .optional()?;
        if here.is_none() {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO loca_pins (room, message_id, pinned_by, pinned_principal, pinned_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(room) DO UPDATE SET message_id = excluded.message_id,
                 pinned_by = excluded.pinned_by, pinned_principal = excluded.pinned_principal,
                 pinned_at = excluded.pinned_at",
            params![room, message_id as i64, by, principal, at as i64],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Take down the pin of `room`. `Ok(false)`: nothing was pinned.
    pub(crate) fn clear_loca_pin(&self, room: &str) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        Ok(c.execute("DELETE FROM loca_pins WHERE room = ?1", params![room])? > 0)
    }
}
