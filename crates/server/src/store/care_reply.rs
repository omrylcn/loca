//! A caretaker's answer to a summons on disk: the summons, and whether it was answered.
//! The summons is read from the Care outbox; the answer is a reply in its loca.

use super::{params, OptionalExtension, Store};

impl Store {
    /// The Care delivery `id` addressed to caretaker `owner`, acknowledged or
    /// not: by its principal (`owner_principal`) when the row records one,
    /// by its name only when it records none. `None` when there is none, or
    /// no persistent store to ask.
    pub fn care_delivery(
        &self,
        id: &str,
        owner: &str,
        owner_principal: Option<&str>,
    ) -> rusqlite::Result<Option<protocol::CareSignal>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let json: Option<String> = c
            .query_row(
                "SELECT signal FROM care_outbox WHERE id = ?1
                   AND ((owner_principal_id IS NULL AND owner = ?2)
                     OR owner_principal_id = ?3)",
                params![id, owner, owner_principal],
                |row| row.get(0),
            )
            .optional()?;
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    /// Has `sender` already replied to message `reply_to` in `room`?
    pub fn has_reply_from(
        &self,
        room: &str,
        reply_to: u64,
        sender: &str,
    ) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages
                           WHERE room = ?1 AND reply_to = ?2 AND sender = ?3)",
            params![room, reply_to as i64, sender],
            |row| row.get(0),
        )
    }
}
