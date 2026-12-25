//! My loca's agents: the person adds an agent with no coworker to their own loca and removes it again.
//!
//! The add rule (`my_loca_addable`): the person, active and not suspended,
//! adds to their own loca an active agent that has no coworker, is neither
//! the caretaker nor a Master Agent, and is not suspended (its principal
//! is then disabled, so it is no active agent). Adding makes no
//! coworker relation: it seats the agent through the one invite path, as a
//! call does, with the invite's issuer saying the person added it
//! (`OwnSeat::Added`); the invite reaches the agent over its Lobby line.
//! The seat lasts while the rule holds (`my_loca_added`, asked by the door
//! and the reconciliation through `sits_in_my_loca`): an agent that finds a
//! coworker elsewhere, or is suspended, or whose person is, leaves. Removing
//! ends that invite as the agent's own leave does, and its socket with it.
//! Nobody but the loca's person adds or removes there; a coworker agent is
//! always there and is not removed here, only handed back
//! (`coworker_hand_back`; ARCHITECTURE AUTH-28).

use protocol::SenderType;
use serde_json::{json, Value};

use crate::hub::outbox::entered::Entry;
use crate::hub::{Hub, InviteError, OwnSeat};
use crate::store::InviteRecord;
use crate::sync::RecoverMutex;

/// Why an add or a remove in a person's own loca was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MyLocaAgentError {
    /// The caller is not an active person who is not suspended: only a
    /// person has a loca of their own.
    NotAPerson,
    /// No active agent has that id (a suspended agent is not active).
    NoSuchAgent,
    /// The caretaker or a Master Agent: never seated in a person's loca.
    BuildingAgent,
    /// The agent has a coworker: only an agent with none is added.
    HasCoworker,
    /// The agent sits there already.
    AlreadyHere,
    /// The person's coworker agent: always there, never removed here.
    Coworker,
    /// The person did not add this agent there.
    NotAdded,
    /// The invite could not be written or ended.
    Storage,
}

/// One agent in a person's loca, as the person's list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyLocaSeat {
    pub principal_id: String,
    pub name: String,
    pub source: OwnSeat,
    /// When the person added it (ms); `None` for a coworker agent.
    pub added_at: Option<u64>,
}

impl Hub {
    /// Is `owner` a person who may have agents in their own loca: active,
    /// a person, not suspended?
    fn my_loca_person(&self, owner: &str) -> bool {
        let person = self
            .store
            .active_principal(owner)
            .is_some_and(|p| p.kind == SenderType::User);
        person
            && !self
                .member_id_of_principal(owner)
                .is_some_and(|member| self.member_suspended(&member))
    }

    /// The add rule: may `owner` add `agent` to their own loca? It does not
    /// ask whether the agent sits there already (`add_agent_to_my_loca` does).
    pub(in crate::hub) fn my_loca_addable(
        &self,
        owner: &str,
        agent: &str,
    ) -> Result<(), MyLocaAgentError> {
        if !self.my_loca_person(owner) {
            return Err(MyLocaAgentError::NotAPerson);
        }
        let Some(principal) = self
            .store
            .active_principal(agent)
            .filter(|p| p.kind == SenderType::Agent)
        else {
            return Err(MyLocaAgentError::NoSuchAgent);
        };
        if !self.rules_bind(&principal) {
            return Err(MyLocaAgentError::BuildingAgent);
        }
        let record = self
            .store
            .coworker_record(agent)
            .map_err(|_| MyLocaAgentError::Storage)?;
        if record.accepted.is_some() {
            return Err(MyLocaAgentError::HasCoworker);
        }
        // A suspended agent's principal is disabled (no active principal
        // above); its membership is asked too, in case that ever differs.
        match self.member_id_of_principal(agent) {
            Some(member) if !self.member_suspended(&member) => Ok(()),
            _ => Err(MyLocaAgentError::NoSuchAgent),
        }
    }

    /// The invite `owner` gave `agent` into their own loca, while the add
    /// rule still allows it; `None` otherwise.
    pub(in crate::hub) fn my_loca_added(&self, owner: &str, agent: &str) -> Option<InviteRecord> {
        let room = Self::my_loca_room_id(owner);
        let invite = self
            .invites_of_principal_in(&room, agent)
            .into_iter()
            .find(|invite| invite.issued_by == OwnSeat::Added.issuer())?;
        self.my_loca_addable(owner, agent).is_ok().then_some(invite)
    }

    /// The agents that sit in `owner`'s loca: the coworker agents the seat
    /// rule seats there, then the ones the person added, oldest first.
    pub(in crate::hub) fn my_loca_agents_seated(&self, owner: &str) -> Vec<MyLocaSeat> {
        let mut seats: Vec<MyLocaSeat> = self
            .store
            .agents_of_coworker(owner)
            .unwrap_or_default()
            .into_iter()
            .filter(|(agent, _, _)| self.my_loca_seat(agent).as_deref() == Some(owner))
            .map(|(agent, name, _)| MyLocaSeat {
                principal_id: agent,
                name,
                source: OwnSeat::Coworker,
                added_at: None,
            })
            .collect();
        let mut added = self.invites_of(&Self::my_loca_room_id(owner));
        added.retain(|invite| invite.issued_by == OwnSeat::Added.issuer());
        for invite in added {
            let Some(agent) = self.member_principal(&invite.member_id) else {
                continue;
            };
            if seats.iter().any(|seat| seat.principal_id == agent)
                || self.my_loca_added(owner, &agent).is_none()
            {
                continue;
            }
            let name = self
                .member_by_id(&invite.member_id)
                .map(|member| member.name)
                .unwrap_or(invite.name);
            seats.push(MyLocaSeat {
                principal_id: agent,
                name,
                source: OwnSeat::Added,
                added_at: Some(invite.issued_at),
            });
        }
        seats
    }

