//! A Meeting on the personal audio channel: the frames a socket sends, who may do what to whom, and the delivery of the book's answers.
//!
//! Everything here runs under the `audio` lock, the hub's outermost, after
//! the frame's reads of people and rights were made without it (`ask.rs`,
//! MEET-5: no store read under the lock). Frames
//! are queued on their sockets (`try_send`) while it is held, in the order
//! the book gave them, so a `meeting_joined` and a `meeting_left` cannot
//! overtake each other. A socket whose queue is full is closed right after;
//! its seat is held and its page comes back to a fresh roster.
use protocol::audio::meeting::MAX_MEETING_SDP;
use protocol::audio::{AudioClientFrame, AudioServerFrame};
use protocol::ModAction;
use tokio::sync::mpsc::error::TrySendError;

use std::collections::HashMap;

use super::super::super::{BuildingRole, Hub, RecoverMutex, RequestAuthority};
use super::super::{AudioBook, Read};
use super::ask::{Asked, Joiner, Reads, Standing};
use super::book::media::meeting_lines;
use super::book::{valid_conn, valid_room, CAP};
use super::calls::places_taken;
use super::types::{Claim, Effect, JoinRequest, Now, Outcome, Participant, Refusal, SocketId};
use super::SeatAccess;

/// The Building rank of each person an act may reach, read before the lock.
type Ranks = HashMap<String, Read<Option<BuildingRole>>>;

/// How often one actor may act on one target with each of
/// `meeting_mute_person`, `meeting_hand_lower`, `meeting_screen_stop` and
/// `meeting_evict`.
pub(crate) const ACT_EVERY_MS: u64 = 3_000;

/// One frame's sender, as the channel knows it.
struct Ask<'a> {
    socket: SocketId,
    token: &'a str,
    principal: &'a str,
    room: &'a str,
    now: Now,
    /// The frame's own `t`, and its offer number for a `meeting_answer`:
    /// what a refusal names (`meeting_error.for`, `n`).
    answers: &'static str,
    n: Option<u32>,
}

impl Ask<'_> {
    fn stage_act(&self) -> super::stage::StageAct<'_> {
        super::stage::StageAct {
            socket: self.socket,
            token: self.token,
            room: self.room,
            now: self.now,
        }
    }

    fn transcript_act(&self) -> super::transcript::TranscriptAct<'_> {
        super::transcript::TranscriptAct {
            socket: self.socket,
            principal: self.principal,
            room: self.room,
            now: self.now,
        }
    }
}

/// What a `meeting_join` says of the page that sent it.
struct Page<'a> {
    conn: &'a str,
    replace: bool,
    /// The held seat it proves, from its `meeting_joined`.
    claim: Option<Claim>,
    /// Sent on its own, not pressed (contract item 18).
    rejoin: bool,
    /// It takes a shared screen.
    screen: bool,
}

impl<'a> Page<'a> {
    /// What a `meeting_join` says of its page; `None` for any other frame.
    fn of(frame: &'a AudioClientFrame) -> Option<Self> {
        let AudioClientFrame::MeetingJoin {
            conn,
            replace,
            seat,
            key,
            muted,
            hand,
            rejoin,
            screen,
            ..
        } = frame
        else {
            return None;
        };
        let claim = seat.zip(key.clone()).map(|(seat, key)| Claim {
            seat,
            key,
            muted: *muted,
            hand: *hand,
        });
        Some(Self {
            conn,
            replace: *replace,
            claim,
            rejoin: *rejoin,
            screen: *screen,
        })
    }
}

/// Someone acting on others in a meeting, as their session shows them.
struct Actor {
    name: String,
    authority: RequestAuthority,
    /// The loca's Operator, the Master or a Smaster, seated in the meeting
    /// or in the loca.
    operator: bool,
}

/// What an act on another person is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    HandLower,
    Mute,
    StopScreen,
    Evict,
}

impl Act {
    fn key(self) -> &'static str {
        match self {
            Act::HandLower => "hand_lower",
            Act::Mute => "mute_person",
            Act::StopScreen => "screen_stop",
            Act::Evict => "evict",
        }
    }
}

