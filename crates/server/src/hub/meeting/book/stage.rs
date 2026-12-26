//! The meeting's stage in an agent's hands: who gave it, what the agent shows, how often it may change, and what ends it.
//!
//! A meeting has one stage (MEET-12). While a person shares their screen no
//! agent can have it; a person who starts sharing takes it from the agent.
//! The view is kept here, in memory, for as long as the agent has the
//! stage: it goes with the agent (taken out, away, muted or banned), with a
//! person who takes the stage back, and with the meeting that holds it.
//! Everyone seated hears the whole state on every change, in order, and so
//! does a page that joins or comes back.
use std::collections::BTreeSet;

use protocol::audio::stage::{VIEW_BURST, VIEW_EVERY_MS};
use protocol::audio::{AudioServerFrame, MeetingView};

use super::{Book, Meeting, Now, Outcome, Refusal, SocketId};

/// The stage while an agent has it.
#[derive(Clone)]
pub(super) struct Stage {
    /// The agent's principal.
    agent: String,
    /// The display name of the person who gave it, and their principal.
    by: String,
    by_principal: String,
    /// The agent's connections that were sent the give.
    told: BTreeSet<u64>,
    /// The give was said a second time.
    told_again: bool,
    view: Option<MeetingView>,
    /// The monotonic moment the views shown so far are paid for: each costs
    /// [`VIEW_EVERY_MS`], and [`VIEW_BURST`] may run ahead of the clock.
    paid_until: u64,
}

// What is shown must not reach a log.
impl std::fmt::Debug for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stage")
            .field("agent", &self.agent)
            .finish_non_exhaustive()
    }
}

/// An agent that was just given the stage, for the one turn it wakes to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) agent: String,
    pub(crate) by: String,
    pub(crate) by_principal: String,
    pub(crate) started_at: u64,
}

/// Why a view was not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShowRefusal {
    /// The caller does not have the stage of this loca's meeting (or there
    /// is no meeting: the answer does not tell which).
    NotYours,
    /// Shown too often.
    Rate,
}

impl Meeting {
    /// What everyone seated hears of the stage; `None` while no agent has it.
    pub(super) fn stage_frame(&self, room: &str) -> Option<AudioServerFrame> {
        let stage = self.stage.as_ref()?;
        Some(AudioServerFrame::MeetingStage {
            room: room.to_string(),
            agent: Some(stage.agent.clone()),
            name: self.agents.name_of(&stage.agent).map(str::to_string),
            by: Some(stage.by.clone()),
            view: stage.view.clone(),
        })
    }

    /// The agent's view ends for everyone; `by`: the person who ended it.
    pub(super) fn clear_stage(&mut self, room: &str, by: Option<&str>, out: &mut Outcome) {
        if self.stage.take().is_none() {
            return;
        }
        let ended = AudioServerFrame::MeetingStage {
            room: room.to_string(),
            agent: None,
            name: None,
            by: by.map(str::to_string),
            view: None,
        };
        for socket in self.here_sockets() {
            out.send(socket, ended.clone());
        }
    }

    /// The agent `principal` is no longer in the meeting: nor is its view.
    pub(super) fn stage_left_by(&mut self, room: &str, principal: &str, out: &mut Outcome) {
        if self.staged(principal) {
            self.clear_stage(room, None, out);
        }
    }

    fn staged(&self, principal: &str) -> bool {
        self.stage.as_ref().is_some_and(|s| s.agent == principal)
    }

    fn tell_stage(&self, room: &str, out: &mut Outcome) {
        if let Some(frame) = self.stage_frame(room) {
            for socket in self.here_sockets() {
                out.send(socket, frame.clone());
            }
        }
    }
}

