//! Managing the relation from Building › Coworker: the Master's bulk assign, a person's hand-back and ask, the weekly notice, the tab's lists.
//!
//! Every path writes the one relation row through the store's
//! `set_coworker_in` or a request the Master answers on the existing
//! accept path (`answer_coworker_request`), so an agent still has one human.
//! What a change does to the Outbox follows from the approver being derived
//! at each decision: what waited for the old approver waits for the new one.

use std::collections::BTreeMap;

use protocol::SenderType;
use serde_json::{json, Value};

use super::super::{BuildingRole, Hub, RequestAuthority};
use super::rules::RulesError;
use super::{master_set_notices, notice, storage, CoworkerError, ASK_LIMIT, ASK_WINDOW_MS};
use crate::hub::outbox::locas::own_levels_say;
use crate::store::{AskLimit, Handover, PersonAsked, PrincipalIdentity};
use crate::sync::RecoverMutex;

/// The most agents one bulk assign names.
pub const ASSIGN_MAX: usize = 200;

/// How long an agent waits with no coworker before the Master's weekly
/// notice names it, and how often that notice goes.
pub const UNCLAIMED_WEEK_MS: u64 = 7 * 24 * 60 * 60 * 1000;

impl Hub {
    /// `PUT /coworker/assign {"agents": [id…], "principal_id"}`: the Master
    /// makes one person the coworker of every agent named, in one
    /// transaction. One refusal (not an agent, exempt, suspended, gone)
    /// refuses the whole batch and nothing changes. Each agent's Outbox keeps
    /// its policy, check step and rules; whoever is concerned is told, as for
    /// the Master's direct change of one agent.
    pub fn coworker_assign(
        &self,
        viewer: &RequestAuthority,
        agents: &[String],
        human: &str,
    ) -> Result<Value, CoworkerError> {
        if !viewer.is_master() {
            return Err(CoworkerError::MasterOnly);
        }
        if agents.is_empty() || agents.len() > ASSIGN_MAX {
            return Err(CoworkerError::BadBody);
        }
        let person = self.assignable_person(human)?;
        let mut subjects: BTreeMap<String, PrincipalIdentity> = BTreeMap::new();
        for id in agents {
            // Suspended first: a suspended agent reads as inactive too.
            if self
                .outbox_agent_suspended(id)
                .map_err(|_| CoworkerError::Storage)?
            {
                let name = self
                    .members
                    .lock_or_recover()
                    .values()
                    .find(|m| m.principal_id.as_deref() == Some(id.as_str()))
                    .map_or_else(|| id.clone(), |m| m.name.clone());
                return Err(CoworkerError::AgentSuspended(name));
            }
            let agent = self.coworker_subject(viewer, id)?;
            if agent.kind != SenderType::Agent {
                return Err(CoworkerError::NotAnAgent);
            }
            if !self.rules_bind(&agent) {
                return Err(CoworkerError::Exempt);
            }
            subjects.insert(agent.id.clone(), agent);
        }
        let actor = viewer
            .principal_id
            .clone()
            .unwrap_or_else(|| "master".into());
        let ids: Vec<String> = subjects.keys().cloned().collect();
        let told = self
            .store
            .assign_coworkers(&ids, &person.id, &actor, self.now(), |agent, handover| {
                let name = subjects
                    .get(agent)
                    .map(|a| a.display_name.as_str())
                    .unwrap_or_default();
                master_set_notices(name, agent, Some(&person), handover)
            })
            .map_err(storage)?
            .ok_or(CoworkerError::Unavailable)?
            .ok_or(CoworkerError::NoSuchPrincipal)?;
        for (to, row) in &told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        self.coworker_state_changed();
        let mut humans: Vec<String> = told.iter().map(|(to, _)| to.clone()).collect();
        humans.extend(self.master_principal_id());
        self.coworker_changed(&humans);
        let done: Vec<Value> = subjects
            .values()
            .map(|agent| json!({ "id": agent.id, "name": agent.display_name }))
            .collect();
        Ok(json!({
            "agents": done,
            "coworker": { "principal_id": person.id, "name": person.display_name },
        }))
    }

