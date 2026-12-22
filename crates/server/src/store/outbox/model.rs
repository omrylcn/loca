//! The Outbox model on disk: each agent's check step and rules, people's defaults, the Building's model row (its sealed key) and its log.
//!
//! An agent's policy stays in `outbox_policies` (no row is free); its check
//! step is a row of its own (`outbox_checks`, no row is `me`), so a policy
//! lowered to free and raised again keeps it. Rules belong to a scope,
//! `building` or an agent's principal, and an agent's go with it when its
//! coworker changes. The Building's bound on what an approver chooses (the
//! least policy, `send` only while allowed) is one rule, `OutboxSettings::
//! allows`, met inside the transaction of every write that sets a choice.
//! The model's key is kept only sealed (`key_sealed`, SEC-12); nothing here
//! opens it. Every change of a setting, a rule, a key or an agent's Outbox
//! is a row of `outbox_model_log`: who, when, what, never a key or a rule's
//! words. The verdict columns of a hold and the marks of a message the
//! model checked are added to existing tables (`add_columns`).

use protocol::{ModelEndpoint, ModelKind, OutboxCheck, OutboxDefault, OutboxPolicy};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::super::migrations::add_column;
use super::super::notifications::{insert_master_notice, MasterNotice, NotificationRow};
use super::super::Store;
use super::no_database;

/// New tables only: a database from before opens with them empty.
pub(in crate::store) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS outbox_checks (
        agent_principal TEXT PRIMARY KEY,
        check_step TEXT NOT NULL CHECK (check_step IN ('me','advise','send')),
        set_by TEXT NOT NULL,
        set_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS outbox_rules (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        scope TEXT NOT NULL,
        position INTEGER NOT NULL,
        text TEXT NOT NULL,
        set_by TEXT NOT NULL,
        set_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS outbox_defaults (
        principal TEXT PRIMARY KEY,
        policy TEXT NOT NULL CHECK (policy IN ('free','outside','always')),
        check_step TEXT NOT NULL CHECK (check_step IN ('me','advise','send')),
        set_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS outbox_accept_choices (
        request_id INTEGER PRIMARY KEY,
        policy TEXT NOT NULL CHECK (policy IN ('free','outside','always')),
        check_step TEXT NOT NULL CHECK (check_step IN ('me','advise','send')),
        at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS outbox_model (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        enabled INTEGER NOT NULL DEFAULT 0,
        kind TEXT NOT NULL DEFAULT 'decision' CHECK (kind IN ('decision','chat')),
        address TEXT NOT NULL DEFAULT '',
        model TEXT NOT NULL DEFAULT '',
        endpoint TEXT,
        may_send INTEGER NOT NULL DEFAULT 0,
        new_agent_policy TEXT NOT NULL DEFAULT 'free'
            CHECK (new_agent_policy IN ('free','outside','always')),
        least_policy TEXT NOT NULL DEFAULT 'free'
            CHECK (least_policy IN ('free','outside','always')),
        key_sealed BLOB,
        key_nonce BLOB,
        key_salt BLOB,
        key_saved_at INTEGER,
        key_saved_by TEXT,
        paused_until INTEGER,
        fail_streak INTEGER NOT NULL DEFAULT 0,
        tested_at INTEGER,
        tested_ms INTEGER,
        tested_ok INTEGER,
        updated_by TEXT,
        updated_at INTEGER
    );
    CREATE TABLE IF NOT EXISTS outbox_model_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at INTEGER NOT NULL,
        actor TEXT NOT NULL,
        what TEXT NOT NULL,
        agent TEXT,
        detail TEXT
    );
    CREATE INDEX IF NOT EXISTS outbox_model_log_at ON outbox_model_log(at);
"#;

/// The verdict columns on `outbox_holds` and the marks on `messages`; each
/// nullable, so an older database opens unchanged. A database written by
/// an unreleased build of this branch names the rules' scope `owner`: it
/// is renamed before the scope's index is made.
pub(in crate::store) fn add_columns(conn: &Connection) -> rusqlite::Result<()> {
    let named_owner: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('outbox_rules') WHERE name = 'owner')",
        [],
        |r| r.get(0),
    )?;
    if named_owner {
        conn.execute("ALTER TABLE outbox_rules RENAME COLUMN owner TO scope", [])?;
    }
    conn.execute(
        "CREATE INDEX IF NOT EXISTS outbox_rules_scope ON outbox_rules(scope, position)",
        [],
    )?;
    for column in [
        "judge_state TEXT",
        "judge_reason TEXT",
        "judge_answers TEXT",
        "judge_model TEXT",
        "judge_ms INTEGER",
        "judge_at INTEGER",
        "judge_rules TEXT",
        "model_for TEXT",
        "judge_claim INTEGER",
        "judge_skip TEXT",
    ] {
        add_column(conn, "outbox_holds", column)?;
    }
    // The model let it out (its name), or a person approved it after the
    // model's verdict (1); NULL on any other message.
    add_column(conn, "messages", "checked_model TEXT")?;
    add_column(conn, "messages", "checked_advised INTEGER")
}

pub use super::bound::{ChoiceRefused, OutboxSettings, Stored};

/// The sealed key as stored: the ciphertext, its nonce and the salt the
/// sealing key was derived with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedKey {
    pub sealed: Vec<u8>,
    pub nonce: Vec<u8>,
    pub salt: Vec<u8>,
}

