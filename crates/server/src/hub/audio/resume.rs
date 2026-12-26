//! A connected call outlives one side's page for a moment. When the socket
//! of a side closes after the audio connected (a reload, a tab closed, the
//! network), the call is held for `REJOIN_MS`: the other side is told
//! (`away`), and the side's last session is kept so the sweep goes on
//! checking that it may still call. The page that comes back in the same
//! tab sends `rejoin` with the key that tab kept from `accepted`; both sides
//! are then sent `accepted` again and negotiate a new connection, the caller
//! offering as before. Anything else ends the call as it always did: the
//! hold running out, the other side leaving too, a lost right, End.
use std::time::{Duration, Instant};

use protocol::audio::{
    AudioClientFrame, AudioServerFrame, Rejoined, NEGOTIATION_TIMEOUT_MS, REJOIN_MS,
};

use super::{seen::Seen, AudioBook, AudioCall};
use crate::hub::Hub;

/// The side of a held call whose page went away.
pub(super) struct Away {
    pub(super) caller_side: bool,
    /// When its socket closed: an expired hold's line measures to here.
    since: Instant,
    until: Instant,
    /// Its last session, which the sweep re-reads while it is away.
    session: String,
}

impl AudioCall {
    fn side_socket(&self, caller_side: bool) -> Option<u64> {
        if caller_side {
            Some(self.caller_socket)
        } else {
            self.callee_socket
        }
    }
    pub(super) fn is_side(&self, socket: u64) -> bool {
        self.caller_socket == socket || self.callee_socket == Some(socket)
    }
    /// The socket of the side that is away: nothing is passed to it.
    pub(super) fn away_socket(&self) -> Option<u64> {
        self.away
            .as_ref()
            .and_then(|away| self.side_socket(away.caller_side))
    }
    /// Where the call's talk ends: now, or when a side went away.
    pub(super) fn talk_end(&self) -> Instant {
        self.away
            .as_ref()
            .map_or_else(Instant::now, |away| away.since)
    }
    /// A call that waits for a side to come back: answered, its audio
    /// connected, and nobody away already (both gone ends it).
    pub(super) fn holdable(&self) -> bool {
        self.connected_at.is_some() && self.callee_socket.is_some() && self.away.is_none()
    }
    pub(super) fn hold_expired(&self, now: Instant) -> bool {
        self.away.as_ref().is_some_and(|away| away.until <= now)
    }
    /// Tests: the wait for the side that went away is over.
    #[cfg(test)]
    pub(super) fn run_out_hold(&mut self) {
        if let Some(away) = self.away.as_mut() {
            away.until = Instant::now() - Duration::from_secs(1);
        }
    }
}

