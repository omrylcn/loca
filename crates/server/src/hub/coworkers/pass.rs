//! The coworker pass and a person's agents: where each sits, whether the coworker is there, and the entry requests that wait.
//!
//! The pass (PRINCIPLES "Coworker"): while the switch is on, an agent's
//! coworker may take a visible seat in every loca where the agent sits,
//! and may take the agent out of one. A pass seat is an ordinary invite in
//! the coworker's own name, recorded in `coworker_pass_seats` so that the
//! switch going off ends exactly those. Capacity holds for it like for any
//! seat, and a floor loca still needs the coworker on its floor. A birebir
//! is never the pass's. A mentat room is listed and its seat may be ended
//! (the final review's decision), but the pass never joins one: seating a
//! person there is its founder's or the Master's decision (`pass_loca`).

use serde_json::{json, Value};

use crate::sync::RecoverMutex;

use super::super::{EnterDecision, Hub, RequestAuthority, SeatSource, SenderType};
use super::holds::HoldReason;
use super::rules::{storage, RulesError};
use crate::store::{EntryRequest, PrincipalIdentity};

/// Where a coworker takes its agent out: a loca by its id, or a seat it may
/// not be told the name of, by the handle the agents list gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassPlace {
    Loca(String),
    Seat(String),
}

/// What a pass join did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassJoin {
    /// A new seat by the pass.
    Seated,
    /// The coworker is already in that loca (a seat, its Operator, a rank).
    Already,
}

impl Hub {
    /// The signed-in person behind a request, refusing an agent.
    fn pass_viewer(viewer: &RequestAuthority) -> Result<(), RulesError> {
        if viewer.principal_id.is_none() && !viewer.is_master() {
            return Err(RulesError::Unauthenticated);
        }
        if viewer.kind == Some(SenderType::Agent) {
            return Err(RulesError::HumansOnly);
        }
        Ok(())
    }

    /// The agents whose accepted coworker is `viewer`. The Master's agents
    /// with no other coworker are listed apart (`unclaimed_agents`). The
    /// caretaker and Master Agents are not listed: the rules do not bind them.
    fn agents_of_viewer(
        &self,
        viewer: &RequestAuthority,
    ) -> Result<Vec<PrincipalIdentity>, RulesError> {
        let Some(me) = viewer.principal_id.as_deref() else {
            return Ok(Vec::new());
        };
        let ids = self.store.agents_of_coworker(me).map_err(storage)?;
        Ok(ids
            .iter()
            .filter_map(|(id, _, _)| self.ruled_agent(id))
            .collect())
    }

    /// The agents with no coworker but the Master (a suspended human's
    /// too), the rules binding them.
    pub(in crate::hub) fn unclaimed_agents(&self) -> Result<Vec<PrincipalIdentity>, RulesError> {
        let ids = self.store.agents_with_no_coworker().map_err(storage)?;
        Ok(ids
            .iter()
            .filter_map(|(id, _, _)| self.ruled_agent(id))
            .collect())
    }

    /// Is `viewer` the coworker of `agent`? `Some(coworker)` (`None` inside
    /// for the Master) when it is.
    fn coworker_for_pass(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
    ) -> Result<Option<Option<String>>, RulesError> {
        if self.ruled_agent(agent).is_none() {
            return Ok(None);
        }
        let coworker = self.coworker_of_agent(agent)?;
        let mine = match coworker.as_deref() {
            Some(human) => viewer.principal_id.as_deref() == Some(human),
            None => viewer.is_master(),
        };
        Ok(mine.then_some(coworker))
    }

    /// The locas the rules reach where `agent` holds a seat (a live
    /// invite), never its birebirs nor a deleted loca (its invites stay in
    /// the record); a mentat room only while the switch is on (off, the list
    /// is as it was before it).
    fn seats_of_principal(&self, agent: &str) -> Vec<String> {
        let rules_on = self.coworker_rules_on();
        let mut rooms: Vec<String> = self
            .invites_of_principal(agent)
            .into_iter()
            .map(|invite| invite.room)
            .filter(|room| !self.is_deleted(room))
            .filter(|room| {
                if rules_on {
                    self.coworker_loca(room)
                } else {
                    self.pass_loca(room)
                }
            })
            .collect();
        rooms.sort();
        rooms.dedup();
        rooms
    }

