//! The meeting book: who sits in each loca's Meeting, seat by seat, and every rule of a seat's life.
//!
//! The book is a plain state machine. It has no clock (every change is given
//! a [`Now`]), sends nothing (it answers with frames and media messages, as
//! values) and reads no store. Every change yields the whole new roster with
//! a rising `rev`, so a lost or reordered frame is repaired by the next one.
//! Nothing in it is stored: a meeting lives in memory and in the media
//! process, which is what a restart reconciles against (`media.rs`).
//!
//! A seat is held while its person's audio socket is here or its media
//! connection is up (design §4.3): a socket that closes leaves the seat
//! `away` for up to [`MEDIA_HOLD_MS`] while the media connection lives, and
//! for the grace of how it went ([`GRACE_LOST_MS`], [`GRACE_UNLOAD_MS`],
//! [`GRACE_RESTART_MS`]) counted from the moment both were gone.
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use protocol::audio::{AudioServerFrame, MeetingSeatState};
use protocol::media::{CallId, ToMedia};

use super::types::{
    Effect, Ended, JoinRequest, LeftReason, Now, Outcome, Participant, Refusal, SocketId,
};

mod actions;
pub(crate) mod agents;
mod claim;
pub(crate) mod media;
mod rate;
mod roster;
mod screen;
pub(crate) mod stage;
pub(crate) mod transcript;
pub(crate) mod voice;
use rate::{count_join, note_join, recent_joins};
pub(crate) use rate::{JOINS_PER_MINUTE, JOIN_WINDOW_MS};

/// The most seats a meeting has; a seat held away counts.
pub(crate) const CAP: u8 = protocol::audio::meeting::MEETING_CAP;
/// How long a seat waits for its page after its socket closed and its media
/// connection is gone too (the Birebir hold, `REJOIN_MS`).
pub(crate) const GRACE_LOST_MS: u64 = protocol::audio::REJOIN_MS;
/// How long a seat waits after its page said it is closing.
pub(crate) const GRACE_UNLOAD_MS: u64 = 5_000;
/// How long a seat the media process still holds after a restart of this
/// server waits for its person (design §4.3).
pub(crate) const GRACE_RESTART_MS: u64 = 45_000;
/// How long a seat whose socket closed is held while its media connection
/// is up: the person hears and speaks meanwhile (design §4.3).
pub(crate) const MEDIA_HOLD_MS: u64 = 300_000;
/// How long a page whose seat was released for loss is told `lost` when it
/// comes back, instead of being seated again unasked.
pub(crate) const LOST_MEMO_MS: u64 = 10 * 60_000;
const MAX_CONN_LEN: usize = 64;
const MAX_ROOM_LEN: usize = 128;

