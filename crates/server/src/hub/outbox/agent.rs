//! An agent's Outbox as its approver sets it: policy, check step and rules, one agent or all of theirs, their default, the choice at Accept.
//!
//! Only the approver computed now (the coworker, else the Master) changes
//! an agent's Outbox, from their own person session; "all of mine" is
//! computed here, never read from the client. The Building layer bounds
//! what an approver picks (`OutboxSettings::allows`: a policy at or above
//! the least policy, `send` only while the Master allows the model to
//! send), met inside the write's own transaction; the choices it allows
//! are sent with each agent, so a page offers only those. Building rules
//! always apply on top of an agent's own.

use protocol::{
    AgentOutbox, AgentOutboxChanged, AgentOutboxRead, AgentPolicyOnly, AgentsOutboxChanged,
    OutboxCheck, OutboxDefault, OutboxDefaultView, OutboxPolicy, OutboxPolicyView, SenderType,
};
use serde::Deserialize;

use super::decide::OutboxCaller;
use super::settings::choices;
use super::OutboxError;
use crate::hub::Hub;
use crate::store::outbox::model::AgentChange;

/// The most rules one scope (the Building, or an agent) has.
pub const OUTBOX_RULES_MAX: usize = 8;
/// The most characters one rule has.
pub const OUTBOX_RULE_CHARS_MAX: usize = 200;

/// A change of an agent's Outbox as a request asks it: each part optional
/// (`PUT /people/{id}/outbox-policy`, `PUT /coworker/outbox`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxChange {
    pub policy: Option<OutboxPolicy>,
    pub check: Option<OutboxCheck>,
    pub rules: Option<Vec<String>>,
}

/// A request body read as `T`; anything else is `400` with `why`.
pub fn body_as<T: serde::de::DeserializeOwned>(
    body: &[u8],
    why: &'static str,
) -> Result<T, OutboxError> {
    serde_json::from_slice(body).map_err(|_| OutboxError::BadRequest(why))
}

/// What `PUT /people/{id}/outbox-policy` and `PUT /coworker/outbox` take.
pub const CHANGE_BODY: &str = "the body is {\"policy\"?, \"check\"?, \"rules\"?}: policy free, \
     outside or always; check me, advise or send; rules a list of sentences";

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

/// Rules as written: trimmed, blank ones dropped, at most
/// [`OUTBOX_RULES_MAX`] of at most [`OUTBOX_RULE_CHARS_MAX`] characters.
/// The one reading of rules, an agent's and the Building's.
pub fn outbox_rules_checked(rules: &[String]) -> Result<Vec<String>, OutboxError> {
    let rules: Vec<String> = rules
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if rules.len() > OUTBOX_RULES_MAX {
        return Err(OutboxError::BadRequest("at most 8 rules"));
    }
    if rules
        .iter()
        .any(|r| r.chars().count() > OUTBOX_RULE_CHARS_MAX)
    {
        return Err(OutboxError::BadRequest(
            "a rule is one sentence of at most 200 characters",
        ));
    }
    Ok(rules)
}

impl Hub {
    /// May an approver choose `policy` and `check` in this Building now: the
    /// Building's bound (`OutboxSettings::allows`, which knows whether the
    /// Outbox can work here). The writes meet it again in their own
    /// transaction.
    pub(in crate::hub) fn outbox_choice_allowed(
        &self,
        policy: Option<OutboxPolicy>,
        check: Option<OutboxCheck>,
    ) -> Result<(), OutboxError> {
        let settings = self.outbox_settings().map_err(storage)?;
        settings.allows(policy, check).map_err(OutboxError::from)
    }

    /// `PUT /people/{id}/outbox-policy {policy?, check?, rules?}`: only the
    /// agent's approver, from their own session. Holds already waiting are
    /// not touched.
    pub fn set_agent_outbox(
        &self,
        caller: &OutboxCaller,
        agent: &str,
        change: OutboxChange,
    ) -> Result<OutboxPolicyView, OutboxError> {
        self.outbox_agent(agent)?;
        let approver = self.outbox_approver(agent)?;
        if approver.as_ref().map(|a| a.principal.as_str()) != Some(caller.principal.as_str()) {
            return Err(OutboxError::NotApprover);
        }
        self.write_agents_outbox(&[agent.to_string()], change, (&caller.principal, "set"))?;
        self.outbox_policy_answer(agent, approver.as_ref(), Some(&caller.principal))
    }