    /// Is `principal` connected in `room` right now?
    fn connected_in(&self, room: &str, principal: &str) -> bool {
        let rooms = self.rooms.lock_or_recover();
        rooms.get(room).is_some_and(|r| {
            r.seat_principals.iter().any(|(seat, p)| {
                p == principal
                    && r.members
                        .get(seat)
                        .is_some_and(|(_, _, sockets)| !sockets.is_empty())
            })
        })
    }

    /// Is the agent online: on its Lobby line or in a loca, and its runtime
    /// not gone quiet (`roster.rs`), so this says what its seats say.
    fn agent_online(&self, agent: &str) -> bool {
        let member = self
            .members
            .lock_or_recover()
            .values()
            .find(|m| m.principal_id.as_deref() == Some(agent))
            .map(|m| (m.id.clone(), m.name.clone()));
        if member
            .as_ref()
            .is_some_and(|(_, name)| self.runtime_stale(name))
        {
            return false;
        }
        if member.is_some_and(|(id, _)| self.lobby_is_online(&id)) {
            return true;
        }
        let rooms: Vec<String> = self.rooms.lock_or_recover().keys().cloned().collect();
        rooms.iter().any(|room| self.connected_in(room, agent))
    }

    /// May `coworker` (`None`: the Master) be told that `agent` sits in
    /// `room`, by name: it enters that loca now (a seat, its Operator, a
    /// rank, its floor), or, with the switch on, a Ground loca its pass
    /// opens because it or the Master let the agent in (review 4, L2).
    /// Otherwise the seat is shown unnamed and the pass answers for it as
    /// for a loca the agent is not in.
    pub(in crate::hub) fn seat_named(
        &self,
        room: &str,
        agent: &str,
        coworker: Option<&str>,
        rules_on: bool,
    ) -> bool {
        let Some(human) = coworker else {
            return true;
        };
        match self.person_door(room, human) {
            EnterDecision::Allowed => true,
            // Banned from the loca, it cannot enter it: not told of it.
            EnterDecision::Banned => false,
            EnterDecision::Denied => {
                rules_on && self.group_of(room).is_none() && self.pass_grant(agent, room, human)
            }
        }
    }

    /// What the pass opens for coworker `human` in Ground loca `room`: its
    /// own grant, or the Master's given since it became `agent`'s coworker
    /// (round 8, MEDIUM-1). An earlier Master's grant keeps the agent there
    /// (the door), but is no consent of this coworker.
    fn pass_grant(&self, agent: &str, room: &str, human: &str) -> bool {
        let since = match self.store.coworker_record(agent) {
            Ok(record) => record
                .accepted
                .filter(|row| row.human_principal == human)
                .map(|row| row.decided_at.unwrap_or(row.asked_at)),
            Err(_) => None,
        };
        since.is_some_and(|since| {
            self.store
                .pass_grant(agent, room, human, since)
                .unwrap_or(false)
        })
    }

    /// The handle of `agent`'s seat in `room`, for its coworker to take it
    /// out of a loca it may not be told the name of. Keyed with the
    /// Building's admin key (the rules are never on without one), so it
    /// names no loca and cannot be guessed from one.
    pub(in crate::hub) fn seat_handle(&self, agent: &str, room: &str) -> String {
        crate::store::hashed_id(
            "seat_",
            &format!(
                "{}\u{0}coworker-seat\u{0}{agent}\u{0}{room}",
                self.admin_token
            ),
        )
    }

    /// One seat of an agent as its coworker reads it. While the rules are
    /// on, `held` says why the door refuses it there (`holds.rs`), and such
    /// a seat needs attention whoever its coworker is, the Master too (D12).
    fn seat_view(&self, agent: &str, room: &str, coworker: Option<&str>, rules_on: bool) -> Value {
        let held = rules_on
            .then(|| self.seat_hold(room, agent))
            .flatten()
            .map(HoldReason::as_str);
        if !self.seat_named(room, agent, coworker, rules_on) {
            return json!({
                "loca": null,
                "loca_name": null,
                "floor": null,
                "floor_name": null,
                "coworker_present": false,
                "needs_attention": rules_on && (!self.is_mentat_room(room) || held.is_some()),
                "held": held,
                "hidden": true,
                "seat": rules_on.then(|| self.seat_handle(agent, room)),
            });
        }
        let floor = self.group_of(room);
        let floor_name = floor.as_deref().and_then(|f| self.floor_label(f));
        let present = coworker.is_some_and(|c| self.connected_in(room, c));
        // What the page offers: to open a loca the door lets its reader into
        // (the Master, every one), or to join one only the pass opens. The
        // pass never joins a mentat room.
        let can_open = coworker.is_none_or(|human| self.person_door(room, human).is_allowed());
        let can_join = rules_on && !can_open && self.pass_loca(room);
        // A mentat room never seats the coworker: being apart there is no
        // call to act.
        let away = !can_open && !self.is_mentat_room(room);
        let mut view = json!({
            "loca": room,
            "loca_name": self.loca_label(room),
            "floor": floor,
            "floor_name": floor_name,
            "coworker_present": present,
            "needs_attention": rules_on && (away || held.is_some()),
            "hidden": false,
            "can_open": can_open,
            "can_join": can_join,
        });
        // The pass never joins a mentat room: a page offers no Join. Off,
        // the view is as it was (round 8, LOW-2).
        if rules_on {
            view["mentat"] = self.is_mentat_room(room).into();
            view["held"] = held.into();
        }
        view
    }

