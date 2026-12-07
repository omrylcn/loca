//! When each person came into the Building, as People lists them.

use std::collections::HashMap;

use super::Store;

impl Store {
    /// Every active person's principal id and when it was made (ms since
    /// the epoch). Empty in memory-only mode, which keeps no principals. A
    /// read that fails is logged and shows as no dates, never as an error
    /// on the People list.
    pub fn principals_joined(&self) -> HashMap<String, u64> {
        let Some(c) = self.conn() else {
            return HashMap::new();
        };
        let read = || -> rusqlite::Result<HashMap<String, u64>> {
            let mut statement =
                c.prepare("SELECT id, created_at FROM principals WHERE disabled_at IS NULL")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
            })?;
            rows.collect()
        };
        read().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read when people joined; People shows no dates");
            HashMap::new()
        })
    }
}
