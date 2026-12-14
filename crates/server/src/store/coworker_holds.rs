//! The coworker holds already told, keyed (agent, place, reason), so each is told once as it starts and once as it ends.
//!
//! Read by `hub/coworkers/holds.rs`.
//!
//! The holds themselves are never stored: the door computes them each time
//! from current state. This table only remembers what was told, and is
//! brought to the computed holds in one transaction, so of two callers
//! racing (an event and the sweep) one tells and the other finds it told.
//! The place is a floor's id, or `loca:` and a loca's id for a seat in a
//! loca off any floor (the column keeps its first name, `floor`).

use std::collections::BTreeSet;

use rusqlite::params;

use super::Store;

/// A new table only: a database from before opens unchanged.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS coworker_holds (
        agent_principal TEXT NOT NULL,
        floor TEXT NOT NULL,
        reason TEXT NOT NULL,
        since INTEGER NOT NULL,
        PRIMARY KEY (agent_principal, floor, reason)
    );
"#;

/// One hold as the table keys it: (agent, place, reason).
pub type HoldKey = (String, String, String);

/// What `swap_coworker_holds` found changed since the holds last told.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HoldsChange {
    /// Held now and not told before.
    pub started: Vec<HoldKey>,
    /// Told before and held no more.
    pub ended: Vec<HoldKey>,
}

impl Store {
    /// Whether any hold is recorded as told. No database: none.
    pub fn any_coworker_hold(&self) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let any = c
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM coworker_holds)")?
            .query_row([], |r| r.get(0));
        any
    }

    /// Bring the record to `now`, the holds computed this moment, and answer
    /// what started and what ended since it was last brought. With `tell`
    /// false (the switch is off) nothing new is recorded or answered: the
    /// record only forgets what is no longer held, so a hold that comes back
    /// later is told again, and one still there is not told twice.
    pub fn swap_coworker_holds(
        &self,
        now: &[HoldKey],
        tell: bool,
        at: u64,
    ) -> rusqlite::Result<HoldsChange> {
        let Some(mut c) = self.conn() else {
            return Ok(HoldsChange::default());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let before: BTreeSet<HoldKey> = tx
            .prepare("SELECT agent_principal, floor, reason FROM coworker_holds")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let now: BTreeSet<HoldKey> = now.iter().cloned().collect();
        let ended: Vec<HoldKey> = before.difference(&now).cloned().collect();
        let started: Vec<HoldKey> = if tell {
            now.difference(&before).cloned().collect()
        } else {
            Vec::new()
        };
        for (agent, floor, reason) in &ended {
            tx.execute(
                "DELETE FROM coworker_holds
                  WHERE agent_principal = ?1 AND floor = ?2 AND reason = ?3",
                params![agent, floor, reason],
            )?;
        }
        for (agent, floor, reason) in &started {
            tx.execute(
                "INSERT OR IGNORE INTO coworker_holds (agent_principal, floor, reason, since)
                 VALUES (?1, ?2, ?3, ?4)",
                params![agent, floor, reason, at as i64],
            )?;
        }
        tx.commit()?;
        Ok(HoldsChange {
            started,
            ended: if tell { ended } else { Vec::new() },
        })
    }
}
