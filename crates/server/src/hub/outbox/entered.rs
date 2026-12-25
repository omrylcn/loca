//! When agents come into locas to choose: one personal notice to each approver, and an entry request's Accept that sets the level first.
//!
//! An entry (a call, an accepted entry request, a floor add, an add to
//! someone's own loca, a new Birebir) notes where the agent was among the
//! locas it covers (`outbox_entering`); after it, those it came into that
//! are to choose (`choose.rs`) are told once to its approver, the coworker
//! or else the Master (`outbox_entered`): a personal notice from Loca, never
//! a Building notification. A floor's is one notice for all its locas, and a
//! loca that opens on a floor, or is moved onto one, is one notice to each
//! approver for all their agents it let in (`outbox_loca_on_floor`). To be
//! in is `outbox_in`: an agent whose pause a call or an accept lifts came
//! in. A loca the approver may not be told of is "a loca you cannot see". An
//! Accept that carries a level writes it before the agent is seated, for
//! each loca it opens, chosen before or not, within the bound a `PUT` of one
//! meets; one that is not written is not accepted.
//!
//! Told of nothing, and only counted (`to_choose`): a Master Agent's own
//! admissions (`master_agent_admissions.rs`), the agents a person's joining
//! a floor or the Master's "Let it stay" lets in again (`hold_notices.rs`
//! tells that), a loca moved to the Ground floor and one no longer archived.

use std::collections::{BTreeMap, BTreeSet};

use protocol::OutboxLevel;
use serde_json::Value;

use super::here::step_now;
use super::{Approver, OutboxError};
use crate::hub::coworkers::rules::{FloorAdd, RulesError};
use crate::hub::loca_removal::copies::shorten;
use crate::hub::notifications::{NOTIFICATION_BODY_MAX, NOTIFICATION_TITLE_MAX};
use crate::hub::{GroupError, Hub, RequestAuthority};
use crate::store::outbox::locas::{ChooseNotice, EntryLevel, EntryLevelWritten};
use crate::store::{EntryKind, EntryRequest};
use crate::sync::RecoverMutex;

/// How many agents a notice of one loca names before "and n more".
const AGENTS_NAMED: usize = 3;

/// What an entry covers.
#[derive(Debug, Clone, Copy)]
pub(in crate::hub) enum Entry<'a> {
    Loca(&'a str),
    Floor(&'a str),
}

impl Entry<'_> {
    /// What accepting `req` lets its agent into.
    fn of(req: &EntryRequest) -> Entry<'_> {
        match req.kind {
            EntryKind::Floor => Entry::Floor(&req.target),
            EntryKind::Loca | EntryKind::MasterCoworkerCall => Entry::Loca(&req.target),
        }
    }
}

/// Where an agent was, among the locas an entry covers, before it.
pub(in crate::hub) struct Entering<'a> {
    agent: String,
    entry: Entry<'a>,
    before: BTreeSet<String>,
}

/// The level an Accept carries, and the approver who chose it.
pub(in crate::hub) struct ChosenAtAccept {
    level: OutboxLevel,
    approver: Approver,
}

/// A level in words, as a notice says the default.
fn level_words(level: OutboxLevel) -> &'static str {
    match level {
        OutboxLevel::Free => "free, its messages go out unheld",
        OutboxLevel::Me => "I check, each message waits for you",
        OutboxLevel::Advise => {
            "the model advises, each message waits and the Outbox model reads it for you"
        }
        OutboxLevel::Send => "the model sends what keeps every rule, and you check the rest",
    }
}