impl AudioBook {
    /// The session a side is checked with: its socket's, or while it is
    /// away, the last one it had.
    pub(super) fn side_session<'a>(
        &'a self,
        call: &'a AudioCall,
        caller_side: bool,
    ) -> Option<&'a str> {
        match &call.away {
            Some(away) if away.caller_side == caller_side => Some(&away.session),
            _ => call
                .side_socket(caller_side)
                .and_then(|id| self.sockets.get(&id))
                .map(|socket| socket.session.as_str()),
        }
    }
    /// A side's socket closed in a holdable call: hold it and tell the other
    /// side. False when the other side cannot be told: the call ends.
    pub(super) fn hold(&mut self, id: &str, caller_side: bool, session: String) -> bool {
        let now = Instant::now();
        let Some(call) = self.calls.get_mut(id) else {
            return false;
        };
        call.away = Some(Away {
            caller_side,
            since: now,
            until: now + Duration::from_millis(REJOIN_MS),
            session,
        });
        // The hold is the wait now: a negotiation still running when the page
        // went is not what ends the call (a rejoin starts a new one).
        call.deadline = None;
        let Some(other) = call.side_socket(!caller_side) else {
            return false;
        };
        self.deliver(
            other,
            AudioServerFrame::Away {
                call_id: id.into(),
                rejoin_ms: REJOIN_MS,
            },
        )
    }
    /// `accepted` to both sides, each with the relay credential made for it
    /// now and its key for `rejoin`; with where the call stands when it had
    /// connected (a side came back). New keys for both when the call is
    /// answered; on a rejoin only for the side that came back (`renew`: the
    /// caller's side or not, and the key its page came back with), so a key
    /// the other page kept stays good while this `accepted` is on its way;
    /// the key the page came back with stays good for `REJOIN_MS` too
    /// (`handover`), for a page that goes again before this `accepted`
    /// reaches it. False if either could not be told.
    pub(super) fn send_accepted(&mut self, id: &str, renew: Option<(bool, &str)>) -> bool {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let Some(call) = self.calls.get_mut(id) else {
            return false;
        };
        let Some(callee_socket) = call.callee_socket else {
            return false;
        };
        match renew {
            None => {
                call.resume = [new_key(), new_key()];
                call.handover = Default::default();
            }
            // The key it came back with (its current one or the one handed
            // over) stays good for one wait more.
            Some((caller_side, presented)) => {
                let side = usize::from(!caller_side);
                call.resume[side] = new_key();
                call.handover[side] = Some((
                    presented.to_string(),
                    Instant::now() + Duration::from_millis(REJOIN_MS),
                ));
            }
        }
        let elapsed_ms = call
            .connected_at
            .map(|at| u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX));
        let muted = |socket: u64| call.muted.get(&socket).copied().unwrap_or(false);
        let sides = [
            (
                call.caller_socket,
                callee_socket,
                &call.caller.principal_id,
                0,
            ),
            (
                callee_socket,
                call.caller_socket,
                &call.callee.principal_id,
                1,
            ),
        ];
        let frames: Vec<_> = sides
            .into_iter()
            .map(|(own, other, principal, side)| {
                let frame = AudioServerFrame::Accepted {
                    call_id: id.into(),
                    room: call.room.clone(),
                    initiator: side == 0,
                    ice_servers: self.relay.ice_servers(principal, now_secs),
                    resume: call.resume[side].clone(),
                    rejoined: elapsed_ms.map(|elapsed_ms| Rejoined {
                        elapsed_ms,
                        muted: muted(own),
                        peer_muted: muted(other),
                    }),
                };
                (own, frame)
            })
            .collect();
        // Both are told, whether or not the first could be.
        let delivered: Vec<bool> = frames
            .into_iter()
            .map(|(socket, frame)| self.deliver(socket, frame))
            .collect();
        delivered.into_iter().all(|told| told)
    }
}

impl Hub {
    /// A frame from a page that is not an endpoint of the call yet, whose
    /// key speaks for it: `rejoin`, or `end` with the key. Whether it was one.
    pub(super) fn audio_by_key(
        &self,
        book: &mut AudioBook,
        socket: u64,
        who: (&str, &str),
        (id, frame): (&str, &AudioClientFrame),
        seen: &Seen,
    ) -> bool {
        match frame {
            AudioClientFrame::Rejoin { resume, .. } => {
                self.audio_rejoin(book, socket, who, (id.into(), resume), seen);
            }
            // From a page already back in the call (its `rejoin` crossed
            // this `end`), the ordinary End path ends it.
            AudioClientFrame::End {
                resume: Some(resume),
                ..
            } if !book.calls.get(id).is_some_and(|call| call.is_side(socket)) => {
                self.audio_end_away(book, socket, who, (id.into(), resume), seen)
            }
            _ => return false,
        }
        true
    }
    /// `rejoin`: the page that came back takes its side of the call. Only
    /// with the key its tab kept, as the same person, with the same right to
    /// the conversation an invite needs (a session scoped to another loca
    /// cannot). Also while the old page's socket is still open: a reload's
    /// new socket can arrive before the old one is seen to close, and the
    /// old one is then dropped. Every refusal is the same `forbidden_call`.
    pub(super) fn audio_rejoin(
        &self,
        book: &mut AudioBook,
        socket: u64,
        who: (&str, &str),
        (id, resume): (String, &str),
        seen: &Seen,
    ) {
        let Some(old) = book
            .calls
            .get(&id)
            .and_then(|call| rejoin_side(call, socket, who, resume, seen))
        else {
            book.deliver(socket, AudioServerFrame::error("forbidden_call", Some(id)));
            return;
        };
        let call = book.calls.get_mut(&id).expect("checked above");
        let caller_side = call.caller_socket == old;
        if caller_side {
            call.caller_socket = socket;
        } else {
            call.callee_socket = Some(socket);
        }
        call.away = None;
        call.offered = false;
        call.answered = false;
        call.deadline = Some(Instant::now() + Duration::from_millis(NEGOTIATION_TIMEOUT_MS));
        call.ice.clear();
        // A shared screen went with the old connection: the side that still
        // shares says so again once the new one connects.
        call.screen = None;
        if let Some(muted) = call.muted.remove(&old) {
            call.muted.insert(socket, muted);
        }
        book.sockets.remove(&old);
        if !book.send_accepted(&id, Some((caller_side, resume))) {
            book.finish(self, &id, "disconnected");
        }
    }
    /// `end` with the key, from a page that has not taken its side back (it
    /// chose Leave, or hung up while the microphone was asked for): the call
    /// ends for the other side at once, as an End from that side would.
    /// The same checks as `rejoin`, the same refusal.
    pub(super) fn audio_end_away(
        &self,
        book: &mut AudioBook,
        socket: u64,
        who: (&str, &str),
        (id, resume): (String, &str),
        seen: &Seen,
    ) {
        let allowed = book
            .calls
            .get(&id)
            .and_then(|call| rejoin_side(call, socket, who, resume, seen))
            .is_some();
        if allowed {
            book.finish(self, &id, "ended");
        } else {
            book.deliver(socket, AudioServerFrame::error("forbidden_call", Some(id)));
        }
    }
}

