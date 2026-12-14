//! Holds: where the coworker rules' door refuses a ruled agent and why, computed each time; told once as one starts and ends.
//!
//! The door (`door.rs`) answers `Refused(Hold)`. A hold's reason is an enum,
//! so a list can be built from it and each reason has its own sentence and
//! its own fix. This first step covers floors (coverage analysis, M1/M2,
//! variant A): an agent already on a floor without its coworker when the
//! switch turns on is held there, not refused at the switch. It keeps its
//! membership and works again by itself once the door opens: a coworker on
//! that floor, or the Master's "Let it stay" (a Master grant for the floor).
//!
//! What was told is the `coworker_holds` table (`store/coworker_holds.rs`);
//! the holds themselves are never stored. `coworker_state_changed` runs at
//! every event that can change the door and in the 15 s sweep, and brings
//! the table to the holds of the moment (`tell_coworker_holds`).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::super::{Hub, RequestAuthority};
use super::rules::RulesError;
use super::{notice, CoworkerNotice};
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

    /// What a refused agent is told: nothing the ordinary door would not say.
    pub fn sentence(self) -> &'static str {
        match self.reason {
            HoldReason::BirebirNotCoworker => super::rules::BIREBIR_HELD,
            _ => super::door::DOOR_REFUSED,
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

/// One agent held on one floor, with what the notices and the Master's
/// list say of it.
struct FloorHold {
    agent: PrincipalIdentity,
    floor: String,
    floor_name: String,
    reason: HoldReason,
    coworker: Option<PrincipalIdentity>,
}

impl FloorHold {
    /// Why it is held, said of the agent in the third person.
    fn why(&self) -> String {
        let agent = &self.agent.display_name;
        match (self.reason, &self.coworker) {
            (HoldReason::NoCoworkerOnFloor, Some(h)) => format!(
                "@{agent}'s coworker @{} is not on this floor",
                h.display_name
            ),
            _ => format!(
                "@{agent} has no coworker recorded, and someone other than the Master put it here"
            ),
        }
    }

    /// How it is fixed, without the Master entering the floor.
    fn fix(&self) -> String {
        let agent = &self.agent.display_name;
        match (self.reason, &self.coworker) {
            (HoldReason::NoCoworkerOnFloor, Some(h)) => format!(
                "@{} joins this floor; or the Master sets another coworker for @{agent}",
                h.display_name
            ),
            _ => format!(
                "the agent names its human (connect.sh coworker-set <server> {agent} <human>), \
                 the human accepts and the Master approves; or the Master sets its coworker, or \
                 lets it stay"
            ),
        }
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

    /// Every ruled agent held on a floor it is a member of, now; `None`
    /// when something could not be read (then nothing is told this round).
    fn floor_holds(&self) -> Option<Vec<FloorHold>> {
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
                holds.push(FloorHold {
                    coworker: coworker.and_then(|h| self.store.active_principal(&h)),
                    agent,
                    floor: floor.clone(),
                    floor_name: floor_name.clone(),
                    reason,
                });
            }
        }
        holds.sort_by(|a, b| {
            (&a.floor_name, &a.agent.display_name).cmp(&(&b.floor_name, &b.agent.display_name))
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

    /// The floors of `agent` that `human` is not on: what it leaves, while
    /// the rules are on, once `human` is its coworker (`floors_follow_coworker`).
    fn floors_left_for(&self, agent: &str, human: &str) -> Vec<Value> {
        self.groups_of_principal(agent)
            .into_iter()
            .filter(|g| !self.on_floor(&g.id, human))
            .map(|g| json!({ "id": g.id, "name": g.name }))
            .collect()
    }

    /// The Master's list of held agents (Building settings, "Paused
    /// agents"), computed now: agent, floor, why, its coworker, and the
    /// floor's humans to choose from, each with the floors the agent would
    /// leave. Names only: nothing of the floor's locas or content.
    pub(in crate::hub) fn held_agents_view(&self) -> Vec<Value> {
        let person = |p: &PrincipalIdentity| json!({ "id": p.id, "name": p.display_name });
        self.floor_holds()
            .unwrap_or_default()
            .iter()
            .map(|hold| {
                let humans: Vec<Value> = self
                    .floor_humans(&hold.floor, &hold.agent.id)
                    .iter()
                    .map(|h| {
                        json!({
                            "id": h.id,
                            "name": h.display_name,
                            "leaves": self.floors_left_for(&hold.agent.id, &h.id),
                        })
                    })
                    .collect();
                json!({
                    "agent": person(&hold.agent),
                    "floor": { "id": hold.floor, "name": hold.floor_name },
                    "reason": hold.reason.as_str(),
                    "coworker": hold.coworker.as_ref().map(person),
                    "humans": humans,
                })
            })
            .collect()
    }

    /// Bring the told holds to the holds of now: each new one is told once,
    /// each ended one once. While the switch is off nothing is held or told;
    /// the record only forgets what is no longer held.
    pub(in crate::hub) fn tell_coworker_holds(&self) {
        let on = self.coworker_rules_on();
        if !on && !self.store.any_coworker_hold().unwrap_or(false) {
            return;
        }
        let Some(holds) = self.floor_holds() else {
            return;
        };
        let keys: Vec<HoldKey> = holds
            .iter()
            .map(|h| {
                (
                    h.agent.id.clone(),
                    h.floor.clone(),
                    h.reason.as_str().to_string(),
                )
            })
            .collect();
        let change = match self.store.swap_coworker_holds(&keys, on, self.now()) {
            Ok(change) => change,
            Err(error) => {
                tracing::warn!(%error, "could not keep which coworker holds were told");
                return;
            }
        };
        let started: Vec<&FloorHold> = holds
            .iter()
            .filter(|h| {
                change
                    .started
                    .iter()
                    .any(|(a, f, r)| *a == h.agent.id && *f == h.floor && r == h.reason.as_str())
            })
            .collect();
        let mut notices = self.hold_notices(&started);
        for (agent, floor, reason) in &change.ended {
            if HoldReason::parse(reason).is_some() {
                notices.extend(self.lift_notices(floor, agent));
            }
        }
        self.tell_now(&notices);
    }

    /// A hold that starts: the floor's founder, each agent (with its kit's
    /// command), its human coworker, and the Master once for them all.
    fn hold_notices(&self, started: &[&FloorHold]) -> Vec<CoworkerNotice> {
        let mut notices = Vec::new();
        let mut by_floor: BTreeMap<&str, Vec<&FloorHold>> = BTreeMap::new();
        for hold in started {
            by_floor.entry(hold.floor.as_str()).or_default().push(hold);
        }
        for (floor, holds) in &by_floor {
            let floor_name = &holds[0].floor_name;
            let title = match holds.as_slice() {
                [one] => format!(
                    "@{} is paused on the floor {floor_name}",
                    one.agent.display_name
                ),
                many => format!("{} agents are paused on the floor {floor_name}", many.len()),
            };
            let lines: Vec<String> = holds
                .iter()
                .map(|h| format!("{}. To fix it: {}.", h.why(), h.fix()))
                .collect();
            let body = format!(
                "Coworker rules are on. On the floor {floor_name}, these agents neither read nor \
                 write until they have their coworker here. {}",
                lines.join(" ")
            );
            if let Some(owner) = self.floor_owner(floor) {
                notices.push(notice(&owner, title.clone(), body));
            }
            for hold in holds {
                notices.push(notice(
                    &hold.agent.id,
                    format!("You are paused on the floor {floor_name}"),
                    format!(
                        "Coworker rules are on. {}. To fix it: {}.",
                        hold.why(),
                        hold.fix()
                    ),
                ));
                if let Some(human) = &hold.coworker {
                    notices.push(notice(
                        &human.id,
                        format!(
                            "@{} is paused on the floor {floor_name}",
                            hold.agent.display_name
                        ),
                        format!(
                            "Coworker rules are on. You are @{}'s coworker and not on this \
                             floor, so it neither reads nor writes there. Ask the floor's \
                             founder to add you, or the Master sets another coworker.",
                            hold.agent.display_name
                        ),
                    ));
                }
            }
        }
        if let (Some(master), false) = (self.master_principal_id(), started.is_empty()) {
            let title = match started {
                [one] => format!(
                    "@{} is paused on the floor {}",
                    one.agent.display_name, one.floor_name
                ),
                many => format!("{} agents are paused on floors", many.len()),
            };
            let listed: Vec<String> = started
                .iter()
                .map(|h| {
                    format!(
                        "@{} on {} ({})",
                        h.agent.display_name,
                        h.floor_name,
                        h.why()
                    )
                })
                .collect();
            let body = format!(
                "Coworker rules are on. Paused until they have their coworker on the floor: {}. \
                 Set a coworker, or let one stay, in Building settings under Coworker rules; \
                 nobody needs to enter the floor.",
                listed.join("; ")
            );
            notices.push(notice(&master, title, body));
        }
        notices
    }

    /// A hold that ended while the agent is still on the floor: the agent,
    /// its coworker and the floor's founder are told.
    fn lift_notices(&self, floor: &str, agent: &str) -> Vec<CoworkerNotice> {
        if !self.on_floor(floor, agent) {
            return Vec::new();
        }
        let (Some(floor_name), Some(identity)) = (self.floor_label(floor), self.ruled_agent(agent))
        else {
            return Vec::new();
        };
        let title = format!(
            "@{} works on the floor {floor_name} again",
            identity.display_name
        );
        let body = "It has its coworker on this floor now, or the Master let it stay: it reads \
                    and writes there again.";
        let mut to = vec![agent.to_string()];
        to.extend(self.coworker_of_agent(agent).ok().flatten());
        to.extend(self.floor_owner(floor));
        to.sort();
        to.dedup();
        to.iter()
            .map(|t| notice(t, title.clone(), body.into()))
            .collect()
    }

    /// The floor's founder while it owns the floor (`None` for a floor the
    /// Master owns: the Master hears of it in its own notice).
    fn floor_owner(&self, floor: &str) -> Option<String> {
        self.groups
            .lock_or_recover()
            .live(floor)
            .and_then(|g| g.owner.clone())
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

    /// Someone joined a floor: a human there may end a hold.
    pub(in crate::hub) fn coworker_floor_added(&self) {
        if self.coworker_rules_on() {
            self.tell_coworker_holds();
        }
    }
}
