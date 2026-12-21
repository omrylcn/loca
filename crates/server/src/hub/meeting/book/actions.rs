//! What people do to seats in a meeting: their own microphone and hand, and what an Operator or rank does to others.
//!
//! Whether the actor may is the channel's to decide (`channel.rs`, by the
//! loca's moderation rules); the book only changes the seats.
use protocol::audio::AudioServerFrame;
use protocol::media::ToMedia;

use super::{Book, Going, Now, Outcome, Refusal, SocketId};

impl Book {
    /// The person's own microphone. Unmuting clears who muted them.
    pub(crate) fn mute(
        &mut self,
        socket: SocketId,
        room: &str,
        muted: bool,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        let seat = &mut meeting.seats[index];
        if seat.muted == muted {
            return Ok(out);
        }
        seat.muted = muted;
        seat.muted_by = None;
        out.media(ToMedia::Muted {
            call: meeting.call.clone(),
            seat: seat.seat,
            muted,
        });
        self.roster(room, &mut out);
        Ok(out)
    }

    /// Raise or lower one's own hand. A raised hand keeps its first moment.
    pub(crate) fn hand(
        &mut self,
        now: Now,
        socket: SocketId,
        room: &str,
        raised: bool,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let seat = &mut meeting.seats[index];
        let mut out = Outcome::default();
        let hand = match (raised, seat.hand_at) {
            (true, Some(at)) => Some(at),
            (true, None) => Some(now.wall),
            (false, _) => None,
        };
        if hand != seat.hand_at {
            seat.hand_at = hand;
            self.roster(room, &mut out);
        }
        Ok(out)
    }

    /// Lower someone's hand. `None` when they are not seated there.
    pub(crate) fn hand_lower(&mut self, room: &str, principal: &str) -> Option<Outcome> {
        let meeting = self.meetings.get_mut(room)?;
        let index = meeting.position(principal)?;
        let mut out = Outcome::default();
        if meeting.seats[index].hand_at.take().is_some() {
            self.roster(room, &mut out);
        }
        Some(out)
    }

    /// Mute someone on behalf of `by` (a name): media drops their sound as a
    /// self-mute, they are told who did it, and they may unmute. Someone
    /// already muted is left as they are. `None` when they are not seated.
    pub(crate) fn mute_person(&mut self, room: &str, principal: &str, by: &str) -> Option<Outcome> {
        let mut out = Outcome::default();
        self.mute_one(room, principal, by, &mut out)?;
        self.roster(room, &mut out);
        Some(out)
    }

    /// Mute each of `principals` as `mute_person` does, with one roster.
    pub(crate) fn mute_many(&mut self, room: &str, principals: &[String], by: &str) -> Outcome {
        let mut out = Outcome::default();
        let mut changed = false;
        for principal in principals {
            changed |= self.mute_one(room, principal, by, &mut out) == Some(true);
        }
        if changed {
            self.roster(room, &mut out);
        }
        out
    }

    /// `Some(true)` when the person was muted now.
    fn mute_one(
        &mut self,
        room: &str,
        principal: &str,
        by: &str,
        out: &mut Outcome,
    ) -> Option<bool> {
        let meeting = self.meetings.get_mut(room)?;
        let index = meeting.position(principal)?;
        let seat = &mut meeting.seats[index];
        if seat.muted {
            return Some(false);
        }
        seat.muted = true;
        seat.muted_by = Some(by.to_string());
        out.media(ToMedia::Muted {
            call: meeting.call.clone(),
            seat: seat.seat,
            muted: true,
        });
        if let Some(socket) = seat.socket() {
            out.send(
                socket,
                AudioServerFrame::MeetingMutedBy {
                    room: room.to_string(),
                    by: by.to_string(),
                },
            );
        }
        Some(true)
    }

    /// Take a person out and keep them out until the meeting ends. `None`
    /// when they are not seated there.
    pub(crate) fn evict(
        &mut self,
        now: Now,
        room: &str,
        principal: &str,
        by: &str,
    ) -> Option<Outcome> {
        self.meetings.get(room)?.position(principal)?;
        let mut out = Outcome::default();
        self.take_out_by(now, room, principal, Going::Evicted, Some(by), &mut out);
        self.roster(room, &mut out);
        Some(out)
    }

    /// Take out a person who may no longer be in the loca's meeting, as the
    /// caller judged the page `conn`. Not kept out: they may join again once
    /// they may. `None` when they are not seated there, or their seat has
    /// since moved to another page, which the judgement was not about.
    pub(crate) fn drop_ineligible(
        &mut self,
        now: Now,
        room: &str,
        principal: &str,
        conn: &str,
    ) -> Option<Outcome> {
        let meeting = self.meetings.get(room)?;
        if meeting.seats[meeting.position(principal)?].conn != conn {
            return None;
        }
        let mut out = Outcome::default();
        self.take_out(now, room, principal, Going::Ineligible, &mut out);
        self.roster(room, &mut out);
        Some(out)
    }
}
