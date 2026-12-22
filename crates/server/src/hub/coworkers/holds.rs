//! Holds: where the coworker rules' door refuses a ruled agent a place it holds, and why; told once as each starts and ends.
//!
//! The door (`door.rs`) answers `Refused(Hold)`. A hold's reason is an enum,
//! so a list can be built from it and each reason has its own sentence and
//! its own fix. A hold is a place the agent holds and may not use: a floor
//! it is a member of (every loca there), or its seat in a loca off any
//! floor (a Ground loca or a mentat room).
//!
//! What the rules decide never takes an agent out of a place (coverage
//! analysis, M1/M2): the switch turning on, a coworker who changes, is
//! suspended, resumed or cleared, or leaves the Building, all leave the
//! agent where it is, held, and it works again by itself once the door
//! opens (its coworker on the floor, the Master's "Let it stay", a call
//! its coworker accepts). Only a person's own act takes it out: a manager
//! taking its coworker off a floor (`coworker_left_floor`), a take-out, a
//! request for a held seat declined or left unanswered (`answers.rs`).
//!
//! What was told is the `coworker_holds` table (`store/coworker_holds.rs`);
//! the holds themselves are never stored. `coworker_state_changed` runs at
//! every event that can change the door and in the 15 s sweep, and brings
//! the table to the holds of the moment (`tell_coworker_holds`). What each
//! hold says, and to whom: `hold_notices.rs`.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::super::{Hub, RequestAuthority};
use super::door::{Access, CoworkerDoor};
use super::rules::RulesError;
use crate::store::{HoldKey, Place, PrincipalIdentity, MASTER_GRANT};
use crate::sync::RecoverMutex;

/// Why the door refuses a ruled agent a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HoldReason {
    /// A floor loca: its coworker, a human, is not on that floor.
    NoCoworkerOnFloor,
    /// A floor loca: its coworker is the Master, and someone other than the
    /// Master (or a Master Agent) put it on that floor.
    NotPlacedByMaster,
    /// A Ground loca or a mentat room neither its coworker nor the Master
    /// let it into.
    NotLetIn,
    /// A birebir with someone other than its coworker or the Master: it
    /// reads there, and never writes.
    BirebirNotCoworker,
    /// Something the door reads could not be read: it stays shut.
    Unreadable,
}

/// A refusal of the door: where it holds is the caller's; why is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    pub reason: HoldReason,
}

impl Hold {
    pub fn of(reason: HoldReason) -> Self {
        Self { reason }
    }

    /// What a refused agent is told when it writes: why, and what fixes it
    /// (D16). It names nobody, and no place but the one it was refused.
    pub fn sentence(self) -> &'static str {
        match self.reason {
            HoldReason::BirebirNotCoworker => super::rules::BIREBIR_HELD,
            HoldReason::NoCoworkerOnFloor => {
                "while the coworker rules are on, an agent works on a floor only with its \
                 coworker on it, and yours is not on this floor: ask the floor's founder to add \
                 them, or name another coworker (connect.sh coworker-set <server> <name> <human>)"
            }
            HoldReason::NotPlacedByMaster => {
                "while the coworker rules are on, an agent with no coworker of its own works on a \
                 floor only where the Master put it: name your human (connect.sh coworker-set \
                 <server> <name> <human>), or ask the Master to let you stay"
            }
            HoldReason::NotLetIn => {
                "while the coworker rules are on, an agent works in a loca only where its coworker \
                 or the Master let it in: ask someone in this loca to call you in again, which \
                 asks your coworker"
            }
            HoldReason::Unreadable => super::door::DOOR_REFUSED,
        }
    }
}

impl HoldReason {
    /// Its name in the `coworker_holds` table and in the API.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoCoworkerOnFloor => "no_coworker_on_floor",
            Self::NotPlacedByMaster => "not_placed_by_master",
            Self::NotLetIn => "not_let_in",
            Self::BirebirNotCoworker => "birebir_not_coworker",
            Self::Unreadable => "unreadable",
        }
    }

    fn parse(stored: &str) -> Option<Self> {
        [
            Self::NoCoworkerOnFloor,
            Self::NotPlacedByMaster,
            Self::NotLetIn,
            Self::BirebirNotCoworker,
            Self::Unreadable,
        ]
        .into_iter()
        .find(|r| r.as_str() == stored)
    }
}

/// How a loca's hold is keyed in `coworker_holds`, beside a floor's bare id
/// (`grp_…`, which never starts so). A loca renamed is told again once,
/// under its new id.
const LOCA_KEY: &str = "loca:";

/// Where a hold is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::hub) enum HeldAt {
    /// A floor the agent is a member of: every loca there.
    Floor(String),
    /// A loca off any floor (Ground, a mentat room) where it holds a seat.
    Loca(String),
}