/// Queue a frame on a socket. `false` when the socket's queue is full (it
/// must then be closed); a socket that is gone takes nothing.
pub(super) fn push(audio: &mut AudioBook, to: SocketId, frame: AudioServerFrame) -> bool {
    let Some(endpoint) = audio.sockets.get(&to) else {
        return true;
    };
    let roster = match &frame {
        AudioServerFrame::MeetingRoster { room, .. } => Some(room.clone()),
        _ => None,
    };
    let refused = match endpoint.tx.try_send(frame) {
        Ok(()) => {
            if let Some(room) = roster {
                audio.meeting.view.repaired(to, &room);
            }
            return true;
        }
        Err(TrySendError::Full(frame) | TrySendError::Closed(frame)) => frame,
    };
    // A roster or a summary is a whole list: one that finds the queue full
    // is dropped, never a reason to close the socket (and with it a Birebir
    // call; review S5), and the next flush sends that socket the current
    // one (review 2, S4).
    match refused {
        AudioServerFrame::MeetingRoster { room, .. } => {
            audio.meeting.view.roster_dropped(to, room);
            true
        }
        AudioServerFrame::Meetings { .. } => {
            audio.meeting.view.summary_dropped(to);
            true
        }
        // The whole state too: the next flush sends that socket the current one.
        AudioServerFrame::MeetingStage { room, .. } => {
            audio.meeting.stage_missed.insert((to, room));
            true
        }
        AudioServerFrame::MeetingVoice { room, .. } => {
            audio.meeting.voice.missed(to, room);
            true
        }
        _ => false,
    }
}

impl AudioBook {
    /// Why a Birebir call between these two cannot ring: `in_meeting` when
    /// either sits in a meeting (contract item 17), `busy` when either is
    /// in a call or called into a meeting; `None` when both are free.
    pub(in crate::hub) fn engaged(&self, caller: &str, callee: &str) -> Option<&'static str> {
        if self.meeting.holds(caller) || self.meeting.holds(callee) {
            Some("in_meeting")
        } else if [caller, callee]
            .iter()
            .any(|one| self.busy.contains_key(*one) || self.meeting.rings.of(one).is_some())
        {
            Some("busy")
        } else {
            None
        }
    }

    /// The person is in a Birebir call that was answered.
    fn in_answered_call(&self, principal: &str) -> bool {
        self.busy
            .get(principal)
            .and_then(|id| self.calls.get(id))
            .is_some_and(|call| call.callee_socket.is_some())
    }

    /// The person took a meeting seat: a Birebir call ringing for them is
    /// ended (the caller is told `declined`, as when a ringing device goes,
    /// and the line says not answered: the person did not decline), one
    /// they placed that nobody answered yet is cancelled.
    fn yield_to_meeting(&mut self, hub: &Hub, principal: &str) {
        let ending: Vec<(String, &'static str)> = self
            .calls
            .iter()
            .filter(|(_, call)| call.callee_socket.is_none())
            .filter_map(|(id, call)| {
                if call.callee.principal_id == principal {
                    Some((id.clone(), "declined"))
                } else if call.caller.principal_id == principal {
                    Some((id.clone(), "cancelled"))
                } else {
                    None
                }
            })
            .collect();
        for (id, reason) in ending {
            let line = match reason {
                "declined" => Some(super::super::Unanswered::NotAnswered),
                _ => super::super::Unanswered::from_reason(reason),
            };
            self.finish_as(hub, &id, reason, line);
        }
    }
}

/// A page's answer to its offer: of a known shape, and only while media is there to take it.
fn take_answer(
    audio: &mut AudioBook,
    ask: &Ask<'_>,
    n: u32,
    sdp: String,
) -> Result<Outcome, Refusal> {
    if sdp.len() > MAX_MEETING_SDP || meeting_lines(&sdp).is_none() {
        return Err(Refusal::BadAnswer);
    }
    if !audio.meeting.link.up() {
        return Err(Refusal::Unavailable);
    }
    let book = &mut audio.meeting.book;
    book.answer(ask.now, ask.socket, ask.room, n, sdp)
}

