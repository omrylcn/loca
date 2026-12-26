//! What the book shows of a meeting: its roster (people, agents, the transcript's state) and the `meetings` summaries.
//!
//! Both are whole lists made from memory: a roster carries a `rev` rising
//! across the book, so a lost or reordered one is repaired by the next.
use protocol::audio::{AudioServerFrame, MeetingPerson, MeetingSummary};

use super::{Book, Effect, Outcome, CAP};

impl Book {
    /// The meeting's whole list with the next `rev`, to everyone who sees it.
    pub(super) fn roster(&mut self, room: &str, out: &mut Outcome) {
        if let Some(frame) = self.roster_frame(room) {
            out.effects.push(Effect::Roster {
                room: room.to_string(),
                frame,
            });
        }
    }

    /// The roster as one frame, with the next `rev`.
    pub(crate) fn roster_frame(&mut self, room: &str) -> Option<AudioServerFrame> {
        let meeting = self.meetings.get(room)?;
        self.rev += 1;
        Some(AudioServerFrame::MeetingRoster {
            room: room.to_string(),
            rev: self.rev,
            started_at: meeting.started_at,
            started_by_rank: meeting.started_by_rank,
            people: meeting
                .seats
                .iter()
                .map(|seat| MeetingPerson {
                    principal_id: seat.principal.clone(),
                    name: seat.name.clone(),
                    seat: seat.seat,
                    rank: seat.rank,
                    state: seat.state(),
                    muted: seat.muted,
                    muted_by: seat.muted_by.clone(),
                    hand_at: seat.hand_at,
                })
                .collect(),
            agents: meeting.agents.roster(),
            transcript: meeting
                .transcript
                .roster(&meeting.seats, self.transcriber()),
            screen: meeting.sharer().map(|seat| seat.principal.clone()),
        })
    }

    /// Every meeting, as `meetings` lists it.
    pub(crate) fn summaries(&self) -> Vec<MeetingSummary> {
        self.meetings
            .iter()
            .map(|(room, meeting)| MeetingSummary {
                room: room.clone(),
                count: meeting.held() as u32,
                started_at: meeting.started_at,
                full: meeting.held() >= usize::from(CAP),
                agents: meeting.agents.count(),
                transcript: meeting.transcript.shown_on(),
                calls: false,
            })
            .collect()
    }
}
