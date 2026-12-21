//! Birebir's people, read before the `audio` lock and decided on under it from memory, so the lock never waits on the store.
//!
//! MEET-5 for Birebir (review 5, S3). A step that asks whether people may
//! call (a call frame, an invite, the sweep) runs in three steps: under the
//! lock it copies which sessions to ask about ([`Asks`]); without it the
//! store is read ([`Hub::seen`]); under the lock again, after asking memory
//! whether each session read still stands (one ended meanwhile is a no,
//! [`Seen::rechecked`]), it decides on what was read. A session the copy did
//! not see was not read: unread, as a store that could not answer, so a
//! call is kept and the next sweep asks again (CALL-6).
use std::collections::{BTreeSet, HashMap, HashSet};

use protocol::audio::{AudioClientFrame, AudioPeer};

use super::super::{secret_hash, Hub, RecoverMutex};
use super::{AudioBook, AudioCall, Read, SOCKET_SWEEP};

const NOT_READ: &str = "not read before the lock: it changed meanwhile";

/// What a step needs read: whether a socket's session is still a person
/// who may call, and a session's right to call in a Birebir.
#[derive(Default)]
pub(super) struct Asks {
    humans: BTreeSet<String>,
    pairs: BTreeSet<(String, String)>,
}

impl Asks {
    fn pair(&mut self, session: &str, room: &str) {
        self.pairs.insert((session.to_string(), room.to_string()));
    }
    /// Every session `Seen::call_stands` asks a call with.
    fn call(&mut self, book: &AudioBook, call: &AudioCall) {
        let (caller, callee) = call_sessions(book, call);
        for session in std::iter::once(caller).chain(callee).flatten() {
            self.pair(session, &call.room);
        }
    }
}

/// What one sweep pass re-reads: the sockets (every few seconds) and the
/// calls it found; one created meanwhile waits for the next pass.
pub(super) struct SweepAsk {
    pub(super) sockets: Vec<(u64, String)>,
    pub(super) calls: HashSet<String>,
}

/// What was read for a step, by session. Deliberately not Debug: sessions
/// are bearers.
pub(super) struct Seen {
    humans: HashMap<String, Read<()>>,
    pairs: HashMap<(String, String), Read<(AudioPeer, AudioPeer)>>,
}

