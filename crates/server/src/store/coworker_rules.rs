//! The coworker rules on disk: entry requests waiting for an agent's coworker, and the seats the coworker pass gave.
//!
//! An entry request is one row of `coworker_entry_requests`, never deleted:
//! its `state` moves once from `pending` to how it ended (`EntryState`),
//! with who answered and when, and who asked the Master to answer in the
//! coworker's place. A partial unique index keeps one waiting request per
//! agent, kind and target, so a second call or floor add finds the first.
//! `coworker_pass_seats` names, by loca and coworker, every seat the
//! coworker pass gave: turning the switch off ends exactly those, whatever
//! re-issued their invite since (PRINCIPLES "Coworker").
//!
//! The switch row (`building_settings`) is read inside the same IMMEDIATE
//! transaction as every write here: a request is filed, claimed as accepted
//! or given a pass seat only while the switch is on, and turning it off
//! drops what waits and takes the pass seats in one transaction
//! (`building_settings.rs`). So of a turn and an answer racing, one comes
//! first, whole.

use rusqlite::{params, OptionalExtension, Transaction};

use super::building_settings::COWORKER_RULES_KEY;
use super::coworkers::tell;
use super::{CoworkerNotice, NotificationRow, PrincipalIdentity, Store};

/// New tables only: a database from before opens unchanged.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS coworker_entry_requests (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        agent_principal TEXT NOT NULL,
        coworker_principal TEXT,
        kind TEXT NOT NULL CHECK (kind IN ('floor', 'loca', 'master_coworker_call')),
        -- What it asks for: a loca (`room`, so a rename carries it), or a
        -- floor (`floor`, its id) and, for a call into one of its locas,
        -- that loca too (`room`).
        room TEXT,
        floor TEXT,
        asked_by TEXT NOT NULL,
        asked_by_name TEXT NOT NULL,
        issuer TEXT NOT NULL,
        asked_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL,
        master_asked_by TEXT,
        master_asked_at INTEGER,
        state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN
            ('pending', 'accepted', 'declined', 'expired', 'dropped', 'gone')),
        answered_by TEXT,
        answered_at INTEGER
    );
    CREATE UNIQUE INDEX IF NOT EXISTS coworker_entry_waiting
        ON coworker_entry_requests(agent_principal, kind, COALESCE(floor, ''), COALESCE(room, ''))
        WHERE state = 'pending';
    CREATE INDEX IF NOT EXISTS coworker_entry_state
        ON coworker_entry_requests(state, expires_at);
    CREATE TABLE IF NOT EXISTS coworker_pass_seats (
        room TEXT NOT NULL,
        coworker_principal TEXT NOT NULL,
        agent_principal TEXT NOT NULL,
        -- The issuer the seat's invite carries: switch-off ends the
        -- coworker's invite there with this issuer, whatever its role since.
        issuer TEXT NOT NULL,
        at INTEGER NOT NULL,
        PRIMARY KEY (room, coworker_principal)
    );
    -- What the door admits a ruled agent to (`hub/coworkers/door.rs`): a
    -- loca (`room`) or a floor (`floor`), let in while the switch was on by
    -- whoever may (`granted_by`: its coworker's principal, or `master`).
    CREATE TABLE IF NOT EXISTS coworker_grants (
        agent_principal TEXT NOT NULL,
        room TEXT,
        floor TEXT,
        granted_by TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX IF NOT EXISTS coworker_grants_once ON coworker_grants(
        agent_principal, COALESCE(room, ''), COALESCE(floor, ''), granted_by);
    -- The seats and floors agents held when the switch turned on: they stay
    -- usable (PRINCIPLES is silent on them) and are never the pass's.
    CREATE TABLE IF NOT EXISTS coworker_prior_access (
        agent_principal TEXT NOT NULL,
        room TEXT,
        floor TEXT
    );
    CREATE UNIQUE INDEX IF NOT EXISTS coworker_prior_once ON coworker_prior_access(
        agent_principal, COALESCE(room, ''), COALESCE(floor, ''));
    -- A coworker change a human accepted while the switch was on: it waits
    -- for the Master while the request itself stays `pending` in
    -- `coworkers`; the row stays once it ends (`waited_for_master`).
    CREATE TABLE IF NOT EXISTS coworker_change_approvals (
        request_id INTEGER PRIMARY KEY,
        human_principal TEXT NOT NULL,
        at INTEGER NOT NULL
    );
"#;

/// Who grants for the Master in `coworker_grants`.
pub const MASTER_GRANT: &str = "master";
/// Who grants a rank's call of an agent with no coworker now into a Ground
/// loca: the door honours it only while the agent still has none.
pub const UNASSIGNED_GRANT: &str = "unassigned";

/// A place the door admits an agent to: a loca or a floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    Loca(&'a str),
    Floor(&'a str),
}

impl Place<'_> {
    fn columns(self) -> (Option<String>, Option<String>) {
        match self {
            Place::Loca(room) => (Some(room.to_string()), None),
            Place::Floor(floor) => (None, Some(floor.to_string())),
        }
    }
}

/// One grant or prior record, for the reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessRecord {
    pub prior: bool,
    pub rowid: i64,
    pub agent: String,
    pub room: Option<String>,
    pub floor: Option<String>,
}

