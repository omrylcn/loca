//! Calling a person into a Meeting, the channel's side: the list, the ring, the answer, and every way a ring ends (MEET-11).
//!
//! Who may be called is [`super::callee`]; the rings are [`super::ring`],
//! memory under the `audio` lock. A frame reads people without the lock and
//! asks memory again under it (MEET-5). Accepting mints the seat there, by
//! the invites' own mint and in one transaction with the loca's line
//! (`mint_seat`), so no other frame comes between the last check and the
//! seat. [`Hub::settle_rings`] is the one place a ring is found over: it
//! runs after every change of a meeting and once a second.
use protocol::audio::meeting::called_in_line_text;
use protocol::audio::{AudioClientFrame, AudioPeer, AudioServerFrame, MeetingCallee};
use protocol::media::CallId;

use super::super::super::{
    secret_hash, Hub, InviteError, PrincipalIdentity, RecoverMutex, RequestAuthority,
};
use super::super::{AudioBook, Read};
use super::book::{valid_room, CAP};
use super::callee::{Callee, CalleeSeat, Caller};
use super::channel::push;
use super::eligibility::Place;
use super::ring::{rings_until, End, Phase, Ring, RINGS_PER_MEETING};
use super::types::{Refusal, SocketId};

/// A caller's socket, seated in the meeting it calls from.
struct Seated {
    socket: SocketId,
    token: String,
    room: String,
    call: CallId,
}

/// A ring the sweep judges: copied under the lock, asked without it.
pub(crate) struct RingCheck {
    id: String,
    room: String,
    callee: String,
}

/// What the store and the loca's rules said of a person called.
type CalleeRead = Read<Result<Callee, Refusal>>;

impl Hub {
    /// One of the five frames of a call into a meeting.
    pub(crate) fn meeting_call_frame(&self, socket: SocketId, frame: AudioClientFrame) {
        let answers = frame.meeting_t().unwrap_or_default();
        let (room, result) = match frame {
            AudioClientFrame::MeetingCallable { room } => {
                let result = self.call_list(socket, &room);
                (room, result)
            }
            AudioClientFrame::MeetingCall { room, principal } => {
                let result = self.call_ring(socket, &room, &principal);
                (room, result)
            }
            AudioClientFrame::MeetingCallCancel { room, principal } => {
                return self.call_cancel(socket, &room, &principal);
            }
            AudioClientFrame::MeetingCallAccept { ring } => return self.call_accept(socket, &ring),
            AudioClientFrame::MeetingCallDecline { ring } => {
                return self.call_decline(socket, &ring);
            }
            _ => return,
        };
        if let Err(refusal) = result {
            let frame = AudioServerFrame::MeetingError {
                room,
                code: refusal.code(),
                answers,
                n: None,
            };
            self.push_all(&mut self.audio_lock(), vec![(socket, frame)]);
        }
    }

    /// The caller's seat and person, and that calling is on in the loca.
    fn call_from(&self, socket: SocketId, room: &str) -> Result<(Seated, Caller), Refusal> {
        if !valid_room(room) {
            return Err(Refusal::NotSeated);
        }
        let seated = {
            let audio = self.audio_lock();
            let book = &audio.meeting.book;
            let endpoint = audio.sockets.get(&socket).ok_or(Refusal::NotSeated)?;
            let meeting = book
                .meetings
                .get(room)
                .filter(|_| book.socket_room(socket) == Some(room))
                .ok_or(Refusal::NotSeated)?;
            Seated {
                socket,
                token: endpoint.session.clone(),
                room: room.to_string(),
                call: meeting.call.clone(),
            }
        };
        let (session, person) = match self.audio_human(&seated.token) {
            Read::Yes(found) => found,
            Read::No => return Err(Refusal::Forbidden),
            Read::Unread(why) => return Err(unread(room, &why)),
        };
        match self.meeting_place(room) {
            Place::Open => Ok((seated, Caller { session, person })),
            Place::Off => Err(Refusal::Off),
            Place::Never => Err(Refusal::Forbidden),
        }
    }

