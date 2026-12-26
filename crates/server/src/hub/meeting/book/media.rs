//! The seats' media connections: offers and answers, media's view of a seat, and the reconciliation after either side restarts.
//!
//! Media admits nothing on its own: a seat exists there only after `admit`
//! from here. So a seat media holds that this book does not is dropped, a
//! call it holds that this book does not is closed, and a seat this book
//! holds that media does not is admitted again (design §4.3). The one
//! exception is the first `hello` after this server started: its book is
//! empty, and a call whose id this server sealed is taken back.
use std::collections::{BTreeMap, HashMap};

use protocol::audio::meeting::MAX_MEETING_SDP;
use protocol::audio::AudioServerFrame;
use protocol::media::{CallId, CallSeats, SeatLink, ToMedia};

use super::super::types::Adopted;
use super::screen::admit;
use super::{
    Book, Endpoint, Ghost, Going, Link, Meeting, Now, Outcome, Refusal, Seat, SocketId,
    GRACE_RESTART_MS,
};

/// How often, at most, the server itself asks media to admit a seat again
/// after media lost it while its page is here, and how often a page may ask.
pub(crate) const READMIT_EVERY_MS: u64 = 3_000;
/// How many times, since its connection was last up, the server admits a
/// seat again on its own before the seat goes as `lost`.
pub(crate) const READMIT_TRIES: u8 = 3;

/// The media lines of an offer or its answer: how many of audio, and
/// whether the two video lines of a shared screen follow them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lines {
    pub audio: usize,
    pub screen: bool,
}

/// The media lines of a session description that has audio lines, then no
/// video line or exactly two, and nothing else, without a NUL or another
/// control character but line ends and tabs, and within
/// [`MAX_MEETING_SDP`]; `None` for any other.
pub(crate) fn meeting_lines(sdp: &str) -> Option<Lines> {
    // A `\r` ends a line only before `\n`: alone it could hide a line from
    // this check that another parser reads.
    let clean = !sdp
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        && sdp.split('\r').skip(1).all(|rest| rest.starts_with('\n'));
    if sdp.len() > MAX_MEETING_SDP || !clean || !sdp.starts_with("v=0") {
        return None;
    }
    let sections: Vec<&str> = sdp.lines().filter(|line| line.starts_with("m=")).collect();
    let audio = sections
        .iter()
        .take_while(|line| line.starts_with("m=audio "))
        .count();
    let rest = &sections[audio..];
    let screen = rest.len() == 2 && rest.iter().all(|line| line.starts_with("m=video "));
    (audio > 0 && (screen || rest.is_empty())).then_some(Lines { audio, screen })
}

impl Book {
    pub(super) fn meeting_of(&mut self, call: &CallId) -> Option<(String, &mut Meeting)> {
        self.meetings
            .iter_mut()
            .find(|(_, meeting)| meeting.call == *call)
            .map(|(room, meeting)| (room.clone(), meeting))
    }

    /// Media's offer for a seat: passed on to its page, numbered `n`. An
    /// offer for a seat or call this book no longer holds drops it there.
    pub(crate) fn offer(
        &mut self,
        now: Now,
        call: &CallId,
        seat: u8,
        n: u32,
        sdp: String,
    ) -> Outcome {
        let mut out = Outcome::default();
        let screens = self.screens;
        let Some((room, meeting)) = self.meeting_of(call) else {
            out.media(ToMedia::Close { call: call.clone() });
            return out;
        };
        let Some(index) = meeting.by_number(seat) else {
            if !meeting.ghosts.contains_key(&seat) {
                out.media(ToMedia::Drop {
                    call: call.clone(),
                    seat,
                });
            }
            return out;
        };
        // Video lines go only to a page that said it takes them.
        let takes = screens && meeting.seats[index].screen.takes;
        let Some(lines) = meeting_lines(&sdp).filter(|lines| takes || !lines.screen) else {
            tracing::warn!(
                seat,
                "media offered a session description with lines nobody asked for"
            );
            meeting.seats[index].link = Link::Lost { since: now.mono };
            out.media(ToMedia::Drop {
                call: call.clone(),
                seat,
            });
            return out;
        };
        let target = &mut meeting.seats[index];
        target.link = Link::Offered {
            n,
            lines,
            since: now.mono,
        };
        super::transcript::note_offer(&mut target.offers, n);
        target.screen.paused = None;
        if let Some(socket) = target.socket() {
            out.send(socket, AudioServerFrame::MeetingOffer { room, n, sdp });
        }
        out
    }

