//! The Outbox in Building › Settings › Outbox: the model connection, its key and Test, the Building rules, and the two least policies.
//!
//! The Master changes it; a Smaster reads it; nobody else does. The key is
//! write-only (SEC-12): sealed as it arrives, never returned, logged or put
//! in an error, opened only for the model's own call. Raising the least
//! policy raises every agent below it in the same transaction and tells
//! their approvers. Every change is a row of `outbox_model_log`.

use std::collections::BTreeMap;
use std::time::Instant;

use protocol::{
    BuildingOutboxBrief, BuildingOutboxView, KeyState, ModelKind, OutboxPolicy, OutboxTestAnswer,
    OutboxTested, PolicyChoice,
};
use serde::Deserialize;

use super::agent::{outbox_rules_checked, OUTBOX_RULES_MAX, OUTBOX_RULE_CHARS_MAX};
use super::audience::Audience;
use super::judge::client::{self, Address, Fault, Question};
use super::judge::PAUSE_AFTER;
use super::sealed::{self, ModelKey};
use super::OutboxError;
use crate::hub::{Hub, RequestAuthority};
use crate::store::outbox::model::{BuildingChange, OutboxSettings, Raised};

/// The models Settings offers as suggestions; the server ships none and
/// checks only the shape of what is typed.
pub const SUGGESTED_MODELS: [&str; 4] = [
    "liquid/d1.3",
    "perplexity/pplx-decider-flash-v1.2",
    "perplexity/pplx-decider-flash-v1.3:free",
    "d1-omni:2b",
];

/// The most characters of a model's name and of its key.
const MODEL_NAME_MAX: usize = 120;
const KEY_MAX: usize = 512;

/// The sample a Test checks: invented, and never a held message.
const SAMPLE_TEXT: &str = "The release notes for version 2 are ready for review.";
const SAMPLE_LOCA: &str = "Release";
const SAMPLE_RULE: &str = "No keys, passwords or tokens.";

/// What `PUT /building/outbox` takes: any of its fields.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingOutboxBody {
    enabled: Option<bool>,
    kind: Option<ModelKind>,
    address: Option<String>,
    model: Option<String>,
    may_send: Option<bool>,
    rules: Option<Vec<String>>,
    new_agent_policy: Option<OutboxPolicy>,
    least_policy: Option<OutboxPolicy>,
}

/// Why a `PUT /building/outbox` body is refused before its fields are read.
pub const BUILDING_BODY: &str = "only enabled and may_send (true or false), kind (decision or \
     chat), address, model, rules (a list of sentences), new_agent_policy and least_policy (free, \
     outside or always) are set here; the key has its own route";

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

/// The host held messages go to, when it is not this machine.
fn online_host(settings: &OutboxSettings) -> Option<String> {
    model_address(settings)
        .filter(|a| !a.loopback)
        .map(|a| a.host)
}

/// A Building setting a request changes, each field checked.
fn building_change(body: BuildingOutboxBody) -> Result<BuildingChange, OutboxError> {
    let address = body
        .address
        .map(|a| a.trim().trim_end_matches('/').to_string());
    if let Some(typed) = address.as_deref().filter(|a| !a.is_empty()) {
        client::address(typed).map_err(OutboxError::BadRequest)?;
    }
    let model = body.model.map(|m| m.trim().to_string());
    if model.as_deref().is_some_and(|m| {
        m.chars().count() > MODEL_NAME_MAX || m.chars().any(|c| c.is_whitespace() || c.is_control())
    }) {
        return Err(OutboxError::BadRequest(
            "model: one name of at most 120 characters, no spaces",
        ));
    }
    Ok(BuildingChange {
        enabled: body.enabled,
        kind: body.kind,
        address,
        model,
        may_send: body.may_send,
        rules: body
            .rules
            .as_deref()
            .map(outbox_rules_checked)
            .transpose()?,
        new_agent_policy: body.new_agent_policy,
        least_policy: body.least_policy,
        forget_key: false,
    })
}

impl Hub {
    /// The model's key opened under this Building's root key. `Ok(None)`:
    /// none is saved; `Err`: one is saved but does not open (the root key
    /// changed, or a copy runs elsewhere), so the Master must enter it again.
    pub(in crate::hub) fn outbox_model_key(
        &self,
        settings: &OutboxSettings,
    ) -> Result<Option<ModelKey>, OutboxError> {
        let Some(sealed) = self.store.outbox_sealed_key().map_err(storage)? else {
            return Ok(None);
        };
        let origin = model_address(settings)
            .map(|a| a.origin)
            .unwrap_or_default();
        sealed::open(&self.admin_token, &sealed, &origin)
            .map(Some)
            .ok_or(OutboxError::KeyUnreadable)
    }

