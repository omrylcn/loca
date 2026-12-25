//! The Outbox on disk: each agent's review policy, its held messages while they wait, and the record left once each is decided.
//!
//! Read by `hub/outbox/`. A held message's words (`body`) and the files it
//! cites (`attachments`, pinned in `outbox_pins` so the pending-upload sweep
//! keeps them) are kept only while it waits: the transaction that decides it
//! empties both and drops its pins. What stays is the audit record: whose,
//! where, how long, who decided, and the message it became.

pub(crate) mod arrival;
pub(crate) mod bound;
pub(crate) mod judge;
pub(crate) mod locas;
pub(crate) mod model;

use protocol::OutboxPolicy;
use rusqlite::{params, OptionalExtension};

use super::migrations::{record_owed_checkpoint, settle_owed_checkpoint};
use super::notifications::{insert_notification, NewNotification, NotificationRow};
use super::{with_secure_delete, Store};

/// A write the Outbox cannot make without a database: it keeps nothing in
/// memory, so a memory-only store refuses rather than pretend.
fn no_database() -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName("the Outbox needs a database".into())
}

/// New tables only: a database from before opens unchanged.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS outbox_policies (
        agent_principal TEXT PRIMARY KEY,
        policy TEXT NOT NULL CHECK (policy IN ('outside','always')),
        set_by TEXT NOT NULL,
        set_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS outbox_holds (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        agent_principal TEXT NOT NULL,
        room TEXT NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('pending','approved','edited','discarded','expired')),
        scope_key TEXT NOT NULL,
        op_id TEXT,
        body TEXT,
        attachments TEXT,
        text_len INTEGER NOT NULL,
        attachment_count INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        decided_by TEXT,
        decided_at INTEGER,
        message_id INTEGER,
        summons TEXT
    );
    CREATE UNIQUE INDEX IF NOT EXISTS outbox_holds_op
        ON outbox_holds(room, scope_key, op_id) WHERE op_id IS NOT NULL;
    CREATE INDEX IF NOT EXISTS outbox_holds_line
        ON outbox_holds(agent_principal, room, state, id);
    CREATE INDEX IF NOT EXISTS outbox_holds_age ON outbox_holds(state, created_at);
    CREATE INDEX IF NOT EXISTS outbox_holds_agent ON outbox_holds(agent_principal, state);
    CREATE TABLE IF NOT EXISTS outbox_pins (
        hold_id INTEGER NOT NULL REFERENCES outbox_holds(id) ON DELETE CASCADE,
        room TEXT NOT NULL,
        attachment TEXT NOT NULL,
        PRIMARY KEY (hold_id, attachment)
    );
"#;

const HOLD_COLUMNS: &str = "id, agent_principal, room, state, scope_key, op_id, body, \
     attachments, text_len, attachment_count, created_at, decided_by, decided_at, message_id, \
     summons";

/// One row of `outbox_holds`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldRow {
    pub id: i64,
    pub agent_principal: String,
    pub room: String,
    pub state: String,
    pub scope_key: String,
    pub op_id: Option<String>,
    /// The `PostMessage` as JSON, while pending.
    pub body: Option<String>,
    /// The resolved attachments as JSON, while pending.
    pub attachments: Option<String>,
    pub text_len: u64,
    pub attachment_count: u64,
    pub created_at: u64,
    /// A principal id, or `loca` for an expiry.
    pub decided_by: Option<String>,
    pub decided_at: Option<u64>,
    pub message_id: Option<u64>,
    /// How it entered: a caretaker's answer to this summons (its signal id)
    /// exactly when set, else an agent's message in a loca. A release asks
    /// that path's own rule again.
    pub summons: Option<String>,
}

fn hold_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HoldRow> {
    Ok(HoldRow {
        id: r.get(0)?,
        agent_principal: r.get(1)?,
        room: r.get(2)?,
        state: r.get(3)?,
        scope_key: r.get(4)?,
        op_id: r.get(5)?,
        body: r.get(6)?,
        attachments: r.get(7)?,
        text_len: r.get::<_, i64>(8)?.max(0) as u64,
        attachment_count: r.get::<_, i64>(9)?.max(0) as u64,
        created_at: r.get::<_, i64>(10)?.max(0) as u64,
        decided_by: r.get(11)?,
        decided_at: r.get::<_, Option<i64>>(12)?.map(|v| v.max(0) as u64),
        message_id: r.get::<_, Option<i64>>(13)?.map(|v| v.max(0) as u64),
        summons: r.get(14)?,
    })
}