/// The socket of the side `socket` may take back, if it may: `who` is the
/// sender's session and principal.
fn rejoin_side(
    call: &AudioCall,
    socket: u64,
    (token, principal): (&str, &str),
    resume: &str,
    seen: &Seen,
) -> Option<u64> {
    let now = Instant::now();
    let caller_side = [true, false].into_iter().find(|&caller_side| {
        let side = usize::from(!caller_side);
        let who = if caller_side {
            &call.caller.principal_id
        } else {
            &call.callee.principal_id
        };
        let handed_over = call.handover[side]
            .as_ref()
            .is_some_and(|(key, until)| *until > now && same_key(key, resume));
        who == principal && (same_key(&call.resume[side], resume) || handed_over)
    })?;
    // A wait that ran out is over, even before the sweep ends the call.
    let open = call.connected_at.is_some()
        && !call.hold_expired(now)
        && call
            .away
            .as_ref()
            .is_none_or(|away| away.caller_side == caller_side);
    let old = call.side_socket(caller_side)?;
    // As `side_stands`: a definite no refuses; a person the store cannot
    // read now keeps the call, as the sweep does (CALL-6), and the key
    // already proved the same person and tab, so the side is taken back
    // (review 5, M1: an unread answered `forbidden_call` and the page
    // dropped a connected call).
    let person = match seen.pair(token, &call.room) {
        super::Read::Yes((me, _)) => me.principal_id == principal,
        super::Read::Unread(_) => true,
        super::Read::No => false,
    };
    (open && old != socket && person).then_some(old)
}