    /// Is the model on now: turned on, an address and a model named, a key
    /// that opens (or none, for this machine), and not paused?
    pub(in crate::hub) fn outbox_model_on(&self, settings: &OutboxSettings) -> bool {
        let Some(address) = model_address(settings) else {
            return false;
        };
        settings.enabled
            && settings.available
            && !settings.model.is_empty()
            && settings.paused_until.is_none_or(|t| t <= (self.now_ms)())
            && match self.outbox_model_key(settings) {
                Ok(Some(_)) => true,
                Ok(None) => address.loopback,
                Err(_) => false,
            }
    }

    /// The Building's Outbox beside an approver's agents (Building › Coworker).
    pub fn building_outbox_brief(&self) -> Result<BuildingOutboxBrief, OutboxError> {
        let settings = self.outbox_settings().map_err(storage)?;
        let (rules, _) = self.store.outbox_rules_of("building").map_err(storage)?;
        Ok(BuildingOutboxBrief {
            rules,
            model_on: self.outbox_model_on(&settings),
            may_send: settings.may_send,
            least_policy: settings.least_policy,
            new_agent_policy: settings.in_force(settings.new_agent_policy),
            online_host: online_host(&settings),
            available: settings.available,
            policies: choices(settings.policies()),
            every_policy: choices(OutboxPolicy::ALL.to_vec()),
            checks: settings.checks(),
            rules_max: OUTBOX_RULES_MAX,
            rule_chars_max: OUTBOX_RULE_CHARS_MAX,
            pause_after: PAUSE_AFTER,
        })
    }

    /// `GET /building/outbox`: the Master and the Smasters read it; the key
    /// is never in it, only whether one is saved.
    pub fn building_outbox(
        &self,
        viewer: &RequestAuthority,
    ) -> Result<BuildingOutboxView, OutboxError> {
        if !viewer.is_building_admin() {
            return Err(if viewer.principal_id.is_none() {
                OutboxError::Unauthenticated
            } else {
                OutboxError::MasterOnly
            });
        }
        let settings = self.outbox_settings().map_err(storage)?;
        let (rules, _) = self.store.outbox_rules_of("building").map_err(storage)?;
        let key_state = match self.outbox_model_key(&settings) {
            Ok(Some(_)) => KeyState::Saved,
            Ok(None) => KeyState::None,
            Err(_) => KeyState::EnterAgain,
        };
        Ok(BuildingOutboxView {
            enabled: settings.enabled,
            kind: settings.kind,
            address: settings.address.clone(),
            model: settings.model.clone(),
            may_send: settings.may_send,
            rules,
            new_agent_policy: settings.in_force(settings.new_agent_policy),
            least_policy: settings.least_policy,
            policies: choices(settings.policies()),
            least_choices: choices(settings.least_choices()),
            every_policy: choices(OutboxPolicy::ALL.to_vec()),
            key_set: settings.key_set,
            key_state,
            key_saved_at: settings.key_saved_at,
            key_saved_by: settings
                .key_saved_by
                .as_deref()
                .map(|by| self.outbox_name(by)),
            paused_until: settings.paused_until.filter(|t| *t > (self.now_ms)()),
            endpoint: settings.endpoint,
            tested: settings.tested_at.map(|at| OutboxTested {
                at,
                ms: settings.tested_ms,
                ok: settings.tested_ok,
            }),
            model_on: self.outbox_model_on(&settings),
            online_host: online_host(&settings),
            suggested_models: SUGGESTED_MODELS.map(String::from).to_vec(),
            last_24h: self.outbox_last_24h()?,
            editable: viewer.is_master(),
            available: settings.available,
            rules_max: OUTBOX_RULES_MAX,
            rule_chars_max: OUTBOX_RULE_CHARS_MAX,
            pause_after: PAUSE_AFTER,
        })
    }

