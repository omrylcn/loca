//! The rings of calls into a Meeting (MEET-11): who is rung, by whom, on which devices, until when, and how often; pure and in memory.
//!
//! One ring per person called, whoever calls: the map is keyed by them. A
//! ring that was accepted stays as [`Phase::Taken`], the place held for the
//! person's page until it has joined ([`TAKEN_MS`]). Nothing here is stored:
//! a restart forgets every ring, and an answer to a forgotten one finds
//! nothing.
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use protocol::audio::{AudioPeer, RING_TIMEOUT_MS};
use protocol::media::CallId;

use super::book::Book;
use super::types::SocketId;

/// How long an accepted call holds a place for the person's page.
pub(crate) const TAKEN_MS: u64 = 30_000;
/// How long someone who declined is not rung again from the same loca.
pub(crate) const DECLINED_MS: u64 = 60_000;
/// How many people one meeting rings at a time.
pub(crate) const RINGS_PER_MEETING: usize = 4;
/// How many calls one person may try in a minute, and how many of them to
/// the same person.
pub(crate) const TRIES_PER_MINUTE: usize = 10;
pub(crate) const TRIES_AT_ONE: usize = 3;
const TRIES_WINDOW_MS: u64 = 60_000;
/// How often one person may ask for the list.
pub(crate) const LIST_EVERY_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Ringing,
    /// Accepted: their page is on its way to the meeting.
    Taken,
}

#[derive(Debug, Clone)]
pub(crate) struct Ring {
    pub(crate) id: String,
    pub(crate) room: String,
    pub(crate) call: CallId,
    pub(crate) caller: AudioPeer,
    /// Who the seat's invite is issued by (`invitation_issuer`).
    pub(crate) issuer: String,
    pub(crate) callee: AudioPeer,
    /// The loca's name, as the person called is told it.
    pub(crate) loca: String,
    pub(crate) sockets: BTreeSet<SocketId>,
    pub(crate) phase: Phase,
    /// Monotonic milliseconds.
    pub(crate) until: u64,
}

/// Why a ring is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The caller stopped it, or left the meeting.
    Cancelled,
    Declined,
    /// Nobody answered in time, or an accepted call's page never came.
    Timeout,
    /// The person sits in this meeting.
    Joined,
    /// The person sits in another meeting.
    Elsewhere,
    /// Every device of theirs is gone.
    Away,
    /// The meeting it called into is over.
    MeetingOver,
    /// A right it rested on is gone.
    Lost,
    /// No place is left, in the meeting or in the loca.
    Full,
}

impl End {
    /// `meeting_ring_ended.reason`, for the person called.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            End::Cancelled | End::Away => "cancelled",
            End::Declined => "declined",
            End::Timeout => "timeout",
            End::Joined | End::Elsewhere => "answered_elsewhere",
            End::MeetingOver => "ended",
            End::Lost => "unavailable",
            End::Full => "full",
        }
    }

    /// `meeting_call_state.state`, for the caller. A lost right reads as an
    /// unanswered call: which right went is not theirs to know.
    pub(crate) fn state(self) -> &'static str {
        match self {
            End::Cancelled | End::MeetingOver => "cancelled",
            End::Declined => "declined",
            End::Timeout | End::Lost => "no_answer",
            End::Joined => "joined",
            End::Elsewhere => "busy",
            End::Away => "away",
            End::Full => "full",
        }
    }
}

impl Ring {
    /// Whether it is over, from the meetings and the clock alone. An
    /// accepted ring outlives its caller's seat and its devices: the person
    /// said yes, and a page may be opening its channel again.
    pub(crate) fn over(&self, now: u64, book: &Book) -> Option<End> {
        let meeting = book.meetings.get(&self.room);
        if meeting.is_none_or(|meeting| meeting.call != self.call) {
            return Some(End::MeetingOver);
        }
        match book.room_of(&self.callee.principal_id) {
            Some(room) if room == self.room => return Some(End::Joined),
            Some(_) => return Some(End::Elsewhere),
            None => {}
        }
        if self.phase == Phase::Ringing {
            if book.seat(&self.room, &self.caller.principal_id).is_none() {
                return Some(End::Cancelled);
            }
            if self.sockets.is_empty() {
                return Some(End::Away);
            }
        }
        (now >= self.until).then_some(End::Timeout)
    }
}