    /// The coworker an admission names (`{"coworker"}` on `POST /members`
    /// and on a join request's Approve), with the Master's principal as its
    /// actor: `None` when none is named. The Master only, an agent whose name
    /// the rules bind (not a caretaker's), and a person `assignable_person`
    /// allows. Checked before admitting; the relation is written in the
    /// admission's own transaction.
    pub fn admission_coworker(
        &self,
        viewer: &RequestAuthority,
        (name, kind): (&str, &str),
        human: Option<&str>,
    ) -> Result<Option<(PrincipalIdentity, String)>, CoworkerError> {
        let Some(human) = human else {
            return Ok(None);
        };
        if !viewer.is_master() {
            return Err(CoworkerError::MasterOnly);
        }
        if kind != "agent" {
            return Err(CoworkerError::NotAnAgent);
        }
        if self.is_caretaker_name_any_spelling(name) {
            return Err(CoworkerError::Exempt);
        }
        let person = self.assignable_person(human)?;
        let actor = viewer
            .principal_id
            .clone()
            .unwrap_or_else(|| "master".into());
        Ok(Some((person, actor)))
    }

    /// What naming `person` at the admission of agent `name` tells, for
    /// the new agent's principal: as the Master's direct change does.
    pub(in crate::hub) fn admission_notices<'a>(
        person: &'a PrincipalIdentity,
        name: &'a str,
    ) -> impl Fn(&str) -> Vec<crate::store::CoworkerNotice> + 'a {
        // An agent new to the Building has no loca yet, and no level there.
        let new = Handover {
            previous: None,
            own_levels: 0,
        };
        move |agent| master_set_notices(name, agent, Some(person), &new)
    }

    /// An admission named a coworker: its notices are said, and the door
    /// and the tab follow the new relation.
    pub(in crate::hub) fn admission_coworker_told(
        &self,
        told: &[(String, crate::store::notifications::NotificationRow)],
        human: &str,
    ) {
        for (to, row) in told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        self.coworker_state_changed();
        let mut humans = vec![human.to_string()];
        humans.extend(self.master_principal_id());
        self.coworker_changed(&humans);
    }

    /// The people the Master may make an agent's coworker (Set, Change, the
    /// bar over several, an Approve): each active human `assignable_person`
    /// allows, by name.
    fn coworker_candidates(&self) -> Vec<PrincipalIdentity> {
        let mut people: Vec<PrincipalIdentity> = self
            .store
            .active_principals()
            .into_iter()
            .filter(|p| p.kind == SenderType::User && p.role != BuildingRole::Master)
            .collect();
        people.sort_by(|a, b| a.display_name.cmp(&b.display_name).then(a.id.cmp(&b.id)));
        people
    }

    /// Where `agent` would be paused if each of `candidates` became its
    /// coworker, while the coworker rules are on: the floors it is on and
    /// that person is not (it stays a member of each). Only people with
    /// such floors are listed; none while the rules are off.
    fn paused_with(
        agent: &str,
        candidates: &[PrincipalIdentity],
        floors: Option<&super::holds::FloorSnapshot>,
    ) -> Value {
        let Some(floors) = floors else {
            return json!([]);
        };
        candidates
            .iter()
            .filter_map(|person| {
                let names = floors.paused_for(agent, &person.id);
                (!names.is_empty()).then(|| json!({ "principal_id": person.id, "floors": names }))
            })
            .collect::<Vec<_>>()
            .into()
    }

    /// The person the Master may make an agent's coworker: an active human
    /// who is not the Master (the Master is the coworker of every agent with
    /// no other already).
    fn assignable_person(&self, human: &str) -> Result<PrincipalIdentity, CoworkerError> {
        let person = self
            .store
            .active_principal(human)
            .ok_or(CoworkerError::NoSuchPrincipal)?;
        if person.kind != SenderType::User {
            return Err(CoworkerError::NotAHuman(person.display_name));
        }
        if person.role == BuildingRole::Master {
            return Err(CoworkerError::IsTheMaster);
        }
        Ok(person)
    }

    /// `POST /coworker/agents/{id}/hand-back`: the agent's coworker gives it
    /// back to the Master. Its waiting messages then wait for the Master;
    /// the Master and the agent are told, but not while the coworker rules
    /// are off: then nothing speaks of a coworker, and it is the person's
    /// Remove in their own loca. The Master then hears only of a message held
    /// before, if one waits. For anyone but its coworker the agent is not
    /// theirs (404).
    pub fn coworker_hand_back(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
    ) -> Result<Value, CoworkerError> {
        let me = Self::coworker_caller(viewer)?.to_string();
        let subject = self.coworker_subject(viewer, agent)?;
        let person = viewer.display_name.clone().unwrap_or_default();
        let name = subject.display_name.clone();
        let master = self.master_principal_id();
        let spoken = self.coworker_rules_on();
        let answers = if self.outbox_available() {
            format!("Until @{name} has a coworker, you approve its Outbox and answer for it. ")
        } else {
            String::new()
        };
        // Checked and cleared in one transaction (`hand_back_agent`).
        let told = self
            .store
            .hand_back_agent((agent, &me), self.now(), |handover| {
                if !spoken {
                    return Vec::new();
                }
                let mut told = vec![notice(
                    agent,
                    format!("@{person} handed you back to the Master"),
                    "The Master is your coworker again.".into(),
                )];
                if let Some(master) = &master {
                    let kept = own_levels_say(&name, handover.own_levels)
                        .map_or_else(String::new, |kept| format!("{kept} "));
                    told.push(notice(
                        master,
                        format!("@{person} handed @{name} back to you"),
                        format!("{answers}{kept}Give it to someone in Building › Coworker."),
                    ));
                }
                told
            })
            .map_err(storage)?
            .ok_or(CoworkerError::Unavailable)?
            .ok_or(CoworkerError::NoSuchPrincipal)?;
        for (to, row) in &told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        if !spoken {
            self.outbox_tell_still_waiting(agent, &name);
        }
        self.coworker_state_changed();
        let mut humans = vec![me];
        humans.extend(self.master_principal_id());
        self.coworker_changed(&humans);
        self.coworker_view(viewer, agent)
    }

    /// `POST /coworker/agents/{id}/ask`: a person asks to be the coworker of
    /// an agent that has none. The request waits for the Master, who
    /// accepts or declines it on the accept path; the Master and the agent
    /// are told now, and the agent again on either outcome. Refused while the
    /// coworker rules are off, as an agent's own ask is.
    pub fn coworker_ask(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
    ) -> Result<Value, CoworkerError> {
        let me = Self::coworker_caller(viewer)?.to_string();
        if viewer.kind != Some(SenderType::User) {
            return Err(CoworkerError::PeopleOnly);
        }
        if viewer.is_master() {
            return Err(CoworkerError::IsTheMaster);
        }
        if !self.coworker_rules_on() {
            return Err(CoworkerError::RulesOff);
        }
        let subject = self.coworker_subject(viewer, agent)?;
        if subject.kind != SenderType::Agent {
            return Err(CoworkerError::NotAnAgent);
        }
        if !self.rules_bind(&subject) {
            return Err(CoworkerError::Exempt);
        }
        let name = subject.display_name.clone();
        if self
            .coworker_of_agent(agent)
            .map_err(|_| CoworkerError::Storage)?
            .is_some()
        {
            return Err(CoworkerError::HasCoworker(name));
        }
        let person = viewer.display_name.clone().unwrap_or_default();
        let mut notices = vec![notice(
            agent,
            format!("@{person} asks to be your coworker"),
            "The Master decides; you are told either way.".into(),
        )];
        if let Some(master) = self.master_principal_id() {
            notices.push(notice(
                &master,
                format!("@{person} asks to be @{name}'s coworker"),
                format!(
                    "@{name} has no coworker. Accept and @{person} approves its Outbox and \
                     answers for it from now on."
                ),
            ));
        }
        let limit = AskLimit {
            max: ASK_LIMIT,
            window_ms: ASK_WINDOW_MS,
        };
        let asked = self
            .store
            .ask_for_agent((agent, &me), self.now(), limit, &notices)
            .map_err(storage)?
            .ok_or(CoworkerError::Unavailable)?;
        let request = match asked {
            PersonAsked::New { request, told } => {
                for (to, row) in &told {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
                request
            }
            PersonAsked::Waiting => return Err(CoworkerError::RequestWaits(name)),
            PersonAsked::HasCoworker => return Err(CoworkerError::HasCoworker(name)),
            PersonAsked::Limited { retry_after_ms } => {
                return Err(CoworkerError::RateLimited {
                    retry_after_secs: retry_after_ms.div_ceil(1000).max(1),
                })
            }
            PersonAsked::Gone => return Err(CoworkerError::NoSuchPrincipal),
        };
        let mut humans = vec![me];
        humans.extend(self.master_principal_id());
        self.coworker_changed(&humans);
        Ok(json!({
            "id": request.to_string(),
            "agent": { "id": agent, "name": name },
            "state": "awaiting_master",
        }))
    }

    /// Is waiting request `request` a person's own ask (only the Master
    /// accepts it)? One that cannot be read counts as one: nobody else
    /// then accepts it.
    pub(in crate::hub) fn person_ask(&self, request: i64) -> bool {
        self.store.is_person_ask(request).unwrap_or_else(|error| {
            tracing::warn!(%error, "a coworker request's asker was not read");
            true
        })
    }

    /// The sweep's step: while an agent has had no coworker for 7 days, the
    /// Master is told once a week, the week kept on disk across restarts.
    /// Never while the coworker rules are off: nobody answers for an agent then.
    pub(in crate::hub) fn weekly_unclaimed_notice(&self) {
        if !self.coworker_rules_on() {
            return;
        }
        let Some(master) = self.master_principal_id() else {
            return;
        };
        let now = self.now();
        let waiting = match self
            .store
            .unclaimed_since(now.saturating_sub(UNCLAIMED_WEEK_MS))
        {
            Ok(waiting) => waiting,
            Err(error) => {
                tracing::warn!(%error, "agents with no coworker not read");
                return;
            }
        };
        let waiting: Vec<_> = waiting
            .into_iter()
            .filter(|(id, _, _)| self.ruled_agent(id).is_some())
            .collect();
        if waiting.is_empty() {
            return;
        }
        let names: Vec<String> = waiting
            .iter()
            .take(5)
            .map(|(_, name, _)| format!("@{name}"))
            .collect();
        let more = waiting.len().saturating_sub(names.len());
        let listed = if more > 0 {
            format!("{} and {more} more", names.join(", "))
        } else {
            names.join(", ")
        };
        let told = notice(
            &master,
            format!("{} agents have had no coworker for a week", waiting.len()),
            format!(
                "{listed}: until each has one, you approve its Outbox and answer for it. Give \
                 each to the person it works with in Building › Coworker."
            ),
        );
        match self
            .store
            .weekly_unclaimed_notice(&told, now, UNCLAIMED_WEEK_MS)
        {
            Ok(Some(row)) => self.announce_notification(std::slice::from_ref(&master), &row),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "the weekly coworker notice was not written"),
        }
    }

    /// The rest of `GET /coworker/agents`: for the Master, `unclaimed` (the
    /// agents with no coworker) and, with `all`, `everyone` (every person's
    /// agents, grouped); for anyone else `askable` (the names of agents with
    /// no coworker, and whether their own ask waits); for everyone
    /// `coworker_requests` (the agents' requests waiting for them) and
    /// `outbox` (their default and the Building's Outbox).
    pub(in crate::hub) fn coworker_tab_extras(
        &self,
        viewer: &RequestAuthority,
        view: &mut Value,
        all: bool,
    ) -> Result<(), RulesError> {
        let rules_on = self.coworker_rules_on();
        let unclaimed = self.unclaimed_agents()?;
        if viewer.is_master() {
            let candidates = self.coworker_candidates();
            // The floors read once for the whole list, while the rules are on.
            let floors = rules_on.then(|| self.floor_snapshot());
            let mut listed = Vec::new();
            for agent in &unclaimed {
                let mut one = self.coworker_agent_view(agent, rules_on, viewer)?;
                one["paused_with"] = Self::paused_with(&agent.id, &candidates, floors.as_ref());
                listed.push(one);
            }
            view["unclaimed"] = listed.into();
            if all {
                view["everyone"] = self
                    .everyones_agents(viewer, (&candidates, floors.as_ref()))?
                    .into();
            }
            view["candidates"] = candidates
                .iter()
                .map(|p| json!({ "principal_id": p.id, "name": p.display_name }))
                .collect::<Vec<_>>()
                .into();
        } else {
            let me = viewer.principal_id.clone().unwrap_or_default();
            let mine: Vec<String> = self
                .store
                .asks_of_person(&me)
                .map_err(super::rules::storage)?
                .into_iter()
                .map(|(_, agent)| agent)
                .collect();
            view["askable"] = unclaimed
                .iter()
                .map(|a| {
                    json!({
                        "id": a.id,
                        "name": a.display_name,
                        "asked": mine.contains(&a.id),
                    })
                })
                .collect::<Vec<_>>()
                .into();
        }
        let me = viewer.principal_id.clone().unwrap_or_default();
        let caller = crate::hub::outbox::OutboxCaller {
            principal: me.clone(),
        };
        let default = self.outbox_default_view(&caller).map_err(|error| {
            tracing::warn!(?error, "a person's Outbox default was not read");
        });
        let building = self.building_outbox_brief().map_err(|error| {
            tracing::warn!(?error, "the Building's Outbox was not read");
        });
        view["outbox"] = json!({ "default": default.ok(), "building": building.ok() });
        let waiting = self
            .store
            .requests_waiting_for(&me, self.now())
            .map_err(super::rules::storage)?;
        view["coworker_requests"] = waiting
            .iter()
            .filter(|r| self.ruled_agent(&r.agent_principal).is_some())
            .map(|r| {
                json!({
                    "id": r.id.to_string(),
                    "agent": { "id": r.agent_principal, "name": r.agent_name },
                    "asked_at": r.asked_at,
                    "state": r.state,
                })
            })
            .collect::<Vec<_>>()
            .into();
        Ok(())
    }

    /// Every person's agents, for the Master's "Works with others": by person,
    /// each agent with its view (another person's agent's Outbox is its
    /// policy alone).
    fn everyones_agents(
        &self,
        viewer: &RequestAuthority,
        (candidates, floors): (&[PrincipalIdentity], Option<&super::holds::FloorSnapshot>),
    ) -> Result<Vec<Value>, RulesError> {
        let rules_on = self.coworker_rules_on();
        let mut groups = Vec::new();
        for human in self
            .store
            .coworker_humans()
            .map_err(super::rules::storage)?
        {
            let Some(person) = self.store.active_principal(&human) else {
                continue;
            };
            let mut agents = Vec::new();
            for (id, _, _) in self
                .store
                .agents_of_coworker(&human)
                .map_err(super::rules::storage)?
            {
                // A suspended human's agents are the Master's meanwhile.
                if self.coworker_of_agent(&id)?.as_deref() != Some(human.as_str()) {
                    continue;
                }
                if let Some(agent) = self.ruled_agent(&id) {
                    let mut one = self.coworker_agent_view(&agent, rules_on, viewer)?;
                    one["paused_with"] = Self::paused_with(&agent.id, candidates, floors);
                    agents.push(one);
                }
            }
            if !agents.is_empty() {
                groups.push(json!({
                    "coworker": { "principal_id": person.id, "name": person.display_name },
                    "agents": agents,
                }));
            }
        }
        Ok(groups)
    }
}