    /// `PUT /building/outbox`: the Master changes any of its settings. A
    /// least policy raised raises every agent below it, in the same
    /// transaction, and their approvers are told.
    pub fn set_building_outbox(
        &self,
        viewer: &RequestAuthority,
        body: BuildingOutboxBody,
    ) -> Result<BuildingOutboxView, OutboxError> {
        if !viewer.is_master() {
            return Err(OutboxError::MasterOnly);
        }
        let mut change = building_change(body)?;
        let before = self.outbox_settings().map_err(storage)?;
        // The key goes only where it was saved for: another kind, or another
        // origin (scheme, host, port), and it is entered again.
        let origin = |address: &str| client::address(address).ok().map(|a| a.origin);
        change.forget_key = change.kind.is_some_and(|k| k != before.kind)
            || change
                .address
                .as_deref()
                .is_some_and(|a| origin(a) != origin(&before.address));
        let least = change.least_policy;
        if change.enabled == Some(true) {
            let address = change.address.as_deref().unwrap_or(&before.address);
            let model = change.model.as_deref().unwrap_or(&before.model);
            if client::address(address).is_err() || model.is_empty() {
                return Err(OutboxError::NotConnected);
            }
        }
        // Each agent the rules bind is read again in the write's own
        // transaction: one lowered meanwhile is raised all the same.
        let ruled = match least {
            Some(least) if least > OutboxPolicy::Free => self.outbox_ruled_agents(),
            _ => Vec::new(),
        };
        let actor = viewer
            .principal_id
            .clone()
            .unwrap_or_else(|| "master".into());
        let raised = self
            .store
            .set_building_outbox(
                &change,
                &ruled,
                &actor,
                ((self.now_ms)(), self.outbox_available()),
            )
            .map_err(storage)?
            .map_err(OutboxError::from)?;
        if let Some(least) = least {
            self.tell_raised(&raised, least);
        }
        self.building_outbox(viewer)
    }

    /// How many locas chosen free the raise from `raised.from` to `least`
    /// holds now, by agent: those the agent is in, where the least holds
    /// and did not before (`outside` leaves the approver's own places).
    fn freed_now_held(&self, raised: &Raised, least: OutboxPolicy) -> BTreeMap<String, u32> {
        let mut held: BTreeMap<String, u32> = BTreeMap::new();
        for (agent, room) in &raised.free {
            let approver = match self.outbox_approver(agent) {
                Ok(approver) => approver,
                Err(error) => {
                    tracing::warn!(?error, "a raised agent's approver was not read");
                    continue;
                }
            };
            let outside = self.outbox_audience(agent, room, approver.as_ref()) == Audience::Outside;
            if least.holds(outside)
                && !raised.from.holds(outside)
                && self.person_door(room, agent).is_allowed()
            {
                *held.entry(agent.clone()).or_default() += 1;
            }
        }
        held
    }

    /// Tell each approver which of their agents the least policy raised,
    /// and in how many locas they had set free it holds one now.
    fn tell_raised(&self, raised: &Raised, least: OutboxPolicy) {
        let mut by_approver: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
        for agent in &raised.agents {
            if let Ok(Some(approver)) = self.outbox_approver(agent) {
                let told = by_approver.entry(approver.principal).or_default();
                told.0.push(format!("@{}", self.outbox_name(agent)));
            }
        }
        for (agent, count) in self.freed_now_held(raised, least) {
            if let Ok(Some(approver)) = self.outbox_approver(&agent) {
                let told = by_approver.entry(approver.principal).or_default();
                let locas = if count == 1 { "loca" } else { "locas" };
                told.1
                    .push(format!("@{} in {count} {locas}", self.outbox_name(&agent)));
            }
        }
        let shown = least.label();
        for (approver, (agents, freed)) in by_approver {
            let mut said = Vec::new();
            if !agents.is_empty() {
                said.push(format!("{}: now at least \"{shown}\".", agents.join(", ")));
            }
            if !freed.is_empty() {
                said.push(format!("Set to free, held now: {}.", freed.join(", ")));
            }
            let row = self.store.tell_from_loca(
                &[crate::store::CoworkerNotice {
                    to: approver.clone(),
                    title: "The Master raised the least Outbox policy".into(),
                    body: said.join(" "),
                }],
                (self.now_ms)(),
            );
            match row {
                Ok(told) => {
                    for (to, row) in &told {
                        self.announce_notification(std::slice::from_ref(to), row);
                    }
                }
                Err(error) => tracing::warn!(%error, "an approver was not told of a raise"),
            }
            self.coworker_changed(&[approver]);
        }
    }