impl Seen {
    /// After the lock is taken again: a session no longer in memory has
    /// ended since it was read, and is a no.
    pub(super) fn rechecked(mut self, hub: &Hub) -> Self {
        let sessions = hub.sessions.lock_or_recover();
        let ended = |session: &str| !sessions.contains_key(&secret_hash(session));
        for (session, read) in &mut self.humans {
            if ended(session) {
                *read = Read::No;
            }
        }
        for ((session, _), read) in &mut self.pairs {
            if ended(session) {
                *read = Read::No;
            }
        }
        self
    }
    fn human(&self, session: &str) -> Read<()> {
        match self.humans.get(session) {
            Some(Read::Yes(())) => Read::Yes(()),
            Some(Read::No) => Read::No,
            Some(Read::Unread(why)) => Read::Unread(why.clone()),
            None => Read::Unread(NOT_READ.into()),
        }
    }
    /// The two people of the Birebir `room` as `session` saw them (`Hub::audio_pair`).
    pub(super) fn pair(&self, session: &str, room: &str) -> Read<(AudioPeer, AudioPeer)> {
        match self.pairs.get(&(session.to_string(), room.to_string())) {
            Some(Read::Yes(pair)) => Read::Yes(pair.clone()),
            Some(Read::No) => Read::No,
            Some(Read::Unread(why)) => Read::Unread(why.clone()),
            None => Read::Unread(NOT_READ.into()),
        }
    }
    /// A side of a call may go on: false only on a definite no. A side the
    /// store cannot read now keeps the call; the sweep asks again (review 3,
    /// S3).
    pub(super) fn side_stands(&self, session: &str, room: &str) -> bool {
        !matches!(self.pair(session, room), Read::No)
    }
    /// Whether a call may go on, both sides asked (a side away with its last
    /// session; a ringing callee by any of its devices). `No` when either
    /// side definitely may not, whatever the other: an unread side never
    /// masks the other's no (review 4, N1). `Unread` when neither said no
    /// and one could not be read: the call is kept and asked again.
    pub(super) fn call_stands(&self, book: &AudioBook, call: &AudioCall) -> Read<()> {
        let pair = |session: Option<&str>| session.map_or(Read::No, |s| self.pair(s, &call.room));
        let (caller_session, callee_sessions) = call_sessions(book, call);
        let caller = match pair(caller_session) {
            Read::Yes((a, b)) => Read::Yes(
                a.principal_id == call.caller.principal_id
                    && b.principal_id == call.callee.principal_id,
            ),
            Read::No => Read::No,
            Read::Unread(why) => Read::Unread(why),
        };
        let callee: Vec<_> = callee_sessions.into_iter().map(pair).collect();
        let callee_unread = callee.iter().find_map(|read| match read {
            Read::Unread(why) => Some(why.clone()),
            _ => None,
        });
        let callee = if callee.iter().any(|read| matches!(read, Read::Yes(_))) {
            Read::Yes(true)
        } else {
            callee_unread.map_or(Read::Yes(false), Read::Unread)
        };
        match (caller, callee) {
            (Read::Yes(false) | Read::No, _) | (_, Read::Yes(false) | Read::No) => Read::No,
            (Read::Unread(why), _) | (_, Read::Unread(why)) => Read::Unread(why),
            (Read::Yes(true), Read::Yes(true)) => Read::Yes(()),
        }
    }
    /// The callee's devices that ring: those whose session may call in
    /// `room`. `Unread` when none rings and some could not be read (the
    /// person is not known to be away), `No` when none may. A device that
    /// came after the read is not rung.
    pub(super) fn devices_to_ring(
        &self,
        book: &AudioBook,
        callee: &str,
        room: &str,
    ) -> Read<HashSet<u64>> {
        let mut ringing = HashSet::new();
        let mut unread = None;
        for (socket, device) in book.sockets.iter().filter(|(_, s)| s.principal == callee) {
            let key = (device.session.clone(), room.to_string());
            match self.pairs.get(&key) {
                Some(Read::Yes(_)) => {
                    ringing.insert(*socket);
                }
                Some(Read::No) | None => {}
                Some(Read::Unread(why)) => unread = Some(why.clone()),
            }
        }
        match unread {
            Some(why) if ringing.is_empty() => Read::Unread(why),
            _ if ringing.is_empty() => Read::No,
            _ => Read::Yes(ringing),
        }
    }
    /// The sweep's socket pass: the sockets read as no longer a person who
    /// may call, and why any was kept unread.
    pub(super) fn dead_sockets(
        &self,
        book: &AudioBook,
        sockets: &[(u64, String)],
    ) -> (Vec<u64>, Option<String>) {
        let mut dead = Vec::new();
        let mut unread = None;
        for (id, session) in sockets {
            if book.sockets.get(id).is_none_or(|s| s.session != *session) {
                continue;
            }
            match self.human(session) {
                Read::Yes(()) => {}
                Read::No => dead.push(*id),
                Read::Unread(why) => unread = Some(why),
            }
        }
        (dead, unread)
    }
}

/// The session a call's caller is asked with, and those of its callee: the
/// one in the call, or while it rings, each ringing device's.
fn call_sessions<'a>(
    book: &'a AudioBook,
    call: &'a AudioCall,
) -> (Option<&'a str>, Vec<Option<&'a str>>) {
    let callee = match call.callee_socket {
        Some(_) => vec![book.side_session(call, false)],
        None => call
            .ringing
            .iter()
            .map(|id| book.sockets.get(id).map(|s| s.session.as_str()))
            .collect(),
    };
    (book.side_session(call, true), callee)
}

