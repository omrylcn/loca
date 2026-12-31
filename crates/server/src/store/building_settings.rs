//! What the Master sets for the whole Building at runtime, one row per setting.
//!
//! The Building's display name, the coworker rules switch and the seats of a
//! new loca are written here, the backups' settings through `store/backups.rs`.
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

/// Write one setting: its key, its value, who changed it, when.
pub(super) const UPSERT: &str =
    "INSERT INTO building_settings (key, value, updated_by_principal, updated_at)
     VALUES (?1, ?2, ?3, ?4)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value,
         updated_by_principal = excluded.updated_by_principal,
         updated_at = excluded.updated_at";

const NAME_KEY: &str = "name";
/// Present (value `on`) while the coworker rules are on; absent means off,
/// the default (PRINCIPLES "Coworker").
pub(super) const COWORKER_RULES_KEY: &str = "coworker_rules";

/// The seats a new loca opens with; absent means the environment's number
/// (`LOCA_CAPACITY`).
const NEW_LOCA_SEATS_KEY: &str = "new_loca_seats";

/// The largest file in MB; absent means the environment's number
/// (`ATTACHMENT_MAX_BYTES`).
const FILE_LIMIT_MB_KEY: &str = "file_limit_mb";

/// The coworker rules switch as stored, read on `c` or inside the caller's
/// transaction. The Outbox is off while it is off.
pub(super) fn coworker_rules_in(c: &rusqlite::Connection) -> rusqlite::Result<bool> {
    // Cached: the coworker door reads it at every check it makes.
    let value: Option<String> = c
        .prepare_cached("SELECT value FROM building_settings WHERE key = ?1")?
        .query_row(params![COWORKER_RULES_KEY], |row| row.get(0))
        .optional()?;
    Ok(value.as_deref() == Some("on"))
}

impl Store {
    /// The seats the Master set for a new loca, if any.
    pub fn new_loca_seats(&self) -> rusqlite::Result<Option<u32>> {
        self.setting_number(NEW_LOCA_SEATS_KEY)
    }

    /// The largest file the Master allows, in MB, if set.
    pub fn file_limit_mb(&self) -> rusqlite::Result<Option<u32>> {
        self.setting_number(FILE_LIMIT_MB_KEY)
    }

    fn setting_number(&self, key: &str) -> rusqlite::Result<Option<u32>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let value: Option<String> = c
            .query_row(
                "SELECT value FROM building_settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.and_then(|text| text.parse().ok()))
    }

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
        coworker_rules_in(&c)
    }

    /// Write the name, the seats of a new loca and the file limit
    /// (`Some(None)` clears each) and the switch together, in one transaction: all change, or
    /// none. The switch going off drops
    /// every waiting entry request and takes the pass seats in the same
    /// transaction (`coworker_rules.rs`). The hub validates and checks the
    /// Master first.
    pub fn write_building_settings(
        &self,
        name: Option<Option<&str>>,
        rules: Option<bool>,
        (seats, file_mb): (Option<Option<u32>>, Option<Option<u32>>),
        prior: &[(String, Option<String>, Option<String>)],
        by_principal: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<SettingsWritten> {
        let Some(mut c) = self.conn() else {
            return Ok(SettingsWritten::default());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let upsert = |key: &str, value: &str| {
            tx.execute(UPSERT, params![key, value, by_principal, at as i64])
        };
        let text = |number: Option<Option<u32>>| number.map(|n| n.map(|n| n.to_string()));
        let (seats, file_mb) = (text(seats), text(file_mb));
        for (key, value) in [
            (NAME_KEY, name),
            (
                NEW_LOCA_SEATS_KEY,
                seats.as_ref().map(|seats| seats.as_deref()),
            ),
            (FILE_LIMIT_MB_KEY, file_mb.as_ref().map(|mb| mb.as_deref())),
        ] {
            match value {
                Some(Some(value)) => {
                    upsert(key, value)?;
                }
                Some(None) => {
                    tx.execute("DELETE FROM building_settings WHERE key = ?1", params![key])?;
                }
                None => {}
            }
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