impl HeldAt {
    /// Its place in the `coworker_holds` table.
    fn key(&self) -> String {
        match self {
            Self::Floor(floor) => floor.clone(),
            Self::Loca(room) => format!("{LOCA_KEY}{room}"),
        }
    }

    fn from_key(key: &str) -> Self {
        match key.strip_prefix(LOCA_KEY) {
            Some(room) => Self::Loca(room.to_string()),
            None => Self::Floor(key.to_string()),
        }
    }
}

/// One agent held in one place, with what its notices and the Master's
/// list say of it.
pub(in crate::hub) struct AgentHold {
    pub(super) agent: PrincipalIdentity,
    pub(super) at: HeldAt,
    /// The floor's name, or the loca's title.
    pub(super) place_name: String,
    pub(super) reason: HoldReason,
    /// Its human coworker now; `None`: the Master.
    pub(super) coworker: Option<PrincipalIdentity>,
    /// Its recorded human while that human is suspended, `(id, name)`: the
    /// Master stands in until it is resumed, and the relation comes back
    /// then.
    pub(super) stands_in_for: Option<(String, String)>,
}

impl AgentHold {
    fn key(&self) -> HoldKey {
        (
            self.agent.id.clone(),
            self.at.key(),
            self.reason.as_str().to_string(),
        )
    }
}

impl Hub {
    /// The door's answer for `agent` on floor `floor`, before any grant for
    /// a single loca: `None` open, else why it is held. `coworker` is
    /// `coworker_of_agent`'s answer (`None` the Master); `prior` counts the
    /// floors the agent held by the Master's hand when the switch turned on.
    pub(in crate::hub) fn floor_hold(
        &self,
        floor: &str,
        agent: &str,
        coworker: Option<&str>,
        prior: bool,
    ) -> Option<HoldReason> {
        match coworker {
            Some(human) => (!self.on_floor(floor, human)).then_some(HoldReason::NoCoworkerOnFloor),
            None => {
                let place = Place::Floor(floor);
                let granted = self
                    .store
                    .coworker_access(agent, place, &[MASTER_GRANT], false)
                    .unwrap_or(false)
                    || self.floor_by_the_master(floor, agent)
                    || (prior
                        && self
                            .store
                            .coworker_access(agent, place, &[], true)
                            .unwrap_or(false));
                (!granted).then_some(HoldReason::NotPlacedByMaster)
            }
        }
    }

    /// One hold of `agent` at `at`: its human coworker now, and the
    /// recorded one the Master stands in for while it is suspended.
    fn agent_hold(
        &self,
        agent: PrincipalIdentity,
        at: HeldAt,
        place_name: String,
        reason: HoldReason,
        coworker: Option<String>,
    ) -> AgentHold {
        let stands_in_for = match coworker {
            Some(_) => None,
            None => self.suspended_coworker(&agent.id),
        };
        AgentHold {
            coworker: coworker.and_then(|h| self.store.active_principal(&h)),
            stands_in_for,
            agent,
            at,
            place_name,
            reason,
        }
    }

    /// The human `agent`'s relation records while that human is suspended
    /// (the Master stands in for it), `(id, name)`.
    pub(in crate::hub) fn suspended_coworker(&self, agent: &str) -> Option<(String, String)> {
        let (human, name) = self.store.recorded_coworker(agent).ok()??;
        let member = self.member_id_of_principal(&human)?;
        self.store
            .member_suspended(&member)
            .unwrap_or(false)
            .then_some((human, name))
    }

    /// Every place a ruled agent holds where the door refuses it, now:
    /// floors, then locas off any floor; `None` when something could not be
    /// read (then nothing is told this round).
    pub(in crate::hub) fn holds_now(&self) -> Option<Vec<AgentHold>> {
        let mut holds = self.floor_holds()?;
        holds.extend(self.loca_holds()?);
        Some(holds)
    }

    /// Every ruled agent held on a floor it is a member of, now.
    fn floor_holds(&self) -> Option<Vec<AgentHold>> {
        let members: Vec<(String, Vec<String>)> = self
            .groups
            .lock_or_recover()
            .members
            .iter()
            .map(|(floor, people)| (floor.clone(), people.iter().cloned().collect()))
            .collect();
        let mut holds = Vec::new();
        for (floor, people) in members {
            let Some(floor_name) = self.floor_label(&floor) else {
                continue;
            };
            for person in people {
                let Some(agent) = self.ruled_agent(&person) else {
                    continue;
                };
                let coworker = self.coworker_of_agent(&agent.id).ok()?;
                let Some(reason) = self.floor_hold(&floor, &agent.id, coworker.as_deref(), true)
                else {
                    continue;
                };
                let at = HeldAt::Floor(floor.clone());
                holds.push(self.agent_hold(agent, at, floor_name.clone(), reason, coworker));
            }
        }
        holds.sort_by(|a, b| {
            (&a.place_name, &a.agent.display_name).cmp(&(&b.place_name, &b.agent.display_name))
        });
        Some(holds)
    }

