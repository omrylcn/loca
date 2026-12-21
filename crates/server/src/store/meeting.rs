//! A running Meeting's evictions on disk: the one thing kept about a meeting while it runs, so a restart keeps the evicted out.
//!
//! A row names the media call (an opaque id naming no loca) and the person
//! evicted from it. The rows of a call go when its meeting ends, and at the
//! first media `hello` after a start for every call not taken back
//! (`hub/meeting/link.rs`). Nothing else about a meeting is stored but its
//! end line.

use super::{params, Store};

/// New table only: a database from before opens unchanged.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS meeting_evictions (
        call TEXT NOT NULL,
        principal TEXT NOT NULL,
        PRIMARY KEY (call, principal)
    );
"#;

impl Store {
    /// Keep `principal` out of the meeting of `call` until it ends.
    pub fn add_meeting_eviction(&self, call: &str, principal: &str) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        let written = c.execute(
            "INSERT OR IGNORE INTO meeting_evictions (call, principal) VALUES (?1, ?2)",
            params![call, principal],
        );
        #[cfg(test)]
        let written = crate::sync::fault::reported(written);
        written.map(|_| ())
    }

    /// The people kept out of the meeting of `call`.
    pub fn meeting_evictions(&self, call: &str) -> rusqlite::Result<Vec<String>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut statement =
            c.prepare_cached("SELECT principal FROM meeting_evictions WHERE call = ?1")?;
        let rows = statement.query_map(params![call], |row| row.get(0))?;
        rows.collect()
    }

    /// An eviction that was not made: its row, if one landed, goes.
    pub fn forget_meeting_eviction(&self, call: &str, principal: &str) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        c.execute(
            "DELETE FROM meeting_evictions WHERE call = ?1 AND principal = ?2",
            params![call, principal],
        )
        .map(|_| ())
    }

    /// The meeting of `call` ended: its evictions go.
    pub fn forget_meeting_evictions(&self, call: &str) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        let written = c.execute(
            "DELETE FROM meeting_evictions WHERE call = ?1",
            params![call],
        );
        #[cfg(test)]
        let written = crate::sync::fault::reported(written);
        written.map(|_| ())
    }

    /// The evictions of every call but `kept` go: media holds no other. One
    /// statement, a write that reads nothing first, so it may run under the
    /// `audio` lock (DATA-10) against the calls running at that moment.
    pub fn keep_meeting_evictions_of(&self, kept: &[&str]) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        let marks = vec!["?"; kept.len()].join(", ");
        let written = c
            .execute(
                &format!("DELETE FROM meeting_evictions WHERE call NOT IN ({marks})"),
                rusqlite::params_from_iter(kept.iter()),
            )
            .map(|_| ());
        #[cfg(test)]
        let written = crate::sync::fault::reported(written);
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evictions_are_kept_per_call_and_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evictions.db");
        let store = Store::open(path.to_str()).unwrap();
        store.add_meeting_eviction("m1-a", "pr_x").unwrap();
        store.add_meeting_eviction("m1-a", "pr_x").unwrap();
        store.add_meeting_eviction("m1-a", "pr_y").unwrap();
        store.add_meeting_eviction("m1-b", "pr_z").unwrap();
        assert_eq!(store.meeting_evictions("m1-a").unwrap().len(), 2);
        store.forget_meeting_evictions("m1-a").unwrap();
        assert!(store.meeting_evictions("m1-a").unwrap().is_empty());
        store.add_meeting_eviction("m1-c", "pr_w").unwrap();
        store.keep_meeting_evictions_of(&["m1-c"]).unwrap();
        assert!(store.meeting_evictions("m1-b").unwrap().is_empty());
        assert_eq!(
            store.meeting_evictions("m1-c").unwrap(),
            vec!["pr_w".to_string()]
        );
        drop(store);
        // A database from before the table gains it, empty, on open.
        let side = rusqlite::Connection::open(&path).unwrap();
        side.execute_batch("DROP TABLE meeting_evictions").unwrap();
        drop(side);
        let store = Store::open(path.to_str()).unwrap();
        assert!(store.meeting_evictions("m1-c").unwrap().is_empty());
    }
}
