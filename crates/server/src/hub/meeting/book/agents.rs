//! The agents a meeting holds: brought in by a seated person, at most three, no seat or sound, kept in memory only.
//!
//! An agent here is a row on the roster (MEET-8), not a seat: it has no
//! number, no media connection and does not count among the twelve or keep
//! the meeting alive. It goes with its meeting (`Book::close`, `Book::end`
//! drop the `Meeting` that holds it) and with a room-server restart. Who may
//! be brought in is the channel's to decide (`hub/meeting/agents.rs`); the
//! book keeps the list, the cap, and how long each has been away.
use protocol::audio::meeting::MEETING_AGENT_CAP;
use protocol::audio::MeetingAgent;

use super::{Book, Now, Outcome, Refusal};

/// How long an agent may be out of the loca's member list (its listener
/// restarting) before it leaves the meeting.
pub(crate) const AGENT_AWAY_MS: u64 = 60_000;

/// One agent in a meeting.
#[derive(Debug, Clone)]
pub(crate) struct AgentSeat {
    pub(crate) principal: String,
    pub(crate) name: String,
    /// The display name of the person who brought it in.
    pub(crate) added_by: String,
    /// Since when (monotonic) it has not been connected to the loca.
    away_since: Option<u64>,
}

/// A meeting's agents, in the order they came.
#[derive(Debug, Clone, Default)]
pub(crate) struct Agents(Vec<AgentSeat>);

impl Agents {
    pub(crate) fn roster(&self) -> Vec<MeetingAgent> {
        self.0
            .iter()
            .map(|agent| MeetingAgent {
                principal_id: agent.principal.clone(),
                name: agent.name.clone(),
                added_by: agent.added_by.clone(),
            })
            .collect()
    }

    pub(crate) fn count(&self) -> u32 {
        self.0.len() as u32
    }

    /// The name an agent of the meeting goes by; `None`: it is not in it.
    pub(super) fn name_of(&self, principal: &str) -> Option<&str> {
        self.position(principal).map(|at| self.0[at].name.as_str())
    }

    fn position(&self, principal: &str) -> Option<usize> {
        self.0.iter().position(|agent| agent.principal == principal)
    }
}

/// An agent being brought in, as the channel found it.
pub(crate) struct AgentIn<'a> {
    pub(crate) principal: &'a str,
    pub(crate) name: &'a str,
    pub(crate) added_by: &'a str,
}

/// Where an agent stands in its loca now, from memory (`rooms`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InLoca {
    /// Connected, neither muted nor banned there.
    Here,
    /// No live connection to the loca now.
    Away,
    /// Muted or banned there: it leaves at once.
    Barred,
}

impl Book {
    /// Bring an agent into `room`'s meeting: `full` past
    /// [`MEETING_AGENT_CAP`]; one already there changes nothing.
    pub(crate) fn add_agent(&mut self, room: &str, agent: AgentIn<'_>) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        if meeting.agents.position(agent.principal).is_some() {
            return Ok(out);
        }
        if meeting.agents.0.len() >= MEETING_AGENT_CAP {
            return Err(Refusal::Full);
        }
        meeting.agents.0.push(AgentSeat {
            principal: agent.principal.to_string(),
            name: agent.name.to_string(),
            added_by: agent.added_by.to_string(),
            away_since: None,
        });
        out.changed.insert(room.to_string());
        self.roster(room, &mut out);
        Ok(out)
    }

    /// Take an agent out of `room`'s meeting; one not there changes nothing.
    pub(crate) fn remove_agent(&mut self, room: &str, principal: &str) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        if let Some(at) = meeting.agents.position(principal) {
            meeting.agents.0.remove(at);
            meeting.stage_left_by(room, principal, &mut out);
            out.changed.insert(room.to_string());
            self.roster(room, &mut out);
        }
        Ok(out)
    }

    /// The agent sits in `room`'s meeting.
    pub(crate) fn sits_in(&self, room: &str, principal: &str) -> bool {
        self.meetings
            .get(room)
            .is_some_and(|meeting| meeting.agents.name_of(principal).is_some())
    }

    /// Every agent of every meeting, as `(room, principal, name)`, for the sweep.
    pub(crate) fn agents(&self) -> Vec<(String, String, String)> {
        self.meetings
            .iter()
            .flat_map(|(room, meeting)| {
                meeting
                    .agents
                    .0
                    .iter()
                    .map(move |agent| (room.clone(), agent.principal.clone(), agent.name.clone()))
            })
            .collect()
    }

    /// The name an agent of `room`'s meeting now wears in the loca (a
    /// rename): the roster and the mark follow it.
    pub(crate) fn rename_agent(&mut self, room: &str, principal: &str, name: &str) -> Outcome {
        let mut out = Outcome::default();
        let Some(meeting) = self.meetings.get_mut(room) else {
            return out;
        };
        let Some(at) = meeting.agents.position(principal) else {
            return out;
        };
        meeting.agents.0[at].name = name.to_string();
        out.changed.insert(room.to_string());
        self.roster(room, &mut out);
        out
    }

    /// The sweep's verdict on one agent: barred leaves now, away leaves
    /// after [`AGENT_AWAY_MS`], here clears the away clock.
    pub(crate) fn judge_agent(
        &mut self,
        now: Now,
        room: &str,
        principal: &str,
        in_loca: InLoca,
    ) -> Outcome {
        let mut out = Outcome::default();
        let Some(meeting) = self.meetings.get_mut(room) else {
            return out;
        };
        let Some(at) = meeting.agents.position(principal) else {
            return out;
        };
        let agent = &mut meeting.agents.0[at];
        let leaves = match in_loca {
            InLoca::Here => {
                agent.away_since = None;
                false
            }
            InLoca::Barred => true,
            InLoca::Away => {
                let since = *agent.away_since.get_or_insert(now.mono);
                now.mono.saturating_sub(since) >= AGENT_AWAY_MS
            }
        };
        if leaves {
            meeting.agents.0.remove(at);
            meeting.stage_left_by(room, principal, &mut out);
            out.changed.insert(room.to_string());
            self.roster(room, &mut out);
        }
        out
    }

    /// The mark a person's message to `target` keeps (PROTO-12): the
    /// meeting's start, when `writer` holds a seat in `room`'s meeting and
    /// an agent seated in it is named `target`.
    pub(crate) fn meeting_mark(&self, room: &str, writer: &str, target: &str) -> Option<u64> {
        let meeting = self.meetings.get(room)?;
        meeting.position(writer)?;
        meeting
            .agents
            .0
            .iter()
            .any(|agent| agent.name == target)
            .then_some(meeting.started_at)
    }

    /// The agents of `room`'s meeting, for tests.
    #[cfg(test)]
    pub(crate) fn agent_principals(&self, room: &str) -> Vec<String> {
        self.meetings.get(room).map_or_else(Vec::new, |meeting| {
            meeting
                .agents
                .0
                .iter()
                .map(|agent| agent.principal.clone())
                .collect()
        })
    }
}
