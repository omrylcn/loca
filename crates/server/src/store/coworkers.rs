//! The coworker relation on disk: the human an agent works with, a request waiting for that human, and the log of every change.
//!
//! Both sides are principal ids, never names, so a rename keeps the
//! relation. `coworkers` holds at most two rows per agent: the `accepted`
//! one (its current human) and one `pending` request; a unique index keeps
//! it so. A request is answered by changing its own row: accepted, it
//! replaces the previous `accepted` row; declined, it is deleted. An agent
//! with no `accepted` row has the Master as its coworker, which is derived
//! by the hub and never stored. `coworker_log` keeps one row per change,
//! with the row (`request_id`) it was about, who did it and when.
//!
//! Every write takes the connection once, in one IMMEDIATE transaction, and
//! writes the notices it gives in that same transaction (`insert_notification`),
//! as the other notices the server gives do.

pub(crate) mod manage;

use rusqlite::{params, OptionalExtension, Transaction};

use self::manage::Handover;
use super::identity::parse_building_role;
use super::notifications::{insert_notification, NewNotification, NotificationRow};
use super::{BuildingRole, Store};

/// New tables only.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS coworkers (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        agent_principal TEXT NOT NULL,
        human_principal TEXT NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('pending', 'accepted')),
        asked_by TEXT NOT NULL,
        asked_at INTEGER NOT NULL,
        decided_by TEXT,
        decided_at INTEGER
    );
    CREATE UNIQUE INDEX IF NOT EXISTS coworkers_agent_state
        ON coworkers(agent_principal, state);
    CREATE INDEX IF NOT EXISTS coworkers_human
        ON coworkers(human_principal, state);
    CREATE TABLE IF NOT EXISTS coworker_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        request_id INTEGER,
        agent_principal TEXT NOT NULL,
        human_principal TEXT,
        event TEXT NOT NULL,
        actor TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS coworker_log_agent
        ON coworker_log(agent_principal, at);
    CREATE INDEX IF NOT EXISTS coworker_log_request
        ON coworker_log(request_id, id);
    CREATE INDEX IF NOT EXISTS coworker_log_human
        ON coworker_log(human_principal, event, at);
"#;

/// One row of `coworkers`, with the human's current name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoworkerRow {
    pub id: i64,
    pub agent_principal: String,
    pub human_principal: String,
    pub human_name: String,
    pub asked_by: String,
    pub asked_at: u64,
    pub decided_by: Option<String>,
    pub decided_at: Option<u64>,
}

impl CoworkerRow {
    /// Did its human choose it: the agent asked and that human accepted,
    /// rather than the Master recording it directly?
    pub fn chosen_by_its_human(&self) -> bool {
        self.asked_by == self.agent_principal
            && self.decided_by.as_deref() == Some(self.human_principal.as_str())
    }
}

/// An agent's rows: its current human, and the request waiting, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoworkerRecord {
    pub accepted: Option<CoworkerRow>,
    pub pending: Option<CoworkerRow>,
}

/// A request waiting for a human, with the agent's current name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingRequest {
    pub id: i64,
    pub agent_principal: String,
    pub agent_name: String,
    pub asked_at: u64,
    /// `pending`, or `awaiting_master` once the human accepted it.
    pub state: String,
}

/// One row of `coworker_log`: `(request_id, human, event, actor, at)`.
#[cfg(test)]
pub type LogRow = (Option<i64>, Option<String>, String, String, u64);

/// One notice a coworker change gives, written in its transaction.
pub struct CoworkerNotice {
    pub to: String,
    pub title: String,
    pub body: String,
}

/// What an agent's request did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// A new request; the notice it gave the human.
    New { notice: NotificationRow },
    /// The same human was already asked: nothing was written.
    Waiting,
    /// That human is already the agent's coworker: nothing was written.
    Already,
    /// The agent asked `max` times within the window, or `max` asks from
    /// all agents reached this human within it: nothing was written.
    Limited { retry_after_ms: u64 },
    /// This human, or the Master in an approval, declined the two within
    /// [`DECLINE_COOLDOWN_MS`]: nothing was written.
    Declined {
        retry_after_ms: u64,
        by_master: bool,
    },
    /// The agent or the human is no longer active: nothing was written.
    Gone,
}