impl Hub {
    /// A Meeting frame from a socket, with what `meeting_ask` read for it.
    /// A socket that has another session by now is not answered.
    pub(in crate::hub) fn meeting_frame(
        &self,
        audio: &mut AudioBook,
        socket: SocketId,
        frame: AudioClientFrame,
        asked: Asked,
    ) {
        let Some(endpoint) = audio.sockets.get(&socket) else {
            return;
        };
        if endpoint.session != asked.token {
            return;
        }
        let mut asked = asked;
        let (token, principal) = (endpoint.session.clone(), endpoint.principal.clone());
        let room = frame.meeting_room().unwrap_or_default().to_string();
        let ask = Ask {
            socket,
            token: &token,
            principal: &principal,
            room: &room,
            now: audio.meeting.now(self.now()),
            answers: frame.meeting_t().unwrap_or_default(),
            n: match &frame {
                AudioClientFrame::MeetingAnswer { n, .. } => Some(*n),
                _ => None,
            },
        };
        if !valid_room(&room) {
            return self.meeting_refuse(audio, &ask, Refusal::Forbidden);
        }
        if let Err(refusal) = self.meeting_recheck(audio, &room, &mut asked) {
            return self.meeting_refuse(audio, &ask, refusal);
        }
        let (joiner, actor, ranks) = match asked.reads {
            Reads::None => (None, None, HashMap::new()),
            Reads::Join(joiner) => (Some(joiner), None, HashMap::new()),
            Reads::Act { actor, ranks } => (None, Some(actor), ranks),
        };
        let book = &mut audio.meeting.book;
        let result = match frame {
            join @ AudioClientFrame::MeetingJoin { .. } => match (joiner, Page::of(&join)) {
                (Some(joiner), Some(page)) => self.meeting_join(audio, &ask, joiner, page),
                _ => return,
            },
            AudioClientFrame::MeetingAnswer { n, sdp, .. } => take_answer(audio, &ask, n, sdp),
            AudioClientFrame::MeetingMute { muted, .. } => book.mute(socket, &room, muted),
            AudioClientFrame::MeetingScreen { on, .. } => book.share(socket, &room, on),
            AudioClientFrame::MeetingLeave { unload, .. } => {
                book.leave(ask.now, socket, &room, unload)
            }
            AudioClientFrame::MeetingResync { .. } if !audio.meeting.link.up() => {
                Err(Refusal::Unavailable)
            }
            AudioClientFrame::MeetingResync { .. } => book.resync(ask.now, socket, &room),
            AudioClientFrame::MeetingHand { raised, .. } => {
                book.hand(ask.now, socket, &room, raised)
            }
            AudioClientFrame::MeetingAgent { agent, seated, .. } => self.meeting_agent(
                audio,
                super::agents::AgentAct {
                    by: ask.principal,
                    token: ask.token,
                    room: ask.room,
                    now: ask.now,
                    agent: &agent,
                    seated,
                    read: asked.agent.take(),
                    call: asked.call.as_ref(),
                },
            ),
            AudioClientFrame::MeetingStageGive { agent, .. } => {
                self.meeting_stage_give(audio, ask.stage_act(), &agent, asked.agent.take())
            }
            AudioClientFrame::MeetingStageTake { .. } => book.take_stage(socket, &room),
            voice if super::voice::of(&voice) => super::voice::act(book, ask.now, socket, &voice),
            AudioClientFrame::MeetingTranscript { on, .. } => {
                self.meeting_transcript(audio, ask.transcript_act(), on)
            }
            AudioClientFrame::MeetingLeaveOut { out, .. } => {
                self.meeting_leave_out(audio, ask.transcript_act(), out)
            }
            frame => {
                let Some(read) = actor else {
                    return;
                };
                let actor = match self.meeting_actor(audio, &ask, read) {
                    Ok(actor) => actor,
                    Err(refusal) => return self.meeting_refuse(audio, &ask, refusal),
                };
                match frame {
                    AudioClientFrame::MeetingEnd { .. } => self.meeting_end(audio, &ask, &actor),
                    AudioClientFrame::MeetingMuteAll { .. } => {
                        self.meeting_mute_all(audio, &ask, &actor, &ranks)
                    }
                    AudioClientFrame::MeetingHandLower {
                        principal: target, ..
                    } => self.meeting_act(audio, &ask, &actor, &ranks, &target, Act::HandLower),
                    AudioClientFrame::MeetingMutePerson {
                        principal: target, ..
                    } => self.meeting_act(audio, &ask, &actor, &ranks, &target, Act::Mute),
                    AudioClientFrame::MeetingScreenStop {
                        principal: target, ..
                    } => self.meeting_act(audio, &ask, &actor, &ranks, &target, Act::StopScreen),
                    AudioClientFrame::MeetingEvict {
                        principal: target, ..
                    } => self.meeting_act(audio, &ask, &actor, &ranks, &target, Act::Evict),
                    _ => return,
                }
            }
        };
        match result {
            Ok(out) => self.meeting_deliver(audio, out),
            Err(refusal) => self.meeting_refuse(audio, &ask, refusal),
        }
    }