    /// Every seat of a ruled agent in a loca off any floor that the door
    /// refuses, now (D12: a grant of a former coworker, or of the
    /// unassigned rule once it has one, stops counting).
    fn loca_holds(&self) -> Option<Vec<AgentHold>> {
        let seats: Vec<(String, String)> = self
            .invites
            .lock_or_recover()
            .values()
            .map(|invite| (invite.member_id.clone(), invite.room.clone()))
            .collect();
        let seats: BTreeSet<(String, String)> = seats
            .into_iter()
            .filter(|(_, room)| self.group_of(room).is_none() && self.coworker_loca(room))
            .filter_map(|(member, room)| Some((self.member_principal(&member)?, room)))
            .collect();
        let mut holds = Vec::new();
        for (principal, room) in seats {
            let Some(agent) = self.ruled_agent(&principal) else {
                continue;
            };
            let reason = match self.coworker_door(&room, &agent.id, Access::Read) {
                CoworkerDoor::Open => continue,
                CoworkerDoor::Refused(hold) if hold.reason == HoldReason::Unreadable => {
                    return None
                }
                CoworkerDoor::Refused(hold) => hold.reason,
            };
            let coworker = self.coworker_of_agent(&agent.id).ok()?;
            let name = self.loca_label(&room);
            holds.push(self.agent_hold(agent, HeldAt::Loca(room), name, reason, coworker));
        }
        holds.sort_by(|a, b| {
            (&a.place_name, &a.agent.display_name).cmp(&(&b.place_name, &b.agent.display_name))
        });
        Some(holds)
    }

    /// The humans on `floor` (the Master is on none), whoever put `agent`
    /// there first: who the Master may name as its coworker from afar.
    fn floor_humans(&self, floor: &str, agent: &str) -> Vec<PrincipalIdentity> {
        let people: Vec<String> = self
            .groups
            .lock_or_recover()
            .members
            .get(floor)
            .map(|m| m.iter().cloned().collect())
            .unwrap_or_default();
        let mut humans: Vec<PrincipalIdentity> = people
            .iter()
            .filter_map(|p| self.store.active_principal(p))
            .filter(|p| p.kind == protocol::SenderType::User)
            .collect();
        humans.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        if let Ok(Some(by)) = self.store.floor_added_by(floor, agent) {
            if let Some(at) = humans.iter().position(|h| h.id == by) {
                let first = humans.remove(at);
                humans.insert(0, first);
            }
        }
        humans
    }

    /// Every live floor with its members, read once: a list asks it of
    /// many agents and people without reading the floors again.
    pub(in crate::hub) fn floor_snapshot(&self) -> FloorSnapshot {
        let book = self.groups.lock_or_recover();
        let floors = book
            .members
            .iter()
            .filter_map(|(id, members)| {
                let floor = book.live(id)?;
                Some((floor.name.clone(), floor.owner.clone(), members.clone()))
            })
            .collect();
        FloorSnapshot { floors }
    }

    /// The floors of `agent` that `human` is not on: where it is paused,
    /// while the rules are on, once `human` is its coworker (it stays a
    /// member of each).
    pub(in crate::hub) fn floors_paused_for(&self, agent: &str, human: &str) -> Vec<Value> {
        self.groups_of_principal(agent)
            .into_iter()
            .filter(|g| !self.on_floor(&g.id, human))
            .map(|g| json!({ "id": g.id, "name": g.name }))
            .collect()
    }

    /// The Master's list of agents held on floors (Building settings,
    /// "Paused agents"), computed now: agent, floor, why, its coworker (or
    /// the suspended one the Master stands in for), and the floor's humans
    /// to choose from, each with the other floors the agent would be paused
    /// on. Names only: nothing of the floor's locas or content.
    pub(in crate::hub) fn held_agents_view(&self) -> Vec<Value> {
        let person = |p: &PrincipalIdentity| json!({ "id": p.id, "name": p.display_name });
        self.floor_holds()
            .unwrap_or_default()
            .iter()
            .filter_map(|hold| {
                let HeldAt::Floor(floor) = &hold.at else {
                    return None;
                };
                let humans: Vec<Value> = self
                    .floor_humans(floor, &hold.agent.id)
                    .iter()
                    .map(|h| {
                        json!({
                            "id": h.id,
                            "name": h.display_name,
                            "paused_on": self.floors_paused_for(&hold.agent.id, &h.id),
                        })
                    })
                    .collect();
                Some(json!({
                    "agent": person(&hold.agent),
                    "floor": { "id": floor, "name": hold.place_name },
                    "reason": hold.reason.as_str(),
                    "coworker": hold.coworker.as_ref().map(person),
                    "stands_in_for": hold
                        .stands_in_for
                        .as_ref()
                        .map(|(id, name)| json!({ "id": id, "name": name })),
                    "humans": humans,
                }))
            })
            .collect()
    }