/// "@a", "@a and @b", "@a, @b and @c", "@a, @b, @c and 2 more".
fn agents_named(names: &[String]) -> String {
    let mut words: Vec<String> = names
        .iter()
        .take(AGENTS_NAMED)
        .map(|name| format!("@{name}"))
        .collect();
    if names.len() > AGENTS_NAMED {
        words.push(format!("{} more", names.len() - AGENTS_NAMED));
    }
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

impl Hub {
    fn entry_rooms(&self, entry: Entry<'_>) -> Vec<String> {
        match entry {
            Entry::Loca(room) => vec![room.to_string()],
            Entry::Floor(floor) => self.floor_rooms(floor),
        }
    }

    /// Before an entry of `agent` (a principal): where it is among the
    /// locas `entry` covers. `None` when the question does not apply.
    pub(in crate::hub) fn outbox_entering<'a>(
        &self,
        agent: Option<&str>,
        entry: Entry<'a>,
    ) -> Option<Entering<'a>> {
        let agent = agent.filter(|agent| self.outbox_asks(agent))?;
        let mut before: BTreeSet<String> = self.entry_rooms(entry).into_iter().collect();
        before.retain(|room| self.outbox_in(room, agent));
        Some(Entering {
            agent: agent.to_string(),
            entry,
            before,
        })
    }

    /// After an entry: its approver is told once of the locas to choose it
    /// came into. A failure is logged; the entry stands.
    pub(in crate::hub) fn outbox_entered(&self, entering: Option<Entering<'_>>) {
        let Some(entering) = entering else {
            return;
        };
        if let Err(error) = self.tell_outbox_to_choose(&entering) {
            tracing::warn!(?error, "an approver was not told of locas to choose");
        }
    }

    fn tell_outbox_to_choose(&self, entering: &Entering<'_>) -> Result<(), OutboxError> {
        let agent = entering.agent.as_str();
        // A floor's locas as they are now: one that opened on it meanwhile
        // found this agent not there yet.
        let came = self
            .entry_rooms(entering.entry)
            .into_iter()
            .filter(|room| !entering.before.contains(room) && self.outbox_in(room, agent));
        let rooms: Vec<String> = self
            .outbox_to_choose_among(agent, came)?
            .into_iter()
            .collect();
        let (Some(first), Some(approver)) = (rooms.first(), self.outbox_approver(agent)?) else {
            return Ok(());
        };
        let named = rooms
            .iter()
            .all(|room| self.outbox_place_told(room, agent, &approver));
        let place = match (entering.entry, rooms.len(), named) {
            (_, 1, true) => self.outbox_loca_name(agent, first, &approver.principal),
            (_, 1, false) => "a loca you cannot see".into(),
            (Entry::Floor(floor), n, true) => format!(
                "{n} locas on the floor {}",
                self.floor_label(floor).unwrap_or_default()
            ),
            (_, n, _) => format!("{n} locas you cannot all see"),
        };
        let name = self.outbox_name(agent);
        // What the default does there now; an unnamed loca does not say by
        // it that it is a Birebir.
        let here = self.outbox_level_here(agent, first)?;
        let settings = self.outbox_settings().map_err(|_| OutboxError::Storage)?;
        let birebir = named && self.outbox_never_judged(first);
        let (step, _) = step_now(here.check, birebir, self.outbox_model_now(&settings));
        let default = level_words(OutboxLevel::held(here.held, step));
        self.send_choose_notice(
            &approver,
            agent,
            &format!("@{name} came into {place} — choose its Outbox there"),
            &format!(
                "Until you choose, its default holds there: {default}. Choose in Building › Coworker, on @{name}'s card."
            ),
        )
    }

    fn outbox_place_told(&self, room: &str, agent: &str, approver: &Approver) -> bool {
        let teller = (!approver.is_master).then_some(approver.principal.as_str());
        self.seat_named(room, agent, teller, self.coworker_rules_on())
    }

    /// One to-choose notice; its button opens `agent`'s card.
    fn send_choose_notice(
        &self,
        approver: &Approver,
        agent: &str,
        title: &str,
        body: &str,
    ) -> Result<(), OutboxError> {
        let row = self
            .store
            .outbox_choose_notice(&ChooseNotice {
                to: &approver.principal,
                agent,
                title: &shorten(title, NOTIFICATION_TITLE_MAX),
                body: &shorten(body, NOTIFICATION_BODY_MAX),
                at: self.now(),
            })
            .map_err(|_| OutboxError::Storage)?;
        self.announce_notification(std::slice::from_ref(&approver.principal), &row);
        self.coworker_changed(std::slice::from_ref(&approver.principal));
        Ok(())
    }

    /// A stored to-choose notice's agent, as its reader gets it:
    /// `{"agent": {"id", "name"}}`.
    pub(in crate::hub) fn outbox_locas_notice(&self, audience: &str) -> Option<Value> {
        let agent = crate::store::outbox::locas::outbox_locas_agent(audience)?;
        let name = self.outbox_name(&agent);
        Some(serde_json::json!({ "agent": { "id": agent, "name": name } }))
    }

    /// `PUT /groups/:id/members/:principal_id`: the add, then the notice of
    /// the locas to choose its agent came into.
    pub fn add_floor_member(
        &self,
        floor: &str,
        principal: &str,
        viewer: &RequestAuthority,
    ) -> Result<FloorAdd, GroupError> {
        let entering = self.outbox_entering(Some(principal), Entry::Floor(floor));
        let added = self.add_group_member(floor, principal, viewer)?;
        if matches!(added, FloorAdd::Added(_)) {
            self.outbox_entered(entering);
        }
        Ok(added)
    }

    // ---- A loca that comes to a floor --------------------------------------

    /// Whose agents, of those on `floor`, are in `room` now and the rules
    /// bind; none while the Outbox does not work.
    fn floor_agents_in(&self, floor: &str, room: &str) -> BTreeSet<String> {
        if !self.outbox_available() {
            return BTreeSet::new();
        }
        let people: Vec<String> = self
            .groups
            .lock_or_recover()
            .members
            .get(floor)
            .map(|members| members.iter().cloned().collect())
            .unwrap_or_default();
        people
            .into_iter()
            .filter(|person| self.ruled_agent(person).is_some() && self.outbox_in(room, person))
            .collect()
    }

    /// `PUT /rooms/:id/group`: the move, then, onto a floor, the notice to
    /// each approver whose agents it let into the loca.
    pub fn move_loca_to_floor(
        &self,
        room: &str,
        floor: Option<&str>,
        viewer: &RequestAuthority,
    ) -> Result<Option<String>, GroupError> {
        let before = floor.map(|floor| self.floor_agents_in(floor, room));
        let moved = self.set_loca_group(room, floor, viewer)?;
        if let (Some(floor), Some(before)) = (floor, before) {
            self.outbox_loca_on_floor(room, floor, &before);
        }
        Ok(moved)
    }

    /// `room` stands on `floor` from now: each approver is told once of
    /// their agents there that came into it by that, but those in it
    /// `before`. Called with no hub lock held.
    pub(in crate::hub) fn outbox_loca_on_floor(
        &self,
        room: &str,
        floor: &str,
        before: &BTreeSet<String>,
    ) {
        let mut theirs: BTreeMap<String, (Approver, Vec<(String, String)>)> = BTreeMap::new();
        for agent in self.floor_agents_in(floor, room).difference(before) {
            let to_choose = self
                .outbox_to_choose_among(agent, [room.to_string()])
                .and_then(|rooms| Ok((!rooms.is_empty(), self.outbox_approver(agent)?)));
            match to_choose {
                Ok((true, Some(approver))) => {
                    let named = (self.outbox_name(agent), agent.clone());
                    theirs
                        .entry(approver.principal.clone())
                        .or_insert_with(|| (approver, Vec::new()))
                        .1
                        .push(named);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(?error, "an agent's new loca to choose was not read")
                }
            }
        }
        for (approver, mut agents) in theirs.into_values() {
            agents.sort();
            if let Err(error) = self.tell_loca_to_choose(room, &approver, &agents) {
                tracing::warn!(?error, "an approver was not told of a loca to choose");
            }
        }
    }

    /// Tell `approver` that their `agents` (name, principal; at least one)
    /// came into `room`.
    fn tell_loca_to_choose(
        &self,
        room: &str,
        approver: &Approver,
        agents: &[(String, String)],
    ) -> Result<(), OutboxError> {
        let Some((_, first)) = agents.first() else {
            return Ok(());
        };
        let place = if self.outbox_place_told(room, first, approver) {
            self.outbox_loca_name(first, room, &approver.principal)
        } else {
            "a loca you cannot see".into()
        };
        let names: Vec<String> = agents.iter().map(|(name, _)| name.clone()).collect();
        let who = agents_named(&names);
        let (its, body) = if agents.len() == 1 {
            (
                "its",
                format!("Until you choose, its default holds there. Choose in Building › Coworker, on {who}'s card."),
            )
        } else {
            (
                "their",
                "Until you choose, each one's own default holds there. Choose in Building › Coworker, on each one's card.".into(),
            )
        };
        let title = format!("{who} came into {place} — choose {its} Outbox there");
        self.send_choose_notice(approver, first, &title, &body)
    }

    // ---- An Accept that carries a level ------------------------------------

    /// The levels the person `me` may choose as they accept an entry of
    /// `agent`: none but for its approver while the Outbox works.
    pub(in crate::hub) fn outbox_entry_levels(&self, agent: &str, me: &str) -> Vec<OutboxLevel> {
        let theirs = self.outbox_available()
            && matches!(self.outbox_approver(agent), Ok(Some(a)) if a.principal == me);
        if !theirs {
            return Vec::new();
        }
        // An entry request never asks for one of the approver's own places.
        self.outbox_settings()
            .map(|settings| settings.levels(true))
            .unwrap_or_default()
    }

    /// `POST /coworker/entry-requests/:id/accept {"outbox"?}`: the accept,
    /// and with it the agent's level in each loca it opens, chosen by its
    /// approver alone; refused, with nothing accepted, for anyone else and
    /// outside the Building's bound.
    pub fn accept_entry_request(
        &self,
        viewer: &RequestAuthority,
        id: &str,
        outbox: Option<OutboxLevel>,
    ) -> Result<Value, RulesError> {
        let (req, me) = self.entry_for_answer(viewer, id)?;
        let chosen = match outbox {
            Some(level) => {
                let approver = self
                    .outbox_approver(&req.agent)?
                    .filter(|approver| approver.principal == me)
                    .ok_or(OutboxError::NotApprover)?;
                self.outbox_settings()
                    .map_err(|_| OutboxError::Storage)?
                    .allows_level(level, true)
                    .map_err(OutboxError::from)?;
                Some(ChosenAtAccept { level, approver })
            }
            None => None,
        };
        let entering = self.outbox_entering(Some(&req.agent), Entry::of(&req));
        let answer = self.answer_entry(viewer, id, true, chosen.as_ref())?;
        self.outbox_entered(entering);
        Ok(answer)
    }

    /// Write the level an Accept of `req` carries, in every loca it opens,
    /// before its agent is seated in any.
    pub(in crate::hub) fn write_entry_level(
        &self,
        req: &EntryRequest,
        chosen: &ChosenAtAccept,
    ) -> Result<EntryLevelWritten, RulesError> {
        let entry = EntryLevel {
            agent: &req.agent,
            rooms: &self.entry_rooms(Entry::of(req)),
            level: chosen.level,
        };
        let written = self
            .store
            .set_outbox_entry_level(
                &entry,
                &chosen.approver.principal,
                ((self.now_ms)(), self.outbox_available()),
            )
            .map_err(|error| {
                tracing::error!(%error, "a level chosen at an accept was not written");
                OutboxError::Storage
            })?
            .map_err(OutboxError::from)?;
        Ok(written)
    }

    /// The Accept that wrote `written` seated nobody: what it replaced holds
    /// again.
    pub(in crate::hub) fn undo_entry_level(&self, written: &EntryLevelWritten) {
        if let Err(error) = self.store.undo_outbox_entry_level(written, (self.now_ms)()) {
            tracing::error!(%error, "a level chosen at an accept that did not stand stays");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::agents_named;

    #[test]
    fn a_notice_names_three_agents_and_counts_the_rest() {
        let names = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("a{i}")).collect() };
        assert_eq!(agents_named(&names(1)), "@a1");
        assert_eq!(agents_named(&names(2)), "@a1 and @a2");
        assert_eq!(agents_named(&names(3)), "@a1, @a2 and @a3");
        assert_eq!(agents_named(&names(5)), "@a1, @a2, @a3 and 2 more");
    }
}