    /// What the person's Agents tab reads (`GET /profile/my-loca/agents`):
    /// the agents in their loca and the agents they may add, each with its
    /// presence. Made now when it is not yet; `None` for anyone but a person.
    pub fn my_loca_agents_view(&self, owner: &str) -> Option<Value> {
        if !self.my_loca_person(owner) {
            return None;
        }
        let room = self.ensure_my_loca(owner)?;
        let residents = self.residents();
        let presence = |name: &str| {
            residents
                .iter()
                .find(|r| r.name == name)
                .map(|r| (r.online && !r.runtime_stale, r.kit_version.clone()))
                .unwrap_or((false, None))
        };
        let seated = self.my_loca_agents_seated(owner);
        let agents: Vec<Value> = seated
            .iter()
            .map(|seat| {
                let (online, _) = presence(&seat.name);
                json!({
                    "principal_id": seat.principal_id,
                    "name": seat.name,
                    "source": match seat.source {
                        OwnSeat::Coworker => "coworker",
                        OwnSeat::Added => "added",
                    },
                    "added_at": seat.added_at,
                    "online": online,
                })
            })
            .collect();
        let mut candidates: Vec<(String, String)> = self
            .members
            .lock_or_recover()
            .values()
            .filter(|member| member.kind == "agent")
            .filter_map(|member| Some((member.principal_id.clone()?, member.name.clone())))
            .collect();
        candidates.sort_by(|a, b| a.1.cmp(&b.1));
        let addable: Vec<Value> = candidates
            .into_iter()
            .filter(|(agent, _)| !seated.iter().any(|seat| &seat.principal_id == agent))
            .filter(|(agent, _)| self.my_loca_addable(owner, agent).is_ok())
            .map(|(agent, name)| {
                let (online, kit_version) = presence(&name);
                json!({
                    "principal_id": agent,
                    "name": name,
                    "online": online,
                    "kit_version": kit_version,
                })
            })
            .collect();
        Some(json!({
            "room": room,
            "agents": agents,
            "addable": addable,
            // Off, the tab itself offers the hand-back of an agent whose
            // coworker the person is: there is no Building › Coworker then.
            "rules_on": self.coworker_rules_on(),
        }))
    }

    /// `owner` adds `agent` to their own loca: the add rule, then the one
    /// invite path, issued as the person's add. The invite reaches the agent
    /// alone, over its Lobby line; the answer says whether it was sent now
    /// or is held for the agent's next Lobby connect.
    pub fn add_agent_to_my_loca(
        &self,
        owner: &str,
        agent: &str,
    ) -> Result<Value, MyLocaAgentError> {
        if !self.my_loca_person(owner) {
            return Err(MyLocaAgentError::NotAPerson);
        }
        if self.sits_in_my_loca(owner, agent) {
            return Err(MyLocaAgentError::AlreadyHere);
        }
        self.my_loca_addable(owner, agent)?;
        let room = self
            .ensure_my_loca(owner)
            .ok_or(MyLocaAgentError::NotAPerson)?;
        let member = self
            .member_id_of_principal(agent)
            .ok_or(MyLocaAgentError::NoSuchAgent)?;
        let entering = self.outbox_entering(Some(agent), Entry::Loca(&room));
        let (invite, _) = self
            .invite_member_to_room_inner(&member, &room, OwnSeat::Added.issuer(), true)
            .map_err(|error| match error {
                InviteError::AlreadyInvited => MyLocaAgentError::AlreadyHere,
                InviteError::MemberNotFound => MyLocaAgentError::NoSuchAgent,
                // The rule changed between its check and the mint.
                InviteError::PrivatePair => MyLocaAgentError::HasCoworker,
                _ => MyLocaAgentError::Storage,
            })?;
        self.outbox_entered(entering);
        Ok(json!({
            "principal_id": agent,
            "name": invite.name,
            "source": "added",
            "added_at": invite.issued_at,
            "delivery": self.invite_delivery(&invite),
        }))
    }

    /// `owner` removes `agent`, which they added, from their own loca: its
    /// invite ends as the agent's own leave ends it, with its sessions and
    /// socket there. A coworker agent is not removed here.
    pub fn remove_agent_from_my_loca(
        &self,
        owner: &str,
        agent: &str,
    ) -> Result<(), MyLocaAgentError> {
        if !self.my_loca_person(owner) {
            return Err(MyLocaAgentError::NotAPerson);
        }
        if self.my_loca_seat(agent).as_deref() == Some(owner) {
            return Err(MyLocaAgentError::Coworker);
        }
        let room = Self::my_loca_room_id(owner);
        let added: Vec<InviteRecord> = self
            .invites_of_principal_in(&room, agent)
            .into_iter()
            .filter(|invite| invite.issued_by == OwnSeat::Added.issuer())
            .collect();
        if added.is_empty() {
            return Err(MyLocaAgentError::NotAdded);
        }
        for invite in added {
            self.revoke_invite_by_hash(&invite.secret_hash)
                .map_err(|_| MyLocaAgentError::Storage)?;
        }
        Ok(())
    }
}