/// A change of the Building's settings; `None` leaves a field as it is.
#[derive(Debug, Clone, Default)]
pub struct BuildingChange {
    pub enabled: Option<bool>,
    pub kind: Option<ModelKind>,
    pub address: Option<String>,
    pub model: Option<String>,
    pub may_send: Option<bool>,
    pub rules: Option<Vec<String>>,
    pub new_agent_policy: Option<OutboxPolicy>,
    pub least_policy: Option<OutboxPolicy>,
    /// The model's kind or origin changes: the sealed key is removed with
    /// the change, and the Master enters it again for the new one.
    pub forget_key: bool,
}

/// A scope's rules in order, and who wrote them last when.
pub type ScopedRules = (Vec<String>, Option<(String, u64)>);

/// A change of agents' Outbox; `None` leaves a part as it is.
#[derive(Debug, Clone, Default)]
pub struct AgentChange {
    pub policy: Option<OutboxPolicy>,
    pub check: Option<OutboxCheck>,
    pub rules: Option<Vec<String>>,
}

impl AgentChange {
    /// What the log says changed: the words of the policy and check, the
    /// count of rules, never their words.
    fn detail(&self) -> String {
        let mut parts = Vec::new();
        if let Some(policy) = self.policy {
            parts.push(format!("policy={}", policy.word()));
        }
        if let Some(check) = self.check {
            parts.push(format!("check={}", check.word()));
        }
        if let Some(rules) = &self.rules {
            parts.push(format!("rules={}", rules.len()));
        }
        parts.join(" ")
    }
}

fn log(
    tx: &Transaction<'_>,
    (actor, what): (&str, &str),
    agent: Option<&str>,
    detail: &str,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO outbox_model_log (at, actor, what, agent, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![at as i64, actor, what, agent, detail],
    )
    .map(|_| ())
}

fn write_policy(
    tx: &Transaction<'_>,
    agent: &str,
    policy: OutboxPolicy,
    by: &str,
    at: u64,
) -> rusqlite::Result<()> {
    match policy.stored() {
        Some(policy) => tx.execute(
            "INSERT INTO outbox_policies (agent_principal, policy, set_by, set_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(agent_principal) DO UPDATE
                SET policy = excluded.policy, set_by = excluded.set_by, set_at = excluded.set_at",
            params![agent, policy, by, at as i64],
        )?,
        None => tx.execute(
            "DELETE FROM outbox_policies WHERE agent_principal = ?1",
            params![agent],
        )?,
    };
    Ok(())
}

