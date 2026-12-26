//! Agents in a meeting, the channel's side: who may bring one in, the act itself, and the sweep that judges them from memory.
//!
//! MEET-8. A person seated in a meeting brings in an agent of the loca, or
//! takes one out, with `meeting_agent`. What needs the store (the agent is
//! an active agent principal, not a Master Agent, not the caretaker) is read
//! before the `audio` lock (MEET-5, `ask.rs`); under it the act asks memory
//! only: the sender's session and seat, and the loca's member list (`rooms`,
//! which DATA-10 lets the channel take under `audio`): the agent connected
//! now, neither muted nor banned there. The once-a-second sweep asks the
//! same of every agent brought in, by the name the meeting knows it by:
//! muted, banned or without an invite of the loca (kicked, released, its key
//! ended), it leaves at once; out of the member list with its invite live
//! (its listener restarting), after [`super::book::agents::AGENT_AWAY_MS`]. A new name it wears in the loca
//! replaces the meeting's at the same sweep.
use std::collections::BTreeSet;

use protocol::SenderType;

use super::super::super::{secret_hash, BuildingRole, Hub, RecoverMutex};
use super::super::{AudioBook, Read};
use super::book::agents::{AgentIn, InLoca};
use super::channel::ACT_EVERY_MS;
use super::types::{Now, Outcome, Refusal};

/// What the store says of an agent someone would bring in, read without
/// the lock.
pub(crate) struct AgentRead {
    /// To come in: an active agent principal that is neither a Master Agent
    /// nor the Building's caretaker. To be given the stage: nothing it says
    /// here waits for approval (`stage.rs`).
    pub(crate) may: bool,
}

/// One `meeting_agent` frame, with what was read for it.
pub(crate) struct AgentAct<'a> {
    /// The sender's principal and session.
    pub(crate) by: &'a str,
    pub(crate) token: &'a str,
    pub(crate) room: &'a str,
    pub(crate) now: Now,
    pub(crate) agent: &'a str,
    pub(crate) seated: bool,
    /// The store's word on the agent (`None` for a removal).
    pub(crate) read: Option<Read<AgentRead>>,
    /// The call of the loca's meeting when the frame was read.
    pub(crate) call: Option<&'a protocol::media::CallId>,
}

impl Hub {
    /// Before the lock: may this principal be brought into a meeting at
    /// all? Three-state, as every read on the audio channel (MEET-5).
    pub(crate) fn meeting_agent_read(&self, agent: &str) -> Read<AgentRead> {
        let person = match Read::of(
            "an agent brought in",
            self.store.active_principal_read(agent),
        ) {
            Read::Yes(person) => person,
            Read::No => return Read::No,
            Read::Unread(why) => return Read::Unread(why),
        };
        Read::Yes(AgentRead {
            may: person.kind == SenderType::Agent
                && person.role != BuildingRole::MasterAgent
                && self.caretaker_by_principal(agent).is_none(),
        })
    }

    /// Where an agent stands in a loca now, from memory: connected,
    /// neither muted nor banned (with the name it wears there), away, or
    /// barred. `known`: the name the meeting holds it by; a ban takes that
    /// name out of the member list at once, so it is asked first. One that
    /// is not connected is away only while it may come back: with its
    /// invite gone (a kick, a release, its key ended) it is barred.
    pub(crate) fn agent_in_loca(
        &self,
        room: &str,
        principal: &str,
        known: Option<&str>,
    ) -> (InLoca, Option<String>) {
        let stands = self.agent_at_its_seat(room, principal, known);
        // Where the Building asks for no invite, nobody holds one.
        if stands.0 == InLoca::Away
            && self.require_invite
            && !self.principal_holds_invite(room, principal)
        {
            return (InLoca::Barred, None);
        }
        stands
    }

