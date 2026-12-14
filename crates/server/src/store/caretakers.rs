//! The caretaker binding on disk: which principal is the Building's caretaker, under which configured name.
//!
//! `LOCA_CARETAKERS` only names the caretakers. Each name is bound once, to
//! the first active agent member that wears it: at start-up for one admitted
//! before this table existed (an older database upgrades so), otherwise at
//! its admission. The row stays when that principal is revoked, so the name
//! is never bound again by whoever wears it next: a name carries nothing.
//! Only someone who edits this table rebinds it (docs/loca-care.md).
//!
//! New table only: an older server opening the file ignores it, and opening
//! it again adds nothing twice.

use rusqlite::{params, OptionalExtension};

use super::Store;

pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS caretakers (
        principal_id TEXT PRIMARY KEY REFERENCES principals(id),
        name TEXT NOT NULL UNIQUE,
        bound_at INTEGER NOT NULL,
        bound_by TEXT NOT NULL
    );
"#;

impl Store {
    /// Every binding: `(principal_id, name)`, active or not. Empty in a
    /// memory-only Building.
    pub fn caretaker_bindings(&self) -> rusqlite::Result<Vec<(String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt =
            c.prepare("SELECT principal_id, name FROM caretakers ORDER BY name, principal_id")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// Bind `name` to `principal_id` if the name was never bound and the
    /// principal is an agent. `Ok(true)` only when this call wrote the row;
    /// a second call, or a name bound before, writes nothing. Whether the
    /// principal is active is the hub's question, not this one: a suspended
    /// caretaker is bound (and is no caretaker while suspended), and a
    /// revoked one is bound as the holder of its name at an upgrade, so no
    /// newcomer takes it. A memory-only Building keeps no row and answers
    /// `Ok(true)`.
    pub fn bind_caretaker(
        &self,
        name: &str,
        principal_id: &str,
        at: u64,
        by: &str,
    ) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(true);
        };
        let written = c.execute(
            "INSERT OR IGNORE INTO caretakers (principal_id, name, bound_at, bound_by)
             SELECT id, ?2, ?3, ?4 FROM principals WHERE id = ?1 AND kind = 'agent'",
            params![principal_id, name, at, by],
        )?;
        Ok(written == 1)
    }

    /// The agent principal that wore `name` last, active or not: who held
    /// a caretaker name before bindings existed, when nobody wears it now.
    pub fn last_agent_named(&self, name: &str) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT id FROM principals WHERE display_name = ?1 AND kind = 'agent'
             ORDER BY created_at DESC, id DESC LIMIT 1",
            params![name],
            |row| row.get(0),
        )
        .optional()
    }
}