    /// One waiting request as `me` reads it.
    fn entry_view(&self, req: &EntryRequest, me: &str, master: bool) -> Value {
        let access = self.entry_access(req, me, master);
        // What its approver may choose for the agent's Outbox there as it
        // accepts (`outbox/entered.rs`).
        let levels = match access.answer {
            true => self.outbox_entry_levels(&req.agent, me),
            false => Vec::new(),
        };
        let agent = self
            .store
            .active_principal(&req.agent)
            .map(|p| p.display_name)
            .unwrap_or_default();
        let asked_by = self
            .store
            .active_principal(&req.asked_by)
            .map(|p| p.display_name)
            .unwrap_or_else(|| req.asked_by_name.clone());
        json!({
            "id": req.id.to_string(),
            "agent": { "id": req.agent, "name": agent },
            "kind": req.kind.as_str(),
            "target": { "id": req.target, "name": self.entry_target_name(req) },
            "loca": req.loca.as_deref().map(|room| json!({ "id": room, "name": self.loca_label(room) })),
            "asked_by": { "id": req.asked_by, "name": asked_by },
            "asked_at": req.asked_at,
            "expires_at": req.expires_at,
            "master_asked": req.master_asked_by.is_some(),
            "can_answer": access.answer,
            "can_ask_master": access.ask_master,
            "can_choose_outbox": !levels.is_empty(),
            "outbox_levels": levels,
        })
    }

    /// `GET /coworker/agents`: the viewer's agents, where each sits, and
    /// the entry requests the viewer answers, asked, or (the Master) was
    /// asked to answer; whatever the switch says. The rest of the tab
    /// (`coworker_tab_extras`): the Master's agents with no coworker and,
    /// with `all`, everyone's; the agents anyone may ask for; the Outbox.
    pub fn coworker_agents(
        &self,
        viewer: &RequestAuthority,
        all: bool,
    ) -> Result<Value, RulesError> {
        Self::pass_viewer(viewer)?;
        let rules_on = self.coworker_rules_on();
        let master = viewer.is_master();
        let me = viewer
            .principal_id
            .clone()
            .or_else(|| {
                master
                    .then(|| self.store.active_master_principal().map(|m| m.id))
                    .flatten()
            })
            .unwrap_or_default();
        let mut agents = Vec::new();
        for agent in self.agents_of_viewer(viewer)? {
            agents.push(self.coworker_agent_view(&agent, rules_on, viewer)?);
        }
        let requests: Vec<Value> = if rules_on {
            self.store
                .waiting_entry_requests()
                .map_err(storage)?
                .iter()
                .filter(|r| self.entry_request_stands(r))
                .filter(|r| self.entry_access(r, &me, master).see)
                .map(|r| self.entry_view(r, &me, master))
                .collect()
        } else {
            Vec::new()
        };
        let mut view = json!({ "rules_on": rules_on, "agents": agents, "requests": requests });
        // The Master's: the accepts and the asks that wait for its approval
        // (D14); an ask waits whatever the switch says.
        if master {
            view["approvals"] = self.coworker_approvals_view().into();
        }
        self.coworker_tab_extras(viewer, &mut view, all)?;
        view["to_choose"] = Self::outbox_to_choose_total(&view).into();
        Ok(view)
    }

