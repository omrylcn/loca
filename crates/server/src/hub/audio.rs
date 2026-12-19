//! Birebir audio calls between two people: the call book, the invite that
//! starts a call, ringing, answer, signalling and the end. No agent turn or
//! notification is involved, and the audio is recorded nowhere. A call owns
//! two particular personal sockets. The one trace a call leaves is the
//! server's line in the Birebir (`missed`): that nobody answered, or how long
//! the two talked.
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use protocol::audio::{
    AudioClientFrame, AudioPeer, AudioServerFrame, IceCandidate, NEGOTIATION_TIMEOUT_MS,
    RING_TIMEOUT_MS,
};
use tokio::sync::mpsc;

use super::{Hub, PrincipalIdentity, RecoverMutex, SenderType, SessionIdentity};

mod missed;
mod resume;
use missed::{CallLine, Unanswered};

const MAX_SOCKETS: usize = 512;
const MAX_DEVICES: usize = 4;
const MAX_CALLS: usize = 128;
const MAX_ICE: usize = 128;
/// How often every idle socket's session is re-read (a call's two sockets
/// are re-read every second with the call).
const SOCKET_SWEEP: Duration = Duration::from_secs(5);

// Deliberately not Debug: the session is a bearer kept only in live memory.
struct AudioSocket {
    principal: String,
    session: String,
    tx: mpsc::Sender<AudioServerFrame>,
    frames: VecDeque<Instant>,
}
struct AudioCall {
    room: String,
    caller: AudioPeer,
    callee: AudioPeer,
    caller_socket: u64,
    callee_socket: Option<u64>,
    ringing: HashSet<u64>,
    deadline: Option<Instant>,
    offered: bool,
    answered: bool,
    /// When a device in the call first said its audio connected (the
    /// `connected` frame, after the answer passed): its line measures from
    /// here. None: it never connected, and it leaves no line.
    connected_at: Option<Instant>,
    ice: HashMap<u64, usize>,
    /// The last mute state each side's socket passed on: a repeat is not
    /// passed again, so the frame cannot be used to flood the other side.
    muted: HashMap<u64, bool>,
    /// Each side's key for `rejoin` (caller, callee), made with `accepted`.
    resume: [String; 2],
    /// Each side's key before its last `rejoin`, and until when it still
    /// opens the call: a page that went again before `accepted` reached it
    /// has only that one (resume.rs).
    handover: [Option<(String, Instant)>; 2],
    /// The side whose page went away from the connected call (resume.rs).
    away: Option<resume::Away>,
}

impl AudioCall {
    /// Who hears that `socket` muted or unmuted: the other side, and only
    /// when it is a change. Before the call is accepted there is nobody to
    /// tell and nothing is recorded: the caller says it again on `accepted`.
    fn mute_heard_by(&mut self, socket: u64, caller: bool, muted: bool) -> Option<u64> {
        let other = if caller {
            self.callee_socket?
        } else {
            self.caller_socket
        };
        (self.muted.insert(socket, muted) != Some(muted)).then_some(other)
    }
}

#[derive(Default)]
pub(crate) struct AudioBook {
    sockets: HashMap<u64, AudioSocket>,
    calls: HashMap<String, AudioCall>,
    busy: HashMap<String, String>,
    invites: HashMap<String, VecDeque<Instant>>,
    /// When each (caller, Birebir) last got a call line: a redial within a
    /// minute writes no second one. Pruned by the sweep.
    call_lines: HashMap<(String, String), Instant>,
    last_sweep: Option<Instant>,
    last_socket_sweep: Option<Instant>,
    relay: crate::relay::CallRelay,
}