    /// Under the lock again: the caller still sits there, in the same
    /// meeting, with the same session, and calling is still on.
    fn call_stands(&self, audio: &AudioBook, from: &Seated) -> Result<(), Refusal> {
        let book = &audio.meeting.book;
        let same = self.speaks_as(audio, from.socket, &from.token)
            && book.socket_room(from.socket) == Some(from.room.as_str())
            && book
                .meetings
                .get(&from.room)
                .is_some_and(|meeting| meeting.call == from.call);
        if !same {
            Err(Refusal::NotSeated)
        } else if self.meeting_place(&from.room) != Place::Open {
            Err(Refusal::Off)
        } else {
            Ok(())
        }
    }

    /// The socket is open with this session, and the session still stands.
    fn speaks_as(&self, audio: &AudioBook, socket: SocketId, token: &str) -> bool {
        audio
            .sockets
            .get(&socket)
            .is_some_and(|endpoint| endpoint.session == token)
            && self
                .sessions
                .lock_or_recover()
                .contains_key(&secret_hash(token))
    }

    /// Whom the caller may call: people the rule lets in, those not in the
    /// meeting already.
    fn call_list(&self, socket: SocketId, room: &str) -> Result<(), Refusal> {
        let (from, caller) = self.call_from(socket, room)?;
        {
            let mut audio = self.audio_lock();
            let now = audio.meeting.now(0).mono;
            if !audio.meeting.rings.may_list(&caller.person.id, now) {
                return Err(Refusal::Rate);
            }
        }
        let everyone = self
            .store
            .active_principals_read()
            .map_err(|error| unread(room, &error.to_string()))?;
        let mut people = Vec::new();
        let mut seats_full = false;
        for person in everyone {
            if person.id == caller.person.id {
                continue;
            }
            match self.meeting_callee(room, &person) {
                Read::Yes(Ok(callee)) => people.push(callee),
                Read::Yes(Err(_)) => seats_full = true,
                Read::No => {}
                Read::Unread(why) => return Err(unread(room, &why)),
            }
        }
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        self.call_stands(audio, &from)?;
        let meeting = &audio.meeting;
        let evicted = |principal: &str| {
            meeting
                .book
                .meetings
                .get(room)
                .is_none_or(|meeting| meeting.evicted.contains(principal))
        };
        let mut people: Vec<MeetingCallee> = people
            .into_iter()
            .filter(|callee| meeting.book.seat(room, &callee.principal).is_none())
            .filter(|callee| !evicted(&callee.principal))
            .map(|callee| MeetingCallee {
                seated: callee.seat.held(),
                calling: meeting.rings.of(&callee.principal).is_some_and(|ring| {
                    ring.phase == Phase::Ringing
                        && ring.room == room
                        && ring.caller.principal_id == caller.person.id
                }),
                principal_id: callee.principal,
                name: callee.name,
            })
            .collect();
        people.sort_by(|a, b| (b.seated, &a.name).cmp(&(a.seated, &b.name)));
        let frame = AudioServerFrame::MeetingCallable {
            room: room.to_string(),
            people,
            seats_full,
        };
        self.push_all(audio, vec![(socket, frame)]);
        Ok(())
    }

    /// Ring one person. What they cannot be rung for is said to the caller
    /// alone; nobody the rule keeps out is told apart from nobody.
    fn call_ring(&self, socket: SocketId, room: &str, target: &str) -> Result<(), Refusal> {
        let (from, caller) = self.call_from(socket, room)?;
        {
            let mut audio = self.audio_lock();
            let now = audio.meeting.now(0).mono;
            let rings = &mut audio.meeting.rings;
            if !rings.may_try(&caller.person.id, target, now) {
                return Err(Refusal::Rate);
            }
        }
        let callee = match self.callee_of(room, target) {
            Read::Yes((person, read)) if person.id != caller.person.id => read,
            Read::Yes(_) | Read::No => return Err(Refusal::Forbidden),
            Read::Unread(why) => return Err(unread(room, &why)),
        };
        #[cfg(test)]
        self.run_ask_hook();
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        self.call_stands(audio, &from)?;
        self.ring_now(audio, &from, &caller, callee)
    }

    /// The person called and what the rules say of them, read three-state.
    fn callee_of(
        &self,
        room: &str,
        target: &str,
    ) -> Read<(PrincipalIdentity, Result<Callee, Refusal>)> {
        let read = self.store.active_principal_read(target);
        let person = super::super::yes!(Read::of("a person called", read));
        let callee = super::super::yes!(self.meeting_callee(room, &person));
        Read::Yes((person, callee))
    }