    /// Join, return, or take the seat over (`book::Book::join`), after the
    /// loca's rules, the media link and the Birebir calls are asked.
    fn meeting_join(
        &self,
        audio: &mut AudioBook,
        ask: &Ask<'_>,
        joiner: Read<Joiner>,
        page: Page<'_>,
    ) -> Result<Outcome, Refusal> {
        let Page {
            conn,
            replace,
            claim,
            rejoin,
            screen,
        } = page;
        if !valid_conn(conn) {
            return Err(Refusal::Forbidden);
        }
        // Seated here already, or taking back a seat media still holds:
        // a return, which needs no seat in the loca.
        let proven = claim.as_ref().filter(|claim| {
            audio
                .meeting
                .book
                .claims_held_seat(ask.room, ask.principal, conn, claim)
        });
        let seated_here = audio.meeting.book.room_of(ask.principal) == Some(ask.room);
        let listed = seated_here || proven.is_some();
        // Seated here already from another page: a seat held for this page
        // is one too many, whatever the join answers (review 3, nit 1).
        if let Some(claim) = proven.filter(|_| seated_here) {
            let out = audio.meeting.book.release_claimed(ask.room, claim);
            self.meeting_deliver(audio, out);
        }
        let person = match Joiner::verdict(joiner, ask.room, listed) {
            Ok(person) => person,
            Err(refusal) => {
                // Only a definite refusal of the person's rights releases
                // the seat they proved; `unavailable` (the store could not
                // answer) releases nothing (review 3, M1).
                if let Some(claim) = proven.filter(|_| refusal == Refusal::Forbidden) {
                    let out = audio.meeting.book.release_claimed(ask.room, claim);
                    self.meeting_deliver(audio, out);
                }
                return Err(refusal);
            }
        };
        if !audio.meeting.link.up() {
            return Err(Refusal::Unavailable);
        }
        if audio.in_answered_call(&person.principal) {
            return Err(Refusal::Busy);
        }
        // Sent by the page on its own: it joins a running meeting, never
        // starts one (contract item 18). Asked after the person's rights,
        // so someone who may not be here learns nothing of a meeting.
        if rejoin && !audio.meeting.book.meetings.contains_key(ask.room) {
            let mut out = Outcome::default();
            out.send(
                ask.socket,
                super::book::left(ask.room, super::types::LeftReason::Ended, None),
            );
            return Ok(out);
        }
        if !listed
            && audio
                .meeting
                .book
                .returning_lost(ask.now, ask.room, &person.principal, conn)
                .is_some()
        {
            let mut out = Outcome::default();
            out.send(
                ask.socket,
                super::book::left(ask.room, super::types::LeftReason::Lost, None),
            );
            return Ok(out);
        }
        // A place held for someone who accepted a call is taken.
        if !listed && places_taken(audio, ask.room, &person.principal) >= usize::from(CAP) {
            return Err(Refusal::Full);
        }
        let rank = person.rank;
        let request = JoinRequest {
            room: ask.room,
            principal: &person.principal,
            name: &person.name,
            conn,
            socket: ask.socket,
            replace,
            rank,
            call: audio.meeting.book.key.seal(ask.room, ask.now.wall, rank),
            claim,
            screen,
        };
        let out = audio.meeting.book.join(ask.now, &request)?;
        audio.meeting.access.insert(
            person.principal.clone(),
            SeatAccess {
                room: ask.room.to_string(),
                conn: conn.to_string(),
                token: ask.token.to_string(),
                expires_at: person.expires_at,
            },
        );
        audio.yield_to_meeting(self, &person.principal);
        Ok(out)
    }