/// A message to hold, as `make_outbox_hold` writes it.
pub struct NewHold<'a> {
    pub agent_principal: &'a str,
    pub room: &'a str,
    pub scope_key: &'a str,
    pub op_id: Option<&'a str>,
    pub body: &'a str,
    pub attachments: &'a str,
    /// The cited attachments' ids, pinned while the hold waits.
    pub pins: &'a [String],
    pub text_len: u64,
    pub created_at: u64,
    /// The caretaker's summons it answers, when it came that way.
    pub summons: Option<&'a str>,
}

/// What `make_outbox_hold` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MadeHold {
    /// A new hold, as written; `first` when it is the agent's only pending one.
    New { row: Box<HoldRow>, first: bool },
    /// The same operation was held already (a race of two sends): its row.
    Existing(Box<HoldRow>),
    /// The agent has `limit` pending holds already; nothing was written.
    Full,
}

/// A notice the Outbox gives one principal, from Loca.
pub struct OutboxNotice<'a> {
    pub to: &'a str,
    pub hold_id: i64,
    /// It asks the approver to decide (the page's `outbox` action).
    pub for_approver: bool,
    pub title: &'a str,
    pub body: &'a str,
    pub at: u64,
}

/// The page's action for a stored notice: `outbox` (open the Outbox) on
/// the one that asks an approver to decide, `outbox-model` (read Building ›
/// Settings › Outbox again) on the Master's notice that the Outbox model
/// paused, `outbox-locas` (open the agent's Locas) on the notice that an
/// agent came into locas to choose; `None` for any other.
pub fn outbox_action(audience: &str) -> Option<&'static str> {
    let stored: serde_json::Value = serde_json::from_str(audience).ok()?;
    if stored.get("outbox_model").is_some() {
        return Some("outbox-model");
    }
    if stored.get("outbox_locas").is_some() {
        return Some("outbox-locas");
    }
    (stored.get("outbox")?.as_str()? == "approve").then_some("outbox")
}

/// Is `agent`'s policy in force not free anywhere (its own row, a loca's
/// level that is not free, or the Building's least policy where it holds:
/// `OutboxSettings::least_holds`), read inside the caller's transaction?
/// Asked of an agent in a coworker relation, which the rules bind. While the coworker rules are off the Outbox is off with
/// them, except for what already waits: a message is decided by the approver
/// it waited for, so an agent with one keeps its coworker until then.
pub(super) fn reviewed(
    tx: &rusqlite::Transaction<'_>,
    agent: &str,
    available: bool,
) -> rusqlite::Result<bool> {
    if !super::building_settings::coworker_rules_in(tx)? {
        return tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox_holds
              WHERE agent_principal = ?1 AND state = 'pending')",
            params![agent],
            |r| r.get(0),
        );
    }
    let own: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM outbox_policies WHERE agent_principal = ?1)",
        params![agent],
        |r| r.get(0),
    )?;
    Ok(own
        || locas::own_levels(tx, agent)?.held
        || model::settings_in(tx, available)?.least_holds())
}

