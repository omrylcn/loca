//! The relation managed from the Coworker tab: the Master's bulk assign, a person's ask for an agent with no coworker, the weekly notice.
//!
//! Every write here goes through the one relation row of `coworkers.rs`:
//! a bulk assign is the Master's direct change (`set_coworker_in`) for each
//! agent in one transaction, so one refusal leaves every agent as it was; a
//! hand-back checks and clears the relation in one transaction; a person's
//! ask is a `pending` row naming the asker, asked by the asker (`asked_by =
//! human_principal`, logged `person_asked`, limited apart from an agent's
//! asks), that waits for the Master like an accept
//! (`coworker_change_approvals`), whatever the coworker rules say. The weekly
//! notice's last time is kept on disk, so a restart does not send it again.

use rusqlite::{params, OptionalExtension, Transaction};

use super::{
    log, stored_row_of, tell, window_full, AskLimit, CoworkerNotice, CoworkerRow, BOTH_ACTIVE,
};
use crate::store::notifications::NotificationRow;
use crate::store::outbox::locas::own_levels;
use crate::store::Store;

/// New tables only.
pub(in crate::store) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS coworker_weekly_notice (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        sent_at INTEGER NOT NULL
    );
"#;

/// What a person's ask for an agent with no coworker did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonAsked {
    /// A new request, waiting for the Master; the notices it gave.
    New {
        request: i64,
        told: Vec<(String, NotificationRow)>,
    },
    /// A request for this agent waits already (its own, or a person's).
    Waiting,
    /// The agent has an active coworker now: nothing was written.
    HasCoworker,
    /// The person asked `max` times within the window: nothing was written.
    Limited { retry_after_ms: u64 },
    /// The agent or the person is no longer active: nothing was written.
    Gone,
}

/// An agent's coworker named at its admission, written in the admission's
/// transaction (`store/admission.rs`): the human, who names them, and the
/// notices for the new agent's principal.
pub struct AdmissionCoworker<'a> {
    pub human: &'a str,
    pub actor: &'a str,
    pub notices: &'a dyn Fn(&str) -> Vec<CoworkerNotice>,
}

/// What an admission writes beside the new member, in its own transaction
/// (`store/admission.rs`): an agent's coworker, and the agent's Outbox where
/// the coworker rules bind it (`outbox: Some(available)`, the hub's word on
/// whether the Outbox can work). A failure of either admits nobody.
#[derive(Default)]
pub struct AdmittedWith<'a> {
    pub coworker: Option<AdmissionCoworker<'a>>,
    pub outbox: Option<bool>,
}

/// What a change of an agent's coworker finds in its own transaction, for
/// the notices it writes.
pub struct Handover<'a> {
    /// The relation it ends.
    pub previous: Option<&'a CoworkerRow>,
    /// How many locas keep a level of their own in the agent's Outbox
    /// (`store/outbox/locas.rs`): the new approver finds them as they are.
    pub own_levels: u32,
}

/// An agent with no coworker, for the weekly notice: id, name, and since when.
pub type Unclaimed = (String, String, u64);