/// A key for `rejoin`: 128 random bits, a tab's to keep, never logged.
pub(super) fn new_key() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// Equal keys, compared in a time that does not depend on where they differ.
fn same_key(kept: &str, given: &str) -> bool {
    !kept.is_empty()
        && kept.len() == given.len()
        && kept
            .bytes()
            .zip(given.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use protocol::audio::{AudioClientFrame, AudioServerFrame};
    use tokio::sync::mpsc;

    use super::super::tests::two_people;
    use super::same_key;
    use crate::hub::Hub;

    const SDP: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";

    struct Call {
        hub: Hub,
        _dir: tempfile::TempDir,
        a: u64,
        a_token: String,
        b: u64,
        _rx_a: mpsc::Receiver<AudioServerFrame>,
        rx_b: mpsc::Receiver<AudioServerFrame>,
        id: String,
    }

    /// A call between the two, answered and, unless `connect` is false,
    /// connected ten seconds ago.
    fn call(connect: bool) -> Call {
        let (hub, dir, a, b, room) = two_people();
        let a_token = a.clone();
        let (tx_a, mut rx_a) = mpsc::channel(64);
        let (tx_b, mut rx_b) = mpsc::channel(64);
        let (a, _) = hub.audio_register(a, tx_a).unwrap();
        let (b, _) = hub.audio_register(b, tx_b).unwrap();
        hub.audio_frame(a, AudioClientFrame::Invite { room });
        let id = rx_a.try_recv().unwrap().call_id().unwrap().to_string();
        let call_id = || id.clone();
        hub.audio_frame(b, AudioClientFrame::Accept { call_id: call_id() });
        let sdp = || SDP.to_string();
        hub.audio_frame(
            a,
            AudioClientFrame::Offer {
                call_id: call_id(),
                sdp: sdp(),
            },
        );
        hub.audio_frame(
            b,
            AudioClientFrame::Answer {
                call_id: call_id(),
                sdp: sdp(),
            },
        );
        if connect {
            hub.audio_frame(a, AudioClientFrame::Connected { call_id: call_id() });
            hub.audio_lock().calls.get_mut(&id).unwrap().connected_at =
                Some(Instant::now() - Duration::from_secs(10));
        }
        while rx_b.try_recv().is_ok() {}
        Call {
            hub,
            _dir: dir,
            a,
            a_token,
            b,
            _rx_a: rx_a,
            rx_b,
            id,
        }
    }
    fn ended(rx: &mut mpsc::Receiver<AudioServerFrame>) -> Option<&'static str> {
        std::iter::from_fn(|| rx.try_recv().ok()).find_map(|frame| match frame {
            AudioServerFrame::Ended { reason, .. } => Some(reason),
            _ => None,
        })
    }
    fn sweep(hub: &Hub) {
        hub.audio_lock().last_sweep = None;
        hub.audio_sweep();
    }

    #[test]
    fn a_closed_socket_holds_a_connected_call_until_the_wait_runs_out() {
        let mut c = call(true);
        c.hub.audio_disconnect(c.a);
        assert!(matches!(
            c.rx_b.try_recv().unwrap(),
            AudioServerFrame::Away {
                rejoin_ms: 20_000,
                ..
            }
        ));
        sweep(&c.hub);
        assert!(c.rx_b.try_recv().is_err(), "held, not ended");
        {
            let mut book = c.hub.audio_lock();
            let call = book.calls.get_mut(&c.id).unwrap();
            let since = call.away.as_ref().unwrap().since;
            // The line of a call nobody came back to ends where the side left.
            assert_eq!(call.talk_end(), since);
            call.run_out_hold();
        }
        sweep(&c.hub);
        assert_eq!(ended(&mut c.rx_b), Some("disconnected"));
        let book = c.hub.audio_lock();
        assert!(book.calls.is_empty() && book.busy.is_empty());
    }

    #[test]
    fn only_a_closed_socket_of_a_connected_call_with_the_other_side_there_is_held() {
        // Answered but never connected: ends at once, as before.
        let mut c = call(false);
        c.hub.audio_disconnect(c.a);
        assert_eq!(ended(&mut c.rx_b), Some("disconnected"));
        // A flood (the socket loop's cut) or a lost right is not a page
        // going away.
        let mut c = call(true);
        c.hub.audio_flooded(c.a);
        assert_eq!(ended(&mut c.rx_b), Some("rate_limited"));
        let mut c = call(true);
        c.hub
            .audio_lock()
            .disconnect(&c.hub, c.a, "eligibility_changed");
        assert_eq!(ended(&mut c.rx_b), Some("eligibility_changed"));
        // Both sides gone: nobody to wait for.
        let c = call(true);
        c.hub.audio_disconnect(c.b);
        assert!(c.hub.audio_lock().calls[&c.id].away.is_some());
        c.hub.audio_disconnect(c.a);
        let book = c.hub.audio_lock();
        assert!(book.calls.is_empty() && book.busy.is_empty());
    }

    #[test]
    fn a_side_away_is_still_checked_for_its_right_to_the_call() {
        let mut c = call(true);
        c.hub.audio_disconnect(c.a);
        let _ = c.rx_b.try_recv();
        c.hub
            .audio_lock()
            .calls
            .get_mut(&c.id)
            .unwrap()
            .away
            .as_mut()
            .unwrap()
            .session = "a-session-that-ended".into();
        sweep(&c.hub);
        assert_eq!(ended(&mut c.rx_b), Some("eligibility_changed"));
    }

    #[test]
    fn a_hold_pauses_negotiation_a_rejoin_renews_its_own_key_only_and_a_late_one_is_refused() {
        let c = call(true);
        let keys = |c: &Call| c.hub.audio_lock().calls[&c.id].resume.clone();
        c.hub.audio_lock().calls.get_mut(&c.id).unwrap().deadline =
            Some(Instant::now() + Duration::from_secs(1));
        c.hub.audio_disconnect(c.a);
        assert!(c.hub.audio_lock().calls[&c.id].deadline.is_none());
        let before = keys(&c);
        let page = |c: &Call| {
            let (tx, rx) = mpsc::channel(64);
            (c.hub.audio_register(c.a_token.clone(), tx).unwrap().0, rx)
        };
        let (a2, _rx2) = page(&c);
        let rejoin = |socket, resume: String| {
            c.hub.audio_frame(
                socket,
                AudioClientFrame::Rejoin {
                    call_id: c.id.clone(),
                    resume,
                },
            )
        };
        rejoin(a2, before[0].clone());
        let after = keys(&c);
        assert_ne!(after[0], before[0], "the side that came back has a new key");
        assert_eq!(after[1], before[1], "the side that stayed keeps its key");
        // Away again, and the wait ran out: refused before the sweep comes.
        c.hub.audio_disconnect(a2);
        c.hub
            .audio_lock()
            .calls
            .get_mut(&c.id)
            .unwrap()
            .run_out_hold();
        let (a3, mut rx3) = page(&c);
        rejoin(a3, after[0].clone());
        assert!(matches!(
            rx3.try_recv().unwrap(),
            AudioServerFrame::Error {
                code: "forbidden_call",
                ..
            }
        ));
    }

    /// The page sent `rejoin` and went again before `accepted`, with the
    /// new key, reached it: the next page has only the key it came back
    /// with. That key still opens the call for a moment, then never.
    #[test]
    fn a_key_renewed_by_a_rejoin_still_opens_the_call_for_a_moment() {
        let c = call(true);
        let page = |c: &Call| {
            let (tx, rx) = mpsc::channel(64);
            (c.hub.audio_register(c.a_token.clone(), tx).unwrap().0, rx)
        };
        let rejoin = |socket, resume: String| {
            c.hub.audio_frame(
                socket,
                AudioClientFrame::Rejoin {
                    call_id: c.id.clone(),
                    resume,
                },
            )
        };
        let kept = c.hub.audio_lock().calls[&c.id].resume[0].clone();
        c.hub.audio_disconnect(c.a);
        let (a2, _rx2) = page(&c);
        rejoin(a2, kept.clone());
        c.hub.audio_disconnect(a2);
        let (a3, mut rx3) = page(&c);
        rejoin(a3, kept.clone());
        assert!(
            matches!(rx3.try_recv(), Ok(AudioServerFrame::Accepted { .. })),
            "the key the page came back with is still good"
        );
        // Gone again before this `accepted` too: the same key still opens it.
        c.hub.audio_disconnect(a3);
        let (a3b, mut rx3b) = page(&c);
        rejoin(a3b, kept.clone());
        assert!(
            matches!(rx3b.try_recv(), Ok(AudioServerFrame::Accepted { .. })),
            "a second quick reload keeps the call too"
        );
        // The moment is over: that key opens nothing any more.
        c.hub.audio_disconnect(a3b);
        for until in c
            .hub
            .audio_lock()
            .calls
            .get_mut(&c.id)
            .unwrap()
            .handover
            .iter_mut()
            .flatten()
        {
            until.1 = Instant::now() - Duration::from_secs(1);
        }
        let (a4, mut rx4) = page(&c);
        rejoin(a4, kept);
        assert!(matches!(
            rx4.try_recv().unwrap(),
            AudioServerFrame::Error {
                code: "forbidden_call",
                ..
            }
        ));
    }

    /// The page sent `rejoin`, then `end` with the key it still has (the
    /// old one: `accepted`, with the new, has not reached it). The `end`
    /// comes from the call's own socket by then: an ordinary End.
    #[test]
    fn an_end_with_the_key_that_crosses_its_rejoin_ends_the_call() {
        let mut c = call(true);
        c.hub.audio_disconnect(c.a);
        let held = c.hub.audio_lock().calls[&c.id].resume[0].clone();
        let (tx, _rx) = mpsc::channel(64);
        let (back, _) = c.hub.audio_register(c.a_token.clone(), tx).unwrap();
        let rejoin = AudioClientFrame::Rejoin {
            call_id: c.id.clone(),
            resume: held.clone(),
        };
        c.hub.audio_frame(back, rejoin);
        let end = AudioClientFrame::End {
            call_id: c.id.clone(),
            resume: Some(held),
        };
        c.hub.audio_frame(back, end);
        assert_eq!(ended(&mut c.rx_b), Some("ended"));
    }

    #[test]
    fn a_rejoin_key_matches_only_itself_and_never_when_empty() {
        assert!(same_key("ab12", "ab12"));
        assert!(!same_key("ab12", "ab13"));
        assert!(!same_key("ab12", "ab1"));
        assert!(!same_key("", ""));
    }
}