impl Store {
    /// The agent's stored policy and who set it when: `None` is free. The
    /// policy in force is this at least the Building's least policy
    /// (`OutboxSettings::in_force`).
    pub fn outbox_policy(
        &self,
        agent: &str,
    ) -> rusqlite::Result<Option<model::Stored<OutboxPolicy>>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let found = c
            .prepare_cached(
                "SELECT policy, set_by, set_at FROM outbox_policies WHERE agent_principal = ?1",
            )?
            .query_row(params![agent], |r| {
                Ok(model::Stored {
                    value: OutboxPolicy::from_stored(&r.get::<_, String>(0)?),
                    set_by: r.get(1)?,
                    set_at: r.get::<_, i64>(2)?.max(0) as u64,
                })
            })
            .optional();
        found
    }

    /// Is any agent's policy in force not free (a row, a loca's level that
    /// is not free, or the least policy where it holds:
    /// `OutboxSettings::least_holds`)?
    pub fn any_outbox_policy(&self, available: bool) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let rows: bool = c
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM outbox_policies)")?
            .query_row([], |r| r.get(0))?;
        Ok(rows || locas::any_held(&c)? || model::settings_in(&c, available)?.least_holds())
    }

    /// Write the agent's policy (`Some` word) or remove it (`None`, free):
    /// the stores' tests set one directly.
    #[cfg(test)]
    pub fn set_outbox_policy(
        &self,
        agent: &str,
        policy: Option<&str>,
        set_by: &str,
        at: u64,
    ) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Err(no_database());
        };
        match policy {
            Some(policy) => c.execute(
                "INSERT INTO outbox_policies (agent_principal, policy, set_by, set_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(agent_principal) DO UPDATE
                    SET policy = excluded.policy, set_by = excluded.set_by, set_at = excluded.set_at",
                params![agent, policy, set_by, at as i64],
            )?,
            None => c.execute(
                "DELETE FROM outbox_policies WHERE agent_principal = ?1",
                params![agent],
            )?,
        };
        Ok(())
    }

    /// The hold an operation made, in any state.
    pub fn outbox_hold_by_op(
        &self,
        room: &str,
        scope_key: &str,
        op_id: &str,
    ) -> rusqlite::Result<Option<HoldRow>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let found = c
            .prepare_cached(&format!(
                "SELECT {HOLD_COLUMNS} FROM outbox_holds
              WHERE room = ?1 AND scope_key = ?2 AND op_id = ?3"
            ))?
            .query_row(params![room, scope_key, op_id], hold_from_row)
            .optional();
        found
    }

    /// The oldest pending hold of `agent` in `room`: the head of its line.
    pub fn outbox_head(&self, agent: &str, room: &str) -> rusqlite::Result<Option<i64>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let found = c
            .prepare_cached(
                "SELECT MIN(id) FROM outbox_holds
              WHERE agent_principal = ?1 AND room = ?2 AND state = 'pending'",
            )?
            .query_row(params![agent, room], |r| r.get(0));
        found
    }

    /// One hold by id.
    pub fn outbox_hold(&self, id: i64) -> rusqlite::Result<Option<HoldRow>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let found = c
            .prepare_cached(&format!(
                "SELECT {HOLD_COLUMNS} FROM outbox_holds WHERE id = ?1"
            ))?
            .query_row(params![id], hold_from_row)
            .optional();
        found
    }

    /// Every pending hold, oldest first; in one loca when `room` is given.
    pub fn outbox_pending(&self, room: Option<&str>) -> rusqlite::Result<Vec<HoldRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare_cached(&format!(
            "SELECT {HOLD_COLUMNS} FROM outbox_holds
              WHERE state = 'pending' AND (?1 IS NULL OR room = ?1) ORDER BY id"
        ))?;
        let rows = st.query_map(params![room], hold_from_row)?;
        rows.collect()
    }

    /// The pending holds made before `cutoff`, oldest first.
    pub fn outbox_older_than(&self, cutoff: u64) -> rusqlite::Result<Vec<HoldRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare_cached(&format!(
            "SELECT {HOLD_COLUMNS} FROM outbox_holds
              WHERE state = 'pending' AND created_at < ?1 ORDER BY id"
        ))?;
        let rows = st.query_map(params![cutoff as i64], hold_from_row)?;
        rows.collect()
    }

    /// Hold a message: the row and its pins in one transaction, unless the
    /// agent has `limit` pending already. The same operation held before
    /// answers its row instead.
    pub fn make_outbox_hold(&self, new: &NewHold<'_>, limit: u32) -> rusqlite::Result<MadeHold> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(op_id) = new.op_id {
            let same = tx
                .query_row(
                    &format!(
                        "SELECT {HOLD_COLUMNS} FROM outbox_holds
                          WHERE room = ?1 AND scope_key = ?2 AND op_id = ?3"
                    ),
                    params![new.room, new.scope_key, op_id],
                    hold_from_row,
                )
                .optional()?;
            if let Some(row) = same {
                return Ok(MadeHold::Existing(Box::new(row)));
            }
        }
        let pending: i64 = tx.query_row(
            "SELECT COUNT(*) FROM outbox_holds WHERE agent_principal = ?1 AND state = 'pending'",
            params![new.agent_principal],
            |r| r.get(0),
        )?;
        if pending >= i64::from(limit) {
            return Ok(MadeHold::Full);
        }
        tx.execute(
            "INSERT INTO outbox_holds
                (agent_principal, room, state, scope_key, op_id, body, attachments,
                 text_len, attachment_count, created_at, summons)
             VALUES (?1, ?2, 'pending', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new.agent_principal,
                new.room,
                new.scope_key,
                new.op_id,
                new.body,
                new.attachments,
                new.text_len as i64,
                new.pins.len() as i64,
                new.created_at as i64,
                new.summons
            ],
        )?;
        let id = tx.last_insert_rowid();
        let row = HoldRow {
            id,
            agent_principal: new.agent_principal.to_string(),
            room: new.room.to_string(),
            state: "pending".into(),
            scope_key: new.scope_key.to_string(),
            op_id: new.op_id.map(str::to_string),
            body: Some(new.body.to_string()),
            attachments: Some(new.attachments.to_string()),
            text_len: new.text_len,
            attachment_count: new.pins.len() as u64,
            created_at: new.created_at,
            decided_by: None,
            decided_at: None,
            message_id: None,
            summons: new.summons.map(str::to_string),
        };
        for pin in new.pins {
            tx.execute(
                "INSERT OR IGNORE INTO outbox_pins (hold_id, room, attachment) VALUES (?1, ?2, ?3)",
                params![id, new.room, pin],
            )?;
        }
        tx.commit()?;
        Ok(MadeHold::New {
            row: Box::new(row),
            first: pending == 0,
        })
    }

    /// Decide a pending hold: its state, who decided when, the message it
    /// became; its words and pins go in the same write, with SQLite's secure
    /// delete so their old image is zeroed in the page. The WAL frames that
    /// still hold it are owed a checkpoint, which the caller settles once
    /// for its decisions (`settle_outbox_checkpoint`). `false` when it was
    /// no longer pending (somebody else decided first).
    pub fn close_outbox_hold(
        &self,
        id: i64,
        state: &str,
        decided_by: &str,
        at: u64,
        message_id: Option<u64>,
    ) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let changed = with_secure_delete(&mut c, |conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let changed = tx.execute(
                "UPDATE outbox_holds
                    SET state = ?2, decided_by = ?3, decided_at = ?4, message_id = ?5,
                        body = NULL, attachments = NULL
                  WHERE id = ?1 AND state = 'pending'",
                params![
                    id,
                    state,
                    decided_by,
                    at as i64,
                    message_id.map(|m| m as i64)
                ],
            )?;
            tx.execute("DELETE FROM outbox_pins WHERE hold_id = ?1", params![id])?;
            if changed == 1 {
                record_owed_checkpoint(&tx)?;
            }
            tx.commit()?;
            Ok(changed)
        })?;
        Ok(changed == 1)
    }

    /// Settle the checkpoint owed since decided holds were cleared, once
    /// after a decision or a sweep's batch of them (best-effort, logged).
    pub fn settle_outbox_checkpoint(&self) {
        let Some(c) = self.conn() else {
            return;
        };
        if let Err(error) = settle_owed_checkpoint(&c) {
            tracing::warn!(%error, "the WAL still holds the words of decided Outbox holds");
        }
    }

    /// The bytes of `file`, a held message's own attachment, to serve its
    /// approver with the name and type it was uploaded with. `None` without
    /// blob storage or when the file is gone.
    pub(crate) fn held_blob(&self, file: &protocol::Attachment) -> Option<super::BlobServe> {
        let bytes = self.blobs.as_ref()?.read(&file.id).ok()?;
        Some(super::BlobServe {
            bytes,
            mime: file.mime.clone(),
            name: file.name.clone(),
        })
    }

    /// Write the Outbox's notice to one principal, from Loca.
    pub fn outbox_notice(&self, notice: &OutboxNotice<'_>) -> rusqlite::Result<NotificationRow> {
        let kind = if notice.for_approver {
            "approve"
        } else {
            "outcome"
        };
        let audience =
            serde_json::json!({ "person": true, "outbox_hold": notice.hold_id, "outbox": kind });
        self.outbox_loca_notice(notice.to, &audience, (notice.title, notice.body), notice.at)
    }

    /// Write one personal notice from Loca to `to`, its audience as given.
    pub(super) fn outbox_loca_notice(
        &self,
        to: &str,
        audience: &serde_json::Value,
        (title, body): (&str, &str),
        at: u64,
    ) -> rusqlite::Result<NotificationRow> {
        let Some(mut c) = self.conn() else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let tx = c.transaction()?;
        let row = insert_notification(
            &tx,
            &NewNotification {
                sender_principal: "loca",
                sender_name: "Loca",
                audience: &audience.to_string(),
                title,
                body,
                created_at: at,
            },
            &[to.to_string()],
        )?;
        tx.commit()?;
        Ok(row)
    }
}