    /// Under the lock: the last checks of a call, and its ring.
    fn ring_now(
        &self,
        audio: &mut AudioBook,
        from: &Seated,
        caller: &Caller,
        callee: Result<Callee, Refusal>,
    ) -> Result<(), Refusal> {
        let room = from.room.as_str();
        let now = audio.meeting.now(0).mono;
        if let Ok(callee) = &callee {
            if !self.still_callable(room, callee) {
                return Err(Refusal::Forbidden);
            }
            if audio.meeting.book.seat(room, &callee.principal).is_some() {
                self.tell_caller(audio, from.socket, room, callee, "joined");
                return Ok(());
            }
            call_barred(audio, room, &callee.principal)?;
        }
        if places_taken(audio, room, "") >= usize::from(CAP) {
            return Err(Refusal::Full);
        }
        let callee = callee?;
        let principal = callee.principal.clone();
        let rings = &audio.meeting.rings;
        if rings.declined_lately(room, &principal, now) {
            self.tell_caller(audio, from.socket, room, &callee, "declined");
            return Ok(());
        }
        if let Some(ring) = rings.of(&principal) {
            let own = ring.room == room && ring.caller.principal_id == caller.person.id;
            let state = if own { "ringing" } else { "busy" };
            self.tell_caller(audio, from.socket, room, &callee, state);
            return Ok(());
        }
        if audio.busy.contains_key(&principal) || audio.meeting.holds(&principal) {
            self.tell_caller(audio, from.socket, room, &callee, "busy");
            return Ok(());
        }
        if audio.meeting.rings.ringing_in(room) >= RINGS_PER_MEETING {
            return Err(Refusal::TooMany);
        }
        // Possessing the id grants nothing: an answer counts only from a
        // socket the ring went to.
        let ring = Ring {
            id: format!("mr_{:032x}", rand::random::<u128>()),
            room: room.to_string(),
            call: from.call.clone(),
            caller: AudioPeer {
                principal_id: caller.person.id.clone(),
                name: caller.person.display_name.clone(),
            },
            issuer: issuer(caller),
            callee: AudioPeer {
                principal_id: principal.clone(),
                name: callee.name.clone(),
            },
            loca: self.loca_label(room),
            sockets: self.devices_for(audio, room, &principal),
            phase: Phase::Ringing,
            until: rings_until(now),
        };
        if ring.sockets.is_empty() {
            self.tell_caller(audio, from.socket, room, &callee, "away");
            return Ok(());
        }
        let mut out: Vec<_> = ring
            .sockets
            .iter()
            .map(|socket| (*socket, ring_frame(&ring, now, None)))
            .collect();
        out.push((from.socket, state_frame(&ring, "ringing")));
        audio.meeting.rings.start(ring);
        self.push_all(audio, out);
        self.settle_rings(audio);
        Ok(())
    }

    /// The person's open pages whose session is not confined to another loca.
    fn devices_for(
        &self,
        audio: &AudioBook,
        room: &str,
        principal: &str,
    ) -> std::collections::BTreeSet<SocketId> {
        let sessions = self.sessions.lock_or_recover();
        audio
            .sockets
            .iter()
            .filter(|(_, device)| device.principal == principal)
            .filter(|(_, device)| {
                sessions
                    .get(&secret_hash(&device.session))
                    .is_some_and(|session| session.loca.as_deref().is_none_or(|only| only == room))
            })
            .map(|(socket, _)| *socket)
            .collect()
    }

    /// The caller stops their own ring. One that is over already, its end
    /// lost with a channel that dropped, is said to be.
    fn call_cancel(&self, socket: SocketId, room: &str, target: &str) {
        let mut audio = self.audio_lock();
        if audio.meeting.book.socket_room(socket) != Some(room) || !plain_id(target) {
            return;
        }
        let own = audio.meeting.rings.of(target).filter(|ring| {
            ring.room == room
                && audio
                    .sockets
                    .get(&socket)
                    .is_some_and(|endpoint| endpoint.principal == ring.caller.principal_id)
        });
        match own.map(|ring| ring.phase) {
            Some(Phase::Ringing) => self.end_ring(&mut audio, target, End::Cancelled),
            // Accepted already: the caller has heard it, and they are coming.
            Some(Phase::Taken) => {}
            None => {
                let frame = AudioServerFrame::MeetingCallState {
                    room: room.to_string(),
                    principal: target.to_string(),
                    name: String::new(),
                    state: End::Cancelled.state(),
                };
                self.push_all(&mut audio, vec![(socket, frame)]);
            }
        }
    }