    /// Write `change` for `agents` in one transaction, which meets the
    /// Building's bound: one refusal changes none. A change that names
    /// nothing is 400 and writes nothing, not even a log row.
    fn write_agents_outbox(
        &self,
        agents: &[String],
        change: OutboxChange,
        (actor, what): (&str, &str),
    ) -> Result<(), OutboxError> {
        if change.policy.is_none() && change.check.is_none() && change.rules.is_none() {
            return Err(OutboxError::BadRequest(
                "say what changes: policy, check or rules",
            ));
        }
        let stored = AgentChange {
            policy: change.policy,
            check: change.check,
            rules: change
                .rules
                .as_deref()
                .map(outbox_rules_checked)
                .transpose()?,
        };
        self.store
            .change_agents_outbox(
                agents,
                &stored,
                (actor, what),
                ((self.now_ms)(), self.outbox_available()),
            )
            .map_err(storage)?
            .map_err(OutboxError::from)
    }

    /// The active agents `caller` approves now: their coworker agents, and
    /// for the Master the agents with no coworker, each asked again of
    /// `outbox_approver`.
    pub(in crate::hub) fn outbox_agents_of(
        &self,
        caller: &OutboxCaller,
    ) -> Result<Vec<String>, OutboxError> {
        let mut ids: Vec<String> = self
            .store
            .agents_of_coworker(&caller.principal)
            .map_err(storage)?
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        if self.master_principal_id().as_deref() == Some(caller.principal.as_str()) {
            ids.extend(
                self.store
                    .agents_with_no_coworker()
                    .map_err(storage)?
                    .into_iter()
                    .map(|(id, _, _)| id),
            );
        }
        let mut theirs = Vec::new();
        for id in ids {
            if self.ruled_agent(&id).is_none() {
                continue;
            }
            let approver = self.outbox_approver(&id)?;
            if approver.is_some_and(|a| a.principal == caller.principal) {
                theirs.push(id);
            }
        }
        theirs.sort();
        theirs.dedup();
        Ok(theirs)
    }

    /// `PUT /coworker/outbox {policy?, check?}`: every agent `caller`
    /// approves now, in one transaction; one refusal changes none.
    pub fn set_my_agents_outbox(
        &self,
        caller: &OutboxCaller,
        change: OutboxChange,
    ) -> Result<AgentsOutboxChanged, OutboxError> {
        if change.rules.is_some() {
            return Err(OutboxError::BadRequest("rules are set one agent at a time"));
        }
        let agents = self.outbox_agents_of(caller)?;
        self.write_agents_outbox(&agents, change, (&caller.principal, "bulk"))?;
        let mut changed = Vec::with_capacity(agents.len());
        for agent in &agents {
            changed.push(AgentOutboxChanged {
                id: agent.clone(),
                name: self.outbox_name(agent),
                outbox: self.agent_outbox_full(agent)?,
            });
        }
        Ok(AgentsOutboxChanged { agents: changed })
    }

    /// One agent's Outbox for Building › Coworker as `reader` reads it: all of
    /// it for its approver; its policy alone, and whether a loca's level
    /// holds it somewhere, for anyone else (the Master beside another
    /// person's agent, design §1). What cannot be read is an
    /// error.
    pub(in crate::hub) fn agent_outbox_view(
        &self,
        agent: &str,
        reader: Option<&str>,
    ) -> Result<AgentOutboxRead, OutboxError> {
        let approver = self.outbox_approver(agent)?;
        if reader.is_some() && approver.map(|a| a.principal).as_deref() == reader {
            return Ok(AgentOutboxRead::Full(self.agent_outbox_full(agent)?));
        }
        let policy = self.outbox_policy_of(agent)?;
        Ok(AgentOutboxRead::PolicyOnly(AgentPolicyOnly {
            policy,
            choice: policy.choice(),
            held_somewhere: self.outbox_own_levels(agent)?.held,
        }))
    }