/// How long an entry request waits for its answer.
pub const ENTRY_REQUEST_TTL_MS: u64 = 72 * 60 * 60 * 1000;

/// What an entry request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// The agent's place on a floor its coworker is not on.
    Floor,
    /// A seat in a Ground loca its coworker is not in.
    Loca,
    /// A call into a floor loca of an agent whose coworker is the Master.
    MasterCoworkerCall,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Floor => "floor",
            Self::Loca => "loca",
            Self::MasterCoworkerCall => "master_coworker_call",
        }
    }

    fn parse(stored: &str) -> Self {
        match stored {
            "floor" => Self::Floor,
            "loca" => Self::Loca,
            _ => Self::MasterCoworkerCall,
        }
    }
}

/// Where an entry request stands. It waits once and ends once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    Pending,
    Accepted,
    Declined,
    /// 72 hours passed unanswered.
    Expired,
    /// The switch went off while it waited.
    Dropped,
    /// Its agent, coworker or target went away.
    Gone,
}

impl EntryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Expired => "expired",
            Self::Dropped => "dropped",
            Self::Gone => "gone",
        }
    }

    fn parse(stored: &str) -> Self {
        match stored {
            "pending" => Self::Pending,
            "accepted" => Self::Accepted,
            "declined" => Self::Declined,
            "expired" => Self::Expired,
            "dropped" => Self::Dropped,
            _ => Self::Gone,
        }
    }
}

/// A seat the coworker pass gave: `coworker` in `room`, beside `agent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassSeat {
    pub room: String,
    pub coworker: String,
    pub agent: String,
    pub issuer: String,
}

/// One entry request as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRequest {
    pub id: i64,
    pub agent: String,
    /// `None`: the Master is the agent's coworker.
    pub coworker: Option<String>,
    pub kind: EntryKind,
    /// A floor's id (`Floor`), else a loca.
    pub target: String,
    /// A `Floor` request made by a call into one of the floor's locas:
    /// that loca, where the agent is seated once it is accepted.
    pub loca: Option<String>,
    /// The asker's principal id (`master` for the root key alone).
    pub asked_by: String,
    pub asked_by_name: String,
    /// Whom the agent's invite names as its issuer when it is accepted.
    pub issuer: String,
    pub asked_at: u64,
    pub expires_at: u64,
    pub master_asked_by: Option<String>,
    pub state: EntryState,
}

/// A request to write: everything but its id, state and answer.
pub struct NewEntryRequest<'a> {
    pub agent: &'a str,
    pub coworker: Option<&'a str>,
    pub kind: EntryKind,
    pub target: &'a str,
    pub loca: Option<&'a str>,
    pub asked_by: &'a str,
    pub asked_by_name: &'a str,
    pub issuer: &'a str,
    pub at: u64,
}