    /// A device of the person called says no: every device stops, and this
    /// loca's meeting does not ring them again for a while. After an accept it
    /// gives the held place back.
    fn call_decline(&self, socket: SocketId, id: &str) {
        let mut audio = self.audio_lock();
        let Some(ring) = ring_at(&audio, socket, id) else {
            return self.ring_gone(&mut audio, socket, id);
        };
        let now = audio.meeting.now(0).mono;
        if ring.phase == Phase::Ringing {
            let rings = &mut audio.meeting.rings;
            rings.note_declined(&ring.room, &ring.callee.principal_id, now);
        }
        self.end_ring(&mut audio, &ring.callee.principal_id, End::Declined);
    }

    /// A device of the person called says yes. The rules are read again,
    /// then under the lock asked again from memory, and the seat given.
    fn call_accept(&self, socket: SocketId, id: &str) {
        let asked = {
            let mut audio = self.audio_lock();
            let ring = ring_at(&audio, socket, id).filter(|ring| ring.phase == Phase::Ringing);
            match ring {
                Some(ring) => audio
                    .sockets
                    .get(&socket)
                    .map(|endpoint| (ring, endpoint.session.clone())),
                None => return self.ring_gone(&mut audio, socket, id),
            }
        };
        let Some((ring, token)) = asked else {
            return;
        };
        let callee: CalleeRead = match self.audio_human(&token) {
            Read::Yes((_, person)) => self.meeting_callee(&ring.room, &person),
            Read::No => Read::No,
            Read::Unread(why) => Read::Unread(why),
        };
        #[cfg(test)]
        self.run_ask_hook();
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        if !self.speaks_as(audio, socket, &token) {
            return;
        }
        let now = audio.meeting.now(0).mono;
        let still = ring_at(audio, socket, id).filter(|ring| ring.phase == Phase::Ringing);
        let Some(ring) = still else {
            return self.ring_gone(audio, socket, id);
        };
        let principal = ring.callee.principal_id.as_str();
        match self.take_call(audio, &ring, callee, now) {
            Ok(()) => {}
            Err(Some(end)) => return self.end_ring(audio, principal, end),
            Err(None) => {
                let frame = ring_frame(&ring, now, Some(Refusal::Unavailable.code()));
                return self.push_all(audio, vec![(socket, frame)]);
            }
        }
        audio.meeting.rings.taken(principal, now, socket);
        // Their pages may see the meeting: the next sweep asks the door.
        let theirs: Vec<SocketId> = audio
            .sockets
            .iter()
            .filter(|(_, device)| device.principal == ring.callee.principal_id)
            .map(|(socket, _)| *socket)
            .collect();
        audio.meeting.view.ask_again(&theirs);
        let mut out: Vec<_> = ring
            .sockets
            .iter()
            .filter(|other| **other != socket)
            .map(|other| (*other, ended_frame(id, End::Elsewhere.reason())))
            .collect();
        out.push((
            socket,
            AudioServerFrame::MeetingCallAccepted {
                ring: id.to_string(),
                room: ring.room.clone(),
            },
        ));
        out.extend(caller_socket(audio, &ring).map(|to| (to, state_frame(&ring, "accepted"))));
        self.push_all(audio, out);
        self.settle_rings(audio);
    }