#[derive(Default)]
pub(crate) struct Rings {
    open: BTreeMap<String, Ring>,
    /// Until when a person who declined is left alone, by loca: a meeting
    /// ended and started again does not ring them sooner.
    declined: HashMap<(String, String), u64>,
    /// The calls each person tried in the last minute: whom, and when.
    tries: HashMap<String, VecDeque<(String, u64)>>,
    asked: HashMap<String, u64>,
}

impl Rings {
    /// The ring of this person, whoever calls them.
    pub(crate) fn of(&self, callee: &str) -> Option<&Ring> {
        self.open.get(callee)
    }

    pub(crate) fn by_id(&self, id: &str) -> Option<&Ring> {
        self.open.values().find(|ring| ring.id == id)
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = &Ring> {
        self.open.values()
    }

    pub(crate) fn start(&mut self, ring: Ring) {
        self.open.insert(ring.callee.principal_id.clone(), ring);
    }

    pub(crate) fn take(&mut self, callee: &str) -> Option<Ring> {
        self.open.remove(callee)
    }

    /// The person's ring becomes the place held for them.
    /// `by` is the one device it stays with.
    pub(crate) fn taken(&mut self, callee: &str, now: u64, by: SocketId) {
        if let Some(ring) = self.open.get_mut(callee) {
            ring.phase = Phase::Taken;
            ring.until = now + TAKEN_MS;
            ring.sockets = BTreeSet::from([by]);
        }
    }

    /// A device that closed its channel rings no more.
    pub(crate) fn keep_sockets<T>(&mut self, open: &BTreeMap<SocketId, T>) {
        for ring in self.open.values_mut() {
            ring.sockets.retain(|socket| open.contains_key(socket));
        }
    }

    /// The places held in `room` for people who accepted, `but` aside.
    pub(crate) fn places_held(&self, room: &str, but: &str, now: u64) -> usize {
        self.open
            .values()
            .filter(|ring| {
                ring.phase == Phase::Taken
                    && ring.until > now
                    && ring.room == room
                    && ring.callee.principal_id != but
            })
            .count()
    }

    pub(crate) fn ringing_in(&self, room: &str) -> usize {
        self.open
            .values()
            .filter(|ring| ring.phase == Phase::Ringing && ring.room == room)
            .count()
    }

    pub(crate) fn note_declined(&mut self, room: &str, callee: &str, now: u64) {
        self.declined
            .insert((room.to_string(), callee.to_string()), now + DECLINED_MS);
    }

    pub(crate) fn declined_lately(&self, room: &str, callee: &str, now: u64) -> bool {
        self.declined
            .get(&(room.to_string(), callee.to_string()))
            .is_some_and(|until| *until > now)
    }

    /// Count one try, or refuse it. Every try counts, the refused ones too:
    /// "busy" is no free way to ask whether someone is in a call.
    pub(crate) fn may_try(&mut self, caller: &str, callee: &str, now: u64) -> bool {
        let tries = self.tries.entry(caller.to_string()).or_default();
        tries.retain(|(_, at)| now.saturating_sub(*at) < TRIES_WINDOW_MS);
        let at_one = tries.iter().filter(|(whom, _)| whom == callee).count();
        if tries.len() >= TRIES_PER_MINUTE || at_one >= TRIES_AT_ONE {
            return false;
        }
        tries.push_back((callee.to_string(), now));
        true
    }

    /// The list, at most once every [`LIST_EVERY_MS`] for each person.
    pub(crate) fn may_list(&mut self, asker: &str, now: u64) -> bool {
        let early = self
            .asked
            .get(asker)
            .is_some_and(|at| now.saturating_sub(*at) < LIST_EVERY_MS);
        if !early {
            self.asked.insert(asker.to_string(), now);
        }
        !early
    }

    /// As if a minute had passed since every try.
    #[cfg(test)]
    pub(crate) fn forget_counts(&mut self) {
        self.tries.clear();
        self.asked.clear();
    }

    /// What is past its time is forgotten.
    pub(crate) fn tick(&mut self, now: u64) {
        self.declined.retain(|_, until| *until > now);
        self.tries.retain(|_, tries| {
            tries.retain(|(_, at)| now.saturating_sub(*at) < TRIES_WINDOW_MS);
            !tries.is_empty()
        });
        self.asked
            .retain(|_, at| now.saturating_sub(*at) < LIST_EVERY_MS);
    }
}

/// When a ring that starts at `now` ends unanswered.
pub(crate) fn rings_until(now: u64) -> u64 {
    now + RING_TIMEOUT_MS
}