    /// One agent's whole Outbox, for its approver: the policy in force, and
    /// the choices the Building allows now.
    fn agent_outbox_full(&self, agent: &str) -> Result<AgentOutbox, OutboxError> {
        let policy = self.store.outbox_policy(agent).map_err(storage)?;
        let check = self.store.outbox_check(agent).map_err(storage)?;
        let (rules, ruled) = self.store.outbox_rules_of(agent).map_err(storage)?;
        let settings = self.outbox_settings().map_err(storage)?;
        let waiting = self.store.outbox_waiting_of(agent).map_err(storage)?;
        let latest = [
            policy.as_ref().map(|p| (p.set_by.clone(), p.set_at)),
            check.as_ref().map(|c| (c.set_by.clone(), c.set_at)),
            ruled,
        ]
        .into_iter()
        .flatten()
        .max_by_key(|(_, at)| *at);
        let in_force = self.outbox_policy_of(agent)?;
        let own = self.outbox_own_levels(agent)?;
        Ok(AgentOutbox {
            policy: in_force,
            choice: in_force.choice(),
            held_somewhere: own.held,
            own_levels: own.count,
            check: check.map_or(OutboxCheck::Me, |c| c.value),
            rules,
            set_by: latest.as_ref().map(|(by, _)| self.outbox_name(by)),
            set_at: latest.map(|(_, at)| at),
            waiting,
            policies: choices(settings.policies()),
            checks: settings.checks(),
        })
    }

    /// `GET /coworker/outbox-default`: the caller's own choice for agents
    /// that become theirs, else the Building's policy for a new agent (in
    /// force: at least the least policy) with the person's own check
    /// (`set: false`).
    pub fn outbox_default_view(
        &self,
        caller: &OutboxCaller,
    ) -> Result<OutboxDefaultView, OutboxError> {
        let stored = self
            .store
            .outbox_default(&caller.principal)
            .map_err(storage)?;
        Ok(match stored {
            Some(default) => OutboxDefaultView {
                policy: default.policy,
                check: default.check,
                set: true,
            },
            None => {
                let settings = self.outbox_settings().map_err(storage)?;
                OutboxDefaultView {
                    policy: settings.in_force(settings.new_agent_policy),
                    check: OutboxCheck::Me,
                    set: false,
                }
            }
        })
    }

    /// `PUT /coworker/outbox-default {policy, check}`: the caller's own.
    pub fn set_outbox_default(
        &self,
        caller: &OutboxCaller,
        default: OutboxDefault,
    ) -> Result<OutboxDefaultView, OutboxError> {
        self.store
            .set_outbox_default(
                &caller.principal,
                default,
                ((self.now_ms)(), self.outbox_available()),
            )
            .map_err(storage)?
            .map_err(OutboxError::from)?;
        self.outbox_default_view(caller)
    }

    /// What an admission of `name` (`kind`) writes of its Outbox, in its
    /// own transaction (`store::coworkers::manage::AdmittedWith`):
    /// `Some(available)` for an agent the coworker rules will bind (one
    /// admitted by a door is a member, so only a caretaker's name, bound
    /// right after, exempts it: `rules_bind_agent`); `None` writes nothing.
    pub(in crate::hub) fn outbox_admitting(&self, name: &str, kind: &str) -> Option<bool> {
        (kind == "agent" && !self.becomes_caretaker(name)).then(|| self.outbox_available())
    }

    /// The agents the rules bind: those a raised least policy may raise
    /// (`set_building_outbox` reads each one's policy in its transaction;
    /// one it misses is held at the least all the same, `in_force`).
    pub(in crate::hub) fn outbox_ruled_agents(&self) -> Vec<String> {
        self.store
            .active_principals()
            .into_iter()
            .filter(|p| p.kind == SenderType::Agent && self.rules_bind(p))
            .map(|p| p.id)
            .collect()
    }
}