/// What the Master's direct change did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetOutcome {
    /// Done; the notices it gave.
    Done(Vec<(String, NotificationRow)>),
    /// The agent or the human is no longer active: nothing was written.
    Gone,
}

/// How long a human's decline keeps the same agent from asking them again.
pub const DECLINE_COOLDOWN_MS: u64 = 24 * 60 * 60 * 1000;

/// What answering a request did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answered {
    /// Done; the notices it gave.
    Done {
        agent_principal: String,
        notices: Vec<(String, NotificationRow)>,
    },
    /// No request waits under that id for this human.
    NotFound,
    /// The agent's Outbox is on (a policy row, `store/outbox.rs`), the
    /// accept would change who approves, and it is not the Master's own
    /// decision: nothing is written.
    OutboxOn { agent_principal: String },
    /// The Outbox chosen at this Accept is outside the Building's bound:
    /// nothing is written.
    Refused(super::outbox::model::ChoiceRefused),
}

/// A human's accept that waits for the Master (`coworker_change_approvals`),
/// with both names as they are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingApproval {
    pub request: i64,
    pub agent: String,
    pub agent_name: String,
    pub human: String,
    pub human_name: String,
    pub at: u64,
}

/// How many requests one agent may make within a window; the same number
/// is the most that may reach one human from all agents.
#[derive(Debug, Clone, Copy)]
pub struct AskLimit {
    pub max: u32,
    pub window_ms: u64,
}

const ROW_COLUMNS: &str = "c.id, c.agent_principal, c.human_principal, p.display_name,
     c.asked_by, c.asked_at, c.decided_by, c.decided_at";

fn row_at(row: &rusqlite::Row<'_>) -> rusqlite::Result<CoworkerRow> {
    Ok(CoworkerRow {
        id: row.get(0)?,
        agent_principal: row.get(1)?,
        human_principal: row.get(2)?,
        human_name: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        asked_by: row.get(4)?,
        asked_at: row.get::<_, i64>(5)?.max(0) as u64,
        decided_by: row.get(6)?,
        decided_at: row.get::<_, Option<i64>>(7)?.map(|t| t.max(0) as u64),
    })
}

/// An agent in a list of agents: `(id, name, Building role)`.
pub type AgentRow = (String, String, BuildingRole);

/// An [`AgentRow`] from `SELECT p.id, p.display_name, p.building_role`.
fn agent_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentRow> {
    let role: String = r.get(2)?;
    Ok((r.get(0)?, r.get(1)?, parse_building_role(&role)))
}

/// The agent's row in `state` whose human is active: what is shown, and
/// what a new ask is compared with. A suspended human's row stays stored
/// (resuming brings it back) but is not read here.
fn row_of(tx: &Transaction<'_>, agent: &str, state: &str) -> rusqlite::Result<Option<CoworkerRow>> {
    tx.prepare_cached(&format!(
        "SELECT {ROW_COLUMNS} FROM coworkers c JOIN principals p ON p.id = c.human_principal
          WHERE c.agent_principal = ?1 AND c.state = ?2 AND p.disabled_at IS NULL"
    ))?
    .query_row(params![agent, state], row_at)
    .optional()
}

/// The agent's row in `state` whoever its human is: what a write replaces
/// or deletes, so the one-row-per-state index always holds.
fn stored_row_of(
    tx: &Transaction<'_>,
    agent: &str,
    state: &str,
) -> rusqlite::Result<Option<CoworkerRow>> {
    tx.query_row(
        &format!(
            "SELECT {ROW_COLUMNS} FROM coworkers c LEFT JOIN principals p ON p.id = c.human_principal
              WHERE c.agent_principal = ?1 AND c.state = ?2"
        ),
        params![agent, state],
        row_at,
    )
    .optional()
}

/// Both principals still active: a write that names either is made only then.
const BOTH_ACTIVE: &str = "EXISTS(SELECT 1 FROM principals WHERE id = ?1 AND disabled_at IS NULL)
     AND EXISTS(SELECT 1 FROM principals WHERE id = ?2 AND disabled_at IS NULL)";