    /// The actor's standing in this loca, as read before the lock:
    /// `forbidden` for someone who is not a human with a session,
    /// `unavailable` when the store could not say (review 3, M1). An
    /// Operator acts only while present: seated in the meeting or the loca.
    fn meeting_actor(
        &self,
        audio: &AudioBook,
        ask: &Ask<'_>,
        read: Read<Standing>,
    ) -> Result<Actor, Refusal> {
        let standing = match read {
            Read::Yes(standing) => standing,
            Read::No => return Err(Refusal::Forbidden),
            Read::Unread(why) => {
                tracing::warn!(room = ask.room, %why, "a meeting act waits: the store could not answer");
                return Err(Refusal::Unavailable);
            }
        };
        let present =
            audio.meeting.book.room_of(ask.principal) == Some(ask.room) || standing.loca_seat;
        Ok(Actor {
            name: standing.name,
            authority: standing.authority,
            operator: present && standing.operator,
        })
    }

    /// End for everyone: the loca's Operator, a Smaster or the Master, and
    /// only at or above the rank the meeting was started with.
    fn meeting_end(
        &self,
        audio: &mut AudioBook,
        ask: &Ask<'_>,
        actor: &Actor,
    ) -> Result<Outcome, Refusal> {
        // The right first: someone without it learns nothing of whether a
        // meeting runs.
        if !actor.operator {
            return Err(Refusal::Forbidden);
        }
        let started_by = audio
            .meeting
            .book
            .started_by_rank(ask.room)
            .ok_or(Refusal::NotSeated)?;
        if actor.authority.moderation_rank() < started_by {
            return Err(Refusal::Forbidden);
        }
        audio
            .meeting
            .book
            .end(ask.now, ask.room, Some(&actor.name))
            .ok_or(Refusal::NotSeated)
    }

    /// May the actor act on the seated `target`? The answer does not tell
    /// whether a principal exists: a target not seated is `not_seated`
    /// whatever the id.
    fn meeting_may(
        &self,
        audio: &AudioBook,
        ask: &Ask<'_>,
        actor: &Actor,
        ranks: &Ranks,
        target: &str,
        act: Act,
    ) -> Result<(), Refusal> {
        let own_hand = act == Act::HandLower && target == ask.principal;
        if !own_hand && (!actor.operator || target == ask.principal) {
            return Err(Refusal::Forbidden);
        }
        let seat = audio
            .meeting
            .book
            .seat(ask.room, target)
            .ok_or(Refusal::NotSeated)?;
        let ranked =
            own_hand || act == Act::HandLower || self.may_mute(ask.room, actor, ranks, &seat)?;
        if ranked {
            Ok(())
        } else {
            Err(Refusal::Forbidden)
        }
    }

    /// Lower a hand, mute a person, stop their screen or evict them, one per actor, target and
    /// act every [`ACT_EVERY_MS`].
    fn meeting_act(
        &self,
        audio: &mut AudioBook,
        ask: &Ask<'_>,
        actor: &Actor,
        ranks: &Ranks,
        target: &str,
        act: Act,
    ) -> Result<Outcome, Refusal> {
        self.meeting_may(audio, ask, actor, ranks, target, act)?;
        let key = (ask.principal.to_string(), target.to_string(), act.key());
        let acts = &mut audio.meeting.acts;
        acts.retain(|_, at| ask.now.mono.saturating_sub(*at) < ACT_EVERY_MS);
        if acts.contains_key(&key) {
            return Err(Refusal::Rate);
        }
        acts.insert(key, ask.now.mono);
        let book = &mut audio.meeting.book;
        match act {
            Act::HandLower => book.hand_lower(ask.room, target).ok_or(Refusal::NotSeated),
            Act::Mute => book
                .mute_person(ask.room, target, &actor.name)
                .ok_or(Refusal::NotSeated),
            Act::StopScreen => book
                .stop_screen(ask.room, target, &actor.name)
                .ok_or(Refusal::NotSeated),
            Act::Evict => self.meeting_evict(audio, ask.now, ask.room, target, &actor.name),
        }
    }

