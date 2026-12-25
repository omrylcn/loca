//! The coworker rules while the switch is on: who is asked for, the gates of a call and a floor add, filing, and who may do what.
//!
//! PRINCIPLES "Coworker". While the switch is on, an agent enters a floor
//! only with its coworker on it, and a Ground loca only with its coworker's
//! consent: the coworker's own call, or the Master's beside a coworker
//! holding a seat there or its Operator role, never by rank; anyone else's call, whatever rank the coworker has, becomes
//! an entry request to the coworker (`Gate::Pending`, review 4). A mentat
//! room takes the agent the same way, unless the Master calls; the pass
//! never opens one (`pass_loca`). An agent whose coworker is the Master is
//! asked for at every call the Master does not make itself. The coworker
//! answers; the Master answers in its place only after the asker or the
//! coworker asked for it, and never for a request it asked for itself
//! (`entry_access`). Humans are never asked for, and neither the caretaker
//! nor a Master Agent: they keep their own narrower rules, and a Master
//! Agent's own calls and floor adds (`master_agent_admissions.rs`) pass no
//! gate. A birebir is outside the gates: its seating is its own
//! (`coworker_loca`). With the switch off, every gate is `Open`, and
//! nothing is filed (the store reads the switch itself).
//!
//! The floor rule's own paths are in `floors.rs`; the door that holds
//! after access is given in `door.rs`.
//!
//! A call reaches the gate through `Hub::call_member_to_room` (one a loca's
//! move carries, `call_carried_member` in it) only, after
//! the invite's own refusals. Answers, ask-master, the 72-hour end and the
//! switch's turns are in `answers.rs`; the pass and the agents list in
//! `pass.rs`.

use std::collections::HashSet;
use std::sync::Arc;

use protocol::SenderType;
use serde_json::{json, Value};

use crate::sync::RecoverMutex;

use super::super::{
    authority_from_principal, BuildingRole, GroupView, Hub, LobbyEvent, RequestAuthority,
    SeatSource,
};
use super::door::{Access, CoworkerDoor};
use super::{notice, CoworkerNotice};
use crate::hub::outbox::OutboxError;
use crate::store::{
    EntryFiled, EntryKind, EntryRequest, NewEntryRequest, Place, PrincipalIdentity, MASTER_GRANT,
    UNASSIGNED_GRANT,
};

/// Why an entry request, or a coworker pass, was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesError {
    /// No Building identity behind the request.
    Unauthenticated,
    /// Only a person reads or uses this.
    HumansOnly,
    /// The switch is off: there is nothing to ask or pass.
    RulesOff,
    /// No such request waits for this caller (or it is not theirs).
    NoSuchRequest,
    /// The request ended meanwhile: its agent, coworker or target is gone.
    Gone,
    /// The agent's coworker is the Master already.
    MasterIsCoworker,
    /// The Master asked for this entry: it waits for the coworker.
    MasterIsAsker,
    /// Not an agent whose coworker is this caller.
    NotYourAgent,
    /// The agent holds no seat in that loca.
    NotSeated,
    /// The loca is on a floor the coworker is not on.
    NotOnFloor,
    /// No free seat for everyone this needs.
    Full,
    /// An archived floor takes nobody.
    FloorArchived,
    /// The pass opens only a loca the coworker (or the Master) let its agent into.
    NotPassable,
    /// A floor loca: the agent sits there by its floor, which only the floor's manager changes.
    FloorSeat,
    /// The body does not say which loca.
    BadBody,
    /// Only the Master lets an agent stay on a floor.
    MasterOnly,
    /// That agent is not held on that floor for want of the Master's hand.
    NotHeld,
    /// The Outbox level an accept carries was refused, or not written.
    Outbox(OutboxError),
    Storage,
}

impl From<OutboxError> for RulesError {
    fn from(error: OutboxError) -> Self {
        Self::Outbox(error)
    }
}