    /// `agent_in_loca` as the loca's member list alone says it.
    fn agent_at_its_seat(
        &self,
        room: &str,
        principal: &str,
        known: Option<&str>,
    ) -> (InLoca, Option<String>) {
        let rooms = self.rooms.lock_or_recover();
        let Some(r) = rooms.get(room) else {
            return (InLoca::Away, None);
        };
        if known.is_some_and(|name| r.banned.contains(name) || r.muted.contains(name)) {
            return (InLoca::Barred, None);
        }
        let seat = r
            .seat_principals
            .iter()
            .filter(|(_, seated)| seated.as_str() == principal)
            .find_map(|(identity, _)| r.members.get(identity));
        let Some((name, kind, connections)) = seat else {
            return (InLoca::Away, None);
        };
        if *kind != SenderType::Agent || r.muted.contains(name) || r.banned.contains(name) {
            return (InLoca::Barred, None);
        }
        if connections.is_empty() {
            return (InLoca::Away, None);
        }
        (InLoca::Here, Some(name.clone()))
    }

    /// The connections `principal` has on `room` now.
    pub(super) fn agent_connections(&self, room: &str, principal: &str) -> BTreeSet<u64> {
        let rooms = self.rooms.lock_or_recover();
        let Some(r) = rooms.get(room) else {
            return BTreeSet::new();
        };
        r.seat_principals
            .iter()
            .filter(|(_, seated)| seated.as_str() == principal)
            .filter_map(|(identity, _)| r.members.get(identity))
            .flat_map(|(_, _, connections)| connections.iter().copied())
            .collect()
    }

    /// Under the lock: bring an agent in or take it out. Only a person
    /// seated in this meeting may (`not_seated`); only an agent the store
    /// allows and the loca holds now can come in (`forbidden`); one act per
    /// sender and agent every [`ACT_EVERY_MS`] (`rate`); at most three
    /// (`full`, the book's).
    pub(crate) fn meeting_agent(
        &self,
        audio: &mut AudioBook,
        act: AgentAct<'_>,
    ) -> Result<Outcome, Refusal> {
        if !self
            .sessions
            .lock_or_recover()
            .contains_key(&secret_hash(act.token))
        {
            return Err(Refusal::Forbidden);
        }
        let book = &audio.meeting.book;
        let running = book.meetings.get(act.room).map(|meeting| &meeting.call);
        if running.is_none() || running != act.call {
            return Err(Refusal::NotSeated);
        }
        let seat = book.seat(act.room, act.by).ok_or(Refusal::NotSeated)?;
        let name = if act.seated {
            match act.read {
                Some(Read::Yes(AgentRead { may: true })) => {}
                Some(Read::Unread(why)) => {
                    tracing::warn!(room = act.room, %why, "an agent waits to be brought in: the store could not answer");
                    return Err(Refusal::Unavailable);
                }
                _ => return Err(Refusal::Forbidden),
            }
            match self.agent_in_loca(act.room, act.agent, None) {
                (InLoca::Here, Some(name)) => Some(name),
                _ => return Err(Refusal::Forbidden),
            }
        } else {
            None
        };
        let key = (act.by.to_string(), act.agent.to_string(), "agent");
        let acts = &mut audio.meeting.acts;
        acts.retain(|_, at| act.now.mono.saturating_sub(*at) < ACT_EVERY_MS);
        if acts.contains_key(&key) {
            return Err(Refusal::Rate);
        }
        let book = &mut audio.meeting.book;
        let out = match &name {
            Some(name) => book.add_agent(
                act.room,
                AgentIn {
                    principal: act.agent,
                    name,
                    added_by: &seat.name,
                },
            )?,
            None => book.remove_agent(act.room, act.agent)?,
        };
        audio.meeting.acts.insert(key, act.now.mono);
        if let Some(name) = &name {
            let agents = audio.meeting.book.transcript_agents(act.room);
            if super::named::clashes(&agents).contains(name) {
                tracing::warn!(
                    room = act.room,
                    "an agent brought into a meeting is called like another there, or by no word: saying its name wakes both, or none"
                );
            }
        }
        self.follow_ears(audio);
        Ok(out)
    }

    /// From the sweep, under the lock: every agent brought in, judged from
    /// memory.
    pub(crate) fn meeting_agents_sweep(&self, audio: &mut AudioBook, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for (room, principal, name) in audio.meeting.book.agents() {
            let (in_loca, worn) = self.agent_in_loca(&room, &principal, Some(&name));
            if let Some(worn) = worn.filter(|worn| *worn != name) {
                out.merge(audio.meeting.book.rename_agent(&room, &principal, &worn));
            }
            out.merge(
                audio
                    .meeting
                    .book
                    .judge_agent(now, &room, &principal, in_loca),
            );
        }
        out
    }
}