impl AudioBook {
    fn deliver(&self, socket: u64, frame: AudioServerFrame) -> bool {
        self.sockets
            .get(&socket)
            .is_some_and(|s| s.tx.try_send(frame).is_ok())
    }
    /// The one place a call ends. Taking it out of the book under the lock
    /// is what makes its end happen once: a second end for the same id (a
    /// decline racing the ring timeout) finds nothing here.
    fn finish(&mut self, hub: &Hub, id: &str, reason: &'static str) {
        self.finish_as(hub, id, reason, Unanswered::from_reason(reason));
    }
    /// Pass a frame of the call to the other side's socket; a side that can
    /// no longer be reached ends the call.
    fn pass(&mut self, hub: &Hub, id: &str, target: u64, frame: AudioServerFrame) {
        // A side that is away hears nothing until it rejoins and negotiates anew.
        if self.calls.get(id).and_then(AudioCall::away_socket) == Some(target) {
            return;
        }
        if !self.deliver(target, frame) {
            self.finish(hub, id, "disconnected");
        }
    }
    /// `finish`, with the line an unanswered call leaves given apart from
    /// the reason the clients are told.
    fn finish_as(&mut self, hub: &Hub, id: &str, reason: &'static str, line: Option<Unanswered>) {
        let Some(call) = self.calls.remove(id) else {
            return;
        };
        // Nobody accepted it: the person called learns of it in the Birebir.
        if call.callee_socket.is_none() {
            if let Some(how) = line {
                hub.write_call_line(self, &call.room, &call.caller, CallLine::Unanswered(how));
            }
        } else if let Some(at) = call.connected_at {
            // Its audio connected: the Birebir says the two talked, and how
            // long, whoever ended it and however. Not where one side lost the
            // right to the conversation (or its session ended): the server
            // writes nothing for them. Accepted but never connected: nothing.
            if reason != "eligibility_changed" {
                // A side that rejoined talked through the gap; one that never
                // came back talked until it went away.
                hub.write_call_line(
                    self,
                    &call.room,
                    &call.caller,
                    CallLine::Talked(call.talk_end().saturating_duration_since(at)),
                );
            }
        }
        self.busy.remove(&call.caller.principal_id);
        self.busy.remove(&call.callee.principal_id);
        let mut endpoints = call.ringing;
        endpoints.insert(call.caller_socket);
        endpoints.extend(call.callee_socket);
        for socket in endpoints {
            self.deliver(
                socket,
                AudioServerFrame::Ended {
                    call_id: id.into(),
                    reason,
                },
            );
        }
    }
    fn disconnect(&mut self, hub: &Hub, socket: u64, reason: &'static str) {
        let session = self.sockets.remove(&socket).map(|s| s.session);
        let mut ended = Vec::new();
        let mut held = Vec::new();
        for (id, call) in &mut self.calls {
            call.ringing.remove(&socket);
            let side = call.caller_socket == socket || call.callee_socket == Some(socket);
            // Only a socket that closed holds a connected call (resume.rs):
            // a lost right or a flood ends it at once, as before.
            if side && reason == "disconnected" && call.holdable() && session.is_some() {
                held.push((id.clone(), call.caller_socket == socket));
            } else if side || (call.callee_socket.is_none() && call.ringing.is_empty()) {
                ended.push(id.clone());
            }
        }
        for (id, caller_side) in held {
            if !self.hold(&id, caller_side, session.clone().unwrap_or_default()) {
                ended.push(id);
            }
        }
        for id in ended {
            self.finish(hub, &id, reason);
        }
    }
}