impl Book {
    /// The person on `socket` gives the stage to an agent in the meeting.
    /// The first of two who press at once has given it; another agent then
    /// is `sharing`, as is a person's shared screen. Given again to the
    /// agent that has it, nothing changes and nobody is woken.
    pub(crate) fn give_stage(
        &mut self,
        socket: SocketId,
        room: &str,
        agent: &str,
    ) -> Result<(Outcome, Option<Given>), Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        if meeting.agents.name_of(agent).is_none() {
            return Err(Refusal::Forbidden);
        }
        if meeting.staged(agent) {
            return Ok((Outcome::default(), None));
        }
        if meeting.sharer.is_some() || meeting.stage.is_some() {
            return Err(Refusal::Sharing);
        }
        let giver = &meeting.seats[index];
        let given = Given {
            agent: agent.to_string(),
            by: giver.name.clone(),
            by_principal: giver.principal.clone(),
            started_at: meeting.started_at,
        };
        meeting.stage = Some(Stage {
            agent: given.agent.clone(),
            by: given.by.clone(),
            by_principal: given.by_principal.clone(),
            told: BTreeSet::new(),
            told_again: false,
            view: None,
            paid_until: 0,
        });
        let mut out = Outcome::default();
        meeting.tell_stage(room, &mut out);
        Ok((out, Some(given)))
    }

    /// The give was sent to these connections of its agent.
    pub(crate) fn stage_told(&mut self, room: &str, connections: BTreeSet<u64>) {
        if let Some(stage) = self.meetings.get_mut(room).and_then(|m| m.stage.as_mut()) {
            stage.told = connections;
        }
    }

    /// The agent's listener may have broken off as the stage was given: the
    /// give, once more, when every connection it was sent to is gone, the
    /// agent is back on another (`here`) and has shown nothing yet.
    pub(crate) fn tell_stage_again(&mut self, room: &str, here: &BTreeSet<u64>) -> Option<Given> {
        let meeting = self.meetings.get_mut(room)?;
        let stage = meeting.stage.as_mut()?;
        if stage.view.is_some()
            || stage.told_again
            || here.is_empty()
            || !stage.told.is_disjoint(here)
        {
            return None;
        }
        stage.told_again = true;
        Some(Given {
            agent: stage.agent.clone(),
            by: stage.by.clone(),
            by_principal: stage.by_principal.clone(),
            started_at: meeting.started_at,
        })
    }

    /// Anyone seated in the meeting takes the stage back; with no agent on
    /// it, nothing changes.
    pub(crate) fn take_stage(&mut self, socket: SocketId, room: &str) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let by = meeting.seats[index].name.clone();
        let mut out = Outcome::default();
        meeting.clear_stage(room, Some(&by), &mut out);
        Ok(out)
    }

    /// The agent shows `view` in place of what it showed before.
    pub(crate) fn show_view(
        &mut self,
        now: Now,
        room: &str,
        agent: &str,
        view: MeetingView,
    ) -> Result<Outcome, ShowRefusal> {
        let meeting = self
            .meetings
            .get_mut(room)
            .filter(|meeting| meeting.staged(agent))
            .ok_or(ShowRefusal::NotYours)?;
        let stage = meeting.stage.as_mut().ok_or(ShowRefusal::NotYours)?;
        let from = stage.paid_until.max(now.mono);
        if from - now.mono > (VIEW_BURST - 1) * VIEW_EVERY_MS {
            return Err(ShowRefusal::Rate);
        }
        stage.paid_until = from + VIEW_EVERY_MS;
        stage.view = Some(view);
        let mut out = Outcome::default();
        meeting.tell_stage(room, &mut out);
        Ok(out)
    }

    /// The agent gives the stage up itself.
    pub(crate) fn end_view(&mut self, room: &str, agent: &str) -> Result<Outcome, ShowRefusal> {
        let meeting = self
            .meetings
            .get_mut(room)
            .filter(|meeting| meeting.staged(agent))
            .ok_or(ShowRefusal::NotYours)?;
        let mut out = Outcome::default();
        meeting.clear_stage(room, None, &mut out);
        Ok(out)
    }

    /// The agent has the stage of `room`'s meeting.
    pub(crate) fn has_stage(&self, room: &str, agent: &str) -> bool {
        self.meetings
            .get(room)
            .is_some_and(|meeting| meeting.staged(agent))
    }

    /// The locas where an agent has the stage now, and the agent, for the
    /// sweep.
    pub(crate) fn staged_agents(&self) -> Vec<(String, String)> {
        self.meetings
            .iter()
            .filter_map(|(room, meeting)| {
                let stage = meeting.stage.as_ref()?;
                Some((room.clone(), stage.agent.clone()))
            })
            .collect()
    }

    /// The name the meeting holds an agent by.
    pub(crate) fn agent_name(&self, room: &str, agent: &str) -> Option<String> {
        let meeting = self.meetings.get(room)?;
        meeting.agents.name_of(agent).map(str::to_string)
    }

    /// The stage of `room` ends by itself (its loca turned Meeting off, or
    /// its agent's messages wait for approval).
    pub(crate) fn end_stage(&mut self, room: &str) -> Outcome {
        let mut out = Outcome::default();
        if let Some(meeting) = self.meetings.get_mut(room) {
            meeting.clear_stage(room, None, &mut out);
        }
        out
    }

    /// What one seated socket hears of the stage now, for one whose queue
    /// was full when it changed: also that no agent has it.
    pub(crate) fn stage_now(&self, room: &str, socket: SocketId) -> Option<AudioServerFrame> {
        let meeting = self.meetings.get(room)?;
        meeting.socket_seat(socket)?;
        meeting.stage_frame(room).or_else(|| {
            Some(AudioServerFrame::MeetingStage {
                room: room.to_string(),
                agent: None,
                name: None,
                by: None,
                view: None,
            })
        })
    }
}
