//! What the Master sets for the whole Building at runtime, one row per
//! setting: the Building's display name and the coworker rules switch.
//! Everything else a Building runs on comes from its environment and is not
//! stored here.
use super::coworker_rules::{rules_on_in, switch_off_in, switch_on_in, EntryRequest, PassSeat};
use super::{params, OptionalExtension, Store};

/// What one write of the Building settings did.
#[derive(Debug, Default)]
pub struct SettingsWritten {
    /// The switch changed (it was asked for and differed).
    pub rules_changed: bool,
    /// The switch went off: the requests that were waiting, now dropped.
    pub dropped: Vec<EntryRequest>,
    /// The switch went off: the seats the pass gave, taken off its record
    /// for the caller to end.
    pub pass_seats: Vec<PassSeat>,
}

/// A new table only, so a database from an earlier version opens unchanged:
/// its Building simply has no name.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS building_settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_by_principal TEXT,
        updated_at INTEGER NOT NULL
    );
"#;

const NAME_KEY: &str = "name";
/// Present (value `on`) while the coworker rules are on; absent means off,
/// the default (PRINCIPLES "Coworker").
pub(super) const COWORKER_RULES_KEY: &str = "coworker_rules";

impl Store {
    /// The Building's display name, or `None` when it has none (or there is
    /// no database).
    pub fn building_name(&self) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT value FROM building_settings WHERE key = ?1",
            params![NAME_KEY],
            |row| row.get(0),
        )
        .optional()
    }

    /// Whether the Master turned the coworker rules on. No database: off.
    pub fn coworker_rules_on(&self) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        // Cached: the coworker door reads it at every check it makes.
        let value: Option<String> = c
            .prepare_cached("SELECT value FROM building_settings WHERE key = ?1")?
            .query_row(params![COWORKER_RULES_KEY], |row| row.get(0))
            .optional()?;
        Ok(value.as_deref() == Some("on"))
    }

    /// Write the name (`Some(None)` clears it) and the switch together, in
    /// one transaction: both change, or neither. The switch going off drops
    /// every waiting entry request and takes the pass seats in the same
    /// transaction (`coworker_rules.rs`). The hub validates and checks the
    /// Master first.
    pub fn write_building_settings(
        &self,
        name: Option<Option<&str>>,
        rules: Option<bool>,
        prior: &[(String, Option<String>, Option<String>)],
        by_principal: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<SettingsWritten> {
        let Some(mut c) = self.conn() else {
            return Ok(SettingsWritten::default());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let upsert = |key: &str, value: &str| {
            tx.execute(
                "INSERT INTO building_settings (key, value, updated_by_principal, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                     updated_by_principal = excluded.updated_by_principal,
                     updated_at = excluded.updated_at",
                params![key, value, by_principal, at as i64],
            )
        };
        match name {
            Some(Some(name)) => {
                upsert(NAME_KEY, name)?;
            }
            Some(None) => {
                tx.execute(
                    "DELETE FROM building_settings WHERE key = ?1",
                    params![NAME_KEY],
                )?;
            }
            None => {}
        }
        let mut written = SettingsWritten::default();
        if let Some(on) = rules {
            if rules_on_in(&tx)? != on {
                written.rules_changed = true;
                if on {
                    upsert(COWORKER_RULES_KEY, "on")?;
                    switch_on_in(&tx, prior)?;
                } else {
                    tx.execute(
                        "DELETE FROM building_settings WHERE key = ?1",
                        params![COWORKER_RULES_KEY],
                    )?;
                    let (dropped, seats) = switch_off_in(&tx, "master", at)?;
                    written.dropped = dropped;
                    written.pass_seats = seats;
                }
            }
        }
        tx.commit()?;
        Ok(written)
    }
}