/// The Master's direct change of one agent inside the caller's transaction
/// (`Store::set_coworker`, and every agent of a bulk assign): `None` when
/// the agent or the human is no longer active, and the caller drops the
/// transaction; else the notices written.
pub(in crate::store) fn set_coworker_in(
    tx: &Transaction<'_>,
    (agent, human): (&str, Option<&str>),
    actor: &str,
    at: u64,
    notices: impl FnOnce(&Handover<'_>) -> Vec<CoworkerNotice>,
) -> rusqlite::Result<Option<Vec<(String, NotificationRow)>>> {
    let previous = stored_row_of(tx, agent, "accepted")?;
    if human.is_none() && previous.is_none() {
        return Ok(Some(Vec::new()));
    }
    if let Some(row) = stored_row_of(tx, agent, "pending")? {
        tx.execute("DELETE FROM coworkers WHERE id = ?1", params![row.id])?;
        log(
            tx,
            Some(row.id),
            agent,
            Some(&row.human_principal),
            "dropped",
            actor,
            at,
        )?;
    }
    if let Some(old) = &previous {
        tx.execute("DELETE FROM coworkers WHERE id = ?1", params![old.id])?;
        let event = if human.is_some() { "ended" } else { "cleared" };
        log(
            tx,
            Some(old.id),
            agent,
            Some(&old.human_principal),
            event,
            actor,
            at,
        )?;
    }
    if let Some(human) = human {
        let written = tx.execute(
            &format!(
                "INSERT INTO coworkers
                    (agent_principal, human_principal, state, asked_by, asked_at, decided_by, decided_at)
                 SELECT ?1, ?2, 'accepted', ?3, ?4, ?3, ?4 WHERE {BOTH_ACTIVE}"
            ),
            params![agent, human, actor, at as i64],
        )?;
        if written == 0 {
            return Ok(None);
        }
        let id = tx.last_insert_rowid();
        log(tx, Some(id), agent, Some(human), "set", actor, at)?;
    }
    let mut told = Vec::new();
    let handover = Handover {
        previous: previous.as_ref(),
        own_levels: own_levels(tx, agent)?.count,
    };
    for notice in notices(&handover) {
        told.push((notice.to.clone(), tell(tx, &notice, None, at)?));
    }
    Ok(Some(told))
}

impl Store {
    /// `human` gives `agent` back to the Master: checked and cleared in one
    /// transaction, so a relation the Master set a moment ago is never
    /// cleared by a hand-back of the one before. `None` without a database;
    /// `Some(None)` when `human` is not its coworker now (nothing written);
    /// else the notices given.
    #[allow(clippy::type_complexity)]
    pub fn hand_back_agent(
        &self,
        (agent, human): (&str, &str),
        at: u64,
        notices: impl FnOnce(&Handover<'_>) -> Vec<CoworkerNotice>,
    ) -> rusqlite::Result<Option<Option<Vec<(String, NotificationRow)>>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let theirs =
            stored_row_of(&tx, agent, "accepted")?.is_some_and(|row| row.human_principal == human);
        if !theirs {
            return Ok(Some(None));
        }
        let Some(told) = set_coworker_in(&tx, (agent, None), human, at, notices)? else {
            return Ok(Some(None));
        };
        tx.commit()?;
        Ok(Some(Some(told)))
    }

    /// The Master sets `human` as the coworker of every agent in `agents`,
    /// in one transaction: `None` without a database, `Some(None)` when one
    /// of them (or the human) is no longer active and nothing was written,
    /// else the notices given. `notices(agent, handover)` says what to tell
    /// whom for each agent; it must not use the store.
    #[allow(clippy::type_complexity)]
    pub fn assign_coworkers(
        &self,
        agents: &[String],
        human: &str,
        actor: &str,
        at: u64,
        notices: impl Fn(&str, &Handover<'_>) -> Vec<CoworkerNotice>,
    ) -> rusqlite::Result<Option<Option<Vec<(String, NotificationRow)>>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut told = Vec::new();
        for agent in agents {
            let same = stored_row_of(&tx, agent, "accepted")?
                .is_some_and(|row| row.human_principal == human);
            if same {
                continue;
            }
            let written = set_coworker_in(&tx, (agent, Some(human)), actor, at, |handover| {
                notices(agent, handover)
            })?;
            match written {
                Some(rows) => told.extend(rows),
                // Dropped with the transaction: no agent changes.
                None => return Ok(Some(None)),
            }
        }
        tx.commit()?;
        Ok(Some(Some(told)))
    }

    /// Person `person` asks to be the coworker of `agent`, which has none:
    /// a `pending` request naming them, asked by them, that waits for the
    /// Master (`coworker_change_approvals`); `notices` are written with it.
    /// A request already waiting for the agent is left as it is. The
    /// person's asks are limited like an agent's, from the log.
    pub fn ask_for_agent(
        &self,
        (agent, person): (&str, &str),
        at: u64,
        limit: AskLimit,
        notices: &[CoworkerNotice],
    ) -> rusqlite::Result<Option<PersonAsked>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let has_coworker: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM coworkers c JOIN principals h ON h.id = c.human_principal
                            WHERE c.agent_principal = ?1 AND c.state = 'accepted'
                              AND h.disabled_at IS NULL)",
            params![agent],
            |r| r.get(0),
        )?;
        if has_coworker {
            return Ok(Some(PersonAsked::HasCoworker));
        }
        if stored_row_of(&tx, agent, "pending")?.is_some() {
            return Ok(Some(PersonAsked::Waiting));
        }
        let asked = "SELECT at FROM coworker_log
                      WHERE actor = ?1 AND event = 'person_asked' AND at > ?2
                      ORDER BY at DESC LIMIT ?3";
        if let Some(retry_after_ms) = window_full(&tx, asked, person, at, limit)? {
            return Ok(Some(PersonAsked::Limited { retry_after_ms }));
        }
        let written = tx.execute(
            &format!(
                "INSERT INTO coworkers (agent_principal, human_principal, state, asked_by, asked_at)
                 SELECT ?1, ?2, 'pending', ?2, ?3 WHERE {BOTH_ACTIVE}"
            ),
            params![agent, person, at as i64],
        )?;
        if written == 0 {
            return Ok(Some(PersonAsked::Gone));
        }
        let request = tx.last_insert_rowid();
        log(
            &tx,
            Some(request),
            agent,
            Some(person),
            "person_asked",
            person,
            at,
        )?;
        tx.execute(
            "INSERT INTO coworker_change_approvals (request_id, human_principal, at)
             VALUES (?1, ?2, ?3)",
            params![request, person, at as i64],
        )?;
        let mut told = Vec::new();
        for notice in notices {
            told.push((notice.to.clone(), tell(&tx, notice, Some(request), at)?));
        }
        tx.commit()?;
        Ok(Some(PersonAsked::New { request, told }))
    }

    /// Is waiting request `request` a person's own ask (asked by the human
    /// it names), which only the Master accepts?
    pub fn is_person_ask(&self, request: i64) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let found: Option<bool> = c
            .query_row(
                "SELECT asked_by = human_principal FROM coworkers
                  WHERE id = ?1 AND state = 'pending'",
                params![request],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.unwrap_or(false))
    }

    /// The pending person's asks of `person`, by agent: `(request, agent)`.
    pub fn asks_of_person(&self, person: &str) -> rusqlite::Result<Vec<(i64, String)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT id, agent_principal FROM coworkers
              WHERE human_principal = ?1 AND asked_by = ?1 AND state = 'pending'
              ORDER BY id",
        )?;
        let rows = st.query_map(params![person], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// The active agents with no active human that have had none since
    /// before `cutoff`: since the later of when the agent was made and the
    /// last change of its relation. `(id, name, since)`, by name.
    pub fn unclaimed_since(&self, cutoff: u64) -> rusqlite::Result<Vec<Unclaimed>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT p.id, p.display_name,
                    MAX(p.created_at, COALESCE((SELECT MAX(l.at) FROM coworker_log l
                                                 WHERE l.agent_principal = p.id
                                                   AND l.event IN ('ended','cleared','left','set','accepted')), 0)) AS since
               FROM principals p
              WHERE p.kind = 'agent' AND p.disabled_at IS NULL AND p.building_role = 'member'
                AND NOT EXISTS(SELECT 1 FROM coworkers c
                                 JOIN principals h ON h.id = c.human_principal
                                WHERE c.agent_principal = p.id AND c.state = 'accepted'
                                  AND h.disabled_at IS NULL)
                AND since < ?1
              ORDER BY p.display_name, p.id",
        )?;
        let rows = st.query_map(params![cutoff as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?.max(0) as u64))
        })?;
        rows.collect()
    }

    /// Send the weekly notice when the last one is older than `week_ms`:
    /// claimed and written in one transaction, so it goes once per week,
    /// across restarts. `None` when it is not due (or no database).
    pub fn weekly_unclaimed_notice(
        &self,
        notice: &CoworkerNotice,
        at: u64,
        week_ms: u64,
    ) -> rusqlite::Result<Option<NotificationRow>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let last: Option<i64> = tx
            .query_row(
                "SELECT sent_at FROM coworker_weekly_notice WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if last.is_some_and(|last| (last.max(0) as u64).saturating_add(week_ms) > at) {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO coworker_weekly_notice (id, sent_at) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET sent_at = excluded.sent_at",
            params![at as i64],
        )?;
        let row = tell(&tx, notice, None, at)?;
        tx.commit()?;
        Ok(Some(row))
    }
}