fn write_check(
    tx: &Transaction<'_>,
    agent: &str,
    check: OutboxCheck,
    by: &str,
    at: u64,
) -> rusqlite::Result<()> {
    if check == OutboxCheck::Me {
        tx.execute(
            "DELETE FROM outbox_checks WHERE agent_principal = ?1",
            params![agent],
        )?;
        return Ok(());
    }
    tx.execute(
        "INSERT INTO outbox_checks (agent_principal, check_step, set_by, set_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(agent_principal) DO UPDATE
            SET check_step = excluded.check_step, set_by = excluded.set_by, set_at = excluded.set_at",
        params![agent, check.word(), by, at as i64],
    )?;
    Ok(())
}

fn write_rules(
    tx: &Transaction<'_>,
    scope: &str,
    rules: &[String],
    by: &str,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM outbox_rules WHERE scope = ?1", params![scope])?;
    for (position, text) in rules.iter().enumerate() {
        tx.execute(
            "INSERT INTO outbox_rules (scope, position, text, set_by, set_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![scope, position as i64, text, by, at as i64],
        )?;
    }
    Ok(())
}

/// The stored policy of `agent`, read inside the caller's transaction.
fn policy_in(tx: &Transaction<'_>, agent: &str) -> rusqlite::Result<OutboxPolicy> {
    let word: Option<String> = tx
        .query_row(
            "SELECT policy FROM outbox_policies WHERE agent_principal = ?1",
            params![agent],
            |r| r.get(0),
        )
        .optional()?;
    Ok(word.map_or(OutboxPolicy::Free, |w| OutboxPolicy::from_stored(&w)))
}

pub(super) fn settings_in(c: &Connection, available: bool) -> rusqlite::Result<OutboxSettings> {
    let found = c
        .query_row(
            "SELECT enabled, kind, address, model, endpoint, may_send, new_agent_policy,
                    least_policy, key_sealed IS NOT NULL, key_saved_at, key_saved_by,
                    paused_until, fail_streak, tested_at, tested_ms, tested_ok
               FROM outbox_model WHERE id = 1",
            [],
            |r| {
                let u = |i: usize| -> rusqlite::Result<Option<u64>> {
                    Ok(r.get::<_, Option<i64>>(i)?.map(|v| v.max(0) as u64))
                };
                let word = |i: usize| r.get::<_, String>(i);
                Ok(OutboxSettings {
                    enabled: r.get::<_, i64>(0)? != 0,
                    kind: ModelKind::from_word(&word(1)?),
                    address: r.get(2)?,
                    model: r.get(3)?,
                    endpoint: r
                        .get::<_, Option<String>>(4)?
                        .and_then(|w| ModelEndpoint::from_word(&w)),
                    may_send: r.get::<_, i64>(5)? != 0,
                    new_agent_policy: OutboxPolicy::from_word(&word(6)?),
                    least_policy: OutboxPolicy::from_word(&word(7)?),
                    key_set: r.get(8)?,
                    key_saved_at: u(9)?,
                    key_saved_by: r.get(10)?,
                    paused_until: u(11)?,
                    fail_streak: r.get::<_, i64>(12)?.max(0) as u32,
                    tested_at: u(13)?,
                    tested_ms: u(14)?,
                    tested_ok: r.get::<_, Option<i64>>(15)?.map(|v| v != 0),
                    available,
                })
            },
        )
        .optional()?;
    Ok(found.unwrap_or(OutboxSettings {
        available,
        ..OutboxSettings::default()
    }))
}

/// The one settings row, made if it is not there yet.
fn ensure_row(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute("INSERT OR IGNORE INTO outbox_model (id) VALUES (1)", [])
        .map(|_| ())
}

/// The choice an accept made for its agent, kept while the accept waits
/// for the Master's approval; written in that accept's transaction.
pub(in crate::store) fn keep_accept_choice(
    tx: &Transaction<'_>,
    request: i64,
    choice: OutboxDefault,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO outbox_accept_choices (request_id, policy, check_step, at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(request_id) DO UPDATE
            SET policy = excluded.policy, check_step = excluded.check_step, at = excluded.at",
        params![
            request,
            choice.policy.word(),
            choice.check.word(),
            at as i64
        ],
    )?;
    Ok(())
}