impl Hub {
    /// The principal's stored kind is authoritative; even an admin session
    /// or spoofed user query cannot turn an agent into a human.
    pub(crate) fn audio_human(&self, token: &str) -> Option<(SessionIdentity, PrincipalIdentity)> {
        let session = self.session_identity(Some(token))?;
        let principal = self
            .store
            .active_principal(session.principal_id.as_deref()?)?;
        (principal.kind == SenderType::User && session.kind == SenderType::User)
            .then_some((session, principal))
    }
    fn audio_pair(&self, token: &str, room: &str) -> Option<(AudioPeer, AudioPeer)> {
        let (session, actor) = self.audio_human(token)?;
        if session.loca.as_deref().is_some_and(|only| only != room) || !self.is_writable(room) {
            return None;
        }
        let dm = self.dm(room)?;
        let peer = self.store.active_principal(dm.other(&actor.id)?)?;
        if peer.kind != SenderType::User
            || self.dm_read_only(&dm)
            || !matches!(
                self.enter_decision(room, None, None, Some(&session), Some(&actor.display_name)),
                super::EnterDecision::Allowed
            )
        {
            return None;
        }
        Some((
            AudioPeer {
                principal_id: actor.id,
                name: actor.display_name,
            },
            AudioPeer {
                principal_id: peer.id,
                name: peer.display_name,
            },
        ))
    }
    pub(crate) fn audio_register(
        &self,
        token: String,
        tx: mpsc::Sender<AudioServerFrame>,
    ) -> Result<(u64, String), &'static str> {
        let (_, actor) = self.audio_human(&token).ok_or("unavailable")?;
        let mut book = self.audio.lock_or_recover();
        if book.sockets.len() >= MAX_SOCKETS
            || book
                .sockets
                .values()
                .filter(|s| s.principal == actor.id)
                .count()
                >= MAX_DEVICES
        {
            return Err("capacity");
        }
        let id = self.next_session_id();
        book.sockets.insert(
            id,
            AudioSocket {
                principal: actor.id.clone(),
                session: token,
                tx,
                frames: VecDeque::new(),
            },
        );
        Ok((id, actor.id))
    }
    /// The Building's STUN/TURN services, read once at start-up.
    pub(crate) fn audio_set_relay(&self, relay: crate::relay::CallRelay) {
        self.audio.lock_or_recover().relay = relay;
    }
    pub(crate) fn audio_connectivity(&self) -> &'static str {
        self.audio.lock_or_recover().relay.connectivity()
    }
    pub(crate) fn audio_disconnect(&self, socket: u64) {
        self.audio
            .lock_or_recover()
            .disconnect(self, socket, "disconnected");
    }
    /// The socket was cut for sending too much: not held (resume.rs).
    pub(crate) fn audio_flooded(&self, socket: u64) {
        self.audio
            .lock_or_recover()
            .disconnect(self, socket, "rate_limited");
    }
    pub(crate) fn audio_sweep(&self) {
        let mut book = self.audio.lock_or_recover();
        let now = Instant::now();
        if book
            .last_sweep
            .is_some_and(|then| now.duration_since(then) < Duration::from_secs(1))
        {
            return;
        }
        book.last_sweep = Some(now);
        self.audio_sweep_locked(&mut book);
    }
    /// The one place eligibility is re-read for everybody, and it reads the
    /// store: each open call every pass, each idle socket every few seconds.
    /// It runs from the sockets' one-second ticks behind `audio_sweep`'s
    /// gate, never per frame: a frame re-checks only its own sender and call.
    fn audio_sweep_locked(&self, book: &mut AudioBook) {
        let now = Instant::now();
        if book
            .last_socket_sweep
            .is_none_or(|then| now.duration_since(then) >= SOCKET_SWEEP)
        {
            book.last_socket_sweep = Some(now);
            let dead: Vec<_> = book
                .sockets
                .iter()
                .filter(|(_, s)| self.audio_human(&s.session).is_none())
                .map(|(id, _)| *id)
                .collect();
            for id in dead {
                book.disconnect(self, id, "eligibility_changed");
            }
        }
        let ended: Vec<_> = book
            .calls
            .iter()
            .filter_map(|(id, call)| {
                if call.deadline.is_some_and(|deadline| deadline <= now) {
                    return Some((id.clone(), "timeout"));
                }
                // Nobody came back to a held call in time.
                if call.hold_expired(now) {
                    return Some((id.clone(), "disconnected"));
                }
                // A side that is away is checked with its last session.
                let caller_ok = book
                    .side_session(call, true)
                    .and_then(|session| self.audio_pair(session, &call.room))
                    .is_some_and(|(a, b)| {
                        a.principal_id == call.caller.principal_id
                            && b.principal_id == call.callee.principal_id
                    });
                let peer_ok = match call.callee_socket {
                    Some(_) => book
                        .side_session(call, false)
                        .and_then(|session| self.audio_pair(session, &call.room))
                        .is_some(),
                    None => call.ringing.iter().any(|id| {
                        book.sockets
                            .get(id)
                            .and_then(|s| self.audio_pair(&s.session, &call.room))
                            .is_some()
                    }),
                };
                (!caller_ok || !peer_ok).then(|| (id.clone(), "eligibility_changed"))
            })
            .collect();
        for (id, reason) in ended {
            book.finish(self, &id, reason);
        }
        book.invites.retain(|_, times| {
            times.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
            !times.is_empty()
        });
        book.call_lines
            .retain(|_, at| now.duration_since(*at) < missed::LINE_GAP);
    }
    /// Re-check immediately before bytes leave a personal socket. Queued
    /// descriptions from a call that ended or lost eligibility are dropped.
    pub(crate) fn audio_delivery_allowed(&self, socket: u64, frame: &AudioServerFrame) -> bool {
        let book = self.audio.lock_or_recover();
        let Some(endpoint) = book.sockets.get(&socket) else {
            return false;
        };
        if self.audio_human(&endpoint.session).is_none() {
            return false;
        }
        match frame {
            AudioServerFrame::Ended { .. }
            | AudioServerFrame::Error { .. }
            | AudioServerFrame::Ready { .. } => true,
            _ => frame
                .call_id()
                .and_then(|id| book.calls.get(id))
                .is_some_and(|call| {
                    call.caller_socket == socket
                        || call.callee_socket == Some(socket)
                        || call.ringing.contains(&socket)
                }),
        }
    }
    /// Still registered. The sweep removes a socket whose session ended;
    /// this is asked per frame and reads no store.
    pub(crate) fn audio_connected(&self, socket: u64) -> bool {
        self.audio.lock_or_recover().sockets.contains_key(&socket)
    }
    pub(crate) fn audio_invalid(&self, socket: u64) {
        self.audio
            .lock_or_recover()
            .deliver(socket, AudioServerFrame::error("invalid_request", None));
    }
    /// An invite: ring every device of the person called, or say at once
    /// why not (no such conversation, busy, offline, too many).
    fn audio_invite(
        &self,
        book: &mut AudioBook,
        socket: u64,
        token: &str,
        principal: String,
        room: String,
        now: Instant,
    ) {
        if room.len() > 128 {
            book.deliver(socket, AudioServerFrame::error("unavailable", None));
            return;
        }
        let Some((caller, callee)) = self.audio_pair(token, &room) else {
            book.deliver(socket, AudioServerFrame::error("unavailable", None));
            return;
        };
        if book.calls.len() >= MAX_CALLS || book.invites.len() >= MAX_SOCKETS {
            book.deliver(socket, AudioServerFrame::error("capacity", None));
            return;
        }
        // Every attempt counts, the refused ones too: "busy" must not be
        // a free way to ask, over and over, whether someone is in a call.
        let times = book.invites.entry(principal).or_default();
        times.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if times.len() >= 4
            || times
                .back()
                .is_some_and(|t| now.duration_since(*t) < Duration::from_secs(2))
        {
            book.deliver(socket, AudioServerFrame::error("rate_limited", None));
            return;
        }
        times.push_back(now);
        let caller_busy = book.busy.contains_key(&caller.principal_id);
        if caller_busy || book.busy.contains_key(&callee.principal_id) {
            book.deliver(socket, AudioServerFrame::error("busy", None));
            // Only the other person being in a call is a call they
            // missed; the caller's own call is not.
            if !caller_busy {
                self.write_call_line(
                    book,
                    &room,
                    &caller,
                    CallLine::Unanswered(Unanswered::NotAnswered),
                );
            }
            return;
        }
        let ringing: HashSet<_> = book
            .sockets
            .iter()
            .filter(|(_, s)| {
                s.principal == callee.principal_id && self.audio_pair(&s.session, &room).is_some()
            })
            .map(|(id, _)| *id)
            .collect();
        if ringing.is_empty() {
            book.deliver(socket, AudioServerFrame::error("offline", None));
            self.write_call_line(
                book,
                &room,
                &caller,
                CallLine::Unanswered(Unanswered::NotAnswered),
            );
            return;
        }
        // Non-secret opaque identifier. Possessing it grants no authority.
        let id = format!("ac_{:032x}", rand::random::<u128>());
        let ring_frame = |incoming| AudioServerFrame::Ringing {
            call_id: id.clone(),
            room: room.clone(),
            caller: caller.clone(),
            callee: callee.clone(),
            incoming,
        };
        let mut delivered = HashSet::new();
        for target in ringing {
            if book.deliver(target, ring_frame(true)) {
                delivered.insert(target);
            }
        }
        if delivered.is_empty() {
            book.deliver(socket, AudioServerFrame::error("offline", None));
            self.write_call_line(
                book,
                &room,
                &caller,
                CallLine::Unanswered(Unanswered::NotAnswered),
            );
            return;
        }
        book.deliver(socket, ring_frame(false));
        book.busy.insert(caller.principal_id.clone(), id.clone());
        book.busy.insert(callee.principal_id.clone(), id.clone());
        book.calls.insert(
            id,
            AudioCall {
                room,
                caller,
                callee,
                caller_socket: socket,
                callee_socket: None,
                ringing: delivered,
                deadline: Some(now + Duration::from_millis(RING_TIMEOUT_MS)),
                offered: false,
                answered: false,
                connected_at: None,
                ice: HashMap::new(),
                muted: HashMap::new(),
                resume: Default::default(),
                handover: Default::default(),
                away: None,
            },
        );
    }
    pub(crate) fn audio_frame(&self, socket: u64, frame: AudioClientFrame) {
        let mut book = self.audio.lock_or_recover();
        let Some(endpoint) = book.sockets.get_mut(&socket) else {
            return;
        };
        let now = Instant::now();
        endpoint
            .frames
            .retain(|t| now.duration_since(*t) < Duration::from_secs(10));
        if endpoint.frames.len() >= 160 {
            book.disconnect(self, socket, "rate_limited");
            return;
        }
        endpoint.frames.push_back(now);
        let token = endpoint.session.clone();
        let principal = endpoint.principal.clone();
        if let AudioClientFrame::Invite { room } = frame {
            self.audio_invite(&mut book, socket, &token, principal, room, now);
            return;
        }
        let id = match &frame {
            AudioClientFrame::Accept { call_id }
            | AudioClientFrame::Decline { call_id }
            | AudioClientFrame::End { call_id, .. }
            | AudioClientFrame::Offer { call_id, .. }
            | AudioClientFrame::Answer { call_id, .. }
            | AudioClientFrame::Ice { call_id, .. }
            | AudioClientFrame::Connected { call_id }
            | AudioClientFrame::Mute { call_id, .. }
            | AudioClientFrame::Rejoin { call_id, .. } => call_id,
            AudioClientFrame::Invite { .. } => unreachable!(),
        }
        .clone();
        if id.len() > 80 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            book.deliver(socket, AudioServerFrame::error("forbidden_call", None));
            return;
        }
        // A page taking back its side of a call, or leaving it (resume.rs).
        if self.audio_by_key(&mut book, socket, (&token, &principal), &id, &frame) {
            return;
        }
        let Some(call) = book.calls.get_mut(&id) else {
            book.deliver(socket, AudioServerFrame::error("forbidden_call", Some(id)));
            return;
        };
        let caller = call.caller_socket == socket;
        let callee = call.callee_socket == Some(socket);
        let ringing = call.callee_socket.is_none() && call.ringing.contains(&socket);
        if !caller && !callee && !ringing {
            book.deliver(socket, AudioServerFrame::error("forbidden_call", Some(id)));
            return;
        }
        if self.audio_pair(&token, &call.room).is_none() {
            book.finish(self, &id, "eligibility_changed");
            return;
        }
        match frame {
            AudioClientFrame::Accept { .. } if ringing => {
                call.callee_socket = Some(socket);
                call.deadline = Some(now + Duration::from_millis(NEGOTIATION_TIMEOUT_MS));
                let others: Vec<_> = call
                    .ringing
                    .drain()
                    .filter(|other| *other != socket)
                    .collect();
                for other in others {
                    book.deliver(
                        other,
                        AudioServerFrame::Ended {
                            call_id: id.clone(),
                            reason: "answered_elsewhere",
                        },
                    );
                }
                if !book.send_accepted(&id, None) {
                    book.finish(self, &id, "disconnected");
                }
            }
            AudioClientFrame::Decline { .. } if ringing => book.finish(self, &id, "declined"),
            AudioClientFrame::End { .. } => {
                if call.callee_socket.is_some() {
                    book.finish(self, &id, "ended");
                } else if caller {
                    book.finish(self, &id, "cancelled");
                } else {
                    // A ringing device of the person called went away (its
                    // page closed, it signed out, its microphone failed
                    // after Accept): nobody said no. Clients are still told
                    // `declined`, as before; the line says not answered.
                    // Only a Decline frame is a refusal.
                    book.finish_as(self, &id, "declined", Some(Unanswered::NotAnswered));
                }
            }
            AudioClientFrame::Offer { sdp, .. } if caller && !call.offered => {
                // Nobody has accepted yet: there is no device to offer to.
                let Some(target) = call.callee_socket else {
                    book.deliver(socket, AudioServerFrame::error("invalid_state", Some(id)));
                    return;
                };
                if !valid_sdp(&sdp) {
                    book.deliver(socket, AudioServerFrame::error("invalid_signal", Some(id)));
                    return;
                }
                call.offered = true;
                book.pass(
                    self,
                    &id,
                    target,
                    AudioServerFrame::Offer {
                        call_id: id.clone(),
                        sdp,
                    },
                );
            }
            AudioClientFrame::Answer { sdp, .. } if callee && call.offered && !call.answered => {
                if !valid_sdp(&sdp) {
                    book.deliver(socket, AudioServerFrame::error("invalid_signal", Some(id)));
                    return;
                }
                call.answered = true;
                call.deadline = None;
                let target = call.caller_socket;
                book.pass(
                    self,
                    &id,
                    target,
                    AudioServerFrame::Answer {
                        call_id: id.clone(),
                        sdp,
                    },
                );
            }
            AudioClientFrame::Ice { candidate, .. } if (caller || callee) && call.offered => {
                let count = call.ice.entry(socket).or_default();
                if *count >= MAX_ICE || !valid_ice(candidate.as_ref()) {
                    book.deliver(socket, AudioServerFrame::error("invalid_signal", Some(id)));
                    return;
                }
                *count += 1;
                let target = if caller {
                    call.callee_socket
                } else {
                    Some(call.caller_socket)
                };
                let Some(target) = target else {
                    book.deliver(socket, AudioServerFrame::error("invalid_state", Some(id)));
                    return;
                };
                book.pass(
                    self,
                    &id,
                    target,
                    AudioServerFrame::Ice {
                        call_id: id.clone(),
                        candidate,
                    },
                );
            }
            AudioClientFrame::Mute { muted, .. } if caller || callee => {
                if let Some(target) = call.mute_heard_by(socket, caller, muted) {
                    let call_id = id.clone();
                    book.pass(
                        self,
                        &id,
                        target,
                        AudioServerFrame::PeerMuted { call_id, muted },
                    );
                }
            }
            // The audio connected on one side of the call. Passing the answer
            // on is not a connection (ICE can still fail): only this frame,
            // from a device in the call, starts the call's length, and only
            // the first one; later ones change nothing.
            AudioClientFrame::Connected { .. } if (caller || callee) && call.answered => {
                call.connected_at.get_or_insert(now);
            }
            _ => {
                book.deliver(socket, AudioServerFrame::error("invalid_state", Some(id)));
            }
        }
    }
}