impl AudioBook {
    /// A sweep pass's copy: every socket when their re-read is due, and
    /// every call.
    pub(super) fn sweep_asks(&mut self, now: std::time::Instant) -> (SweepAsk, Asks) {
        let mut asks = Asks::default();
        let mut sockets = Vec::new();
        if self
            .last_socket_sweep
            .is_none_or(|then| now.duration_since(then) >= SOCKET_SWEEP)
        {
            self.last_socket_sweep = Some(now);
            for (id, socket) in &self.sockets {
                asks.humans.insert(socket.session.clone());
                sockets.push((*id, socket.session.clone()));
            }
        }
        for call in self.calls.values() {
            asks.call(self, call);
        }
        let calls = self.calls.keys().cloned().collect();
        (SweepAsk { sockets, calls }, asks)
    }
}

impl Hub {
    /// Read without the lock what was asked.
    pub(super) fn seen(&self, asks: Asks) -> Seen {
        Seen {
            humans: asks
                .humans
                .into_iter()
                .map(|session| {
                    let read = match self.audio_human(&session) {
                        Read::Yes(_) => Read::Yes(()),
                        Read::No => Read::No,
                        Read::Unread(why) => Read::Unread(why),
                    };
                    (session, read)
                })
                .collect(),
            pairs: asks
                .pairs
                .into_iter()
                .map(|(session, room)| {
                    let read = self.audio_pair(&session, &room);
                    ((session, room), read)
                })
                .collect(),
        }
    }
    /// A Birebir frame's reads, before the lock: the sender's right in the
    /// call's conversation, and for an invite also each device of the
    /// person called. `None` when the socket is gone. The session it was
    /// read with comes back too: the frame is dropped if the socket has
    /// another by the time the lock is taken.
    pub(super) fn birebir_seen(
        &self,
        socket: u64,
        frame: &AudioClientFrame,
    ) -> Option<(String, Seen)> {
        let mut asks = Asks::default();
        let token = {
            let book = self.audio_lock();
            let token = book.sockets.get(&socket)?.session.clone();
            let room = match frame {
                AudioClientFrame::Invite { room } if room.len() <= 128 => Some(room.clone()),
                AudioClientFrame::Invite { .. } => None,
                _ => frame
                    .call_id()
                    .and_then(|id| book.calls.get(id))
                    .map(|call| call.room.clone()),
            };
            if let Some(room) = room {
                asks.pair(&token, &room);
            }
            token
        };
        let mut seen = self.seen(asks);
        let AudioClientFrame::Invite { room } = frame else {
            return Some((token, seen));
        };
        let Read::Yes((_, callee)) = seen.pair(&token, room) else {
            return Some((token, seen));
        };
        let mut asks = Asks::default();
        for device in self
            .audio_lock()
            .sockets
            .values()
            .filter(|s| s.principal == callee.principal_id)
        {
            asks.pair(&device.session, room);
        }
        let devices = self.seen(asks);
        seen.pairs.extend(devices.pairs);
        Some((token, seen))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::two_people;
    use super::{Asks, Read};

    #[test]
    fn a_session_ended_after_the_read_is_a_no_when_the_step_decides() {
        let (hub, _dir, a, _b, room) = two_people();
        let mut asks = Asks::default();
        asks.pair(&a, &room);
        asks.humans.insert(a.clone());
        let seen = hub.seen(asks);
        assert!(matches!(seen.pair(&a, &room), Read::Yes(_)));
        assert!(matches!(seen.human(&a), Read::Yes(())));
        assert!(hub.revoke_session(&a).unwrap());
        let seen = seen.rechecked(&hub);
        assert!(matches!(seen.pair(&a, &room), Read::No));
        assert!(matches!(seen.human(&a), Read::No));
        // What was not read is not known: kept, asked again.
        assert!(matches!(seen.pair(&a, "dm-not-asked"), Read::Unread(_)));
    }
}