/// The kept choice of request `request`, taken (its row removed) inside the
/// caller's transaction: by the accept that writes it, or by the decline,
/// expiry or drop that ends the request.
pub(in crate::store) fn take_accept_choice(
    tx: &Transaction<'_>,
    request: i64,
) -> rusqlite::Result<Option<OutboxDefault>> {
    let kept: Option<(String, String)> = tx
        .query_row(
            "SELECT policy, check_step FROM outbox_accept_choices WHERE request_id = ?1",
            params![request],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    tx.execute(
        "DELETE FROM outbox_accept_choices WHERE request_id = ?1",
        params![request],
    )?;
    Ok(kept.map(|(policy, check)| OutboxDefault {
        policy: OutboxPolicy::from_word(&policy),
        check: OutboxCheck::from_word(&check),
    }))
}

fn default_in(tx: &Transaction<'_>, principal: &str) -> rusqlite::Result<Option<OutboxDefault>> {
    let found: Option<(String, String)> = tx
        .query_row(
            "SELECT policy, check_step FROM outbox_defaults WHERE principal = ?1",
            params![principal],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(found.map(|(policy, check)| OutboxDefault {
        policy: OutboxPolicy::from_word(&policy),
        check: OutboxCheck::from_word(&check),
    }))
}

/// What a human's accept of an agent's own request writes for the agent's
/// Outbox, inside the accept's transaction: the choice made at this Accept
/// (`chosen`, refused below the Building's bound), else the one kept while
/// it waited for the Master, else the human's default, each kept choice
/// bounded as it lands. Nothing is written when there is none. A person's
/// own ask the Master approves keeps the agent's Outbox: its caller does
/// not come here.
pub(in crate::store) fn outbox_on_accept(
    tx: &Transaction<'_>,
    request: i64,
    (agent, human): (&str, &str),
    (actor, chosen): (&str, Option<OutboxDefault>),
    (at, available): (u64, bool),
) -> rusqlite::Result<Result<(), ChoiceRefused>> {
    let settings = settings_in(tx, available)?;
    let kept = take_accept_choice(tx, request)?;
    let (what, choice) = match (chosen, kept) {
        (Some(chosen), _) => {
            if let Err(refused) = settings.allows(Some(chosen.policy), Some(chosen.check)) {
                return Ok(Err(refused));
            }
            ("accept", chosen)
        }
        (None, Some(kept)) => ("accept", settings.bounded(kept)),
        (None, None) => match default_in(tx, human)? {
            Some(default) => ("default", settings.bounded(default)),
            None => return Ok(Ok(())),
        },
    };
    write_policy(tx, agent, choice.policy, human, at)?;
    write_check(tx, agent, choice.check, human, at)?;
    log(
        tx,
        (actor, what),
        Some(agent),
        &format!(
            "policy={} check={}",
            choice.policy.word(),
            choice.check.word()
        ),
        at,
    )?;
    Ok(Ok(()))
}

impl Store {
    /// The Building's Outbox model settings (the default while unset), with
    /// whether the Outbox can work here (`available`, the hub's word).
    pub fn outbox_settings(&self, available: bool) -> rusqlite::Result<OutboxSettings> {
        let Some(c) = self.conn() else {
            return Ok(OutboxSettings {
                available,
                ..OutboxSettings::default()
            });
        };
        settings_in(&c, available)
    }

    /// The agent's check step and who set it when; `None` is `me`.
    pub fn outbox_check(&self, agent: &str) -> rusqlite::Result<Option<Stored<OutboxCheck>>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let found = c
            .prepare_cached(
                "SELECT check_step, set_by, set_at FROM outbox_checks WHERE agent_principal = ?1",
            )?
            .query_row(params![agent], |r| {
                Ok(Stored {
                    value: OutboxCheck::from_word(&r.get::<_, String>(0)?),
                    set_by: r.get(1)?,
                    set_at: r.get::<_, i64>(2)?.max(0) as u64,
                })
            })
            .optional();
        found
    }

    /// The rules of `scope` (`building`, or an agent's principal), in order,
    /// and who wrote them last when.
    pub fn outbox_rules_of(&self, scope: &str) -> rusqlite::Result<ScopedRules> {
        let Some(c) = self.conn() else {
            return Ok((Vec::new(), None));
        };
        let mut st = c.prepare_cached(
            "SELECT text, set_by, set_at FROM outbox_rules WHERE scope = ?1 ORDER BY position, id",
        )?;
        let rows: Vec<(String, String, i64)> = st
            .query_map(params![scope], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let set = rows
            .first()
            .map(|(_, by, at)| (by.clone(), (*at).max(0) as u64));
        Ok((rows.into_iter().map(|(text, _, _)| text).collect(), set))
    }

    /// How many messages of `agent` wait now.
    pub fn outbox_waiting_of(&self, agent: &str) -> rusqlite::Result<u32> {
        let Some(c) = self.conn() else {
            return Ok(0);
        };
        let n = c
            .prepare_cached(
                "SELECT COUNT(*) FROM outbox_holds WHERE agent_principal = ?1 AND state = 'pending'",
            )?
            .query_row(params![agent], |r| r.get::<_, i64>(0));
        Ok(n?.max(0) as u32)
    }

    /// Change the Outbox of every agent in `agents` in one transaction, each
    /// change logged as `what` (`set`, `bulk`) by `actor`; a choice outside
    /// the Building's bound, read in the same transaction, changes none.
    pub fn change_agents_outbox(
        &self,
        agents: &[String],
        change: &AgentChange,
        (actor, what): (&str, &str),
        (at, available): (u64, bool),
    ) -> rusqlite::Result<Result<(), ChoiceRefused>> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Err(refused) = settings_in(&tx, available)?.allows(change.policy, change.check) {
            return Ok(Err(refused));
        }
        for agent in agents {
            if let Some(policy) = change.policy {
                write_policy(&tx, agent, policy, actor, at)?;
            }
            if let Some(check) = change.check {
                write_check(&tx, agent, check, actor, at)?;
            }
            if let Some(rules) = &change.rules {
                write_rules(&tx, agent, rules, actor, at)?;
            }
            log(&tx, (actor, what), Some(agent), &change.detail(), at)?;
        }
        tx.commit()?;
        Ok(Ok(()))
    }

    /// A person's own default for agents that become theirs.
    pub fn outbox_default(&self, principal: &str) -> rusqlite::Result<Option<OutboxDefault>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction()?;
        default_in(&tx, principal)
    }

    /// Write a person's own default, logged; one outside the Building's
    /// bound, read in the same transaction, is not written.
    pub fn set_outbox_default(
        &self,
        principal: &str,
        default: OutboxDefault,
        (at, available): (u64, bool),
    ) -> rusqlite::Result<Result<(), ChoiceRefused>> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Err(refused) =
            settings_in(&tx, available)?.allows(Some(default.policy), Some(default.check))
        {
            return Ok(Err(refused));
        }
        let (policy, check) = (default.policy.word(), default.check.word());
        tx.execute(
            "INSERT INTO outbox_defaults (principal, policy, check_step, set_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(principal) DO UPDATE
                SET policy = excluded.policy, check_step = excluded.check_step,
                    set_at = excluded.set_at",
            params![principal, policy, check, at as i64],
        )?;
        log(
            &tx,
            (principal, "default"),
            None,
            &format!("policy={policy} check={check}"),
            at,
        )?;
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Change the Building's settings and rules. A least policy, and a
    /// policy for a new agent, meet the Building's bound read in the same
    /// transaction (only free where the Outbox cannot work; the policy for a
    /// new agent never below the least): refused, nothing is written. A
    /// least policy raised raises each agent of `ruled` (the agents the rules
    /// bind) whose policy, read in the same transaction, is below it: those
    /// raised are returned; one it misses is held at the least all the same
    /// (`OutboxSettings::in_force`). Each part that changed is logged, the
    /// rules by count.
    pub fn set_building_outbox(
        &self,
        change: &BuildingChange,
        ruled: &[String],
        actor: &str,
        (at, available): (u64, bool),
    ) -> rusqlite::Result<Result<Vec<String>, ChoiceRefused>> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_row(&tx)?;
        let mut after = settings_in(&tx, available)?;
        after.least_policy = change.least_policy.unwrap_or(after.least_policy);
        if let Some(least) = change.least_policy {
            if !after.least_choices().contains(&least) {
                return Ok(Err(ChoiceRefused::Unavailable));
            }
        }
        if let Some(new) = change.new_agent_policy {
            if let Err(refused) = after.allows(Some(new), None) {
                return Ok(Err(refused));
            }
        }
        let flag = |b: bool| i64::from(b);
        let word = |w: &str| rusqlite::types::Value::Text(w.to_string());
        let columns: [(&str, Option<rusqlite::types::Value>); 7] = [
            ("enabled", change.enabled.map(|b| flag(b).into())),
            ("kind", change.kind.map(|k| word(k.word()))),
            ("address", change.address.clone().map(Into::into)),
            ("model", change.model.clone().map(Into::into)),
            ("may_send", change.may_send.map(|b| flag(b).into())),
            (
                "new_agent_policy",
                change.new_agent_policy.map(|p| word(p.word())),
            ),
            ("least_policy", change.least_policy.map(|p| word(p.word()))),
        ];
        for (column, value) in columns {
            let Some(value) = value else {
                continue;
            };
            tx.execute(
                &format!("UPDATE outbox_model SET {column} = ?1 WHERE id = 1"),
                params![value],
            )?;
            // Where the model is, and which model, changes what Test found.
            if matches!(column, "kind" | "address" | "model") {
                tx.execute(
                    "UPDATE outbox_model SET endpoint = NULL, tested_ok = NULL WHERE id = 1",
                    [],
                )?;
            }
            log(
                &tx,
                (actor, "building"),
                None,
                &format!("{column} changed"),
                at,
            )?;
        }
        if change.forget_key {
            let removed = tx.execute(
                "UPDATE outbox_model
                    SET key_sealed = NULL, key_nonce = NULL, key_salt = NULL,
                        key_saved_at = NULL, key_saved_by = NULL
                  WHERE id = 1 AND key_sealed IS NOT NULL",
                [],
            )?;
            if removed > 0 {
                log(&tx, (actor, "key_removed"), None, "the model moved", at)?;
            }
        }
        if let Some(rules) = &change.rules {
            write_rules(&tx, "building", rules, actor, at)?;
            log(
                &tx,
                (actor, "building_rules"),
                None,
                &format!("rules={}", rules.len()),
                at,
            )?;
        }
        let mut raised = Vec::new();
        if let Some(least) = change.least_policy {
            for agent in ruled {
                if policy_in(&tx, agent)? >= least {
                    continue;
                }
                write_policy(&tx, agent, least, actor, at)?;
                log(
                    &tx,
                    (actor, "least"),
                    Some(agent),
                    &format!("policy={}", least.word()),
                    at,
                )?;
                raised.push(agent.clone());
            }
        }
        tx.execute(
            "UPDATE outbox_model SET updated_by = ?1, updated_at = ?2 WHERE id = 1",
            params![actor, at as i64],
        )?;
        tx.commit()?;
        Ok(Ok(raised))
    }

    /// The sealed key, when one is saved.
    pub fn outbox_sealed_key(&self) -> rusqlite::Result<Option<SealedKey>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT key_sealed, key_nonce, key_salt FROM outbox_model
                  WHERE id = 1 AND key_sealed IS NOT NULL",
            [],
            |r| {
                Ok(SealedKey {
                    sealed: r.get(0)?,
                    nonce: r.get(1)?,
                    salt: r.get(2)?,
                })
            },
        )
        .optional()
    }

    /// Save the sealed key (`Some`) or remove it (`None`), logged without it.
    pub fn set_outbox_key(
        &self,
        key: Option<&SealedKey>,
        actor: &str,
        at: u64,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_row(&tx)?;
        match key {
            Some(key) => tx.execute(
                "UPDATE outbox_model
                    SET key_sealed = ?1, key_nonce = ?2, key_salt = ?3, key_saved_at = ?4,
                        key_saved_by = ?5, paused_until = NULL, fail_streak = 0
                  WHERE id = 1",
                params![key.sealed, key.nonce, key.salt, at as i64, actor],
            )?,
            None => tx.execute(
                "UPDATE outbox_model
                    SET key_sealed = NULL, key_nonce = NULL, key_salt = NULL,
                        key_saved_at = NULL, key_saved_by = NULL
                  WHERE id = 1",
                [],
            )?,
        };
        let what = if key.is_some() {
            "key_saved"
        } else {
            "key_removed"
        };
        log(&tx, (actor, what), None, "", at)?;
        tx.commit()
    }

    /// What a Test found: the path that answered (`None`: none did), how
    /// long it took and whether it answered as it must.
    pub fn record_outbox_test(
        &self,
        endpoint: Option<ModelEndpoint>,
        (ms, ok): (u64, bool),
        actor: &str,
        at: u64,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_row(&tx)?;
        tx.execute(
            "UPDATE outbox_model
                SET endpoint = COALESCE(?1, endpoint), tested_at = ?2, tested_ms = ?3,
                    tested_ok = ?4
              WHERE id = 1",
            params![
                endpoint.map(|e| e.word()),
                at as i64,
                ms as i64,
                i64::from(ok)
            ],
        )?;
        log(
            &tx,
            (actor, "test"),
            None,
            if ok { "answered" } else { "failed" },
            at,
        )?;
        tx.commit()
    }

    /// A model call's outcome for the pause: a success clears the streak; a
    /// failure counts, and the `limit`-th in a row pauses the model until
    /// `pause_until` and writes `notice` for the Master in the same
    /// transaction (its row then, once per pause).
    pub fn outbox_model_outcome(
        &self,
        ok: bool,
        limit: u32,
        (at, pause_until): (u64, u64),
        notice: Option<&MasterNotice>,
    ) -> rusqlite::Result<Option<NotificationRow>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_row(&tx)?;
        if ok {
            tx.execute("UPDATE outbox_model SET fail_streak = 0 WHERE id = 1", [])?;
            tx.commit()?;
            return Ok(None);
        }
        tx.execute(
            "UPDATE outbox_model SET fail_streak = fail_streak + 1 WHERE id = 1",
            [],
        )?;
        let streak: i64 = tx.query_row(
            "SELECT fail_streak FROM outbox_model WHERE id = 1",
            [],
            |r| r.get(0),
        )?;
        let mut told = None;
        if streak >= i64::from(limit) {
            tx.execute(
                "UPDATE outbox_model SET paused_until = ?1, fail_streak = 0 WHERE id = 1",
                params![pause_until as i64],
            )?;
            log(&tx, ("loca", "paused"), None, "failures in a row", at)?;
            if let Some(notice) = notice {
                told = Some(insert_master_notice(&tx, notice, at)?);
            }
        }
        tx.commit()?;
        Ok(told)
    }
}