impl RulesError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Unauthenticated => 401,
            Self::HumansOnly | Self::MasterOnly => 403,
            Self::NoSuchRequest | Self::NotYourAgent | Self::NotSeated => 404,
            Self::BadBody => 400,
            Self::RulesOff
            | Self::Gone
            | Self::MasterIsCoworker
            | Self::MasterIsAsker
            | Self::NotOnFloor
            | Self::FloorArchived
            | Self::NotPassable
            | Self::FloorSeat
            | Self::NotHeld
            | Self::Full => 409,
            Self::Outbox(error) => error.status(),
            Self::Storage => 503,
        }
    }

    pub fn message(&self) -> String {
        let said = match self {
            Self::Outbox(error) => return error.message(),
            Self::Unauthenticated => "sign in with your own Building identity",
            Self::HumansOnly => "only a person has agents whose coworker they are",
            Self::RulesOff => "the coworker rules are off in this Building",
            Self::NoSuchRequest => "no such entry request",
            Self::Gone => {
                "this request ended: its agent, its coworker or the place it asked for changed"
            }
            Self::MasterIsCoworker => "the Master is this agent's coworker and answers it already",
            Self::MasterIsAsker => {
                "the Master asked for this entry: it waits for the agent's coworker to answer"
            }
            Self::NotYourAgent => "you are not the coworker of an agent with that id",
            Self::NotSeated => "that agent holds no seat in that loca",
            Self::NotOnFloor => {
                "that loca is on a floor you are not on: ask one of its owners or the Master to add you"
            }
            Self::Full => "this loca is full: no free seat for everyone this needs",
            Self::FloorArchived => "this floor is archived: it takes nobody",
            Self::NotPassable => {
                "the pass opens only a loca you, or the Master, let the agent into"
            }
            Self::FloorSeat => {
                "the agent is on this loca's floor, so it enters every loca there: only an owner \
                 of the floor or the Master takes it off the floor"
            }
            Self::BadBody => "say the loca: {\"loca\": \"<id>\"}",
            Self::MasterOnly => "only the Master lets an agent stay on a floor",
            Self::NotHeld => {
                "that agent is not paused on that floor for want of the Master's hand: it has a \
                 coworker, or it may already be there"
            }
            Self::Storage => "could not save; try again",
        };
        said.into()
    }
}

pub(in crate::hub) fn storage(error: rusqlite::Error) -> RulesError {
    tracing::error!(%error, "coworker rules could not be read or saved");
    RulesError::Storage
}

/// What a call or a floor add may do under the rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// Go ahead as without the rules (or the door admits it already).
    Open,
    /// Go ahead: this is who lets the agent in (its coworker's principal,
    /// or `MASTER_GRANT`); the door admits it from now (`door.rs`).
    Granted(String),
    /// An entry request waits for the agent's coworker; its id.
    Pending(i64),
}

/// What the rules decide for one call, before anything is written: a
/// `Gate` whose ask is not filed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallRule {
    Open,
    Granted(String),
    /// The call becomes this entry request (`Hub::coworker_gate_of` files it).
    Ask(Box<EntryAsk>),
}

/// The entry request a call would file: for whom, to whom, for where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryAsk {
    agent: PrincipalIdentity,
    coworker: Option<String>,
    kind: EntryKind,
    target: String,
    target_name: String,
    /// The loca on a floor the request is for: its id and name.
    loca: Option<(String, String)>,
}

/// A floor add the rules refuse: an archived floor as the add itself would
/// say; anything else could not be read or written.
impl From<RulesError> for crate::hub::GroupError {
    fn from(error: RulesError) -> Self {
        match error {
            RulesError::FloorArchived => Self::Archived,
            _ => Self::Storage,
        }
    }
}

/// What a floor add did (`Hub::add_group_member`): the person is on the
/// floor, or an entry request waits for the agent's coworker.
#[derive(Debug)]
pub enum FloorAdd {
    Added(GroupView),
    Pending(i64),
}

/// What a viewer may do with a waiting request. The one rule the list, an
/// answer and ask-master all read (`Hub::entry_access`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryAccess {
    /// It is listed for the viewer: its coworker, its asker, or the Master
    /// where the Master answers.
    pub see: bool,
    /// The viewer may accept or decline it.
    pub answer: bool,
    /// The viewer is one of its two sides: its coworker or its asker.
    pub side: bool,
    /// The viewer may ask the Master to answer it now.
    pub ask_master: bool,
}