/// What filing a request did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryFiled {
    /// A new request; the notices it gave.
    New(i64, Vec<(String, NotificationRow)>),
    /// The same request already waits; nothing was written.
    Waiting(i64),
    /// The switch is off (or there is no database): nothing is asked, the
    /// call goes ahead as without the rules.
    RulesOff,
}

const COLUMNS: &str = "id, agent_principal, coworker_principal, kind,
     CASE kind WHEN 'floor' THEN floor ELSE room END, asked_by, asked_by_name, issuer, asked_at,
     expires_at, master_asked_by, state, CASE kind WHEN 'floor' THEN room END";

fn request_at(row: &rusqlite::Row<'_>) -> rusqlite::Result<EntryRequest> {
    Ok(EntryRequest {
        id: row.get(0)?,
        agent: row.get(1)?,
        coworker: row.get(2)?,
        kind: EntryKind::parse(&row.get::<_, String>(3)?),
        target: row.get(4)?,
        asked_by: row.get(5)?,
        asked_by_name: row.get(6)?,
        issuer: row.get(7)?,
        asked_at: row.get::<_, i64>(8)?.max(0) as u64,
        expires_at: row.get::<_, i64>(9)?.max(0) as u64,
        master_asked_by: row.get(10)?,
        state: EntryState::parse(&row.get::<_, String>(11)?),
        loca: row.get(12)?,
    })
}

/// The `(floor, room)` columns a request is stored under.
fn place(new: &NewEntryRequest<'_>) -> (Option<String>, Option<String>) {
    match new.kind {
        EntryKind::Floor => (Some(new.target.into()), new.loca.map(str::to_string)),
        _ => (None, Some(new.target.into())),
    }
}

fn waiting(tx: &Transaction<'_>, new: &NewEntryRequest<'_>) -> rusqlite::Result<Option<i64>> {
    let (floor, room) = place(new);
    tx.query_row(
        "SELECT id FROM coworker_entry_requests
          WHERE agent_principal = ?1 AND kind = ?2 AND COALESCE(floor, '') = COALESCE(?3, '')
            AND COALESCE(room, '') = COALESCE(?4, '') AND state = 'pending'",
        params![new.agent, new.kind.as_str(), floor, room],
        |r| r.get(0),
    )
    .optional()
}

/// The switch turning on, inside its transaction: what agents hold now is
/// recorded as prior (`agent`, `room` or `floor`).
pub(super) fn switch_on_in(
    tx: &Transaction<'_>,
    prior: &[(String, Option<String>, Option<String>)],
) -> rusqlite::Result<()> {
    for (agent, room, floor) in prior {
        tx.execute(
            "INSERT OR IGNORE INTO coworker_prior_access (agent_principal, room, floor)
             VALUES (?1, ?2, ?3)",
            params![agent, room, floor],
        )?;
    }
    Ok(())
}

/// Is the switch on, as this transaction reads it?
pub(super) fn rules_on_in(tx: &Transaction<'_>) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM building_settings WHERE key = ?1 AND value = 'on')",
        params![COWORKER_RULES_KEY],
        |r| r.get(0),
    )
}