/// A new agent's Outbox, written inside its admission's transaction (by
/// `loca`, logged): the default of the coworker named with it (`coworker`),
/// when they set one ("Agents that become mine later"), else the Building's
/// policy for a new agent; bounded as it lands (`OutboxSettings::bounded`:
/// free where the Outbox cannot work). Nothing when it would be free with
/// `me`. `false` when nothing was written.
pub(in crate::store) fn admitted_outbox_in(
    tx: &Transaction<'_>,
    agent: &str,
    coworker: Option<&str>,
    (at, available): (u64, bool),
) -> rusqlite::Result<bool> {
    let settings = settings_in(tx, available)?;
    let named = match coworker {
        Some(human) => default_in(tx, human)?,
        None => None,
    };
    let (what, chosen) = match named {
        Some(default) => ("admitted_default", settings.bounded(default)),
        None => (
            "admitted",
            settings.bounded(OutboxDefault {
                policy: settings.new_agent_policy,
                check: OutboxCheck::Me,
            }),
        ),
    };
    if chosen.policy == OutboxPolicy::Free && chosen.check == OutboxCheck::Me {
        return Ok(false);
    }
    write_policy(tx, agent, chosen.policy, "loca", at)?;
    write_check(tx, agent, chosen.check, "loca", at)?;
    log(
        tx,
        ("loca", what),
        Some(agent),
        &format!(
            "policy={} check={}",
            chosen.policy.word(),
            chosen.check.word()
        ),
        at,
    )?;
    Ok(true)
}