    /// What media saw of a seat's connection on its own.
    pub(crate) fn seat_state(
        &mut self,
        now: Now,
        call: &CallId,
        seat: u8,
        state: SeatLink,
    ) -> Outcome {
        let mut out = Outcome::default();
        let screens = self.screens;
        let Some((room, meeting)) = self.meeting_of(call) else {
            out.media(ToMedia::Close { call: call.clone() });
            return out;
        };
        meeting.note_presence(now);
        let Some(index) = meeting.by_number(seat) else {
            match (state, meeting.ghosts.get_mut(&seat)) {
                (SeatLink::Connected, Some(ghost)) => ghost.connected = true,
                (SeatLink::Lost, Some(_)) => self.release_ghost(&room, seat, false, &mut out),
                (SeatLink::Connected, None) => out.media(ToMedia::Drop {
                    call: call.clone(),
                    seat,
                }),
                (SeatLink::Lost, None) => {}
            }
            return out;
        };
        let target = &mut meeting.seats[index];
        match state {
            SeatLink::Connected => {
                target.link = Link::Connected;
                target.failures = 0;
            }
            SeatLink::Lost => {
                target.link = Link::Lost { since: now.mono };
                if target.socket().is_some() && target.failures >= READMIT_TRIES {
                    // Its connection keeps failing (media gives up after
                    // 30 s, or at once on a broken handshake): admitting it
                    // again would loop. The page is told.
                    let principal = target.principal.clone();
                    self.take_out(now, &room, &principal, Going::Unconnected, &mut out);
                    self.roster(&room, &mut out);
                    return out;
                }
                readmit_if_due(target, call, (meeting.sharer, screens), now, &mut out);
            }
        }
        meeting.note_presence(now);
        self.roster(&room, &mut out);
        out
    }

    /// Seats media lost while their page is here, whose next re-admit came
    /// due since (review 2, nit 3): admitted again, not left waiting for the
    /// page's `meeting_resync`. Asked by the sweep while media is up.
    pub(crate) fn readmit_due(&mut self, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let mut touched = Vec::new();
        let screens = self.screens;
        for (room, meeting) in &mut self.meetings {
            let before = out.effects.len();
            for seat in &mut meeting.seats {
                if matches!(seat.link, Link::Lost { .. }) {
                    let screen = (meeting.sharer, screens);
                    readmit_if_due(seat, &meeting.call, screen, now, &mut out);
                }
            }
            if out.effects.len() > before {
                touched.push(room.clone());
            }
        }
        for room in touched {
            self.roster(&room, &mut out);
        }
        out
    }

    /// The page's answer to offer `n` of its seat, already checked for size
    /// and content by the caller.
    pub(crate) fn answer(
        &mut self,
        now: Now,
        socket: SocketId,
        room: &str,
        n: u32,
        sdp: String,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let seat = &mut meeting.seats[index];
        let Link::Offered {
            n: outstanding,
            lines,
            ..
        } = seat.link
        else {
            return Err(Refusal::BadAnswer);
        };
        if n != outstanding || meeting_lines(&sdp) != Some(lines) {
            return Err(Refusal::BadAnswer);
        }
        seat.link = Link::Answered { since: now.mono };
        let mut out = Outcome::default();
        out.media(ToMedia::Answer {
            call: meeting.call.clone(),
            seat: seat.seat,
            n,
            sdp,
        });
        Ok(out)
    }