/// The switch going off, inside its transaction: every waiting request
/// ends as dropped (answered by `by`), and the pass seats are taken. Both
/// come back for the caller to tell and to end.
pub(super) fn switch_off_in(
    tx: &Transaction<'_>,
    by: &str,
    at: u64,
) -> rusqlite::Result<(Vec<EntryRequest>, Vec<PassSeat>)> {
    let dropped: Vec<EntryRequest> = tx
        .prepare(&format!(
            "SELECT {COLUMNS} FROM coworker_entry_requests WHERE state = 'pending' ORDER BY id"
        ))?
        .query_map([], request_at)?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute(
        "UPDATE coworker_entry_requests SET state = 'dropped', answered_by = ?1, answered_at = ?2
          WHERE state = 'pending'",
        params![by, at as i64],
    )?;
    let seats: Vec<PassSeat> = tx
        .prepare(
            "SELECT room, coworker_principal, agent_principal, issuer FROM coworker_pass_seats",
        )?
        .query_map([], |r| {
            Ok(PassSeat {
                room: r.get(0)?,
                coworker: r.get(1)?,
                agent: r.get(2)?,
                issuer: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute("DELETE FROM coworker_pass_seats", [])?;
    // An accept waiting for the Master stays: the hub records it once the
    // switch is off (`settle_coworker_approvals`).
    tx.execute_batch("DELETE FROM coworker_grants; DELETE FROM coworker_prior_access;")?;
    Ok((dropped, seats))
}

/// Write `notices` in the caller's transaction.
fn tell_all(
    tx: &Transaction<'_>,
    notices: &[CoworkerNotice],
    at: u64,
) -> rusqlite::Result<Vec<(String, NotificationRow)>> {
    notices
        .iter()
        .map(|notice| Ok((notice.to.clone(), tell(tx, notice, None, at)?)))
        .collect()
}

impl Store {
    /// File an entry request, or find the one already waiting for the same
    /// agent, kind and target. `notices` are written with a new one. With
    /// the switch off nothing is written (`RulesOff`).
    pub fn file_entry_request(
        &self,
        new: &NewEntryRequest<'_>,
        notices: &[CoworkerNotice],
    ) -> rusqlite::Result<EntryFiled> {
        let Some(mut c) = self.conn() else {
            return Ok(EntryFiled::RulesOff);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !rules_on_in(&tx)? {
            return Ok(EntryFiled::RulesOff);
        }
        if let Some(id) = waiting(&tx, new)? {
            return Ok(EntryFiled::Waiting(id));
        }
        tx.execute(
            "INSERT INTO coworker_entry_requests
                (agent_principal, coworker_principal, kind, room, floor, asked_by, asked_by_name,
                 issuer, asked_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new.agent,
                new.coworker,
                new.kind.as_str(),
                place(new).1,
                place(new).0,
                new.asked_by,
                new.asked_by_name,
                new.issuer,
                new.at as i64,
                new.at.saturating_add(ENTRY_REQUEST_TTL_MS) as i64,
            ],
        )?;
        let id = tx.last_insert_rowid();
        let told = tell_all(&tx, notices, new.at)?;
        tx.commit()?;
        Ok(EntryFiled::New(id, told))
    }

    /// One request by id, whatever its state.
    pub fn entry_request(&self, id: i64) -> rusqlite::Result<Option<EntryRequest>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            &format!("SELECT {COLUMNS} FROM coworker_entry_requests WHERE id = ?1"),
            params![id],
            request_at,
        )
        .optional()
    }

    /// Every waiting request, oldest first.
    pub fn waiting_entry_requests(&self) -> rusqlite::Result<Vec<EntryRequest>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(&format!(
            "SELECT {COLUMNS} FROM coworker_entry_requests WHERE state = 'pending' ORDER BY id"
        ))?;
        let rows = st.query_map([], request_at)?;
        rows.collect()
    }

    /// End waiting request `id` as `state`, answered by `by`, writing
    /// `notices`. `while_on`: only while the switch is on (an accept).
    /// `None` when it no longer waits, or the switch is off for an accept.
    pub fn end_entry_request(
        &self,
        id: i64,
        state: EntryState,
        by: &str,
        at: u64,
        notices: &[CoworkerNotice],
        while_on: bool,
    ) -> rusqlite::Result<Option<Vec<(String, NotificationRow)>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if while_on && !rules_on_in(&tx)? {
            return Ok(None);
        }
        let changed = tx.execute(
            "UPDATE coworker_entry_requests SET state = ?2, answered_by = ?3, answered_at = ?4
              WHERE id = ?1 AND state = 'pending'",
            params![id, state.as_str(), by, at as i64],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        let told = tell_all(&tx, notices, at)?;
        tx.commit()?;
        Ok(Some(told))
    }

    /// An accept whose seats could not be given after it was claimed (the
    /// loca filled meanwhile): the request waits again. If another request
    /// for the same entry waits already, this one stays accepted with
    /// nobody seated: the waiting one stands for it.
    pub fn reopen_entry_request(&self, id: i64) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        c.execute(
            "UPDATE coworker_entry_requests AS r SET state = 'pending', answered_by = NULL,
                    answered_at = NULL
              WHERE r.id = ?1 AND r.state = 'accepted'
                AND NOT EXISTS (SELECT 1 FROM coworker_entry_requests o
                                 WHERE o.state = 'pending'
                                   AND o.agent_principal = r.agent_principal
                                   AND o.kind = r.kind
                                   AND COALESCE(o.floor, '') = COALESCE(r.floor, '')
                                   AND COALESCE(o.room, '') = COALESCE(r.room, ''))",
            params![id],
        )?;
        Ok(())
    }

    /// Record that `by` asked the Master to answer waiting request `id`,
    /// writing `notices`. `None` when it no longer waits; `Some(empty)`
    /// when the Master was already asked (nothing written).
    pub fn ask_master_for_entry(
        &self,
        id: i64,
        by: &str,
        at: u64,
        notices: &[CoworkerNotice],
    ) -> rusqlite::Result<Option<Vec<(String, NotificationRow)>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found: Option<Option<String>> = tx
            .query_row(
                "SELECT master_asked_by FROM coworker_entry_requests
                  WHERE id = ?1 AND state = 'pending'",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(asked) = found else {
            return Ok(None);
        };
        if asked.is_some() {
            return Ok(Some(Vec::new()));
        }
        tx.execute(
            "UPDATE coworker_entry_requests SET master_asked_by = ?2, master_asked_at = ?3
              WHERE id = ?1",
            params![id, by, at as i64],
        )?;
        let told = tell_all(&tx, notices, at)?;
        tx.commit()?;
        Ok(Some(told))
    }

    /// Record a seat the coworker pass gave `coworker` in `room`, beside
    /// `agent`, by the issuer its invite carries. `false`, and nothing
    /// written, when the switch is off by now: the caller ends the seat it
    /// just gave.
    pub fn record_pass_seat(
        &self,
        room: &str,
        agent: &str,
        coworker: &str,
        issuer: &str,
        at: u64,
    ) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(false);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !rules_on_in(&tx)? {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR REPLACE INTO coworker_pass_seats
                (room, coworker_principal, agent_principal, issuer, at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![room, coworker, agent, issuer, at as i64],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The pass no longer holds `coworker`'s seat in `room`: it ended
    /// another way, or became a call's (`issuer: None`). With `issuer`, only
    /// a record of a seat with that issuer goes.
    pub fn forget_pass_seat(
        &self,
        room: &str,
        coworker: &str,
        issuer: Option<&str>,
    ) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        c.execute(
            "DELETE FROM coworker_pass_seats
              WHERE room = ?1 AND coworker_principal = ?2 AND (?3 IS NULL OR issuer = ?3)",
            params![room, coworker, issuer],
        )?;
        Ok(())
    }

    /// Record that `by` let `agent` into `place`, while the switch is on.
    pub fn record_coworker_grant(
        &self,
        agent: &str,
        place: Place<'_>,
        by: &str,
        at: u64,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !rules_on_in(&tx)? {
            return Ok(());
        }
        let (room, floor) = place.columns();
        // A grant given again keeps its latest time: the pass reads it
        // against the coworker relation's (`pass_grant`).
        tx.execute(
            "INSERT OR REPLACE INTO coworker_grants (agent_principal, room, floor, granted_by, at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![agent, room, floor, by, at as i64],
        )?;
        tx.commit()
    }

    /// Did `human` let `agent` into Ground loca `room`, or the Master since
    /// `since` (when `human` became its coworker)? What the coworker pass
    /// opens: the Master's grant from before is no consent of this coworker.
    pub fn pass_grant(
        &self,
        agent: &str,
        room: &str,
        human: &str,
        since: u64,
    ) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let found = c
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM coworker_grants
                  WHERE agent_principal = ?1 AND room = ?2 AND floor IS NULL
                    AND (granted_by = ?3 OR (granted_by = ?4 AND at >= ?5)))",
            )?
            .query_row(
                params![agent, room, human, MASTER_GRANT, since as i64],
                |r| r.get(0),
            );
        found
    }

    /// The coworker epoch: a live socket keeps the door's answer while it
    /// stands (`hub/coworkers/door.rs`). Per store, so per Building.
    pub fn coworker_epoch(&self) -> u64 {
        self.coworker_epoch
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Something that can narrow the coworker door happened: every kept
    /// answer is read again.
    pub fn move_coworker_epoch(&self) {
        self.coworker_epoch
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Did one of `by` let `agent` into `place` (a grant), or did `agent`
    /// hold it when the switch turned on (`prior`, with `by` empty)?
    pub fn coworker_access(
        &self,
        agent: &str,
        place: Place<'_>,
        by: &[&str],
        prior: bool,
    ) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let (room, floor) = place.columns();
        let same = "agent_principal = ?1 AND COALESCE(room, '') = COALESCE(?2, '')
                    AND COALESCE(floor, '') = COALESCE(?3, '')";
        // Cached: the coworker door reads these at every check it makes.
        if prior {
            return c
                .prepare_cached(&format!(
                    "SELECT EXISTS(SELECT 1 FROM coworker_prior_access WHERE {same})"
                ))?
                .query_row(params![agent, room, floor], |r| r.get(0));
        }
        let mut granted = c.prepare_cached(&format!(
            "SELECT EXISTS(SELECT 1 FROM coworker_grants WHERE {same} AND granted_by = ?4)"
        ))?;
        for granter in by {
            let found: bool =
                granted.query_row(params![agent, room, floor, granter], |r| r.get(0))?;
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Every grant and prior record, for the reconciliation.
    pub fn coworker_access_records(&self) -> rusqlite::Result<Vec<AccessRecord>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT 0, rowid, agent_principal, room, floor FROM coworker_grants
             UNION ALL
             SELECT 1, rowid, agent_principal, room, floor FROM coworker_prior_access",
        )?;
        let rows = st.query_map([], |r| {
            Ok(AccessRecord {
                prior: r.get::<_, i64>(0)? == 1,
                rowid: r.get(1)?,
                agent: r.get(2)?,
                room: r.get(3)?,
                floor: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Forget a grant or prior record whose seat or floor has ended.
    pub fn forget_coworker_access(&self, record: &AccessRecord) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        let table = if record.prior {
            "coworker_prior_access"
        } else {
            "coworker_grants"
        };
        c.execute(
            &format!("DELETE FROM {table} WHERE rowid = ?1"),
            params![record.rowid],
        )?;
        Ok(())
    }

    /// Who put `principal` on `floor` (`None` when the record names nobody:
    /// the root key, which is the Master's).
    pub fn floor_added_by(&self, floor: &str, principal: &str) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let added_by = c
            .prepare_cached(
                "SELECT added_by FROM group_members WHERE group_id = ?1 AND principal_id = ?2",
            )?
            .query_row(params![floor, principal], |r| r.get::<_, Option<String>>(0))
            .optional()
            .map(Option::flatten);
        added_by
    }

    /// Every seat the pass gave, as recorded.
    pub fn pass_seats(&self) -> rusqlite::Result<Vec<PassSeat>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT room, coworker_principal, agent_principal, issuer FROM coworker_pass_seats",
        )?;
        let rows = st.query_map([], |r| {
            Ok(PassSeat {
                room: r.get(0)?,
                coworker: r.get(1)?,
                agent: r.get(2)?,
                issuer: r.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// The human a pending coworker request names accepted it while the
    /// switch was on: it waits for the Master, who is told (`to_master`, a
    /// notice about this request), and the Outbox the human chose is kept
    /// with it. `None` when no such request waits for that human, or its agent
    /// is suspended (the request stands, and is answered once it is back);
    /// `Some(None)` when it waited already (nothing written).
    pub fn await_master_for_coworker(
        &self,
        (request, human): (i64, &str),
        at: u64,
        to_master: Option<&CoworkerNotice>,
        choice: Option<protocol::OutboxDefault>,
    ) -> rusqlite::Result<Option<Option<NotificationRow>>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let pending: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM coworkers c
                             JOIN principals p ON p.id = c.agent_principal AND p.disabled_at IS NULL
                            WHERE c.id = ?1 AND c.state = 'pending' AND c.human_principal = ?2)",
            params![request, human],
            |r| r.get(0),
        )?;
        if !pending {
            return Ok(None);
        }
        let changed = tx.execute(
            "INSERT OR IGNORE INTO coworker_change_approvals (request_id, human_principal, at)
             VALUES (?1, ?2, ?3)",
            params![request, human, at as i64],
        )?;
        if changed == 0 {
            return Ok(Some(None));
        }
        if let Some(choice) = choice {
            super::outbox::model::keep_accept_choice(&tx, request, choice, at)?;
        }
        let told = to_master
            .map(|notice| tell(&tx, notice, Some(request), at))
            .transpose()?;
        tx.commit()?;
        Ok(Some(told))
    }

    /// The human whose accept of request `request` waits for the Master.
    pub fn awaiting_master(&self, request: i64, now: u64) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        // Past its 72 hours it waits no more, swept or not.
        c.query_row(
            "SELECT a.human_principal FROM coworker_change_approvals a
               JOIN coworkers c ON c.id = a.request_id AND c.state = 'pending'
              WHERE a.request_id = ?1 AND a.at > ?2",
            params![request, now.saturating_sub(ENTRY_REQUEST_TTL_MS) as i64],
            |r| r.get(0),
        )
        .optional()
    }

    /// Did request `request` ever wait for the Master? Its row is kept once
    /// the request ends, so a late button on the Master's notice is told how
    /// it ended (`awaiting_master` reads only a request still pending).
    pub fn waited_for_master(&self, request: i64) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM coworker_change_approvals WHERE request_id = ?1)",
            params![request],
            |r| r.get(0),
        )
    }

    /// An active principal, `None` when it is not one, and an error when it
    /// cannot be read: a request is then kept, never ended as gone.
    pub fn active_principal_read(
        &self,
        principal_id: &str,
    ) -> rusqlite::Result<Option<PrincipalIdentity>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let principal = c
            .prepare_cached(
                "SELECT id, display_name, kind, building_role FROM principals
                  WHERE id = ?1 AND disabled_at IS NULL",
            )?
            .query_row(params![principal_id], super::identity::principal_from_row)
            .optional();
        principal
    }

    /// Write one notice from Loca to each of `notices`, alone (a switch
    /// change tells everyone concerned at once).
    pub fn tell_from_loca(
        &self,
        notices: &[CoworkerNotice],
        at: u64,
    ) -> rusqlite::Result<Vec<(String, NotificationRow)>> {
        let Some(mut c) = self.conn() else {
            return Ok(Vec::new());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let told = tell_all(&tx, notices, at)?;
        tx.commit()?;
        Ok(told)
    }

    /// The humans who are some active agent's accepted coworker.
    pub fn coworker_humans(&self) -> rusqlite::Result<Vec<String>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT DISTINCT c.human_principal FROM coworkers c
               JOIN principals a ON a.id = c.agent_principal
               JOIN principals h ON h.id = c.human_principal
              WHERE c.state = 'accepted' AND a.disabled_at IS NULL AND h.disabled_at IS NULL
              ORDER BY c.human_principal",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.collect()
    }
}