fn valid_sdp(sdp: &str) -> bool {
    sdp.len() <= 32 * 1024
        && !sdp.contains('\0')
        && sdp.lines().filter(|line| line.starts_with("m=")).count() == 1
        && sdp.lines().any(|line| line.starts_with("m=audio "))
}
fn valid_ice(candidate: Option<&IceCandidate>) -> bool {
    candidate.is_none_or(|c| {
        c.candidate.len() <= 4096
            && !c.candidate.chars().any(char::is_control)
            && c.sdp_mid
                .as_ref()
                .is_none_or(|s| s.len() <= 64 && !s.chars().any(char::is_control))
            && c.sdp_m_line_index.is_none_or(|n| n <= 16)
            && c.username_fragment
                .as_ref()
                .is_none_or(|s| s.len() <= 256 && !s.chars().any(char::is_control))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::HubConfig;
    use crate::store::Store;
    use std::sync::Arc;

    fn session(hub: &Hub, key: &str) -> String {
        hub.create_session_scoped(
            protocol::CreateSession {
                name: "untrusted-test-name".into(),
                kind: Some(SenderType::User),
                runtime: None,
                capabilities: vec![],
            },
            None,
            hub.admin_session_grant(Some(key), Hub::ADMIN_SESSION_TTL_MS),
            false,
            None,
        )
        .unwrap()
        .unwrap()
        .session_token
    }

    /// A Hub with two people and their Birebir: (hub, its directory, the
    /// first person's session, the second's, the room).
    pub(super) fn two_people() -> (Hub, tempfile::TempDir, String, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio-unit.db");
        let hub = Hub::build(
            HubConfig {
                admin_token: "audio-unit-root".into(),
                room_token: String::new(),
                require_sessions: true,
                require_invite: true,
                home_room: "iye".into(),
                reserved_room: "iye".into(),
                caretakers: HashSet::new(),
            },
            Arc::new(Store::open(Some(path.to_str().unwrap())).unwrap()),
            protocol::RoomSettings::default(),
            1,
        );
        let (_, key) = hub
            .admit_member_once("audio-unit-person", "user", "master")
            .unwrap();
        let a = session(&hub, "audio-unit-root");
        let b = session(&hub, &key.unwrap());
        let (room, _) = hub
            .open_dm(
                &hub.session_identity(Some(&a)).unwrap(),
                "audio-unit-person",
            )
            .unwrap();
        (hub, dir, a, b, room.room)
    }

    #[test]
    fn ringing_and_negotiation_deadlines_release_busy_and_notify_both_sides() {
        for accepted in [false, true] {
            let (hub, _dir, a, b, room) = two_people();
            let (tx_a, mut rx_a) = mpsc::channel(64);
            let (tx_b, mut rx_b) = mpsc::channel(64);
            let (a, _) = hub.audio_register(a, tx_a).unwrap();
            let (b, _) = hub.audio_register(b, tx_b).unwrap();
            hub.audio_frame(a, AudioClientFrame::Invite { room });
            let ring = rx_a.try_recv().unwrap();
            let id = ring.call_id().unwrap().to_string();
            let _ = rx_b.try_recv().unwrap();
            if !accepted {
                // A call rings for 45 seconds before it ends unanswered.
                let left = hub.audio.lock_or_recover().calls[&id]
                    .deadline
                    .unwrap()
                    .saturating_duration_since(Instant::now());
                assert!(
                    left > Duration::from_secs(44) && left <= Duration::from_secs(45),
                    "{left:?}"
                );
            }
            if accepted {
                hub.audio_frame(
                    b,
                    AudioClientFrame::Accept {
                        call_id: id.clone(),
                    },
                );
                assert!(matches!(
                    rx_a.try_recv().unwrap(),
                    AudioServerFrame::Accepted { .. }
                ));
                assert!(matches!(
                    rx_b.try_recv().unwrap(),
                    AudioServerFrame::Accepted { .. }
                ));
            }
            hub.audio
                .lock_or_recover()
                .calls
                .get_mut(&id)
                .unwrap()
                .deadline = Some(Instant::now() - Duration::from_secs(1));
            hub.audio_sweep();
            assert!(matches!(
                rx_a.try_recv().unwrap(),
                AudioServerFrame::Ended {
                    reason: "timeout",
                    ..
                }
            ));
            assert!(matches!(
                rx_b.try_recv().unwrap(),
                AudioServerFrame::Ended {
                    reason: "timeout",
                    ..
                }
            ));
            let book = hub.audio.lock_or_recover();
            assert!(book.calls.is_empty() && book.busy.is_empty());
        }
    }

    #[test]
    fn signals_have_audio_only_and_candidate_bounds() {
        assert!(valid_sdp("v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"));
        assert!(!valid_sdp("m=audio 9 RTP/AVP 0\r\nm=video 9 RTP/AVP 0\r\n"));
        assert!(!valid_sdp(&format!("m=audio {}", "x".repeat(32 * 1024))));
        assert!(valid_ice(None));
        let mut candidate = IceCandidate {
            candidate: "candidate:local".into(),
            sdp_mid: Some("0".into()),
            sdp_m_line_index: Some(0),
            username_fragment: None,
        };
        assert!(valid_ice(Some(&candidate)));
        candidate.candidate = "x".repeat(4097);
        assert!(!valid_ice(Some(&candidate)));
        candidate.candidate = "candidate:local\r\n".into();
        assert!(!valid_ice(Some(&candidate)));
    }
}