    /// One agent as the Coworker tab lists it for `viewer`: where it sits,
    /// whether it is online, and its Outbox as `viewer` may read it.
    pub(in crate::hub) fn coworker_agent_view(
        &self,
        agent: &PrincipalIdentity,
        rules_on: bool,
        viewer: &RequestAuthority,
    ) -> Result<Value, RulesError> {
        let outbox = self
            .agent_outbox_view(&agent.id, viewer.principal_id.as_deref())
            .map_err(|error| {
                tracing::warn!(?error, "an agent's Outbox was not read");
                RulesError::Storage
            })?;
        let coworker = self.coworker_of_agent(&agent.id)?;
        let seats: Vec<Value> = self
            .seats_of_principal(&agent.id)
            .iter()
            .map(|room| self.seat_view(&agent.id, room, coworker.as_deref(), rules_on))
            .collect();
        let mut view = json!({
            "id": agent.id,
            "name": agent.display_name,
            "online": self.agent_online(&agent.id),
            "seats": seats,
            "outbox": outbox,
        });
        // Its approver's count of locas to choose (`outbox/choose.rs`).
        if let Some(n) = self.outbox_to_choose_for(&agent.id, viewer) {
            view["to_choose"] = n.into();
        }
        Ok(view)
    }

    /// `POST /coworker/agents/:agent_id/join {"loca"}`: the coworker takes
    /// a visible seat beside its agent.
    pub fn coworker_pass_join(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
        room: &str,
    ) -> Result<PassJoin, RulesError> {
        Self::pass_viewer(viewer)?;
        if !self.coworker_rules_on() {
            return Err(RulesError::RulesOff);
        }
        let Some(coworker) = self.coworker_for_pass(viewer, agent)? else {
            return Err(RulesError::NotYourAgent);
        };
        if !self.pass_loca(room)
            || !self.principal_holds_invite(room, agent)
            || !self.seat_named(room, agent, coworker.as_deref(), true)
        {
            return Err(RulesError::NotSeated);
        }
        // The Master reaches every loca by rank already.
        let Some(human) = coworker else {
            return Ok(PassJoin::Already);
        };
        // A floor's people enter its locas by the floor: no seat to take.
        if self.loca_policy(room).seats == SeatSource::Group {
            return Ok(PassJoin::Already);
        }
        if self.person_door(room, &human).is_allowed() {
            return Ok(PassJoin::Already);
        }
        // The pass opens only what this coworker, or the Master for it, let
        // the agent into: never a seat held before (prior) or before a change.
        if !self.pass_grant(agent, room, &human) {
            return Err(RulesError::NotPassable);
        }
        self.give_pass_seat(room, agent, &human)?;
        self.coworker_changed(&[human]);
        Ok(PassJoin::Seated)
    }

    /// `POST /coworker/agents/:agent_id/leave {"loca"}`: the coworker takes
    /// its agent out of a loca: the agent's seat there ends.
    pub fn coworker_pass_leave(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
        place: &PassPlace,
    ) -> Result<(), RulesError> {
        Self::pass_viewer(viewer)?;
        if !self.coworker_rules_on() {
            return Err(RulesError::RulesOff);
        }
        let Some(coworker) = self.coworker_for_pass(viewer, agent)? else {
            return Err(RulesError::NotYourAgent);
        };
        // A loca named is one the coworker may be told of; a seat it may
        // not, by the handle the agents list gave it. Either way only a
        // loca the rules reach (a mentat room too), never a birebir.
        let room = match place {
            PassPlace::Loca(room) => Some(room.clone())
                .filter(|room| self.seat_named(room, agent, coworker.as_deref(), true)),
            PassPlace::Seat(handle) => self
                .seats_of_principal(agent)
                .into_iter()
                .find(|room| self.seat_handle(agent, room) == *handle),
        };
        let room = room.filter(|room| self.coworker_loca(room));
        // On a floor its coworker shares the agent enters every loca there:
        // ending its seat would change nothing. Only the floor's manager
        // takes it off the floor.
        if let Some(floor) = room.as_deref().and_then(|room| self.group_of(room)) {
            if self.on_floor(&floor, agent) {
                return Err(RulesError::FloorSeat);
            }
        }
        let held = match room {
            Some(room) => self.invites_of_principal_in(&room, agent),
            None => Vec::new(),
        };
        if held.is_empty() {
            return Err(RulesError::NotSeated);
        }
        for invite in held {
            self.revoke_invite_by_hash(&invite.secret_hash)
                .map_err(storage)?;
        }
        let mut humans: Vec<String> = coworker.into_iter().collect();
        humans.extend(viewer.principal_id.clone());
        self.coworker_changed(&humans);
        self.coworker_state_changed();
        Ok(())
    }
}