    /// Evict, once its row is stored: an eviction a restart would forget is
    /// not made (`unavailable`, nothing changes; the actor may try again).
    /// The row is written before anything is shown (review 2, nit 4; found
    /// by the fault table: a failed write left the person out, and free to
    /// come back after a restart).
    pub(in crate::hub) fn meeting_evict(
        &self,
        audio: &mut AudioBook,
        now: Now,
        room: &str,
        target: &str,
        by: &str,
    ) -> Result<Outcome, Refusal> {
        let book = &mut audio.meeting.book;
        let call = book
            .meetings
            .get(room)
            .filter(|meeting| meeting.position(target).is_some())
            .map(|meeting| meeting.call.clone())
            .ok_or(Refusal::NotSeated)?;
        if let Err(error) = self.store.add_meeting_eviction(&call.0, target) {
            tracing::warn!(%error, room, "an eviction waits: its row could not be stored");
            // The write may have landed and still reported a failure: its
            // row goes too, or a restart would keep out someone never
            // evicted (review 5, nit 4). Both failing leaves it, and says so.
            if let Err(error) = self.store.forget_meeting_eviction(&call.0, target) {
                tracing::error!(%error, room, "an eviction refused may have left its row: a restart would keep that person out of this meeting");
            }
            return Err(Refusal::Unavailable);
        }
        book.evict(now, room, target, by).ok_or(Refusal::NotSeated)
    }

    /// The loca's moderation rule for a mute of this seat's person, their
    /// Building rank read three-state: `unavailable` when the store cannot
    /// say whether they are the Master or a Smaster (review 3, M1).
    fn may_mute(
        &self,
        room: &str,
        actor: &Actor,
        ranks: &Ranks,
        seat: &Participant,
    ) -> Result<bool, Refusal> {
        let rank = match ranks.get(&seat.principal) {
            Some(Read::Yes(rank)) => *rank,
            Some(Read::Unread(why)) => {
                tracing::warn!(room, %why, "a meeting act waits: the store could not answer");
                return Err(Refusal::Unavailable);
            }
            // Read as no person, or seated since it was read: no rank
            // known; the next act reads it.
            Some(Read::No) | None => return Ok(false),
        };
        Ok(self.may_moderate_ranked(
            room,
            &actor.authority,
            ModAction::Mute,
            &seat.name,
            &self.moderation_ranks.lock_or_recover(),
            || rank,
        ))
    }

    /// Mute everyone but the actor that the actor may mute.
    fn meeting_mute_all(
        &self,
        audio: &mut AudioBook,
        ask: &Ask<'_>,
        actor: &Actor,
        ranks: &Ranks,
    ) -> Result<Outcome, Refusal> {
        if !actor.operator {
            return Err(Refusal::Forbidden);
        }
        if audio.meeting.book.started_by_rank(ask.room).is_none() {
            return Err(Refusal::NotSeated);
        }
        let mut targets = Vec::new();
        for seat in audio.meeting.book.participants() {
            if seat.room == ask.room
                && seat.principal != ask.principal
                && self.may_mute(ask.room, actor, ranks, &seat)?
            {
                targets.push(seat.principal);
            }
        }
        Ok(audio
            .meeting
            .book
            .mute_many(ask.room, &targets, &actor.name))
    }

    fn meeting_refuse(&self, audio: &mut AudioBook, ask: &Ask<'_>, refusal: Refusal) {
        let mut out = Outcome::default();
        out.send(
            ask.socket,
            AudioServerFrame::MeetingError {
                room: ask.room.to_string(),
                code: refusal.code(),
                answers: ask.answers,
                n: ask.n,
            },
        );
        self.meeting_deliver(audio, out);
    }

