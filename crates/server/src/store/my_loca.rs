//! My loca: one private loca per person, with the agents that person accepted as coworkers.
//! A row names the loca's room and the person it belongs to; the room
//! itself is an ordinary room row in the reserved `bb-` id space, so no
//! name can take it and a rename never moves it.

use rusqlite::OptionalExtension;

use super::{params, Store};

/// New table only: an older database opens with no person's loca made yet.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS my_locas (
        room TEXT PRIMARY KEY,
        owner TEXT NOT NULL UNIQUE REFERENCES principals(id),
        created_at INTEGER NOT NULL
    );
"#;

/// One person's loca: its room, its person and when it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyLoca {
    pub room: String,
    pub owner: String,
    pub created_at: u64,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MyLoca> {
    Ok(MyLoca {
        room: r.get(0)?,
        owner: r.get(1)?,
        created_at: r.get::<_, i64>(2)? as u64,
    })
}

impl Store {
    /// Every person's loca made so far.
    pub fn my_locas(&self) -> rusqlite::Result<Vec<MyLoca>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare("SELECT room, owner, created_at FROM my_locas ORDER BY room")?;
        let rows = stmt.query_map([], row)?;
        rows.collect()
    }

    /// The ownership record of a personal loca, when one is stored.
    pub fn my_loca_record(&self, room: &str) -> rusqlite::Result<Option<MyLoca>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT room, owner, created_at FROM my_locas WHERE room = ?1",
            params![room],
            row,
        )
        .optional()
    }

    /// Make `owner`'s loca with its room state in one commit. A person has
    /// one: when it exists already, that one is returned and nothing is
    /// written.
    pub fn create_my_loca(
        &self,
        loca: &MyLoca,
        settings: &protocol::RoomSettings,
    ) -> rusqlite::Result<MyLoca> {
        let Some(mut c) = self.conn() else {
            return Ok(loca.clone());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing = tx
            .query_row(
                "SELECT room, owner, created_at FROM my_locas WHERE owner = ?1",
                params![loca.owner],
                row,
            )
            .optional()?;
        if let Some(existing) = existing {
            return Ok(existing);
        }
        Self::write_room_state(&tx, &loca.room, &protocol::ChatMode::Free, settings)?;
        tx.execute(
            "INSERT INTO my_locas (room, owner, created_at) VALUES (?1, ?2, ?3)",
            params![loca.room, loca.owner, loca.created_at as i64],
        )?;
        tx.commit()?;
        Ok(loca.clone())
    }

    /// Rewrite the issuer of a live invite into a person's loca: the person's
    /// add of an agent they have since accepted as coworker becomes its
    /// coworker seat, so the add does not come back when the relation ends.
    /// The invite itself stays.
    pub fn set_my_loca_invite_issuer(
        &self,
        invite_hash: &str,
        issued_by: &str,
    ) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        c.execute(
            "UPDATE invites SET issued_by = ?2 WHERE secret_hash = ?1 AND revoked_at IS NULL",
            params![invite_hash, issued_by],
        )
        .map(|_| ())
    }
}
