//! My loca: each person's own loca, where only they and the agents they accepted as coworkers enter.
//!
//! A person's loca is made the first time it is needed: when the person's
//! session reads its profile, or when an agent is first seated there. Its
//! id lies in the reserved `bb-` space and is derived from the person, so
//! no name can take it and no rename moves it. It belongs to no floor and
//! the coworker rules never reach it: its own door (`my_loca_door`) admits
//! the person and the agents the seat rule seats there, nobody by rank. The Master knows it exists
//! (`my_loca_overview`), never what is said in it. A caretaker called there
//! by name answers the call (`hub/attention/care_reply.rs`) and reads
//! nothing else.
//!
//! Who sits there is one rule (`my_loca_seat`): an agent whose request the
//! person accepted. A relation the Master recorded seats nobody, and a
//! caretaker or a Master Agent never sits there. The agents follow that rule
//! (`reconcile_my_locas`, run at every coworker change and by the sweep): a
//! seated agent holds an invite here, delivered over its Lobby line like a
//! call; one the rule no longer seats loses it, and its socket with it. The
//! door asks the rule again at every entry, so an invite alone admits nobody.
//! A newly seated agent reads what was said before it came: the place is the
//! person's, and the person accepted that agent (ARCHITECTURE AUTH-28).

use protocol::SenderType;
use serde_json::{json, Value};

use crate::hub::{EnterDecision, Hub, LocaKind, Room};
use crate::store::MyLoca;
use crate::sync::RecoverMutex;

/// What issues the invite a coworker relation gives an agent into its
/// person's loca (the invite record's `issued_by`).
const ISSUER: &str = "my-loca";

impl Hub {
    /// The door of a person's loca: its person (whose id derives the room),
    /// or an agent holding the invite the seat rule gave it while that rule
    /// still seats it here (`my_loca_seat`). Nobody enters by rank.
    /// `principals` are the identities at the door (session, credential, the
    /// invite's member).
    pub(in crate::hub) fn my_loca_door(&self, room: &str, principals: &[&str]) -> EnterDecision {
        let admitted = principals.iter().any(|p| {
            Self::my_loca_room_id(p) == room
                || (self.principal_holds_invite(room, p)
                    && self
                        .my_loca_seat(p)
                        .is_some_and(|person| Self::my_loca_room_id(&person) == room))
        });
        if admitted {
            EnterDecision::Allowed
        } else {
            EnterDecision::Denied
        }
    }

    /// Make `owner`'s loca when it does not exist yet, and return its id.
    /// Only a person has one.
    pub(in crate::hub) fn ensure_my_loca(&self, owner: &str) -> Option<String> {
        let person = self.store.active_principal(owner)?;
        if person.kind != SenderType::User {
            return None;
        }
        let room = Self::my_loca_room_id(owner);
        if self.room_exists(&room) {
            return Some(room);
        }
        let mut settings = self.default_settings.clone();
        // Nothing leaves it: no care reminders, no live broadcast, no lead
        // or operator; its extensions are a direct message's (Notes).
        settings.care_goal_secs = 0;
        settings.care_task_secs = 0;
        settings.care_silence_secs = 0;
        settings.live = false;
        settings.lead = None;
        settings.operators = Vec::new();
        crate::hub::extensions::fix_dm_extensions(&mut settings);
        let made = self
            .store
            .create_my_loca(
                &MyLoca {
                    room: room.clone(),
                    owner: owner.to_string(),
                    created_at: self.now(),
                },
                &settings,
            )
            .map_err(|error| tracing::warn!(%error, "a person's loca was not made"))
            .ok()?;
        self.rooms
            .lock_or_recover()
            .entry(made.room.clone())
            .or_insert_with(|| Room::with(protocol::ChatMode::Free, settings, 1));
        Some(made.room)
    }

    /// What a person's own session reads of its loca (`GET /profile`,
    /// `my_loca`): the room, and the agents that sit there with them. It is
    /// made now only when `make` (Home asks): a plain profile read changes
    /// nothing. `None` for anyone but a person, and for one not made yet.
    pub fn own_my_loca(&self, owner: &str, make: bool) -> Option<Value> {
        let room = if make {
            self.ensure_my_loca(owner)?
        } else {
            let room = Self::my_loca_room_id(owner);
            (self.loca_kind(&room) == LocaKind::Own).then_some(room)?
        };
        // The agents the seat rule seats here, by name.
        let agents: Vec<String> = self
            .store
            .agents_of_coworker(owner)
            .unwrap_or_default()
            .into_iter()
            .filter(|(agent, _, _)| self.my_loca_seat(agent).as_deref() == Some(owner))
            .map(|(_, name, _)| name)
            .collect();
        Some(json!({ "room": room, "agents": agents }))
    }