/// How long until the window has room again, when it is full: `sql`
/// selects the times logged for `key` inside the window, newest first, at
/// most `max`. With `max` of them the window is full, and it has room once
/// the oldest of those last `max` leaves it.
pub(in crate::store) fn window_full(
    tx: &Transaction<'_>,
    sql: &str,
    key: &str,
    at: u64,
    limit: AskLimit,
) -> rusqlite::Result<Option<u64>> {
    let asks: Vec<i64> = tx
        .prepare(sql)?
        .query_map(
            params![
                key,
                at.saturating_sub(limit.window_ms) as i64,
                i64::from(limit.max)
            ],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    if (asks.len() as u64) < u64::from(limit.max) {
        return Ok(None);
    }
    let oldest = asks.last().copied().unwrap_or(0).max(0) as u64;
    Ok(Some(
        oldest
            .saturating_add(limit.window_ms)
            .saturating_sub(at)
            .max(1),
    ))
}

fn log(
    tx: &Transaction<'_>,
    request: Option<i64>,
    agent: &str,
    human: Option<&str>,
    event: &str,
    actor: &str,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO coworker_log (request_id, agent_principal, human_principal, event, actor, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![request, agent, human, event, actor, at as i64],
    )
    .map(|_| ())
}

/// Write `notice` from Loca to its one recipient. `request` names the
/// request it is about in the stored audience, which is how the reader's
/// list finds the request's state (`coworker_request_state`).
pub(super) fn tell(
    tx: &Transaction<'_>,
    notice: &CoworkerNotice,
    request: Option<i64>,
    at: u64,
) -> rusqlite::Result<NotificationRow> {
    let audience = match request {
        Some(id) => serde_json::json!({ "person": true, "coworker_request": id }),
        None => serde_json::json!({ "person": true }),
    };
    insert_notification(
        tx,
        &NewNotification {
            sender_principal: "loca",
            sender_name: "Loca",
            audience: &audience.to_string(),
            title: &notice.title,
            body: &notice.body,
            created_at: at,
        },
        std::slice::from_ref(&notice.to),
    )
}

/// End every relation and request `principal` is a side of, inside the
/// caller's transaction: a Leave, a revoke, a Smaster's or a Master Agent's
/// removal. The agents whose human it was fall back to the Master. Each
/// ended row is logged as `left`, with the departing principal as actor.
pub(super) fn forget_coworkers_in(
    tx: &Transaction<'_>,
    principal: &str,
    at: u64,
) -> rusqlite::Result<()> {
    let ended: Vec<(i64, String, String)> = tx
        .prepare(
            "SELECT id, agent_principal, human_principal FROM coworkers
              WHERE agent_principal = ?1 OR human_principal = ?1",
        )?
        .query_map(params![principal], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (id, agent, human) in &ended {
        log(tx, Some(*id), agent, Some(human), "left", principal, at)?;
    }
    tx.execute(
        "DELETE FROM coworkers WHERE agent_principal = ?1 OR human_principal = ?1",
        params![principal],
    )?;
    Ok(())
}

impl Store {
    /// An agent's current human and waiting request. Empty in a memory-only
    /// store, so every agent there has the Master.
    pub fn coworker_record(&self, agent: &str) -> rusqlite::Result<CoworkerRecord> {
        let Some(mut c) = self.conn() else {
            return Ok(CoworkerRecord::default());
        };
        let tx = c.transaction()?;
        let record = CoworkerRecord {
            accepted: row_of(&tx, agent, "accepted")?,
            pending: row_of(&tx, agent, "pending")?,
        };
        tx.commit()?;
        Ok(record)
    }

    /// The active agents whose accepted human is `human`: `(id, name, role)`,
    /// by name.
    pub fn agents_of_coworker(&self, human: &str) -> rusqlite::Result<Vec<AgentRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT p.id, p.display_name, p.building_role FROM coworkers c
               JOIN principals p ON p.id = c.agent_principal
              WHERE c.human_principal = ?1 AND c.state = 'accepted' AND p.disabled_at IS NULL
              ORDER BY p.display_name, p.id",
        )?;
        let rows = st.query_map(params![human], agent_row)?;
        rows.collect()
    }

    /// The active agents with no accepted human who is active: the Master
    /// is their coworker (an agent whose human is suspended shows the
    /// Master too). `(id, name, role)`, by name.
    pub fn agents_with_no_coworker(&self) -> rusqlite::Result<Vec<AgentRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT p.id, p.display_name, p.building_role FROM principals p
              WHERE p.kind = 'agent' AND p.disabled_at IS NULL
                AND NOT EXISTS(SELECT 1 FROM coworkers c
                                 JOIN principals h ON h.id = c.human_principal
                                WHERE c.agent_principal = p.id AND c.state = 'accepted'
                                  AND h.disabled_at IS NULL)
              ORDER BY p.display_name, p.id",
        )?;
        let rows = st.query_map([], agent_row)?;
        rows.collect()
    }

    /// The requests that name `human`, oldest first, from active agents;
    /// not a person's own ask for an agent, which waits for the Master. One
    /// the human accepted stays until the Master answers, for as long
    /// as an accept waits (`awaiting_master`).
    pub fn requests_waiting_for(
        &self,
        human: &str,
        now: u64,
    ) -> rusqlite::Result<Vec<WaitingRequest>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT c.id, c.agent_principal, p.display_name, c.asked_at,
                    IIF(EXISTS(SELECT 1 FROM coworker_change_approvals a
                                WHERE a.request_id = c.id AND a.at > ?2), 'awaiting_master', 'pending')
               FROM coworkers c
               JOIN principals p ON p.id = c.agent_principal
              WHERE c.human_principal = ?1 AND c.state = 'pending' AND p.disabled_at IS NULL
                AND c.asked_by <> c.human_principal
              ORDER BY c.id",
        )?;
        let accepted_after = now.saturating_sub(super::ENTRY_REQUEST_TTL_MS) as i64;
        let rows = st.query_map(params![human, accepted_after], |r| {
            Ok(WaitingRequest {
                id: r.get(0)?,
                agent_principal: r.get(1)?,
                agent_name: r.get(2)?,
                asked_at: r.get::<_, i64>(3)?.max(0) as u64,
                state: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Where request `id` stands now, for the notice that asked: `pending`
    /// or `accepted` while its row is there, else the last thing logged
    /// about it (`declined`, `declined_by_master` when its human did not
    /// decline it, `replaced`, `dropped`, `ended`, `left`), and the agent's
    /// id and current name. `None` for an id never written.
    pub fn coworker_request_state(
        &self,
        id: i64,
    ) -> rusqlite::Result<Option<(String, String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let live: Option<(String, String)> = c
            .query_row(
                "SELECT state, agent_principal FROM coworkers WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let found = match live {
            Some(found) => Some(found),
            None => c
                .query_row(
                    "SELECT CASE WHEN event = 'declined' AND actor <> human_principal
                                 THEN 'declined_by_master' ELSE event END, agent_principal
                       FROM coworker_log WHERE request_id = ?1 ORDER BY id DESC LIMIT 1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
        };
        let Some((state, agent)) = found else {
            return Ok(None);
        };
        let name: String = c
            .query_row(
                "SELECT display_name FROM principals WHERE id = ?1",
                params![agent],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        Ok(Some((state, agent, name)))
    }

    /// Agent `agent` asks `human` to be its coworker. A request waiting for
    /// another human is replaced (`replaced`); one for the same human is
    /// left waiting and nothing is written; a human who already is its
    /// coworker is not asked again, nor one who declined this agent within
    /// [`DECLINE_COOLDOWN_MS`]. `notice` (whose `to` is `human`) is written
    /// with the new request. The limits (per agent, and per human from all
    /// agents) and the cooldown are read from the log in this transaction,
    /// so a restart does not reset them.
    pub fn ask_coworker(
        &self,
        agent: &str,
        human: &str,
        notice: &CoworkerNotice,
        at: u64,
        limit: AskLimit,
    ) -> rusqlite::Result<Option<Asked>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // The person chose it already. A relation the Master recorded
        // directly may still be asked for: the person's accept makes it
        // their own choice (it seats the agent in their own loca).
        if row_of(&tx, agent, "accepted")?
            .is_some_and(|row| row.human_principal == human && row.chosen_by_its_human())
        {
            return Ok(Some(Asked::Already));
        }
        let pending = stored_row_of(&tx, agent, "pending")?;
        if pending
            .as_ref()
            .is_some_and(|row| row.human_principal == human)
        {
            return Ok(Some(Asked::Waiting));
        }
        let declined: Option<(i64, bool)> = tx
            .query_row(
                "SELECT at, actor <> human_principal FROM coworker_log
                  WHERE agent_principal = ?1 AND human_principal = ?2 AND event = 'declined'
                    AND at > ?3
                  ORDER BY at DESC, id DESC LIMIT 1",
                params![agent, human, at.saturating_sub(DECLINE_COOLDOWN_MS) as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((when, by_master)) = declined {
            let retry_after_ms = (when.max(0) as u64)
                .saturating_add(DECLINE_COOLDOWN_MS)
                .saturating_sub(at)
                .max(1);
            return Ok(Some(Asked::Declined {
                retry_after_ms,
                by_master,
            }));
        }
        for (sql, key) in [
            (
                "SELECT at FROM coworker_log
                  WHERE agent_principal = ?1 AND event = 'asked' AND at > ?2
                  ORDER BY at DESC LIMIT ?3",
                agent,
            ),
            (
                "SELECT at FROM coworker_log
                  WHERE human_principal = ?1 AND event = 'asked' AND at > ?2
                  ORDER BY at DESC LIMIT ?3",
                human,
            ),
        ] {
            if let Some(retry_after_ms) = window_full(&tx, sql, key, at, limit)? {
                return Ok(Some(Asked::Limited { retry_after_ms }));
            }
        }
        if let Some(row) = pending {
            tx.execute("DELETE FROM coworkers WHERE id = ?1", params![row.id])?;
            log(
                &tx,
                Some(row.id),
                agent,
                Some(&row.human_principal),
                "replaced",
                agent,
                at,
            )?;
        }
        let written = tx.execute(
            &format!(
                "INSERT INTO coworkers (agent_principal, human_principal, state, asked_by, asked_at)
                 SELECT ?1, ?2, 'pending', ?1, ?3 WHERE {BOTH_ACTIVE}"
            ),
            params![agent, human, at as i64],
        )?;
        if written == 0 {
            return Ok(Some(Asked::Gone));
        }
        let request = tx.last_insert_rowid();
        log(&tx, Some(request), agent, Some(human), "asked", agent, at)?;
        let notice = tell(&tx, notice, Some(request), at)?;
        tx.commit()?;
        Ok(Some(Asked::New { notice }))
    }

    /// Request `id`, which names `human`, is answered by `actor` (that
    /// human, or the Master once the human accepted). Accepted, it becomes the agent's
    /// current relation in place of the previous one (logged `ended`);
    /// declined, it is deleted. It is answered only for the human it
    /// names, only while it waits and only while its agent is active (not
    /// suspended): anything else is `NotFound`.
    /// `notices(agent, agent's name, handover)` says what to tell
    /// whom, written here; it must not use the store. An accept writes the
    /// agent's Outbox with the relation (`outbox_on_accept`, `choice` the
    /// one made at this Accept), except for a person's own ask, where the
    /// agent keeps its Outbox; any choice kept for the request goes.
    pub fn answer_coworker_request(
        &self,
        id: i64,
        (human, actor): (&str, &str),
        (accept, choice, available): (bool, Option<protocol::OutboxDefault>, bool),
        at: u64,
        notices: impl FnOnce(&str, &str, &Handover<'_>) -> Vec<CoworkerNotice>,
    ) -> rusqlite::Result<Option<Answered>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let agent: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT c.agent_principal, p.display_name FROM coworkers c
                   JOIN principals p ON p.id = c.agent_principal
                  WHERE c.id = ?1 AND c.state = 'pending' AND c.human_principal = ?2
                    AND p.disabled_at IS NULL",
                params![id, human],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((agent, agent_name)) = agent else {
            return Ok(Some(Answered::NotFound));
        };
        let previous = if accept {
            stored_row_of(&tx, &agent, "accepted")?
        } else {
            None
        };
        // While the agent's words are reviewed, only the Master's own
        // decision (`actor` not the human) changes who reviews them: read
        // in this transaction, so a policy set a moment ago counts.
        let changes = previous.as_ref().is_none_or(|p| p.human_principal != human);
        if accept && changes && actor == human && super::outbox::reviewed(&tx, &agent, available)? {
            return Ok(Some(Answered::OutboxOn {
                agent_principal: agent,
            }));
        }
        if accept {
            if let Some(old) = &previous {
                tx.execute("DELETE FROM coworkers WHERE id = ?1", params![old.id])?;
                log(
                    &tx,
                    Some(old.id),
                    &agent,
                    Some(&old.human_principal),
                    "ended",
                    actor,
                    at,
                )?;
            }
            let person_ask: bool = tx.query_row(
                "SELECT asked_by = human_principal FROM coworkers WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?;
            tx.execute(
                "UPDATE coworkers SET state = 'accepted', decided_by = ?2, decided_at = ?3
                  WHERE id = ?1",
                params![id, human, at as i64],
            )?;
            log(&tx, Some(id), &agent, Some(human), "accepted", actor, at)?;
            if person_ask {
                super::outbox::model::take_accept_choice(&tx, id)?;
            } else if let Err(refused) = super::outbox::arrival::outbox_on_accept(
                &tx,
                id,
                (&agent, human),
                (actor, choice),
                (at, available),
            )? {
                return Ok(Some(Answered::Refused(refused)));
            }
        } else {
            super::outbox::model::take_accept_choice(&tx, id)?;
            tx.execute("DELETE FROM coworkers WHERE id = ?1", params![id])?;
            log(&tx, Some(id), &agent, Some(human), "declined", actor, at)?;
        }
        let mut told = Vec::new();
        let handover = Handover {
            previous: previous.as_ref(),
            own_levels: super::outbox::locas::own_levels(&tx, &agent)?.count,
        };
        for notice in notices(&agent, &agent_name.unwrap_or_default(), &handover) {
            told.push((notice.to.clone(), tell(&tx, &notice, None, at)?));
        }
        tx.commit()?;
        Ok(Some(Answered::Done {
            agent_principal: agent,
            notices: told,
        }))
    }

    /// The Master sets (`Some`) or clears (`None`) agent `agent`'s coworker
    /// directly: a waiting request is dropped (`dropped`), the current
    /// relation ends (`ended`), and the new one is written as accepted by
    /// `actor` (`set`), or nothing is (`cleared`: the Master again). Clearing
    /// an agent with no stored relation writes nothing: the Master already
    /// is its coworker, and a waiting request stays for its human to answer.
    /// `notices(handover)` says what to tell whom, written here; it
    /// must not use the store.
    pub fn set_coworker(
        &self,
        agent: &str,
        human: Option<&str>,
        actor: &str,
        at: u64,
        notices: impl FnOnce(&Handover<'_>) -> Vec<CoworkerNotice>,
    ) -> rusqlite::Result<Option<SetOutcome>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Gone: dropped with the transaction, so nothing above is kept.
        let Some(told) = manage::set_coworker_in(&tx, (agent, human), actor, at, notices)? else {
            return Ok(Some(SetOutcome::Gone));
        };
        tx.commit()?;
        Ok(Some(SetOutcome::Done(told)))
    }

    /// Every accept that waits for the Master, oldest first: its request
    /// still pending and both sides active.
    pub fn coworker_approvals(&self) -> rusqlite::Result<Vec<WaitingApproval>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT a.request_id, c.agent_principal, pa.display_name, a.human_principal,
                    ph.display_name, a.at
               FROM coworker_change_approvals a
               JOIN coworkers c ON c.id = a.request_id AND c.state = 'pending'
               JOIN principals pa ON pa.id = c.agent_principal AND pa.disabled_at IS NULL
               JOIN principals ph ON ph.id = a.human_principal AND ph.disabled_at IS NULL
              ORDER BY a.at, a.request_id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(WaitingApproval {
                request: r.get(0)?,
                agent: r.get(1)?,
                agent_name: r.get(2)?,
                human: r.get(3)?,
                human_name: r.get(4)?,
                at: r.get::<_, i64>(5)?.max(0) as u64,
            })
        })?;
        rows.collect()
    }

    /// An accept waited for the Master past its time: request `request`
    /// (still pending for `human`) ends, logged `expired` (its wait, read
    /// through the pending request, ends with it); `notices` are written in
    /// the same transaction. `None` when it no
    /// longer waits (answered meanwhile): nothing is written.
    pub fn expire_coworker_approval(
        &self,
        request: i64,
        human: &str,
        at: u64,
        notices: &[CoworkerNotice],
    ) -> rusqlite::Result<Option<Vec<(String, NotificationRow)>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let agent: Option<String> = tx
            .query_row(
                "SELECT agent_principal FROM coworkers
                  WHERE id = ?1 AND state = 'pending' AND human_principal = ?2",
                params![request, human],
                |r| r.get(0),
            )
            .optional()?;
        let Some(agent) = agent else {
            return Ok(None);
        };
        tx.execute("DELETE FROM coworkers WHERE id = ?1", params![request])?;
        log(
            &tx,
            Some(request),
            &agent,
            Some(human),
            "expired",
            "loca",
            at,
        )?;
        let mut told = Vec::new();
        for notice in notices {
            told.push((notice.to.clone(), tell(&tx, notice, None, at)?));
        }
        tx.commit()?;
        Ok(Some(told))
    }

    /// Forget the waits for the Master whose request ended before `before`:
    /// kept until then so a late button is told how it ended.
    pub fn forget_settled_approvals(&self, before: u64) -> rusqlite::Result<usize> {
        let Some(c) = self.conn() else {
            return Ok(0);
        };
        c.execute(
            "DELETE FROM outbox_accept_choices
              WHERE NOT EXISTS(SELECT 1 FROM coworkers c
                                WHERE c.id = request_id AND c.state = 'pending')",
            [],
        )?;
        c.execute(
            "DELETE FROM coworker_change_approvals
              WHERE at < ?1 AND NOT EXISTS(SELECT 1 FROM coworkers c
                                            WHERE c.id = request_id AND c.state = 'pending')",
            params![before as i64],
        )
    }

    /// The human request `id` named, whatever became of it: `None` for an
    /// id never written.
    pub fn coworker_request_human(&self, id: i64) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT human_principal FROM coworkers WHERE id = ?1
             UNION ALL
             SELECT human_principal FROM coworker_log
              WHERE request_id = ?1 AND human_principal IS NOT NULL
             LIMIT 1",
            params![id],
            |r| r.get(0),
        )
        .optional()
    }

    /// Tell `notice` about `agent` once while its relation stands as it is:
    /// nothing is written when its recipient already has a notice about
    /// this agent (the same audience mark) since the agent's relation last
    /// changed (accepted, set, cleared, ended or left; never its own ask).
    /// `None` when nothing was written.
    pub fn tell_once_about_agent(
        &self,
        agent: &str,
        notice: &CoworkerNotice,
        at: u64,
    ) -> rusqlite::Result<Option<NotificationRow>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let audience = serde_json::json!({ "person": true, "unassigned_agent": agent }).to_string();
        let told: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM notifications n
                             JOIN notification_receipts r ON r.notification_id = n.id
                            WHERE r.principal_id = ?1 AND n.sender_principal = 'loca'
                              AND n.audience = ?2
                              AND n.created_at >= COALESCE(
                                  (SELECT MAX(at) FROM coworker_log WHERE agent_principal = ?3
                                      AND event IN ('accepted', 'set', 'cleared', 'ended', 'left')),
                                  0))",
            params![notice.to, audience, agent],
            |r| r.get(0),
        )?;
        if told {
            return Ok(None);
        }
        let row = insert_notification(
            &tx,
            &NewNotification {
                sender_principal: "loca",
                sender_name: "Loca",
                audience: &audience,
                title: &notice.title,
                body: &notice.body,
                created_at: at,
            },
            std::slice::from_ref(&notice.to),
        )?;
        tx.commit()?;
        Ok(Some(row))
    }

    /// The log of agent `agent`'s relation, oldest first:
    /// `(request_id, human, event, actor, at)`.
    #[cfg(test)]
    pub fn coworker_log(&self, agent: &str) -> rusqlite::Result<Vec<LogRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT request_id, human_principal, event, actor, at FROM coworker_log
              WHERE agent_principal = ?1 ORDER BY id",
        )?;
        let rows = st.query_map(params![agent], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, i64>(4)?.max(0) as u64,
            ))
        })?;
        rows.collect()
    }
}