    /// The page lost its connection or never got its offer: media admits
    /// the seat again and a fresh offer follows. At most once per
    /// [`READMIT_EVERY_MS`].
    pub(crate) fn resync(
        &mut self,
        now: Now,
        socket: SocketId,
        room: &str,
    ) -> Result<Outcome, Refusal> {
        let screens = self.screens;
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let seat = &mut meeting.seats[index];
        if seat
            .readmitted
            .is_some_and(|at| now.mono.saturating_sub(at) < READMIT_EVERY_MS)
        {
            return Err(Refusal::Rate);
        }
        seat.readmitted = Some(now.mono);
        seat.link = Link::Admitting { since: now.mono };
        let mut out = Outcome::default();
        admit(&meeting.call, seat, meeting.sharer, screens, &mut out);
        let room = room.to_string();
        self.roster(&room, &mut out);
        Ok(out)
    }

    /// Media said `hello`: compare what it holds with this book and make
    /// them one. `adopt` names the calls this server takes back (only at its
    /// first `hello`; empty otherwise).
    pub(crate) fn reconcile(
        &mut self,
        now: Now,
        held: Vec<CallSeats>,
        adopt: &HashMap<CallId, Adopted>,
    ) -> Outcome {
        let mut out = Outcome::default();
        let mut in_media: BTreeMap<CallId, Vec<protocol::media::SeatSummary>> = held
            .into_iter()
            .map(|call| (call.call, call.seats))
            .collect();
        let rooms: Vec<String> = self.meetings.keys().cloned().collect();
        for room in rooms {
            let seats = self
                .meetings
                .get(&room)
                .and_then(|meeting| in_media.remove(&meeting.call));
            self.reconcile_meeting(now, &room, seats, &mut out);
            self.roster(&room, &mut out);
        }
        // Of two calls taken back for one loca, the newest is its meeting.
        let mut rest: Vec<_> = in_media.into_iter().collect();
        rest.sort_by_key(|(call, _)| {
            std::cmp::Reverse(adopt.get(call).map(|adopted| adopted.started_at))
        });
        for (call, seats) in rest {
            let taken = adopt
                .get(&call)
                .filter(|adopted| !self.meetings.contains_key(&adopted.room));
            let Some(adopted) = taken else {
                // Closed at adoption (the older of two calls for one loca):
                // its evictions go now, not at the next start (review 3).
                if adopt
                    .get(&call)
                    .is_some_and(|older| older.evictions_unread || !older.evicted.is_empty())
                {
                    out.closed.push(call.clone());
                }
                out.media(ToMedia::Close { call });
                continue;
            };
            let ghosts = seats
                .iter()
                .filter(|seat| (1..=super::CAP).contains(&seat.seat))
                .map(|seat| {
                    let ghost = Ghost {
                        connected: seat.connected,
                        muted: seat.muted,
                        paused: None,
                        until: now.mono + GRACE_RESTART_MS,
                    };
                    (seat.seat, ghost)
                })
                .collect::<BTreeMap<u8, Ghost>>();
            // A seat number outside 1 to 12 is none media can hold: ignored,
            // no `drop` each (review S7).
            if ghosts.is_empty() {
                // Rows it may have, read or not (review 5, nit 6).
                if adopted.evictions_unread || !adopted.evicted.is_empty() {
                    out.closed.push(call.clone());
                }
                out.media(ToMedia::Close { call });
                continue;
            }
            out.changed.insert(adopted.room.clone());
            if self.screens {
                // Whose screen media may still forward is not known here:
                // its page asks again when it is back.
                out.media(ToMedia::Screen {
                    call: call.clone(),
                    seat: None,
                });
            }
            self.meetings.insert(
                adopted.room.clone(),
                Meeting {
                    call,
                    started_at: adopted.started_at,
                    started_by_rank: adopted.started_by_rank,
                    peak: ghosts.len(),
                    last_here: now.wall,
                    seats: Vec::new(),
                    ghosts,
                    evicted: adopted.evicted.clone(),
                    evictions_unread: adopted.evictions_unread,
                    agents: Default::default(),
                    transcript: super::transcript::Transcript::restarted(
                        &adopted.room,
                        adopted.started_at,
                        now,
                        adopted.transcribed,
                        &mut out,
                    ),
                    sharer: None,
                    stage: None,
                    voice: Default::default(),
                },
            );
        }
        out
    }