    /// Who sits in a person's own loca: the person whose loca `agent` sits
    /// in, if any. The one seat rule; seating, unseating, the door and the
    /// person's list of agents all ask it. An active agent sits in its
    /// person's loca only when the relation is one the person chose: the
    /// agent asked and the person accepted (under the coworker rules the
    /// Master then approved that accept; it stays the person's). A relation
    /// the Master recorded directly (`PUT /people/:id/coworker`) seats
    /// nobody, since no person agreed to it, and neither does a suspended
    /// person. A caretaker and a Master Agent never sit there, whatever
    /// their relation: the coworker rules' own exemption (`ruled_agent`).
    pub(in crate::hub) fn my_loca_seat(&self, agent: &str) -> Option<String> {
        self.ruled_agent(agent)?;
        let person = self.coworker_of_agent(agent).ok().flatten()?;
        let row = self.store.coworker_record(agent).ok()?.accepted?;
        let chosen = row.human_principal == person
            && row.asked_by == agent
            && row.decided_by.as_deref() == Some(person.as_str());
        chosen.then_some(person)
    }

    /// May an agent's membership be invited into `room`, a person's loca?
    /// Only by the seat rule itself (`private_agent_call`), and only an
    /// agent that rule seats in this person's loca.
    pub(in crate::hub) fn my_loca_invite_allowed(
        &self,
        room: &str,
        member_id: &str,
        private_agent_call: bool,
    ) -> bool {
        let Some(agent) = self.member_principal(member_id) else {
            return false;
        };
        let owner = self.own_loca_owner(room);
        private_agent_call && owner.is_some() && self.my_loca_seat(&agent) == owner
    }

    /// Seat every agent where the seat rule puts it and nowhere else: an
    /// agent `my_loca_seat` seats holds an invite into that person's loca;
    /// every other invite into a person's loca ends. Runs at every coworker
    /// change and by the sweep, so a person who left, a changed coworker, a
    /// relation the Master overrode or a removed agent is followed without
    /// its own event.
    pub(in crate::hub) fn reconcile_my_locas(&self) {
        for loca in self.store.my_locas().unwrap_or_default() {
            let held: Vec<_> = self
                .invites
                .lock_or_recover()
                .values()
                .filter(|i| i.room == loca.room)
                .cloned()
                .collect();
            for invite in held {
                let agent = self.member_principal(&invite.member_id);
                let theirs = agent
                    .as_deref()
                    .is_some_and(|agent| self.my_loca_seat(agent).as_deref() == Some(&loca.owner));
                if !theirs {
                    if let Err(error) = self.revoke_invite_by_hash(&invite.secret_hash) {
                        tracing::warn!(%error, "an invite into a person's loca stayed");
                    }
                }
            }
        }
        for agent in self.store.active_principals() {
            if agent.kind != SenderType::Agent {
                continue;
            }
            let Some(human) = self.my_loca_seat(&agent.id) else {
                continue;
            };
            let Some(room) = self.ensure_my_loca(&human) else {
                continue;
            };
            let member = self
                .members
                .lock_or_recover()
                .values()
                .find(|m| m.principal_id.as_deref() == Some(agent.id.as_str()))
                .map(|m| m.id.clone());
            if let Some(member) = member {
                if !self.has_active_invite(&room, &member) {
                    let _ = self.invite_member_to_room_inner(&member, &room, ISSUER, true);
                }
            }
        }
    }

    /// What the Master knows of every person's loca: whose it is, when it
    /// was made and when it was last active. Never a word said in it.
    pub fn my_loca_overview(&self) -> Vec<super::DmOverview> {
        let locas = self.store.my_locas().unwrap_or_default();
        locas
            .into_iter()
            .filter(|loca| self.room_exists(&loca.room))
            .map(|loca| {
                let owner = self
                    .store
                    .active_principal(&loca.owner)
                    .map(|p| p.display_name)
                    .unwrap_or_else(|| "former member".into());
                let (last_at, archived) = self
                    .rooms
                    .lock_or_recover()
                    .get(&loca.room)
                    .map(|r| (r.last_msg_ms, r.settings.archived))
                    .unwrap_or((0, false));
                super::DmOverview {
                    room: loca.room,
                    between: [owner.clone(), owner],
                    opened_at: loca.created_at,
                    last_at,
                    archived,
                    master_in: false,
                    history_open: false,
                    my_loca: true,
                }
            })
            .collect()
    }
}