    /// Under the lock: may the call be taken now, and the seat it needs.
    /// `Err(Some)`: it is over; `Err(None)`: the store could not answer, or
    /// could not write the seat, and nothing changed.
    fn take_call(
        &self,
        audio: &AudioBook,
        ring: &Ring,
        callee: CalleeRead,
        now: u64,
    ) -> Result<(), Option<End>> {
        let (room, principal) = (ring.room.as_str(), ring.callee.principal_id.as_str());
        if let Some(end) = ring.over(now, &audio.meeting.book) {
            return Err(Some(end));
        }
        let callee = match callee {
            Read::Yes(Ok(callee)) => callee,
            Read::Yes(Err(_)) => return Err(Some(End::Full)),
            Read::No => return Err(Some(End::Lost)),
            Read::Unread(why) => {
                tracing::warn!(room, %why, "a call into a meeting is not taken yet: the store could not answer");
                return Err(None);
            }
        };
        if self.meeting_place(room) != Place::Open || !self.still_callable(room, &callee) {
            return Err(Some(End::Lost));
        }
        match call_barred(audio, room, principal) {
            Ok(()) => {}
            Err(Refusal::Unavailable) => return Err(None),
            Err(_) => return Err(Some(End::Lost)),
        }
        if places_taken(audio, room, principal) >= usize::from(CAP) {
            return Err(Some(End::Full));
        }
        let CalleeSeat::Given(member) = &callee.seat else {
            return Ok(());
        };
        let line = called_in_line_text(&callee.name, &ring.caller.name);
        match self.mint_seat(member, room, &ring.issuer, Some(line)) {
            // Someone else gave them the seat since it was read.
            Ok(_) | Err(InviteError::AlreadyInvited) => Ok(()),
            Err(InviteError::Full) => Err(Some(End::Full)),
            Err(InviteError::Storage) => Err(None),
            Err(_) => Err(Some(End::Lost)),
        }
    }

    /// An answer to a ring this device does not have.
    fn ring_gone(&self, audio: &mut AudioBook, socket: SocketId, id: &str) {
        if plain_id(id) {
            self.push_all(audio, vec![(socket, ended_frame(id, "gone"))]);
        }
    }

    /// Take a ring out and tell both sides, once.
    fn end_ring(&self, audio: &mut AudioBook, callee: &str, end: End) {
        let Some(ring) = audio.meeting.rings.take(callee) else {
            return;
        };
        let mut out = Vec::new();
        // The device that took the call is on its way: its own join says
        // how that went.
        if ring.phase == Phase::Ringing {
            out.extend(
                ring.sockets
                    .iter()
                    .map(|socket| (*socket, ended_frame(&ring.id, end.reason()))),
            );
        }
        out.extend(caller_socket(audio, &ring).map(|to| (to, state_frame(&ring, end.state()))));
        self.push_all(audio, out);
    }

    /// Every ring that is over now, ended: the caller left, the meeting
    /// ended, the person sits somewhere, their devices are gone, the time
    /// ran out. After each change of a meeting, and once a second.
    pub(super) fn settle_rings(&self, audio: &mut AudioBook) {
        let now = audio.meeting.now(0).mono;
        audio.meeting.rings.keep_sockets(&audio.sockets);
        let over: Vec<(String, End)> = audio
            .meeting
            .rings
            .all()
            .filter_map(|ring| {
                let end = ring.over(now, &audio.meeting.book)?;
                Some((ring.callee.principal_id.clone(), end))
            })
            .collect();
        for (callee, end) in over {
            self.end_ring(audio, &callee, end);
        }
    }

    /// The sweep's copy of the rings, and the counts past their time gone.
    pub(super) fn rings_to_judge(&self, audio: &mut AudioBook) -> Vec<RingCheck> {
        let now = audio.meeting.now(0).mono;
        audio.meeting.rings.tick(now);
        self.settle_rings(audio);
        audio
            .meeting
            .rings
            .all()
            .map(|ring| RingCheck {
                id: ring.id.clone(),
                room: ring.room.clone(),
                callee: ring.callee.principal_id.clone(),
            })
            .collect()
    }

    /// Without the lock: the ids of the rings whose right is gone. What the
    /// store cannot say now is asked again next second.
    pub(super) fn judge_rings(&self, rings: Vec<RingCheck>) -> Vec<String> {
        rings
            .into_iter()
            .filter(|ring| {
                self.meeting_place(&ring.room) != Place::Open
                    || match self.callee_of(&ring.room, &ring.callee) {
                        Read::No => true,
                        Read::Yes(_) => false,
                        Read::Unread(why) => {
                            tracing::warn!(room = %ring.room, %why, "a call into a meeting rings on: the store could not answer");
                            false
                        }
                    }
            })
            .map(|ring| ring.id)
            .collect()
    }