    /// `PUT /building/outbox/key {"key"}`: the Master saves the model's key,
    /// sealed as it arrives (SEC-12). The answer says only that it is saved.
    pub fn set_outbox_key(
        &self,
        viewer: &RequestAuthority,
        key: Option<&str>,
    ) -> Result<serde_json::Value, OutboxError> {
        if !viewer.is_master() {
            return Err(OutboxError::MasterOnly);
        }
        let actor = viewer
            .principal_id
            .clone()
            .unwrap_or_else(|| "master".into());
        let settings = self.outbox_settings().map_err(storage)?;
        let sealed = match key.map(str::trim) {
            None => None,
            Some(key)
                if key.is_empty()
                    || key.len() > KEY_MAX
                    || key.chars().any(|c| c.is_whitespace() || c.is_control()) =>
            {
                return Err(OutboxError::BadRequest(
                    "the key is one token of at most 512 characters",
                ))
            }
            // Sealed for the address the model has now: it needs one first.
            Some(key) => {
                let address = model_address(&settings).ok_or(OutboxError::NotConnected)?;
                Some(
                    sealed::seal(&self.admin_token, key, &address.origin)
                        .ok_or(OutboxError::Unavailable)?,
                )
            }
        };
        self.store
            .set_outbox_key(sealed.as_ref(), &actor, (self.now_ms)())
            .map_err(storage)?;
        let settings = self.outbox_settings().map_err(storage)?;
        Ok(serde_json::json!({
            "key_set": settings.key_set,
            "key_saved_at": settings.key_saved_at,
        }))
    }

    /// `POST /building/outbox/test`: the Master checks a sample message
    /// against the Building rules (or a sample rule) with the model as set
    /// now, blocking up to 8 s per endpoint tried; called off the async
    /// runtime. The endpoints of the model's kind are tried in order
    /// (`client::APIS`), the next one only on the answer that says this one
    /// is not there; the one that answered is kept. Test reports a status
    /// and a time from whatever address the Master named: that is the
    /// Master's authority (SEC-12).
    pub fn test_outbox_model(
        &self,
        viewer: &RequestAuthority,
    ) -> Result<OutboxTestAnswer, OutboxError> {
        if !viewer.is_master() {
            return Err(OutboxError::MasterOnly);
        }
        let settings = self.outbox_settings().map_err(storage)?;
        let address = model_address(&settings).ok_or(OutboxError::NotConnected)?;
        if settings.model.is_empty() {
            return Err(OutboxError::NotConnected);
        }
        let key = self.outbox_model_key(&settings)?;
        let (mut rules, _) = self.store.outbox_rules_of("building").map_err(storage)?;
        if rules.is_empty() {
            rules.push(SAMPLE_RULE.into());
        }
        let question = Question {
            model: &settings.model,
            loca: SAMPLE_LOCA,
            text: SAMPLE_TEXT,
            rules: &rules,
        };
        let started = Instant::now();
        let mut outcome = Err(Fault::Unreachable);
        let mut answered = None;
        for (endpoint, next_on) in client::endpoints_of(settings.kind) {
            let api = client::api_at(endpoint);
            outcome = client::ask(&address, api.as_ref(), key.as_ref(), &question);
            match &outcome {
                Err(Fault::Status(status)) if *status == next_on => continue,
                Ok(_) => answered = Some(endpoint),
                Err(_) => {}
            }
            break;
        }
        let ms = started.elapsed().as_millis() as u64;
        let actor = viewer
            .principal_id
            .clone()
            .unwrap_or_else(|| "master".into());
        self.store
            .record_outbox_test(answered, (ms, outcome.is_ok()), &actor, (self.now_ms)())
            .map_err(storage)?;
        Ok(match outcome {
            Ok(answer) => OutboxTestAnswer {
                ok: true,
                ms,
                endpoint: answered,
                rules_checked: Some(answer.kept.len()),
                online_host: (!address.loopback).then_some(address.host.clone()),
                error: None,
            },
            Err(fault) => OutboxTestAnswer {
                ok: false,
                ms,
                endpoint: None,
                rules_checked: None,
                online_host: None,
                error: Some(fault.reason()),
            },
        })
    }
}

/// Each policy as a page offers it, with its name and what it does.
pub(in crate::hub) fn choices(policies: Vec<OutboxPolicy>) -> Vec<PolicyChoice> {
    policies.into_iter().map(OutboxPolicy::choice).collect()
}

impl Hub {
    /// The Building's Outbox settings, with whether the Outbox can work
    /// here: the one place `OutboxSettings` is made, so every bound read
    /// from it (`allows`, `policies`, `bounded`, `in_force`) knows it.
    pub(in crate::hub) fn outbox_settings(&self) -> rusqlite::Result<OutboxSettings> {
        self.store.outbox_settings(self.outbox_available())
    }
}

/// The address a stored setting names: `None` while it names none.
pub(in crate::hub) fn model_address(settings: &OutboxSettings) -> Option<Address> {
    client::address(&settings.address).ok()
}
