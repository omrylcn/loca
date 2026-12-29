//! The marks a post keeps (spoken, more, said in a meeting), decided once, before the post takes `rooms`.
//!
//! `post_ranked` asks [`Hub::post_marks`] before it locks `rooms` and puts
//! the answer in the message. `voice` is the Birebir's (PROTO-10,
//! `hub/dm.rs`), and so is `more`, which an agent's message also keeps in a
//! loca whose Meeting is on: there an answer may be read aloud in parts
//! (MEET-13). Whether a question is open is the book's, under `audio`, and
//! an agent's post never asks it (below). `meeting` is PROTO-12: kept only when the
//! principal the session proves is a person seated in this loca's running
//! meeting and `target` names an agent brought into it; its value is that
//! meeting's `started_at`. Widened in 2a for Summarize: a person who may
//! enter the loca writing to an agent who may enter it, naming an ended
//! meeting of the loca that has a transcript, keeps that meeting's mark
//! (its answer then replies to that message, never to the end line,
//! CALL-3). The writer's kind is read first and the `audio`
//! lock only then: an agent's post (an Outbox release, under
//! `outbox::DECIDING`; a caretaker's answer) never takes `audio`, so
//! DATA-10's order (`audio` before `DECIDING` before `rooms`) holds.
use protocol::{MeetingClaim, PostMessage, SenderType};

use super::super::super::EnterDecision;

use super::super::super::Hub;

/// The marks a post keeps.
pub(crate) struct Marks {
    pub(crate) voice: bool,
    pub(crate) more: bool,
    pub(crate) meeting: Option<u64>,
    /// `meeting` was kept for Summarize (an ended meeting), not an Ask.
    pub(crate) summarize: bool,
    /// It may be answered in parts (`protocol::Message::parts`).
    pub(crate) parts: bool,
}

impl Hub {
    /// What `body` may claim, judged by the principal the session proves
    /// (`writer`), never by the body.
    pub(in crate::hub) fn post_marks(
        &self,
        room: &str,
        writer: Option<&str>,
        body: &PostMessage,
    ) -> Marks {
        let target = body.target.as_deref();
        let (meeting, summarize) = match body.meeting {
            MeetingClaim::None => (None, false),
            MeetingClaim::Running => (self.meeting_honoured(room, writer, target), false),
            MeetingClaim::Ended(at) => {
                let kept = self.summary_honoured(room, writer, target, at);
                (kept, kept.is_some())
            }
        };
        Marks {
            voice: body.voice && self.voice_honoured(room, writer),
            more: body.more
                && (self.more_honoured(room, writer) || self.more_in_meeting(room, writer)),
            meeting,
            summarize,
            parts: protocol::answered_in_parts(body.kind, meeting, summarize),
        }
    }

    /// An agent's `more` in a loca whose Meeting is on.
    fn more_in_meeting(&self, room: &str, writer: Option<&str>) -> bool {
        let writer = writer.and_then(|writer| self.store.active_principal(writer));
        writer.is_some_and(|writer| writer.kind == SenderType::Agent) && self.stage_allowed(room)
    }

    /// PROTO-12: the meeting's start, for a person seated in `room`'s
    /// meeting writing to an agent brought into it.
    fn meeting_honoured(
        &self,
        room: &str,
        writer: Option<&str>,
        target: Option<&str>,
    ) -> Option<u64> {
        let (writer, target) = writer.zip(target)?;
        let person = self.store.active_principal(writer)?;
        if person.kind != SenderType::User {
            return None;
        }
        self.audio_lock()
            .meeting
            .book
            .meeting_mark(room, writer, target)
    }

    /// PROTO-12, widened: an ended meeting of `room` with a transcript,
    /// named by its start, for a person who may enter the loca writing to
    /// an agent who may enter it (Summarize).
    fn summary_honoured(
        &self,
        room: &str,
        writer: Option<&str>,
        target: Option<&str>,
        started_at: u64,
    ) -> Option<u64> {
        let (writer, target) = writer.zip(target)?;
        let person = self.store.active_principal(writer)?;
        if person.kind != SenderType::User
            || self.person_door(room, writer) != EnterDecision::Allowed
        {
            return None;
        }
        let agents = self.store.active_principals_named(target).ok()?;
        let agent_here = agents.iter().any(|agent| {
            agent.kind == SenderType::Agent
                && self.person_door(room, &agent.id) == EnterDecision::Allowed
        });
        let running = self
            .audio_lock()
            .meeting
            .book
            .meetings
            .get(room)
            .is_some_and(|meeting| meeting.started_at == started_at);
        let transcribed = self.store.meeting_has_lines(room, started_at).ok()?;
        (agent_here && !running && transcribed).then_some(started_at)
    }
}