/// Why an agent's write in a birebir is refused while the rules are on.
pub const BIREBIR_HELD: &str =
    "while the coworker rules are on, an agent writes only in a private \
                                conversation with its coworker or the Master";

/// The 202 answer a call or floor add gives when its request waits, with
/// whom it waits for (`waits_for`, as a page says it: D4).
pub fn pending_answer(id: i64, waits_for: &str) -> Value {
    json!({ "pending": "coworker", "request": id.to_string(), "waits_for": waits_for })
}

impl Hub {
    /// The agent `principal` when the rules bind it: an active agent that is
    /// neither the caretaker nor a Master Agent.
    pub(in crate::hub) fn ruled_agent(&self, principal: &str) -> Option<PrincipalIdentity> {
        self.store
            .active_principal(principal)
            .filter(|agent| self.rules_bind(agent))
    }

    /// Does the rule bind `principal`, as a check that refuses reads it:
    /// one that cannot be read counts as bound (review 4, L5).
    pub(in crate::hub) fn ruled_or_unread(&self, principal: &str) -> bool {
        match self.store.active_principal_read(principal) {
            Ok(Some(agent)) => self.rules_bind(&agent),
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(%error, "a principal could not be read; held as ruled");
                true
            }
        }
    }

    /// Do the rules bind `agent`: an agent that is neither the caretaker
    /// nor a Master Agent?
    pub(in crate::hub) fn rules_bind(&self, agent: &PrincipalIdentity) -> bool {
        agent.kind == SenderType::Agent && self.rules_bind_agent(&agent.id, agent.role)
    }

    /// Do the rules bind the agent `id` of Building role `role`? The one
    /// test of who stands outside them (a Master Agent, the caretaker):
    /// the gates, the door, the agents lists, the coworker shown on a card
    /// and in People, and who may have a coworker at all read it.
    pub(in crate::hub) fn rules_bind_agent(&self, id: &str, role: BuildingRole) -> bool {
        role != BuildingRole::MasterAgent && self.caretaker_by_principal(id).is_none()
    }

    /// Is `room` a loca the gates and the door reach: not a birebir or a
    /// person's own loca, not the Lobby room or the reserved loca? Those seat
    /// by their own rules. A mentat room is one (the lead's decision in review 4).
    pub(in crate::hub) fn coworker_loca(&self, room: &str) -> bool {
        self.loca_policy(room).coworker_rules
    }

    /// Is `room` a loca the coworker pass lists, joins or leaves: one the
    /// rules reach, never a mentat room (seating a person there is its
    /// founder's or the Master's decision).
    pub(in crate::hub) fn pass_loca(&self, room: &str) -> bool {
        self.coworker_loca(room) && !self.is_mentat_room(room)
    }

    /// Did the Master ask for this request?
    fn asked_by_master(&self, req: &EntryRequest) -> bool {
        req.asked_by == "master" || Some(&req.asked_by) == self.master_principal_id().as_ref()
    }

    /// What `me` (the Master's principal when `master`) may do with `req`.
    pub(in crate::hub) fn entry_access(
        &self,
        req: &EntryRequest,
        me: &str,
        master: bool,
    ) -> EntryAccess {
        let coworker = req.coworker.as_deref() == Some(me);
        let asker = req.asked_by == me;
        let answer =
            coworker || (master && (req.coworker.is_none() || req.master_asked_by.is_some()));
        EntryAccess {
            see: answer || asker,
            answer,
            side: coworker || asker,
            ask_master: (coworker || asker)
                && req.master_asked_by.is_none()
                && self.ask_master_refusal(req).is_none(),
        }
    }

    /// Why `ask-master` is refused for `req` to one of its two sides.
    pub(in crate::hub) fn ask_master_refusal(&self, req: &EntryRequest) -> Option<RulesError> {
        if req.coworker.is_none() {
            Some(RulesError::MasterIsCoworker)
        } else if self.asked_by_master(req) {
            Some(RulesError::MasterIsAsker)
        } else {
            None
        }
    }

    /// The agent's current coworker: its accepted human while that human is
    /// active and not suspended; `None` for the Master (also while the human
    /// is suspended: the agent counts as the Master's until it resumes). A
    /// relation, principal or suspension that cannot be read is an error.
    pub(in crate::hub) fn coworker_of_agent(
        &self,
        agent: &str,
    ) -> Result<Option<String>, RulesError> {
        let human = self
            .store
            .coworker_record(agent)
            .map_err(storage)?
            .accepted
            .map(|row| row.human_principal);
        let Some(human) = human else {
            return Ok(None);
        };
        // What cannot be read is an error, never the Master: the door then
        // shuts rather than open by the Master's grants (final review).
        if self
            .store
            .active_principal_read(&human)
            .map_err(storage)?
            .is_none()
        {
            return Ok(None);
        }
        let suspended = match self.member_id_of_principal(&human) {
            Some(member) => self.store.member_suspended(&member).map_err(storage)?,
            None => false,
        };
        Ok((!suspended).then_some(human))
    }

    /// Who grants for `principal` (its principal, or the Master's mark).
    pub(in crate::hub) fn granter(&self, principal: &str) -> String {
        if principal == MASTER_GRANT || self.master_principal_id().as_deref() == Some(principal) {
            MASTER_GRANT.to_string()
        } else {
            principal.to_string()
        }
    }

    /// Is `principal` on floor `floor`?
    pub(in crate::hub) fn on_floor(&self, floor: &str, principal: &str) -> bool {
        self.groups.lock_or_recover().has_member(floor, principal)
    }

    /// Is the human `principal` at Ground loca `room` itself: a seat there or
    /// its Operator, where the door lets it in; never by rank (the Master's
    /// call, review 4 L-a). Where it may go at all is the door's own answer
    /// (`Hub::person_door`).
    pub(in crate::hub) fn human_seated(&self, room: &str, principal: &str) -> bool {
        (self.is_operator_principal(room, principal)
            || self.principal_holds_invite(room, principal))
            && self.person_door(room, principal).is_allowed()
    }

    /// The Master's principal id, if the Building has one.
    pub(in crate::hub) fn master_principal_id(&self) -> Option<String> {
        self.store.active_master_principal().map(|m| m.id)
    }

    /// Who stands for the actor in a request: its principal, or the
    /// Master's when it is the root key alone.
    pub(in crate::hub) fn asker_of(&self, actor: &RequestAuthority) -> (String, String) {
        let id = actor
            .principal_id
            .clone()
            .or_else(|| {
                actor
                    .is_master()
                    .then(|| self.master_principal_id())
                    .flatten()
            })
            .unwrap_or_else(|| "master".into());
        let name = actor
            .display_name
            .clone()
            .unwrap_or_else(|| "the Master".into());
        (id, name)
    }

    /// A display name for a loca: its title, else its id.
    pub(in crate::hub) fn loca_label(&self, room: &str) -> String {
        self.settings(room)
            .title
            .unwrap_or_else(|| room.to_string())
    }

    /// A floor's name, when it is live.
    pub(in crate::hub) fn floor_label(&self, floor: &str) -> Option<String> {
        self.groups
            .lock_or_recover()
            .live(floor)
            .map(|g| g.name.clone())
    }

    /// The Lobby event that tells a page to read `GET /coworker/agents`
    /// again, to every one of `humans` who has a Lobby line.
    pub(in crate::hub) fn coworker_changed(&self, humans: &[String]) {
        let recipients: HashSet<String> =
            humans.iter().filter(|h| !h.is_empty()).cloned().collect();
        if recipients.is_empty() {
            return;
        }
        let _ = self.lobby_tx.send(LobbyEvent::Notification {
            recipients: Arc::new(recipients),
            frame: Arc::new(json!({ "t": "coworker_changed" }).to_string()),
        });
    }

    /// The rule for calling member `member_id` into `room`, filing the
    /// entry request the rule asks for: the gate alone, for the hub's
    /// tests. A call reaches it through `call_member_to_room` (`plan_call`).
    #[cfg(test)]
    pub(in crate::hub) fn coworker_call_gate(
        &self,
        member_id: &str,
        room: &str,
        actor: &RequestAuthority,
    ) -> Result<Gate, RulesError> {
        let rule = self.coworker_call_rule(member_id, room, actor)?;
        self.coworker_gate_of(rule, actor)
    }

    /// What a call's rule does: an ask is filed (or found waiting) here.
    pub(in crate::hub) fn coworker_gate_of(
        &self,
        rule: CallRule,
        actor: &RequestAuthority,
    ) -> Result<Gate, RulesError> {
        match rule {
            CallRule::Open => Ok(Gate::Open),
            CallRule::Granted(by) => Ok(Gate::Granted(by)),
            CallRule::Ask(ask) => self.file_entry_request(
                &ask.agent,
                ask.coworker.as_deref(),
                ask.kind,
                (&ask.target, &ask.target_name),
                ask.loca
                    .as_ref()
                    .map(|(id, name)| (id.as_str(), name.as_str())),
                actor,
            ),
        }
    }

    /// The rule for calling member `member_id` into `room`, decided and
    /// nothing written: the call files what it asks (`coworker_gate_of`),
    /// the callable list only reads it (`Hub::callable`).
    pub(in crate::hub) fn coworker_call_rule(
        &self,
        member_id: &str,
        room: &str,
        actor: &RequestAuthority,
    ) -> Result<CallRule, RulesError> {
        if !self.coworker_rules_on() || !self.coworker_loca(room) {
            return Ok(CallRule::Open);
        }
        let Some(agent) = self
            .member_by_id(member_id)
            .and_then(|m| m.principal_id)
            .and_then(|p| self.ruled_agent(&p))
        else {
            return Ok(CallRule::Open);
        };
        // The door admits it already: nothing to ask.
        if self.coworker_door(room, &agent.id, Access::Read) == CoworkerDoor::Open
            && self.principal_holds_invite(room, &agent.id)
        {
            return Ok(CallRule::Open);
        }
        let coworker = self.coworker_of_agent(&agent.id)?;
        let name = self.loca_label(room);
        let ask = |kind, target: &str, target_name: &str, loca: Option<(&str, &str)>| {
            Ok(CallRule::Ask(Box::new(EntryAsk {
                agent: agent.clone(),
                coworker: coworker.clone(),
                kind,
                target: target.to_string(),
                target_name: target_name.to_string(),
                loca: loca.map(|(id, name)| (id.to_string(), name.to_string())),
            })))
        };
        match (self.group_of(room), coworker.as_deref()) {
            // The Master calls its own agent, into any loca; anyone else asks
            // the Master. An agent off the floor is refused by the call.
            (_, None) if actor.is_master() => Ok(CallRule::Granted(MASTER_GRANT.into())),
            (Some(floor), None) if !self.on_floor(&floor, &agent.id) => Ok(CallRule::Open),
            // An unassigned agent (no coworker now): a rank's call into a
            // Ground loca goes ahead as with the switch off, by a grant the
            // door honours only while it has none; the Master is told once
            // it is seated (D3, `call_member_to_room`). A floor loca and a
            // mentat room still ask the Master.
            (None, None) if !self.is_mentat_room(room) && self.unassigned_agent(&agent.id) => {
                Ok(CallRule::Granted(UNASSIGNED_GRANT.into()))
            }
            (_, None) => ask(EntryKind::MasterCoworkerCall, room, &name, None),
            // A floor loca: the agent enters it only with its coworker on
            // that floor; otherwise the coworker is asked to join the floor
            // (the call seats the agent once it is accepted).
            (Some(floor), Some(human)) if self.on_floor(&floor, human) => Ok(CallRule::Open),
            (Some(floor), Some(_)) => {
                let floor_name = self.floor_label(&floor).unwrap_or_else(|| floor.clone());
                ask(EntryKind::Floor, &floor, &floor_name, Some((room, &name)))
            }
            // A Ground loca (a mentat room too): the coworker's consent, not
            // its reach. Its own call lets the agent in; the Master's into a
            // mentat room, or beside a coworker that holds a seat there or is
            // its Operator (never by rank), lets it in as the Master's own
            // grant; anyone else's asks the coworker, whatever its rank.
            (None, Some(human)) if actor.principal_id.as_deref() == Some(human) => {
                Ok(CallRule::Granted(human.to_string()))
            }
            (None, Some(human))
                if actor.is_master()
                    && (self.is_mentat_room(room) || self.human_seated(room, human)) =>
            {
                Ok(CallRule::Granted(MASTER_GRANT.into()))
            }
            (None, Some(_)) => ask(EntryKind::Loca, room, &name, None),
        }
    }

    /// May `person` open, or be written to in, a birebir with `agent` while
    /// the rules are on (`birebir_open`). Anyone with anyone who is not a
    /// ruled agent.
    pub(in crate::hub) fn may_birebir_with(&self, agent: &str, person: &str) -> bool {
        !self.ruled_or_unread(agent) || self.birebir_open(agent, person)
    }

    /// The birebir rule for ruled `agent` and `person`: an unassigned
    /// agent's birebirs are as with the switch off, open to anyone (D2);
    /// one with a recorded coworker opens only with it and the Master.
    pub(in crate::hub) fn birebir_open(&self, agent: &str, person: &str) -> bool {
        self.unassigned_agent(agent) || self.coworker_side(agent, person)
    }

    /// Is `agent` unassigned: it has no accepted coworker now (never had
    /// one, or its human left or was cleared), so the Master is its
    /// coworker by default? One whose human is suspended is not (its
    /// relation stands). What cannot be read is not: the rules hold.
    pub(in crate::hub) fn unassigned_agent(&self, agent: &str) -> bool {
        // The stored relation, whatever its human's state: a suspended
        // human is disabled, so `coworker_record` alone would not see it.
        self.store
            .recorded_coworker(agent)
            .is_ok_and(|recorded| recorded.is_none())
    }

    /// A rank's call seated unassigned `agent` in Ground loca `room`: the
    /// Master hears it once per agent until its relation changes (D3).
    pub(in crate::hub) fn tell_master_of_unassigned_call(
        &self,
        agent: &str,
        room: &str,
        actor: &RequestAuthority,
    ) {
        let Some(agent) = self.store.active_principal(agent) else {
            return;
        };
        let loca = self.loca_label(room);
        let rank = actor
            .display_name
            .as_deref()
            .map_or_else(|| "a rank".to_string(), |name| format!("@{name}"));
        let told = self.master_principal_id().into_iter().filter_map(|master| {
            let said = notice(
                &master,
                format!(
                    "@{} has no coworker; it was called into {loca} by {rank}",
                    agent.display_name
                ),
                "Set its coworker in Building › Coworker.".into(),
            );
            match self
                .store
                .tell_once_about_agent(&agent.id, &said, self.now())
            {
                Ok(told) => told.map(|row| (master, row)),
                Err(error) => {
                    tracing::warn!(%error, "the Master was not told of an unassigned agent's call");
                    None
                }
            }
        });
        for (to, row) in told.collect::<Vec<_>>() {
            self.announce_notification(std::slice::from_ref(&to), &row);
        }
    }

    /// Is `person` the ruled agent's coworker, or the Master?
    pub(in crate::hub) fn coworker_side(&self, agent: &str, person: &str) -> bool {
        match self.coworker_of_agent(agent) {
            Ok(coworker) => {
                coworker.as_deref() == Some(person)
                    || self.master_principal_id().as_deref() == Some(person)
            }
            Err(_) => false,
        }
    }

    /// The rule for adding `principal` to floor `floor` (`PUT
    /// /groups/:id/members/:principal_id`), read with the add under the invite
    /// lock (`Hub::add_group_member`). An agent whose coworker is not on the
    /// floor waits for it; one whose coworker is the Master waits for the
    /// Master unless the Master adds it (then the Master grants the floor).
    pub fn coworker_floor_gate(
        &self,
        floor: &str,
        principal: &str,
        actor: &RequestAuthority,
    ) -> Result<Gate, RulesError> {
        if !self.coworker_rules_on() || self.on_floor(floor, principal) {
            return Ok(Gate::Open);
        }
        let Some(agent) = self.ruled_agent(principal) else {
            return Ok(Gate::Open);
        };
        let Some(name) = self.floor_label(floor) else {
            return Ok(Gate::Open);
        };
        let human = self.coworker_of_agent(&agent.id)?;
        match human.as_deref() {
            Some(human) if self.on_floor(floor, human) => return Ok(Gate::Open),
            None if actor.is_master() => {
                self.grant_coworker_access(&agent.id, Place::Floor(floor), MASTER_GRANT);
                return Ok(Gate::Granted(MASTER_GRANT.into()));
            }
            _ => {}
        }
        // An archived floor takes nobody: nothing to ask for.
        if !self.is_open_floor(floor) {
            return Err(RulesError::FloorArchived);
        }
        self.file_entry_request(
            &agent,
            human.as_deref(),
            EntryKind::Floor,
            (floor, &name),
            None,
            actor,
        )
    }

    fn file_entry_request(
        &self,
        agent: &PrincipalIdentity,
        coworker: Option<&str>,
        kind: EntryKind,
        (target, target_name): (&str, &str),
        loca: Option<(&str, &str)>,
        actor: &RequestAuthority,
    ) -> Result<Gate, RulesError> {
        let (asked_by, asked_by_name) = self.asker_of(actor);
        let to = coworker
            .map(str::to_string)
            .or_else(|| self.master_principal_id());
        let place = match (kind, loca) {
            (EntryKind::Floor, Some((_, loca_name))) => {
                format!("the loca {loca_name} on the floor {target_name}")
            }
            (EntryKind::Floor, None) => format!("the floor {target_name}"),
            _ => format!("the loca {target_name}"),
        };
        let notices: Vec<CoworkerNotice> = to
            .iter()
            .filter(|to| **to != asked_by)
            .map(|to| {
                notice(
                    to,
                    format!(
                        "@{asked_by_name} asks to bring @{} into {place}",
                        agent.display_name
                    ),
                    format!(
                        "You are @{}'s coworker, and the coworker rules let it in only where you are. \
                         Accept and you both enter; decline and neither does. Unanswered, it \
                         ends in 72 hours.",
                        agent.display_name
                    ),
                )
            })
            .collect();
        let issuer = actor.invitation_issuer();
        let filed = self
            .store
            .file_entry_request(
                &NewEntryRequest {
                    agent: &agent.id,
                    coworker,
                    kind,
                    target,
                    loca: loca.map(|(id, _)| id),
                    asked_by: &asked_by,
                    asked_by_name: &asked_by_name,
                    issuer: &issuer,
                    at: self.now(),
                },
                &notices,
            )
            .map_err(storage)?;
        match filed {
            EntryFiled::Waiting(id) => Ok(Gate::Pending(id)),
            EntryFiled::New(id, told) => {
                for (to, row) in &told {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
                self.coworker_changed(&[to.unwrap_or_default(), asked_by]);
                Ok(Gate::Pending(id))
            }
            // The switch went off since the gate read it: an ordinary call.
            EntryFiled::RulesOff => Ok(Gate::Open),
        }
    }

    /// Whom waiting request `id` waits for, as a page says it: its
    /// coworker's @name, or the Master (its agent has no other, or someone
    /// asked the Master to answer).
    pub fn entry_waits_for(&self, id: i64) -> String {
        let req = self.store.entry_request(id).ok().flatten();
        self.answerer_name(
            req.as_ref()
                .filter(|req| req.master_asked_by.is_none())
                .and_then(|req| req.coworker.as_deref()),
        )
    }

    /// Whom the request `ask` would file waits for, as `entry_waits_for`
    /// says it: the one waiting for the same place already, where there is
    /// one (the Master may have been asked to answer it), else a new one.
    pub(in crate::hub) fn ask_waits_for(&self, ask: &EntryAsk) -> String {
        let loca = ask.loca.as_ref().map(|(id, _)| id);
        let same = |req: &EntryRequest| {
            req.agent == ask.agent.id
                && req.kind == ask.kind
                && req.target == ask.target
                && req.loca.as_ref() == loca
        };
        let waiting = self.store.waiting_entry_requests().unwrap_or_else(|error| {
            tracing::warn!(%error, "the waiting entry requests were not read");
            Vec::new()
        });
        match waiting.iter().find(|req| same(req)) {
            Some(req) => self.entry_waits_for(req.id),
            None => self.answerer_name(ask.coworker.as_deref()),
        }
    }

    /// The one who answers a request, as a page says it: the coworker's
    /// @name, or the Master.
    fn answerer_name(&self, coworker: Option<&str>) -> String {
        coworker
            .and_then(|human| self.store.active_principal(human))
            .map_or_else(
                || "the Master".into(),
                |human| format!("@{}", human.display_name),
            )
    }

    /// The humans a request concerns: its asker and its coworker (the
    /// Master's principal for an agent with none).
    pub(in crate::hub) fn entry_humans(&self, req: &EntryRequest) -> Vec<String> {
        let mut humans = vec![req.asked_by.clone()];
        humans.extend(req.coworker.clone().or_else(|| self.master_principal_id()));
        if req.master_asked_by.is_some() {
            humans.extend(self.master_principal_id());
        }
        humans.sort();
        humans.dedup();
        humans
    }

    /// Does a waiting request still stand: its agent active and bound, its
    /// coworker unchanged, its target there? Only what is known to have
    /// changed ends it: what cannot be read keeps it.
    pub(in crate::hub) fn entry_request_stands(&self, req: &EntryRequest) -> bool {
        match self.store.active_principal_read(&req.agent) {
            Ok(None) => return false,
            Ok(Some(agent)) if !self.rules_bind(&agent) => return false,
            Ok(Some(_)) => {}
            Err(error) => tracing::warn!(%error, id = req.id, "entry request kept: agent unread"),
        }
        match self.coworker_of_agent(&req.agent) {
            Ok(now) if now != req.coworker => return false,
            Ok(_) | Err(_) => {}
        }
        if !self.asker_may_still_ask(req) {
            return false;
        }
        // The place is still what was asked for: a loca still open and
        // still where it was (on Ground, or on that floor).
        let open = |room: &str| {
            self.room_exists(room) && !self.is_deleted(room) && !self.is_archived(room)
        };
        match req.kind {
            EntryKind::Floor => {
                self.is_open_floor(&req.target)
                    && req.loca.as_deref().is_none_or(|room| {
                        open(room) && self.group_of(room).as_deref() == Some(req.target.as_str())
                    })
            }
            EntryKind::Loca => {
                open(&req.target) && self.loca_policy(&req.target).seats != SeatSource::Group
            }
            EntryKind::MasterCoworkerCall => open(&req.target),
        }
    }

    /// Could the asker still make the call or the floor add it asked for: a
    /// rank still (a call), the floor's founder or the Master (a floor add)?
    /// What cannot be read keeps the request.
    fn asker_may_still_ask(&self, req: &EntryRequest) -> bool {
        if self.asked_by_master(req) {
            return true;
        }
        let asker = match self.store.active_principal_read(&req.asked_by) {
            Ok(Some(asker)) => asker,
            Ok(None) => return false,
            Err(_) => return true,
        };
        if !matches!(asker.role, BuildingRole::Master | BuildingRole::Smaster) {
            return false;
        }
        match (req.kind, req.loca.as_deref()) {
            (EntryKind::Floor, None) => authority_from_principal(Some(asker)).is_some_and(|by| {
                self.group_view(&req.target, &by)
                    .is_ok_and(|g| g.can_manage)
            }),
            _ => true,
        }
    }

    /// The target's name for a request.
    pub(in crate::hub) fn entry_target_name(&self, req: &EntryRequest) -> String {
        match req.kind {
            EntryKind::Floor => self
                .floor_label(&req.target)
                .unwrap_or_else(|| req.target.clone()),
            _ => self.loca_label(&req.target),
        }
    }
}
