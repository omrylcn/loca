//! A returning page taking back the seat media still holds for it, with its `meeting_joined` key: no new connection, the sound never stops.
//!
//! After this server restarted, media's seats are held for nobody known
//! (ghosts, `media.rs`). A page that proves one of them (the key binds the
//! call, the seat, the person and the page) is seated there again with the
//! mute and hand it kept, and media is told the mute; nothing is admitted
//! and no offer is made. A key that proves nothing, or a seat media no
//! longer holds connected, is a fresh join.
use protocol::media::ToMedia;

use super::{proven, Book, Endpoint, Going, Link, Now, Outcome, Refusal, Seat};
use crate::hub::audio::meeting::types::{Claim, JoinRequest};

impl Book {
    /// The seat the request proves, taken back; `None` to join afresh.
    pub(super) fn take_back(
        &mut self,
        now: Now,
        request: &JoinRequest<'_>,
    ) -> Option<Result<Outcome, Refusal>> {
        let claim = request.claim.as_ref()?;
        let meeting = self.meetings.get_mut(request.room)?;
        let ghost = *meeting.ghosts.get(&claim.seat)?;
        if !proven(&self.key, &meeting.call, claim.seat, request) {
            return None;
        }
        // Every refusal is decided before anything changes (review 2, M1).
        if meeting.evicted.contains(request.principal) {
            return Some(Err(Refusal::Forbidden));
        }
        let busy_elsewhere = self.meetings.values().any(|other| {
            other.seats.iter().any(|seat| {
                seat.principal == request.principal && matches!(seat.endpoint, Endpoint::Here(_))
            })
        });
        if busy_elsewhere {
            return Some(Err(Refusal::Busy));
        }
        let mut out = Outcome::default();
        // A seat the person still holds away in another meeting goes, as
        // for a fresh join: one person never holds two seats.
        let elsewhere = self
            .meetings
            .iter()
            .find(|(_, other)| other.position(request.principal).is_some())
            .map(|(room, _)| room.clone());
        if let Some(other) = elsewhere {
            self.take_out(now, &other, request.principal, Going::Lost, &mut out);
            self.roster(&other, &mut out);
        }
        let screens = self.screens;
        let meeting = self.meetings.get_mut(request.room)?;
        meeting.ghosts.remove(&claim.seat);
        meeting.note_presence(now);
        // A return keeps its own seat number. Its sound still flowing, the
        // peer connection stays (media is told the mute); its sound gone,
        // media makes the seat anew and offers again (review 3, S2). Either
        // way it is no new seat: the join rate does not count it.
        let muted = claim.muted || ghost.muted;
        let link = if ghost.connected {
            Link::Connected
        } else {
            Link::Admitting { since: now.mono }
        };
        let seat = Seat {
            seat: claim.seat,
            principal: request.principal.to_string(),
            name: request.name.to_string(),
            conn: request.conn.to_string(),
            endpoint: Endpoint::Here(request.socket),
            link,
            muted,
            muted_by: None,
            hand_at: claim.hand.then_some(now.wall),
            rank: request.rank,
            readmitted: None,
            failures: 0,
            // Media's number for a connection this server did not see made
            // is learned from the first transcript line of it.
            offers: Vec::new(),
            screen: super::screen::Side {
                takes: request.screen,
                stopped_by: None,
                paused: ghost.paused.filter(|_| ghost.connected),
            },
        };
        if ghost.connected {
            out.media(ToMedia::Muted {
                call: meeting.call.clone(),
                seat: claim.seat,
                muted,
            });
        } else {
            super::screen::admit(&meeting.call, &seat, None, screens, &mut out);
        }
        meeting.insert(seat);
        Some(Ok(self.joined(request, claim.seat, out)))
    }

    /// A held seat whose proven claim was refused for the person's rights
    /// goes at media at once, rather than forward their audio until its
    /// hold runs out (review 2, nit 5).
    pub(crate) fn release_claimed(&mut self, room: &str, claim: &Claim) -> Outcome {
        let mut out = Outcome::default();
        self.release_ghost(room, claim.seat, true, &mut out);
        out
    }

    /// The request proves a seat media still holds for nobody known,
    /// connected or not: its person may take it back as a return, without
    /// a seat in the loca and through the extension switched off; every
    /// right is still asked (review 3, S2, the lead's decision).
    pub(crate) fn claims_held_seat(
        &self,
        room: &str,
        principal: &str,
        conn: &str,
        claim: &Claim,
    ) -> bool {
        self.meetings.get(room).is_some_and(|meeting| {
            meeting.ghosts.contains_key(&claim.seat)
                && self
                    .key
                    .proves_seat(&claim.key, &meeting.call, claim.seat, principal, conn)
        })
    }
}