    /// Under the lock again: the rings judged over, ended.
    pub(super) fn end_lost_rings(&self, audio: &mut AudioBook, lost: Vec<String>) {
        for id in lost {
            let callee = audio
                .meeting
                .rings
                .by_id(&id)
                .map(|ring| ring.callee.principal_id.clone());
            if let Some(callee) = callee {
                self.end_ring(audio, &callee, End::Lost);
            }
        }
    }

    /// One state to the caller of a call that does not ring.
    fn tell_caller(
        &self,
        audio: &mut AudioBook,
        to: SocketId,
        room: &str,
        callee: &Callee,
        state: &'static str,
    ) {
        let frame = AudioServerFrame::MeetingCallState {
            room: room.to_string(),
            principal: callee.principal.clone(),
            name: callee.name.clone(),
            state,
        };
        self.push_all(audio, vec![(to, frame)]);
    }

    /// Queue frames; a socket whose queue is full is closed after them.
    fn push_all(&self, audio: &mut AudioBook, frames: Vec<(SocketId, AudioServerFrame)>) {
        let mut full = Vec::new();
        for (to, frame) in frames {
            if !push(audio, to, frame) {
                full.push(to);
            }
        }
        for socket in full {
            audio.disconnect(self, socket, "disconnected");
        }
    }

    #[cfg(test)]
    fn run_ask_hook(&self) {
        let hook = self.audio_lock().meeting.ask_hook.clone();
        if let Some(hook) = hook {
            hook();
        }
    }
}

/// The store could not answer: said to the log, and `unavailable`.
fn unread(room: &str, why: &str) -> Refusal {
    tracing::warn!(room, %why, "a call into a meeting waits: the store could not answer");
    Refusal::Unavailable
}

/// Evicted from this meeting: not called back into it. While its evictions
/// are not read nobody new comes in.
fn call_barred(audio: &AudioBook, room: &str, principal: &str) -> Result<(), Refusal> {
    match audio.meeting.book.meetings.get(room) {
        None => Err(Refusal::NotSeated),
        Some(meeting) if meeting.evictions_unread => Err(Refusal::Unavailable),
        Some(meeting) if meeting.evicted.contains(principal) => Err(Refusal::Forbidden),
        Some(_) => Ok(()),
    }
}

/// The seats of the meeting and the places held for people on their way,
/// `but` aside.
pub(super) fn places_taken(audio: &AudioBook, room: &str, but: &str) -> usize {
    let now = audio.meeting.now(0).mono;
    audio.meeting.book.held_in(room) + audio.meeting.rings.places_held(room, but, now)
}

/// As whom a seat given at this caller's word is issued.
fn issuer(caller: &Caller) -> String {
    let authority = Hub::authority_of(&caller.session, &caller.person);
    RequestAuthority {
        principal_id: Some(caller.person.id.clone()),
        ..authority
    }
    .invitation_issuer()
}

/// The ring this device has, by its id.
fn ring_at(audio: &AudioBook, socket: SocketId, id: &str) -> Option<Ring> {
    let ring = audio.meeting.rings.by_id(id)?;
    ring.sockets.contains(&socket).then(|| ring.clone())
}

/// Where the caller of a ring sits in its meeting now.
fn caller_socket(audio: &AudioBook, ring: &Ring) -> Option<SocketId> {
    let book = &audio.meeting.book;
    book.seat(&ring.room, &ring.caller.principal_id)?.socket
}

/// An id of the shape this server gives: anything else is not repeated back.
fn plain_id(id: &str) -> bool {
    id.len() <= 80
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn ring_frame(ring: &Ring, now: u64, refused: Option<&'static str>) -> AudioServerFrame {
    AudioServerFrame::MeetingRing {
        ring: ring.id.clone(),
        caller: ring.caller.clone(),
        loca: ring.loca.clone(),
        left_ms: ring.until.saturating_sub(now),
        refused,
    }
}

fn ended_frame(ring: &str, reason: &'static str) -> AudioServerFrame {
    AudioServerFrame::MeetingRingEnded {
        ring: ring.to_string(),
        reason,
    }
}

fn state_frame(ring: &Ring, state: &'static str) -> AudioServerFrame {
    AudioServerFrame::MeetingCallState {
        room: ring.room.clone(),
        principal: ring.callee.principal_id.clone(),
        name: ring.callee.name.clone(),
        state,
    }
}