    /// One meeting against what media holds of its call (`None`: nothing).
    fn reconcile_meeting(
        &mut self,
        now: Now,
        room: &str,
        held: Option<Vec<protocol::media::SeatSummary>>,
        out: &mut Outcome,
    ) {
        let screens = self.screens;
        let Some(meeting) = self.meetings.get_mut(room) else {
            return;
        };
        let call = meeting.call.clone();
        meeting.sharer = meeting.sharer.filter(|_| screens);
        let held = match held {
            Some(seats) => seats,
            None => {
                out.media(ToMedia::Open {
                    call: call.clone(),
                    cap: super::CAP,
                });
                meeting.ghosts.clear();
                Vec::new()
            }
        };
        let by_seat: BTreeMap<u8, bool> = held
            .iter()
            .map(|seat| (seat.seat, seat.connected))
            .collect();
        for seat in held
            .iter()
            .filter(|seat| (1..=super::CAP).contains(&seat.seat))
        {
            let ours =
                meeting.by_number(seat.seat).is_some() || meeting.ghosts.contains_key(&seat.seat);
            if !ours {
                out.media(ToMedia::Drop {
                    call: call.clone(),
                    seat: seat.seat,
                });
            }
        }
        meeting.ghosts.retain(|seat, _| by_seat.contains_key(seat));
        for (number, ghost) in meeting.ghosts.iter_mut() {
            ghost.connected = by_seat.get(number).copied().unwrap_or(false);
            ghost.muted |= held.iter().any(|seat| seat.seat == *number && seat.muted);
        }
        for seat in &mut meeting.seats {
            // A seat media holds unconnected while an offer is out is being
            // made; any other seat media does not hold connected is made anew.
            let in_progress = matches!(seat.link, Link::Offered { .. } | Link::Answered { .. });
            let rebuild = match by_seat.get(&seat.seat) {
                Some(true) => {
                    seat.link = Link::Connected;
                    false
                }
                Some(false) => !in_progress,
                None => true,
            };
            if !rebuild {
                out.media(ToMedia::Muted {
                    call: call.clone(),
                    seat: seat.seat,
                    muted: seat.muted,
                });
                continue;
            }
            seat.link = Link::Lost { since: now.mono };
            if let Endpoint::Here(socket) = seat.endpoint {
                seat.link = Link::Admitting { since: now.mono };
                out.send(
                    socket,
                    AudioServerFrame::MeetingReset {
                        room: room.to_string(),
                    },
                );
                admit(&call, seat, meeting.sharer, screens, out);
            }
        }
        if screens {
            out.media(ToMedia::Screen {
                call: call.clone(),
                seat: meeting.sharer,
            });
        }
        meeting.note_presence(now);
        out.changed.insert(room.to_string());
        self.close_if_empty(room, out);
    }

    /// Media is gone for good: every meeting ends, each leaving its line.
    pub(crate) fn end_all(&mut self, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for room in self.rooms() {
            if let Some(ended) = self.end(now, &room, None) {
                out.merge(ended);
            }
        }
        out
    }
}

/// A lost seat whose page is here is admitted again, at most every
/// [`READMIT_EVERY_MS`]; each admit counts toward [`READMIT_TRIES`]. The
/// call is opened first: media may have closed it as empty
/// (`EMPTY_CALL_SECS`), and its `lost` to an admit into a call it does not
/// hold is final; an open of a call it holds changes nothing. `screen`: who
/// shares theirs, and whether media carries one.
fn readmit_if_due(
    target: &mut Seat,
    call: &CallId,
    screen: (Option<u8>, bool),
    now: Now,
    out: &mut Outcome,
) {
    let due = target
        .readmitted
        .is_none_or(|at| now.mono.saturating_sub(at) >= READMIT_EVERY_MS);
    if target.socket().is_some() && due {
        target.readmitted = Some(now.mono);
        target.failures += 1;
        target.link = Link::Admitting { since: now.mono };
        out.media(ToMedia::Open {
            call: call.clone(),
            cap: super::CAP,
        });
        admit(call, target, screen.0, screen.1, out);
    }
}
