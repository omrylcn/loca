//! Where a Master or Smaster sits in each loca: at the table or at the door.
//! A rank opens every loca it may enter and only watches it until it takes a
//! seat; that choice is one row per (principal, loca), so it follows the
//! person to every address, browser and device instead of staying in one
//! browser's storage. The rows end with the rank.

use super::{params, Store};

/// New table only: an older database opens with no seat remembered.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS principal_seats (
        principal_id TEXT NOT NULL REFERENCES principals(id),
        room TEXT NOT NULL,
        seated INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (principal_id, room)
    );
"#;

/// At most this many locas remembered per person.
pub const SEATS_MAX: usize = 2000;

#[derive(Debug, PartialEq, Eq)]
pub enum SeatError {
    TooMany,
    Storage,
}

impl Store {
    /// The person's kept seats (empty when they never saved one). An error
    /// is not an empty list: the caller must not offer or overwrite anything
    /// on it.
    pub fn principal_seats(&self, principal_id: &str) -> rusqlite::Result<Vec<(String, bool)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare(
            "SELECT room, seated FROM principal_seats WHERE principal_id = ?1 ORDER BY room",
        )?;
        let rows = stmt.query_map(params![principal_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? != 0))
        })?;
        rows.collect()
    }

    /// The rooms the person has written in. Nobody writes from the door, so
    /// each was a seat once: what a rank with no kept seat is offered. No
    /// index serves `sender_principal`, so this reads every message; it is
    /// asked only for a rank that has no row here yet.
    pub fn rooms_written_in(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> rusqlite::Result<Vec<String>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare(
            "SELECT DISTINCT room FROM messages WHERE sender_principal = ?1 ORDER BY room LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![principal_id, limit as i64], |row| {
            row.get::<_, String>(0)
        })?;
        rows.collect()
    }

    /// Save these seats (a later entry for the same room wins), in one
    /// transaction; refused whole when the person would keep too many.
    pub fn set_principal_seats(
        &self,
        principal_id: &str,
        seats: &[(String, bool)],
        at: u64,
    ) -> Result<(), SeatError> {
        let Some(mut c) = self.conn() else {
            return Err(SeatError::Storage);
        };
        let tx = c.transaction().map_err(|_| SeatError::Storage)?;
        for (room, seated) in seats {
            tx.execute(
                "INSERT INTO principal_seats (principal_id, room, seated, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(principal_id, room) DO UPDATE SET seated = excluded.seated,
                     updated_at = excluded.updated_at",
                params![principal_id, room, *seated as i64, at as i64],
            )
            .map_err(|_| SeatError::Storage)?;
        }
        let kept: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM principal_seats WHERE principal_id = ?1",
                params![principal_id],
                |row| row.get(0),
            )
            .map_err(|_| SeatError::Storage)?;
        if kept as usize > SEATS_MAX {
            return Err(SeatError::TooMany);
        }
        tx.commit().map_err(|_| SeatError::Storage)
    }
}

/// Forget `principal_id`'s seats inside the caller's transaction: a revoke,
/// a Leave and a Smaster's removal end them with the rank.
pub(super) fn forget_seats_in(
    tx: &rusqlite::Transaction<'_>,
    principal_id: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM principal_seats WHERE principal_id = ?1",
        params![principal_id],
    )?;
    Ok(())
}
