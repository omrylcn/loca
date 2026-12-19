//! What names one stored file: the locas it was shared in, whose picture it is, whether it waits to be sent.

use rusqlite::OptionalExtension;

use super::super::{params, Store};

/// The newest message of one loca that carries the file.
pub(crate) struct FileShare {
    pub room: String,
    /// The file's name there.
    pub name: String,
    pub sender: String,
    pub sent_at: u64,
}

/// Everything that names a file.
#[derive(Default)]
pub(crate) struct FileUses {
    /// One for each loca, the newest first. A birebir and a person's own loca
    /// are among them: whoever tells of these decides what may be told.
    pub shares: Vec<FileShare>,
    /// The name of a person whose profile picture it is.
    pub picture_of: Option<String>,
    /// When it was uploaded, if it waits to be sent.
    pub waiting_since: Option<u64>,
}

impl Store {
    pub(crate) fn file_uses(&self, sha: &str) -> rusqlite::Result<FileUses> {
        let Some(c) = self.conn() else {
            return Ok(FileUses::default());
        };
        // SQLite reads the other columns from the row that has the MAX.
        let mut st = c.prepare(
            "SELECT r.room, r.name, m.sender, r.created_at, MAX(r.message_id)
               FROM attachment_refs r JOIN messages m ON m.id = r.message_id
              WHERE r.sha = ?1 GROUP BY r.room ORDER BY 5 DESC",
        )?;
        let shares = st
            .query_map(params![sha], |r| {
                Ok(FileShare {
                    room: r.get(0)?,
                    name: r.get(1)?,
                    sender: r.get(2)?,
                    sent_at: r.get::<_, i64>(3)?.max(0) as u64,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let picture_of = c
            .query_row(
                "SELECT display_name FROM principals WHERE picture = ?1 LIMIT 1",
                params![sha],
                |r| r.get(0),
            )
            .optional()?;
        let waiting_since: Option<i64> = c.query_row(
            "SELECT MAX(created_at) FROM attachment_pending WHERE sha = ?1",
            params![sha],
            |r| r.get(0),
        )?;
        Ok(FileUses {
            shares,
            picture_of,
            waiting_since: waiting_since.map(|at| at.max(0) as u64),
        })
    }
}