/// A page load's id: made by the page, opaque to the server, bounded like a
/// Birebir `call_id`.
pub(crate) fn valid_conn(conn: &str) -> bool {
    !conn.is_empty()
        && conn.len() <= MAX_CONN_LEN
        && conn
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

pub(crate) fn valid_room(room: &str) -> bool {
    !room.is_empty() && room.len() <= MAX_ROOM_LEN
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Endpoint {
    Here(SocketId),
    /// The socket went at `since` (monotonic); `grace` is how long the seat
    /// then waits once its media connection is gone too.
    Away {
        since: u64,
        grace: u64,
    },
}

/// The seat's media connection, as this server knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Link {
    /// `admit` sent at `since`; no offer yet.
    Admitting {
        since: u64,
    },
    /// Offer `n` passed on; the answer must have its media lines exactly.
    Offered {
        n: u32,
        lines: media::Lines,
        since: u64,
    },
    /// The answer went to media at `since`; the connection is being made.
    Answered {
        since: u64,
    },
    Connected,
    /// Media holds nothing for the seat since `since`.
    Lost {
        since: u64,
    },
}

impl Link {
    /// Since when the seat has had no live media connection; `None` while it has one.
    fn down_since(self) -> Option<u64> {
        match self {
            Link::Connected => None,
            Link::Admitting { since }
            | Link::Offered { since, .. }
            | Link::Answered { since }
            | Link::Lost { since } => Some(since),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Seat {
    pub(super) seat: u8,
    pub(super) principal: String,
    pub(super) name: String,
    pub(super) conn: String,
    pub(super) endpoint: Endpoint,
    pub(super) link: Link,
    pub(super) muted: bool,
    pub(super) muted_by: Option<String>,
    pub(super) hand_at: Option<u64>,
    /// The person's moderation rank in the loca (`MeetingPerson::rank`).
    pub(super) rank: u8,
    /// The monotonic moment the server last asked media to admit this seat
    /// on its own (a media `lost` while the page is here).
    pub(super) readmitted: Option<u64>,
    /// The server's own admits of this seat since its connection was last
    /// up (`media.rs`, bounded by `READMIT_TRIES`).
    pub(super) failures: u8,
    /// Media's numbers of this occupant's offers, newest last: a transcript
    /// line names the seat and one of them (`book/transcript.rs`).
    pub(super) offers: Vec<u32>,
    screen: screen::Side,
}

impl Seat {
    fn socket(&self) -> Option<SocketId> {
        match self.endpoint {
            Endpoint::Here(socket) => Some(socket),
            Endpoint::Away { .. } => None,
        }
    }

    /// Present: its page is here or its audio flows.
    fn present(&self) -> bool {
        matches!(self.endpoint, Endpoint::Here(_)) || self.link == Link::Connected
    }

    /// The seat's hold ran out at `now`.
    fn expired(&self, now: u64) -> bool {
        let Endpoint::Away { since, grace } = self.endpoint else {
            return false;
        };
        match self.link.down_since() {
            None => now >= since + MEDIA_HOLD_MS,
            Some(down) => now >= since.max(down) + grace,
        }
    }

    fn state(&self) -> MeetingSeatState {
        match (self.endpoint, self.link) {
            (Endpoint::Away { .. }, _) => MeetingSeatState::Away,
            (Endpoint::Here(_), Link::Connected) => MeetingSeatState::Connected,
            (Endpoint::Here(_), _) => MeetingSeatState::Connecting,
        }
    }
}

/// A seat the media process holds for a person this server does not know:
/// found at the first `hello` after this server started. Nobody can be
/// judged for it, so it is held only [`GRACE_RESTART_MS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ghost {
    pub(super) connected: bool,
    /// Media reports the seat muted: it stays muted when taken back.
    pub(super) muted: bool,
    /// Media's word on the picture it is sent, as `screen::Side::paused`.
    paused: Option<bool>,
    pub(super) until: u64,
}

#[derive(Debug, Clone)]
pub(super) struct Meeting {
    pub(super) call: CallId,
    pub(super) started_at: u64,
    pub(super) started_by_rank: u8,
    pub(super) peak: usize,
    /// The last moment (wall clock) a seat was present; the end when it ends.
    pub(super) last_here: u64,
    /// In seat order.
    pub(super) seats: Vec<Seat>,
    pub(super) ghosts: BTreeMap<u8, Ghost>,
    /// Out until this meeting ends.
    pub(super) evicted: BTreeSet<String>,
    /// Taken back while its eviction rows could not be read: no one not
    /// seated comes in until the sweep has read them.
    pub(super) evictions_unread: bool,
    /// The agents brought in (MEET-8): no seat, no sound, memory only.
    pub(super) agents: agents::Agents,
    /// Its transcript, memory only: `off` until a person turns it on.
    pub(super) transcript: transcript::Transcript,
    /// The seat whose screen everyone sees (`screen.rs`).
    pub(super) sharer: Option<u8>,
    /// The stage while an agent has it (`stage.rs`); never beside a sharer.
    stage: Option<stage::Stage>,
    /// Its agents' answers read aloud (`voice.rs`).
    voice: voice::Voice,
}

impl Meeting {
    fn held(&self) -> usize {
        self.seats.len() + self.ghosts.len()
    }

    pub(super) fn position(&self, principal: &str) -> Option<usize> {
        self.seats
            .iter()
            .position(|seat| seat.principal == principal)
    }

    fn socket_seat(&self, socket: SocketId) -> Option<usize> {
        self.seats
            .iter()
            .position(|seat| seat.endpoint == Endpoint::Here(socket))
    }

    fn by_number(&self, number: u8) -> Option<usize> {
        self.seats.iter().position(|seat| seat.seat == number)
    }

    fn free_seat(&self) -> Option<u8> {
        (1..=CAP).find(|n| self.by_number(*n).is_none() && !self.ghosts.contains_key(n))
    }

    /// Whoever is present was present until now.
    fn note_presence(&mut self, now: Now) {
        let ghost_up = self.ghosts.values().any(|ghost| ghost.connected);
        if ghost_up || self.seats.iter().any(Seat::present) {
            self.last_here = self.last_here.max(now.wall);
        }
    }

    fn insert(&mut self, seat: Seat) {
        let at = self
            .seats
            .iter()
            .position(|other| other.seat > seat.seat)
            .unwrap_or(self.seats.len());
        self.seats.insert(at, seat);
        // A seat held for someone unknown after a restart is likely the seat
        // of a person who comes back: it is not counted twice.
        self.peak = self.peak.max(self.seats.len());
    }

    pub(super) fn here_sockets(&self) -> Vec<SocketId> {
        self.seats.iter().filter_map(Seat::socket).collect()
    }
}

/// How a seat goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Going {
    /// The person left: told so.
    Left,
    /// Its hold ran out: nobody is told, the page hears `lost` on return.
    Lost,
    /// Media lost a connection that never came up, the page being here: it
    /// is told `lost` now, and its next join seats it.
    Unconnected,
    Evicted,
    Ineligible,
}

#[derive(Default)]
pub(crate) struct Book {
    pub(super) meetings: BTreeMap<String, Meeting>,
    /// When (monotonic) each person's recent new seats began.
    joins: HashMap<String, VecDeque<u64>>,
    /// The last roster's `rev`, one counter for the whole book.
    rev: u64,
    /// Pages whose seat in a loca's meeting was released for loss, until
    /// when they hear `lost` there.
    lost: HashMap<(String, String, String), u64>,
    /// What call ids are sealed and seat keys made with (`callid.rs`).
    pub(crate) key: super::callid::CallKey,
    /// Whether a transcriber can be reached, as the links last said.
    pub(super) reach: transcript::Reach,
    /// Media carries a shared screen (control version 3).
    pub(crate) screens: bool,
}

impl Book {
    /// Join, return, or move the seat to this page.
    pub(crate) fn join(&mut self, now: Now, request: &JoinRequest<'_>) -> Result<Outcome, Refusal> {
        if !valid_room(request.room) || !valid_conn(request.conn) {
            return Err(Refusal::Forbidden);
        }
        // Whom this meeting evicted is not known yet: no new seat, no
        // take-back, until it is (try again).
        if self.meetings.get(request.room).is_some_and(|meeting| {
            meeting.evictions_unread && meeting.position(request.principal).is_none()
        }) {
            return Err(Refusal::Unavailable);
        }
        let listed = self
            .meetings
            .get(request.room)
            .and_then(|meeting| meeting.position(request.principal));
        match listed {
            Some(index) => self.rejoin(now, request, index),
            None => match self.take_back(now, request) {
                Some(taken) => taken,
                None => self.seat_new(now, request),
            },
        }
    }

    /// The person is seated here: the same page returns, or another takes the seat.
    fn rejoin(
        &mut self,
        now: Now,
        request: &JoinRequest<'_>,
        index: usize,
    ) -> Result<Outcome, Refusal> {
        let room = request.room;
        let screens = self.screens;
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::Unavailable)?;
        let mut out = Outcome::default();
        meeting.note_presence(now);
        let seat = &mut meeting.seats[index];
        let previous = seat.endpoint;
        if seat.conn != request.conn && matches!(previous, Endpoint::Here(_)) && !request.replace {
            return Err(Refusal::Elsewhere);
        }
        // Another page, or a connection made anew, counts like a new seat
        // (review S6): media rebuilds the seat each time.
        if seat.conn != request.conn || seat.link != Link::Connected {
            count_join(&mut self.joins, request.principal, now)?;
        }
        // Another page, or the same page from another socket (a duplicated
        // tab keeps its `conn`): the socket that had the seat is told.
        if let Endpoint::Here(old) = previous {
            if seat.conn != request.conn || old != request.socket {
                out.send(old, left(room, LeftReason::Replaced, None));
            }
        }
        if seat.conn != request.conn {
            seat.conn = request.conn.to_string();
            seat.failures = 0;
            seat.muted = false;
            seat.muted_by = None;
            seat.link = Link::Lost { since: now.mono };
            seat.screen = screen::Side::default();
            // The page that captured the screen no longer has the seat.
            let number = seat.seat;
            meeting.unshare(number, &mut out);
        }
        let seat = &mut meeting.seats[index];
        seat.endpoint = Endpoint::Here(request.socket);
        seat.name = request.name.to_string();
        seat.rank = request.rank;
        seat.screen.takes = request.screen;
        let number = seat.seat;
        let proven = proven(&self.key, &meeting.call, number, request);
        if let Some(claim) = request.claim.as_ref().filter(|_| proven) {
            // What the page kept while it was away: a mute or a hand it
            // raised is not lost with its socket.
            if claim.muted && !seat.muted {
                seat.muted = true;
                out.media(ToMedia::Muted {
                    call: meeting.call.clone(),
                    seat: number,
                    muted: true,
                });
            }
            if claim.hand && seat.hand_at.is_none() {
                seat.hand_at = Some(now.wall);
            }
        }
        if seat.link != Link::Connected {
            seat.link = Link::Admitting { since: now.mono };
            screen::admit(&meeting.call, seat, meeting.sharer, screens, &mut out);
        }
        meeting.note_presence(now);
        Ok(self.joined(request, number, out))
    }

    /// The person is not seated in this meeting.
    fn seat_new(&mut self, now: Now, request: &JoinRequest<'_>) -> Result<Outcome, Refusal> {
        let room = request.room;
        // One meeting per person: a seat elsewhere whose page is gone is
        // given up for this one; one whose page is here is not.
        let elsewhere = self.meetings.iter().find_map(|(other, meeting)| {
            meeting
                .position(request.principal)
                .map(|index| (other.clone(), meeting.seats[index].endpoint))
        });
        if matches!(elsewhere, Some((_, Endpoint::Here(_)))) {
            return Err(Refusal::Busy);
        }
        // The seat number owns the cap: there is none past the twelfth, and
        // a seat held away or held for someone after a restart is taken.
        let number = match self.meetings.get(room) {
            Some(meeting) if meeting.evicted.contains(request.principal) => {
                return Err(Refusal::Forbidden);
            }
            Some(meeting) => meeting.free_seat().ok_or(Refusal::Full)?,
            None => 1,
        };
        if recent_joins(&self.joins, request.principal, now) >= JOINS_PER_MINUTE {
            return Err(Refusal::Rate);
        }
        if !self.meetings.contains_key(room) && self.meetings.len() >= protocol::media::MAX_CALLS {
            tracing::warn!(
                max = protocol::media::MAX_CALLS,
                "a meeting was refused: media holds no more calls"
            );
            return Err(Refusal::Unavailable);
        }
        let mut out = Outcome::default();
        if let Some((other, _)) = elsewhere {
            self.take_out(now, &other, request.principal, Going::Lost, &mut out);
            self.roster(&other, &mut out);
        }
        let screens = self.screens;
        let meeting = self.meetings.entry(room.to_string()).or_insert_with(|| {
            out.media(ToMedia::Open {
                call: request.call.clone(),
                cap: CAP,
            });
            out.changed.insert(room.to_string());
            Meeting {
                call: request.call.clone(),
                started_at: now.wall,
                started_by_rank: request.rank,
                peak: 0,
                last_here: now.wall,
                seats: Vec::new(),
                ghosts: BTreeMap::new(),
                evicted: BTreeSet::new(),
                evictions_unread: false,
                agents: Default::default(),
                transcript: Default::default(),
                sharer: None,
                stage: None,
                voice: Default::default(),
            }
        });
        meeting.note_presence(now);
        let seat = Seat {
            seat: number,
            principal: request.principal.to_string(),
            name: request.name.to_string(),
            conn: request.conn.to_string(),
            endpoint: Endpoint::Here(request.socket),
            link: Link::Admitting { since: now.mono },
            muted: false,
            muted_by: None,
            hand_at: None,
            rank: request.rank,
            readmitted: None,
            failures: 0,
            offers: Vec::new(),
            screen: screen::Side::of(request.screen),
        };
        screen::admit(&meeting.call, &seat, None, screens, &mut out);
        meeting.insert(seat);
        note_join(&mut self.joins, request.principal, now);
        self.lost.remove(&(
            room.to_string(),
            request.principal.to_string(),
            request.conn.to_string(),
        ));
        Ok(self.joined(request, number, out))
    }

    /// The seat is held: the joining socket is told which, and everyone
    /// who sees the meeting gets its roster.
    fn joined(&mut self, request: &JoinRequest<'_>, number: u8, mut out: Outcome) -> Outcome {
        let meeting = self.meetings.get(request.room);
        let key = meeting.map_or_else(String::new, |meeting| {
            self.key
                .seat_key(&meeting.call, number, request.principal, request.conn)
        });
        let screen = meeting.and_then(|m| Some(&m.seats[m.by_number(number)?].screen));
        if let Some(stopped) = screen.and_then(|s| s.missed_stop(request.room)) {
            out.send(request.socket, stopped);
        }
        out.send(
            request.socket,
            AudioServerFrame::MeetingJoined {
                room: request.room.to_string(),
                conn: request.conn.to_string(),
                seat: number,
                key,
            },
        );
        if let Some(pause) = screen.and_then(|s| s.missed_pause(request.room)) {
            out.send(request.socket, pause);
        }
        // Before any roster, which so tells the page that no more comes.
        let held = meeting.map(|m| [m.stage_frame(request.room), m.voice_frame(request.room)]);
        for frame in held.into_iter().flatten().flatten() {
            out.send(request.socket, frame);
        }
        out.changed.insert(request.room.to_string());
        self.roster(request.room, &mut out);
        // The page that joined gets the list now, whether or not it changed
        // for the others (rosters to everyone are sent only on a change).
        if let Some(frame) = self.roster_frame(request.room) {
            out.send(request.socket, frame);
        }
        out
    }

    /// A page whose seat went for loss comes back: it hears `lost`, once,
    /// instead of being seated again unasked. `None` for any other page.
    pub(crate) fn returning_lost(
        &mut self,
        now: Now,
        room: &str,
        principal: &str,
        conn: &str,
    ) -> Option<()> {
        let key = (room.to_string(), principal.to_string(), conn.to_string());
        let until = self.lost.remove(&key)?;
        (now.mono < until).then_some(())
    }

    /// The socket's page leaves. With `unload` the page is closing: the seat
    /// is held a short while, so the next page takes it at once.
    pub(crate) fn leave(
        &mut self,
        now: Now,
        socket: SocketId,
        room: &str,
        unload: bool,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        if unload {
            meeting.note_presence(now);
            meeting.seats[index].endpoint = Endpoint::Away {
                since: now.mono,
                grace: GRACE_UNLOAD_MS,
            };
        } else {
            let principal = meeting.seats[index].principal.clone();
            self.take_out(now, room, &principal, Going::Left, &mut out);
        }
        self.roster(room, &mut out);
        Ok(out)
    }

    /// The socket closed. Its seat, if it held one, is held for the page.
    pub(crate) fn socket_lost(&mut self, now: Now, socket: SocketId) -> Outcome {
        let mut out = Outcome::default();
        let found = self.meetings.iter_mut().find_map(|(room, meeting)| {
            let index = meeting.socket_seat(socket)?;
            meeting.note_presence(now);
            meeting.seats[index].endpoint = Endpoint::Away {
                since: now.mono,
                grace: GRACE_LOST_MS,
            };
            Some(room.clone())
        });
        if let Some(room) = found {
            self.roster(&room, &mut out);
        }
        out
    }

    /// End the meeting for everyone: an actor (`by`, a name), or the loca
    /// that may no longer hold one (`by` none). `None` when it has none.
    pub(crate) fn end(&mut self, now: Now, room: &str, by: Option<&str>) -> Option<Outcome> {
        let mut meeting = self.meetings.remove(room)?;
        meeting.note_presence(now);
        let mut out = Outcome::default();
        for socket in meeting.here_sockets() {
            out.send(socket, left(room, LeftReason::Ended, by));
        }
        self.close(room, &meeting, &mut out);
        Some(out)
    }

    /// Once a second: seats and ghosts whose hold ran out go, and the rate
    /// windows forget what is older than they count.
    pub(crate) fn tick(&mut self, now: Now) -> Outcome {
        let mut out = Outcome::default();
        self.joins.retain(|_, times| {
            times.retain(|at| now.mono.saturating_sub(*at) < JOIN_WINDOW_MS);
            !times.is_empty()
        });
        self.lost.retain(|_, until| *until > now.mono);
        let expired: Vec<(String, String)> = self
            .meetings
            .iter()
            .flat_map(|(room, meeting)| {
                meeting
                    .seats
                    .iter()
                    .filter(|seat| seat.expired(now.mono))
                    .map(move |seat| (room.clone(), seat.principal.clone()))
            })
            .collect();
        let mut touched = BTreeSet::new();
        for (room, principal) in expired {
            self.take_out(now, &room, &principal, Going::Lost, &mut out);
            touched.insert(room);
        }
        let rooms: Vec<String> = self.meetings.keys().cloned().collect();
        for room in rooms {
            let Some(meeting) = self.meetings.get_mut(&room) else {
                continue;
            };
            meeting.note_presence(now);
            let gone: Vec<u8> = meeting
                .ghosts
                .iter()
                .filter(|(_, ghost)| ghost.until <= now.mono)
                .map(|(seat, _)| *seat)
                .collect();
            if gone.is_empty() {
                continue;
            }
            for seat in gone {
                self.release_ghost(&room, seat, true, &mut out);
            }
            touched.insert(room.clone());
        }
        for room in touched {
            self.roster(&room, &mut out);
        }
        out
    }

    /// The one way a seat goes: out of memory, media told to drop it, the
    /// socket it was connected to told why, and the meeting closed when it
    /// was the last. The remaining people's roster is the caller's to send.
    pub(super) fn take_out(
        &mut self,
        now: Now,
        room: &str,
        principal: &str,
        going: Going,
        out: &mut Outcome,
    ) {
        self.take_out_by(now, room, principal, going, None, out);
    }

    pub(super) fn take_out_by(
        &mut self,
        now: Now,
        room: &str,
        principal: &str,
        going: Going,
        by: Option<&str>,
        out: &mut Outcome,
    ) {
        let Some(meeting) = self.meetings.get_mut(room) else {
            return;
        };
        let Some(index) = meeting.position(principal) else {
            return;
        };
        meeting.note_presence(now);
        let seat = meeting.seats.remove(index);
        meeting.unshare(seat.seat, out);
        let reason = match going {
            Going::Left => LeftReason::Left,
            Going::Lost => {
                self.lost.insert(
                    (room.to_string(), seat.principal.clone(), seat.conn.clone()),
                    now.mono + LOST_MEMO_MS,
                );
                LeftReason::Lost
            }
            Going::Unconnected => LeftReason::Lost,
            Going::Evicted => {
                meeting.evicted.insert(seat.principal.clone());
                LeftReason::Evicted
            }
            Going::Ineligible => LeftReason::EligibilityChanged,
        };
        if let Some(socket) = seat.socket() {
            out.send(socket, left(room, reason, by));
        }
        out.changed.insert(room.to_string());
        if meeting.held() > 0 {
            out.media(ToMedia::Drop {
                call: meeting.call.clone(),
                seat: seat.seat,
            });
        }
        self.close_if_empty(room, out);
    }

    /// The one way a seat held for nobody known goes: out of the meeting,
    /// media told to drop it (`tell_media`; not when media itself lost it),
    /// and the meeting closed when nothing is held any more. A meeting with
    /// no seat and nothing held never stays in the book.
    pub(super) fn release_ghost(
        &mut self,
        room: &str,
        seat: u8,
        tell_media: bool,
        out: &mut Outcome,
    ) {
        let Some(meeting) = self.meetings.get_mut(room) else {
            return;
        };
        if meeting.ghosts.remove(&seat).is_none() {
            return;
        }
        out.changed.insert(room.to_string());
        if tell_media && meeting.held() > 0 {
            out.media(ToMedia::Drop {
                call: meeting.call.clone(),
                seat,
            });
        }
        self.close_if_empty(room, out);
    }

    fn close_if_empty(&mut self, room: &str, out: &mut Outcome) {
        if self
            .meetings
            .get(room)
            .is_some_and(|meeting| meeting.held() == 0)
        {
            if let Some(meeting) = self.meetings.remove(room) {
                self.close(room, &meeting, out);
            }
        }
    }

    /// A meeting is over: media closes its call and its end is reported, once.
    fn close(&mut self, room: &str, meeting: &Meeting, out: &mut Outcome) {
        out.media(ToMedia::Close {
            call: meeting.call.clone(),
        });
        out.changed.insert(room.to_string());
        if meeting.evictions_unread || !meeting.evicted.is_empty() {
            out.closed.push(meeting.call.clone());
        }
        let ask = self.reach.next_ask();
        meeting.transcript.close(&meeting.call, ask, out);
        out.ended.push(Ended {
            room: room.to_string(),
            started_at: meeting.started_at,
            ended_at: meeting.last_here,
            peak: meeting.peak,
            transcribed: meeting.transcript.exists(),
        });
    }

    /// The loca whose meeting this socket holds a seat in.
    pub(crate) fn socket_room(&self, socket: SocketId) -> Option<&str> {
        self.meetings
            .iter()
            .find(|(_, meeting)| meeting.socket_seat(socket).is_some())
            .map(|(room, _)| room.as_str())
    }

    /// The loca whose meeting this person is seated in.
    pub(crate) fn room_of(&self, principal: &str) -> Option<&str> {
        self.meetings
            .iter()
            .find(|(_, meeting)| meeting.position(principal).is_some())
            .map(|(room, _)| room.as_str())
    }

    /// The sockets seated in a loca's meeting.
    pub(crate) fn here_sockets(&self, room: &str) -> Vec<SocketId> {
        self.meetings
            .get(room)
            .map(Meeting::here_sockets)
            .unwrap_or_default()
    }

    /// The rank recorded when the loca's meeting started.
    pub(crate) fn started_by_rank(&self, room: &str) -> Option<u8> {
        self.meetings
            .get(room)
            .map(|meeting| meeting.started_by_rank)
    }

    /// The seats taken in a loca's meeting.
    pub(crate) fn held_in(&self, room: &str) -> usize {
        self.meetings.get(room).map_or(0, Meeting::held)
    }

    /// The rooms with a meeting.
    pub(crate) fn rooms(&self) -> Vec<String> {
        self.meetings.keys().cloned().collect()
    }

    pub(crate) fn participants(&self) -> Vec<Participant> {
        self.meetings
            .iter()
            .flat_map(|(room, meeting)| {
                meeting.seats.iter().map(move |seat| Participant {
                    room: room.clone(),
                    principal: seat.principal.clone(),
                    name: seat.name.clone(),
                    conn: seat.conn.clone(),
                    seat: seat.seat,
                    socket: seat.socket(),
                })
            })
            .collect()
    }

    /// One person's seat in a loca's meeting.
    pub(crate) fn seat(&self, room: &str, principal: &str) -> Option<Participant> {
        self.participants()
            .into_iter()
            .find(|seat| seat.room == room && seat.principal == principal)
    }

    /// A display name or a rank in the loca changed: the roster says so.
    /// `None` when the person is not seated there or nothing changed.
    pub(crate) fn restyle(
        &mut self,
        room: &str,
        principal: &str,
        name: &str,
        rank: u8,
    ) -> Option<Outcome> {
        let meeting = self.meetings.get_mut(room)?;
        let index = meeting.position(principal)?;
        let seat = &mut meeting.seats[index];
        if seat.name == name && seat.rank == rank {
            return None;
        }
        seat.name = name.to_string();
        seat.rank = rank;
        let mut out = Outcome::default();
        self.roster(room, &mut out);
        Some(out)
    }

    /// Seats waiting for an offer longer than `limit`, as (room, principal).
    pub(crate) fn overdue_admits(&self, now: Now, limit: u64) -> Vec<(String, String)> {
        self.meetings
            .iter()
            .flat_map(|(room, meeting)| {
                meeting
                    .seats
                    .iter()
                    .filter(move |seat| {
                        matches!(seat.link, Link::Admitting { since } if now.mono.saturating_sub(since) >= limit)
                    })
                    .map(move |seat| (room.clone(), seat.principal.clone()))
            })
            .collect()
    }

    /// A seat whose connection could not be made goes; its page, if here,
    /// is told `lost` and may join again.
    pub(crate) fn give_up(&mut self, now: Now, room: &str, principal: &str) -> Outcome {
        let mut out = Outcome::default();
        self.take_out(now, room, principal, Going::Unconnected, &mut out);
        self.roster(room, &mut out);
        out
    }
}

/// The request carries a key that proves `seat` of `call` for its person and page.
fn proven(
    key: &super::callid::CallKey,
    call: &CallId,
    seat: u8,
    request: &JoinRequest<'_>,
) -> bool {
    request.claim.as_ref().is_some_and(|claim| {
        claim.seat == seat
            && key.proves_seat(&claim.key, call, seat, request.principal, request.conn)
    })
}

pub(super) fn left(room: &str, reason: LeftReason, by: Option<&str>) -> AudioServerFrame {
    AudioServerFrame::MeetingLeft {
        room: room.to_string(),
        reason: reason.as_str(),
        by: by.map(str::to_string),
    }
}