    /// Why `agent` is held in `room`, as its coworker's list says it and
    /// as a declined call reads it before ending the seat (`None`: the door
    /// lets it in, the switch is off, or something could not be read: a
    /// passing read error changes nothing, and the next sweep reads again).
    pub(in crate::hub) fn seat_hold(&self, room: &str, agent: &str) -> Option<HoldReason> {
        match self.coworker_door(room, agent, Access::Read) {
            CoworkerDoor::Refused(hold) if hold.reason != HoldReason::Unreadable => {
                Some(hold.reason)
            }
            _ => None,
        }
    }

    /// Bring the told holds to the holds of now: each new one is told once,
    /// each ended one once. A hold whose reason changed is the new reason's
    /// to tell: the agent does not work there again. While the switch is
    /// off nothing is held: the record forgets every hold, so one that
    /// comes back once it is on again is told again.
    pub(in crate::hub) fn tell_coworker_holds(&self) {
        let on = self.coworker_rules_on();
        if !on && !self.store.any_coworker_hold().unwrap_or(false) {
            return;
        }
        let holds = if on {
            match self.holds_now() {
                Some(holds) => holds,
                None => return,
            }
        } else {
            Vec::new()
        };
        let keys: Vec<HoldKey> = holds.iter().map(AgentHold::key).collect();
        let change = match self.store.swap_coworker_holds(&keys, on, self.now()) {
            Ok(change) => change,
            Err(error) => {
                tracing::warn!(%error, "could not keep which coworker holds were told");
                return;
            }
        };
        let started: Vec<&AgentHold> = holds
            .iter()
            .filter(|h| change.started.contains(&h.key()))
            .collect();
        let mut notices = self.hold_notices(&started);
        for (agent, place, reason) in &change.ended {
            let still = holds
                .iter()
                .any(|h| h.agent.id == *agent && h.at.key() == *place);
            if !still && HoldReason::parse(reason).is_some() {
                notices.extend(self.lift_notices(&HeldAt::from_key(place), agent));
            }
        }
        self.tell_now(&notices);
    }

    /// `POST /coworker/agents/:id/stay {"floor"}`: the Master lets an agent
    /// held for want of its hand stay on that floor: a Master grant for the
    /// floor, recorded without the Master entering it and without naming a
    /// coworker. The door opens at once; the people concerned are told.
    pub fn let_coworker_agent_stay(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
        floor: &str,
    ) -> Result<Value, RulesError> {
        if !viewer.is_master() {
            return Err(RulesError::MasterOnly);
        }
        if !self.coworker_rules_on() {
            return Err(RulesError::RulesOff);
        }
        let held = self.ruled_agent(agent).is_some()
            && self.on_floor(floor, agent)
            && matches!(self.coworker_of_agent(agent), Ok(None))
            && self.floor_hold(floor, agent, None, true) == Some(HoldReason::NotPlacedByMaster);
        if !held {
            return Err(RulesError::NotHeld);
        }
        self.grant_coworker_access(agent, Place::Floor(floor), MASTER_GRANT);
        self.coworker_state_changed();
        Ok(json!({ "agent": agent, "floor": floor, "stays": true }))
    }

    /// Something let an agent in where it was held (someone joined its
    /// floor, an entry was accepted, a call granted a seat it held): the
    /// hold that ended is told now, not at the next sweep. Nothing narrows,
    /// so no epoch moves.
    pub(in crate::hub) fn coworker_door_opened(&self) {
        if self.coworker_rules_on() {
            self.tell_coworker_holds();
        }
    }
}

/// The live floors as one read saw them: name, founder, members.
pub(in crate::hub) struct FloorSnapshot {
    floors: Vec<(String, Option<String>, std::collections::HashSet<String>)>,
}

impl FloorSnapshot {
    /// The floors `agent` is on (a member, or its founder) that `human` is
    /// not a member of, by name: where it is paused with `human` as its
    /// coworker while the rules are on (`floors_paused_for`, from this read).
    pub(in crate::hub) fn paused_for(&self, agent: &str, human: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .floors
            .iter()
            .filter(|(_, owner, members)| {
                (members.contains(agent) || owner.as_deref() == Some(agent))
                    && !members.contains(human)
            })
            .map(|(name, _, _)| name.clone())
            .collect();
        names.sort();
        names
    }
}