    /// Queue what the book answered, in its order; messages for media go to
    /// the link; the sockets whose queue is full are closed; ended meetings
    /// leave their line; the summaries follow a change.
    pub(in crate::hub) fn meeting_deliver(&self, audio: &mut AudioBook, mut out: Outcome) {
        self.follow_transcripts(audio, &mut out);
        let mut full = Vec::new();
        for effect in out.effects {
            match effect {
                Effect::Send { to, frame } => {
                    if !push(audio, to, frame) {
                        full.push(to);
                    }
                }
                Effect::Roster { room, frame } => self.offer_roster(audio, &room, frame),
                Effect::Media(message) => audio.meeting.link.send(message),
                Effect::Scribe(message) => audio.meeting.scribe.send(message),
            }
        }
        for call in &out.closed {
            if let Err(error) = self.store.forget_meeting_evictions(&call.0) {
                tracing::error!(%error, "could not delete an ended meeting's evictions");
            }
        }
        let meeting = &mut audio.meeting;
        let book = &meeting.book;
        meeting
            .access
            .retain(|principal, access| book.room_of(principal) == Some(access.room.as_str()));
        for ended in &out.ended {
            meeting.view.forget_room(&ended.room);
        }
        if !out.changed.is_empty() {
            meeting.view.due = true;
        }
        self.write_meeting_lines(out.ended);
        full.sort_unstable();
        full.dedup();
        for socket in full {
            audio.disconnect(self, socket, "disconnected");
        }
        self.settle_rings(audio);
        if std::mem::take(&mut audio.meeting.view.due) {
            self.send_meeting_summaries(audio, None);
        }
    }

    /// A socket is gone: its seat, if it held one, is held for its page.
    pub(in crate::hub) fn meeting_socket_gone(&self, audio: &mut AudioBook, socket: SocketId) {
        let now = audio.meeting.now(self.now());
        audio.meeting.view.forget(socket);
        audio.meeting.stage_missed.retain(|(id, _)| *id != socket);
        audio.meeting.voice.forget(socket);
        audio.meeting.seated_until.remove(&socket);
        let out = audio.meeting.book.socket_lost(now, socket);
        self.meeting_deliver(audio, out);
    }
}

/// Which Meeting frames a socket may receive, from memory: the sweep
/// re-checks who may be in a meeting every second. A frame of a meeting
/// passes while the socket holds its seat there (the roster also while the
/// person has the loca open); a summary, a `meeting_left` or an error while
/// the socket is registered. `None` for every other frame.
pub(in crate::hub) fn meeting_delivery(
    audio: &AudioBook,
    socket: SocketId,
    frame: &AudioServerFrame,
) -> Option<bool> {
    let seated = |room: &str| audio.meeting.book.socket_room(socket) == Some(room);
    match frame {
        AudioServerFrame::MeetingRoster { room, .. }
        | AudioServerFrame::MeetingText { room, .. } => {
            Some(seated(room) || audio.meeting.view.watches(room, socket))
        }
        AudioServerFrame::MeetingJoined { room, .. }
        | AudioServerFrame::MeetingOffer { room, .. }
        | AudioServerFrame::MeetingReset { room }
        | AudioServerFrame::MeetingScreenStopped { room, .. }
        | AudioServerFrame::MeetingScreenPaused { room, .. }
        | AudioServerFrame::MeetingStage { room, .. }
        | AudioServerFrame::MeetingVoice { room, .. }
        | AudioServerFrame::MeetingMutedBy { room, .. } => Some(seated(room)),
        AudioServerFrame::MeetingCallable { room, .. }
        | AudioServerFrame::MeetingCallState { room, .. } => Some(seated(room)),
        // A ring that ended while its frame waited is not shown.
        AudioServerFrame::MeetingRing { ring, .. } => Some(
            (audio.meeting.rings.by_id(ring)).is_some_and(|ring| ring.sockets.contains(&socket)),
        ),
        AudioServerFrame::Meetings { .. }
        | AudioServerFrame::MeetingRingEnded { .. }
        | AudioServerFrame::MeetingCallAccepted { .. }
        | AudioServerFrame::MeetingAvailable { .. }
        | AudioServerFrame::MeetingLeft { .. }
        | AudioServerFrame::MeetingError { .. } => Some(true),
        _ => None,
    }
}
