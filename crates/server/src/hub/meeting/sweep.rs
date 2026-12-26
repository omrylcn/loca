//! The meetings' once-a-second sweep: holds, the media link, every seat's rights, watchers, summaries; the store read outside the lock.
//!
//! Three steps (review S4): under the `audio` lock the book's tick, the
//! media link's health, the watchers, and a copy of what must be judged;
//! without it, every seat's rights (its session, the loca's door, its
//! mutes and bans), each meeting's place and what each socket may see,
//! which read sessions, locas and the store; under the lock again, the
//! verdicts applied. One judge runs at a time (`Meetings::judging`), so a
//! slow store holds one thread and verdicts land in order. A verdict
//! about a seat that changed in between is
//! not applied (`drop_ineligible` asks for the page judged). So a ban, kick
//! or moderation mute takes a person out within about two seconds, and a
//! Birebir frame never waits on a store read for a meeting.
use std::collections::{BTreeSet, HashMap};

use protocol::audio::AudioServerFrame;

use super::super::super::{EnterDecision, Hub};
use super::super::{AudioBook, Read};
use super::calls::RingCheck;
use super::eligibility::{Place, Verdict};
use protocol::media::CallId;

use super::types::{Outcome, SocketId};

/// How often, at most, a meeting's seats the store could not judge are
/// reported.
const UNREAD_TOLD_EVERY_MS: u64 = 10_000;
/// How often, at most, the summaries ask the door again.
const VISIBILITY_EVERY_MS: u64 = 3_000;
/// How often, at most, a meeting's roster goes out; a change in between
/// waits for the next flush and only the newest is sent (review S5).
pub(crate) const ROSTER_EVERY_MS: u64 = 250;

/// A meeting's last roster sent, and whether a newer one waits.
#[derive(Default)]
struct RosterLine {
    sent_at: Option<u64>,
    /// What the last one said, its `rev` left out.
    said: String,
    /// A change waits for the flush, which sends the list as it is then,
    /// with a new `rev`: never an older one than a socket already got.
    waiting: bool,
}
/// An `admit` media has not answered with an offer in this long: the
/// control channel stalled, and is let go so the next one reconciles.
pub(crate) const OFFER_TIMEOUT_MS: u64 = 5_000;
/// No media process for this long: every meeting ends.
pub(crate) const MEDIA_GONE_MS: u64 = 30_000;

/// What each socket may see, what it was sent, and who has each loca open.
#[derive(Default)]
pub(crate) struct View {
    /// Whether a socket may see a loca's meeting, by its session's door.
    seen: HashMap<(SocketId, String), bool>,
    /// The last `meetings` frame each socket was sent, as sent.
    shown: HashMap<SocketId, String>,
    /// When (monotonic) `seen` was last cleared.
    refreshed: Option<u64>,
    /// The sockets not seated in a loca's meeting whose person has the loca
    /// open: they get its roster too.
    watchers: HashMap<String, BTreeSet<SocketId>>,
    /// A change the summaries have not followed yet.
    pub(crate) due: bool,
    /// A socket and loca pair is not judged yet: the next sweep asks.
    pending: bool,
    rosters: HashMap<String, RosterLine>,
    /// Sockets whose last roster of a meeting found their queue full: the
    /// next flush sends them its current one.
    stale: BTreeSet<(SocketId, String)>,
    /// When (monotonic) each meeting's unread seats were last reported.
    unread_told: HashMap<String, u64>,
    /// The sockets a summary found with a full queue (their `shown` is
    /// cleared): the next flush sends each its summary again.
    unshown: BTreeSet<SocketId>,
}

/// One seat as the sweep judges it, copied under the lock.
pub(crate) struct SeatCheck {
    room: String,
    principal: String,
    /// The name the seat shows (asked against the loca's bans and mutes
    /// before any store read).
    name: String,
    conn: String,
    /// The session of its last socket; `None` when none was kept (then the
    /// seat cannot be judged, and goes).
    access: Option<(String, u64)>,
}

/// Every socket and its session, and every loca with a meeting.
type VisibilityAsk = (Vec<(SocketId, String)>, Vec<String>);

/// What the sweep asks without the lock.
pub(crate) struct SweepWork {
    seats: Vec<SeatCheck>,
    rooms: Vec<String>,
    /// Every socket and its session, and every loca with a meeting, when
    /// what each socket may see is asked again.
    visibility: Option<VisibilityAsk>,
    /// The meetings taken back whose eviction rows could not be read.
    evictions: Vec<(String, CallId)>,
    /// The calls into meetings that ring.
    rings: Vec<RingCheck>,
    /// The agents that have a meeting's stage, by loca.
    staged: Vec<(String, String)>,
}

/// What the sweep found, applied under the lock.
pub(crate) struct Judged {
    seats: Vec<(SeatCheck, Verdict)>,
    gone: Vec<String>,
    seen: Option<Vec<((SocketId, String), bool)>>,
    evictions: Vec<(String, CallId, rusqlite::Result<Vec<String>>)>,
    /// The calls whose person may no longer be called, by ring.
    lost_rings: Vec<String>,
    /// The agents with a stage that may show nothing any more, by loca.
    lost_stages: Vec<(String, String)>,
}

impl View {
    pub(crate) fn forget(&mut self, socket: SocketId) {
        self.seen.retain(|(id, _), _| *id != socket);
        self.shown.remove(&socket);
        self.unshown.remove(&socket);
        self.stale.retain(|(id, _)| *id != socket);
        for sockets in self.watchers.values_mut() {
            sockets.remove(&socket);
        }
    }

    /// A loca's meeting ended: what was judged for it goes with it.
    pub(crate) fn forget_room(&mut self, room: &str) {
        self.seen.retain(|(_, seen), _| seen != room);
        self.watchers.remove(room);
        self.rosters.remove(room);
        self.stale.retain(|(_, stale)| stale != room);
        self.unread_told.remove(room);
    }

    /// These sockets may see more: the next sweep asks the door again for
    /// what it kept from them, and what they saw stays.
    pub(super) fn ask_again(&mut self, sockets: &[SocketId]) {
        self.seen
            .retain(|(id, _), seen| *seen || !sockets.contains(id));
        self.pending = true;
    }

    pub(super) fn roster_dropped(&mut self, socket: SocketId, room: String) {
        self.stale.insert((socket, room));
    }

    pub(super) fn summary_dropped(&mut self, socket: SocketId) {
        self.shown.remove(&socket);
        self.unshown.insert(socket);
    }

    /// A roster reached the socket: nothing of that meeting is stale there.
    pub(super) fn repaired(&mut self, socket: SocketId, room: &str) {
        if !self.stale.is_empty() {
            self.stale.remove(&(socket, room.to_string()));
        }
    }

    /// What the door said, kept only for sockets still open and meetings
    /// still running: either may have gone while it was asked without the
    /// lock (review 2, nit 2).
    fn learn<T>(
        &mut self,
        seen: Vec<((SocketId, String), bool)>,
        sockets: &std::collections::BTreeMap<SocketId, T>,
        rooms: &[String],
    ) {
        self.seen
            .extend(seen.into_iter().filter(|((socket, room), _)| {
                sockets.contains_key(socket) && rooms.contains(room)
            }));
    }

    /// Anything is kept about this socket.
    #[cfg(test)]
    pub(crate) fn knows(&self, socket: SocketId) -> bool {
        self.seen.keys().any(|(id, _)| *id == socket)
            || self.shown.contains_key(&socket)
            || self.stale.iter().any(|(id, _)| *id == socket)
    }

    pub(crate) fn watches(&self, room: &str, socket: SocketId) -> bool {
        self.watchers
            .get(room)
            .is_some_and(|sockets| sockets.contains(&socket))
    }
}

impl Hub {
    /// Once a second, from the audio sweep, under the lock: what needs no
    /// store, and a copy of what does; none while the last copy is still
    /// being judged.
    pub(in crate::hub) fn meeting_sweep(&self, audio: &mut AudioBook) -> Option<SweepWork> {
        self.follow_media_link(audio);
        let now = audio.meeting.now(self.now());
        self.scribe_confirm_sweep(audio, now);
        let out = audio.meeting.book.tick(now);
        self.meeting_deliver(audio, out);
        let out = self.meeting_agents_sweep(audio, now);
        self.meeting_deliver(audio, out);
        self.transcript_sweep(audio, now);
        self.stage_sweep(audio);
        if audio.meeting.link.up() {
            let out = audio.meeting.book.readmit_due(now);
            self.meeting_deliver(audio, out);
        }
        self.follow_watchers(audio);
        if audio.meeting.judging {
            return None;
        }
        audio.meeting.judging = true;
        let seats = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .map(|seat| SeatCheck {
                access: audio
                    .meeting
                    .access
                    .get(&seat.principal)
                    .filter(|access| access.conn == seat.conn && access.room == seat.room)
                    .map(|access| (access.token.clone(), access.expires_at)),
                room: seat.room,
                principal: seat.principal,
                name: seat.name,
                conn: seat.conn,
            })
            .collect();
        let rooms = audio.meeting.book.rooms();
        let view = &mut audio.meeting.view;
        let refresh = view
            .refreshed
            .is_none_or(|at| now.mono.saturating_sub(at) >= VISIBILITY_EVERY_MS);
        let visibility = (!rooms.is_empty() && (refresh || view.pending)).then(|| {
            view.refreshed = Some(now.mono);
            view.pending = false;
            let sockets = audio
                .sockets
                .iter()
                .map(|(id, socket)| (*id, socket.session.clone()))
                .collect();
            (sockets, rooms.clone())
        });
        let rings = self.rings_to_judge(audio);
        let evictions = audio
            .meeting
            .book
            .meetings
            .iter()
            .filter(|(_, meeting)| meeting.evictions_unread)
            .map(|(room, meeting)| (room.clone(), meeting.call.clone()))
            .collect();
        Some(SweepWork {
            seats,
            rooms,
            visibility,
            evictions,
            rings,
            staged: audio.meeting.book.staged_agents(),
        })
    }

    /// The seats the store could not judge wait; each meeting's are
    /// reported at most once every [`UNREAD_TOLD_EVERY_MS`], so an outage
    /// is one line per meeting, not one per seat a second (review 2, nit 9).
    fn tell_unread(
        &self,
        audio: &mut AudioBook,
        now: u64,
        unread: HashMap<String, (usize, String)>,
    ) {
        let told = &mut audio.meeting.view.unread_told;
        for (room, (seats, what)) in unread {
            if told
                .get(&room)
                .is_some_and(|at| now.saturating_sub(*at) < UNREAD_TOLD_EVERY_MS)
            {
                continue;
            }
            told.insert(room.clone(), now);
            tracing::warn!(
                room,
                seats,
                "could not read {what}; the meeting's seats wait for the next second"
            );
        }
    }

    /// Without the lock: every seat's rights, each meeting's place, and
    /// what each socket may see.
    pub(in crate::hub) fn meeting_judge(&self, work: SweepWork) -> Judged {
        let seats = work
            .seats
            .into_iter()
            .map(|seat| {
                let verdict = match &seat.access {
                    Some((token, expires_at)) => {
                        self.judge_meeting_seat(&seat.room, &seat.principal, &seat.name, token, *expires_at)
                    }
                    None => {
                        tracing::warn!(room = %seat.room, "a seat with no session kept for it cannot be judged; it goes");
                        Verdict::Out
                    }
                };
                (seat, verdict)
            })
            .collect();
        // A loca that can no longer hold one (archived, gone); the
        // extension switched off is not a rank's end.
        let gone = work
            .rooms
            .into_iter()
            .filter(|room| self.meeting_place(room) == Place::Never)
            .collect();
        let seen = work
            .visibility
            .map(|(sockets, rooms)| self.meeting_visibility(&sockets, &rooms));
        let evictions = work
            .evictions
            .into_iter()
            .map(|(room, call)| {
                let read = self.store.meeting_evictions(&call.0);
                (room, call, read)
            })
            .collect();
        Judged {
            seats,
            gone,
            seen,
            evictions,
            lost_rings: self.judge_rings(work.rings),
            lost_stages: self.stages_to_end(work.staged),
        }
    }

    /// Under the lock again: the verdicts, the ends, the summaries.
    pub(in crate::hub) fn meeting_apply(&self, audio: &mut AudioBook, judged: Judged) {
        audio.meeting.judging = false;
        let now = audio.meeting.now(self.now());
        let mut unread: HashMap<String, (usize, String)> = HashMap::new();
        for (seat, verdict) in judged.seats {
            let out = match verdict {
                Verdict::Unread(what) => {
                    let entry = unread.entry(seat.room.clone()).or_insert((0, what));
                    entry.0 += 1;
                    None
                }
                Verdict::Stay { name, rank } => {
                    audio
                        .meeting
                        .book
                        .restyle(&seat.room, &seat.principal, &name, rank)
                }
                Verdict::Wait => None,
                Verdict::Out => {
                    audio
                        .meeting
                        .book
                        .drop_ineligible(now, &seat.room, &seat.principal, &seat.conn)
                }
            };
            if let Some(out) = out {
                self.meeting_deliver(audio, out);
            }
        }
        // The first `hello`'s clean-up of other calls' eviction rows failed:
        // tried again, against the calls running now (a write, DATA-10).
        if audio.meeting.rows_to_clean {
            let calls: Vec<String> = audio
                .meeting
                .book
                .meetings
                .values()
                .map(|meeting| meeting.call.0.clone())
                .collect();
            let kept: Vec<&str> = calls.iter().map(String::as_str).collect();
            match self.store.keep_meeting_evictions_of(&kept) {
                Ok(()) => audio.meeting.rows_to_clean = false,
                Err(error) => {
                    tracing::warn!(%error, "the evictions of meetings not taken back still cannot be deleted");
                }
            }
        }
        // Evictions read at last: the meeting lets people in again, the
        // evicted kept out (review 4, S1).
        for (room, call, read) in judged.evictions {
            let Some(meeting) = audio.meeting.book.meetings.get_mut(&room) else {
                continue;
            };
            match read {
                Ok(evicted) if meeting.call == call => {
                    meeting.evicted.extend(evicted);
                    meeting.evictions_unread = false;
                }
                Ok(_) => {}
                Err(error) => {
                    unread
                        .entry(room)
                        .or_insert((0, format!("its evictions (nobody new comes in): {error}")));
                }
            }
        }
        self.tell_unread(audio, now.mono, unread);
        self.end_lost_rings(audio, judged.lost_rings);
        self.end_stages(audio, judged.lost_stages);
        for room in judged.gone {
            if let Some(out) = audio.meeting.book.end(now, &room, None) {
                self.meeting_deliver(audio, out);
            }
        }
        if let Some(seen) = judged.seen {
            let rooms = audio.meeting.book.rooms();
            audio.meeting.view.learn(seen, &audio.sockets, &rooms);
            audio.meeting.view.due = true;
        }
        if std::mem::take(&mut audio.meeting.view.due) {
            self.send_meeting_summaries(audio, None);
        }
    }

    /// The door's answer for each socket's session and each loca. A session
    /// the store cannot read now is left out: its socket keeps what it was
    /// shown, and the next ask reads it again.
    fn meeting_visibility(
        &self,
        sockets: &[(SocketId, String)],
        rooms: &[String],
    ) -> Vec<((SocketId, String), bool)> {
        let mut seen = Vec::new();
        let mut unread = None;
        for (socket, token) in sockets {
            // The person three-state, then the door for a person read as a
            // human: what cannot be read now leaves what the socket was
            // shown, and is asked again (review 4, N9 and M2).
            let (session, person) = match self.audio_human(token) {
                Read::Yes(found) => found,
                Read::No => {
                    seen.extend(rooms.iter().map(|room| ((*socket, room.clone()), false)));
                    continue;
                }
                Read::Unread(why) => {
                    unread = Some(why);
                    continue;
                }
            };
            for room in rooms {
                match self.human_door(room, &session, &person) {
                    Read::Yes(door) => {
                        seen.push(((*socket, room.clone()), door == EnterDecision::Allowed));
                    }
                    Read::No => seen.push(((*socket, room.clone()), false)),
                    Read::Unread(why) => unread = Some(why),
                }
            }
        }
        if let Some(why) = unread {
            tracing::warn!(%why, "what some sockets may see waits: the store could not answer");
        }
        seen
    }

    /// A seat media has not answered in time goes (its page is told
    /// `lost`); the control channel is let go only when media has said
    /// nothing at all meanwhile (review S7). Media gone too long ends every
    /// meeting.
    fn follow_media_link(&self, audio: &mut AudioBook) {
        let now = audio.meeting.now(self.now());
        let overdue = audio.meeting.book.overdue_admits(now, OFFER_TIMEOUT_MS);
        let link = &mut audio.meeting.link;
        let silent = link
            .heard_at
            .is_none_or(|at| now.mono.saturating_sub(at) >= OFFER_TIMEOUT_MS);
        if link.up() && !overdue.is_empty() && silent {
            tracing::warn!("media has said nothing for 5 s with admits waiting; reconnecting its control channel");
            link.go_down(Some(now.mono));
        } else if link.up() {
            for (room, principal) in overdue {
                tracing::warn!(room = %room, "media did not offer for a seat in time; the seat goes");
                let out = audio.meeting.book.give_up(now, &room, &principal);
                self.meeting_deliver(audio, out);
            }
        }
        let link = &mut audio.meeting.link;
        let gone = link
            .down_since
            .is_some_and(|since| now.mono.saturating_sub(since) >= MEDIA_GONE_MS);
        if link.configured && !link.up() && gone {
            let out = audio.meeting.book.end_all(now);
            self.meeting_deliver(audio, out);
        }
    }

    /// The sockets whose person has a meeting's loca open get its roster
    /// when they start to; those who closed it stop getting it.
    fn follow_watchers(&self, audio: &mut AudioBook) {
        let rooms = audio.meeting.book.rooms();
        let holders = self.loca_seat_holders(&rooms);
        for (room, principals) in holders {
            let seated = audio.meeting.book.here_sockets(&room);
            let watching: BTreeSet<SocketId> = audio
                .sockets
                .iter()
                .filter(|(id, socket)| {
                    !seated.contains(id) && principals.contains(&socket.principal)
                })
                .map(|(id, _)| *id)
                .collect();
            let before = audio
                .meeting
                .view
                .watchers
                .insert(room.clone(), watching.clone());
            let new: Vec<SocketId> = watching
                .iter()
                .filter(|id| before.as_ref().is_none_or(|before| !before.contains(id)))
                .copied()
                .collect();
            if new.is_empty() {
                continue;
            }
            let Some(frame) = audio.meeting.book.roster_frame(&room) else {
                continue;
            };
            let mut out = Outcome::default();
            for socket in new {
                out.send(socket, frame.clone());
            }
            self.meeting_deliver(audio, out);
        }
    }

    /// The `meetings` frame a socket gets right after `ready`: what it may
    /// see is asked without the lock.
    pub(crate) fn audio_meetings_hello(&self, socket: SocketId) {
        let asked = {
            let audio = self.audio_lock();
            let token = audio.sockets.get(&socket).map(|s| s.session.clone());
            token.map(|token| (token, audio.meeting.book.rooms()))
        };
        let Some((token, rooms)) = asked else {
            return;
        };
        let seen = self.meeting_visibility(&[(socket, token)], &rooms);
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        audio.meeting.view.forget(socket);
        let rooms = audio.meeting.book.rooms();
        audio.meeting.view.learn(seen, &audio.sockets, &rooms);
        self.send_meeting_summaries(audio, Some(socket));
    }

    /// Send each socket (or the one given) its `meetings` frame when it
    /// differs from the last it was sent.
    pub(in crate::hub) fn send_meeting_summaries(
        &self,
        audio: &mut AudioBook,
        only: Option<SocketId>,
    ) {
        let mut summaries = audio.meeting.book.summaries();
        for summary in &mut summaries {
            summary.calls = self.meeting_place(&summary.room) == Place::Open;
        }
        let sockets: Vec<SocketId> = audio
            .sockets
            .keys()
            .filter(|id| only.is_none_or(|only| only == **id))
            .copied()
            .collect();
        let mut out = Outcome::default();
        for socket in sockets {
            let mut rooms = Vec::new();
            for summary in &summaries {
                let key = (socket, summary.room.clone());
                // Not judged yet (a meeting that just started): shown once
                // the next sweep has asked the door, within a second.
                let seen = match audio.meeting.view.seen.get(&key) {
                    Some(seen) => *seen,
                    None => {
                        audio.meeting.view.pending = true;
                        false
                    }
                };
                if seen {
                    rooms.push(summary.clone());
                }
            }
            let frame = AudioServerFrame::Meetings { rooms };
            let text = match serde_json::to_string(&frame) {
                Ok(text) => text,
                Err(error) => {
                    tracing::error!(%error, "a meetings frame did not serialize");
                    continue;
                }
            };
            if audio.meeting.view.shown.get(&socket) != Some(&text) {
                audio.meeting.view.shown.insert(socket, text);
                out.send(socket, frame);
            }
        }
        if !out.effects.is_empty() {
            self.meeting_deliver(audio, out);
        }
    }

    /// A meeting's new roster: sent when it says something new, at most
    /// once every [`ROSTER_EVERY_MS`]; one in between waits for the flush.
    pub(in crate::hub) fn offer_roster(
        &self,
        audio: &mut AudioBook,
        room: &str,
        frame: AudioServerFrame,
    ) {
        let now = audio.meeting.now(self.now()).mono;
        let said = match &frame {
            AudioServerFrame::MeetingRoster {
                started_at,
                started_by_rank,
                people,
                agents,
                transcript,
                screen,
                ..
            } => serde_json::to_string(&(
                started_at,
                started_by_rank,
                people,
                agents,
                transcript,
                screen,
            ))
            .expect("a roster's numbers, names and states serialize"),
            _ => String::new(),
        };
        let line = audio
            .meeting
            .view
            .rosters
            .entry(room.to_string())
            .or_default();
        if line.said == said && !line.waiting {
            return;
        }
        line.said = said;
        if line
            .sent_at
            .is_some_and(|at| now.saturating_sub(at) < ROSTER_EVERY_MS)
        {
            line.waiting = true;
            return;
        }
        line.sent_at = Some(now);
        line.waiting = false;
        for to in self.roster_audience(audio, room) {
            super::channel::push(audio, to, frame.clone());
        }
    }

    /// What found a full queue is sent again, current (review 2, S4): each
    /// socket's stale roster, and the summaries a socket missed.
    fn repair_dropped(&self, audio: &mut AudioBook) {
        let stale = std::mem::take(&mut audio.meeting.view.stale);
        for (socket, room) in stale {
            if !self.roster_audience(audio, &room).contains(&socket) {
                continue;
            }
            if let Some(frame) = audio.meeting.book.roster_frame(&room) {
                super::channel::push(audio, socket, frame);
            }
        }
        // Only the sockets that missed one: the others' summaries are not
        // made again every 250 ms (review 3, nit).
        for socket in std::mem::take(&mut audio.meeting.view.unshown) {
            self.send_meeting_summaries(audio, Some(socket));
        }
    }

    /// The rosters that waited, sent once their time came, and what a full
    /// queue dropped (every 250 ms from the media link's tick).
    pub(crate) fn meeting_flush_rosters(&self) {
        let mut audio = self.audio_lock();
        let now = audio.meeting.now(self.now()).mono;
        let due: Vec<String> = audio
            .meeting
            .view
            .rosters
            .iter_mut()
            .filter(|(_, line)| {
                line.waiting
                    && line
                        .sent_at
                        .is_none_or(|at| now.saturating_sub(at) >= ROSTER_EVERY_MS)
            })
            .map(|(room, line)| {
                line.waiting = false;
                line.sent_at = Some(now);
                room.clone()
            })
            .collect();
        for room in due {
            let Some(frame) = audio.meeting.book.roster_frame(&room) else {
                continue;
            };
            for to in self.roster_audience(&audio, &room) {
                super::channel::push(&mut audio, to, frame.clone());
            }
        }
        self.repair_dropped(&mut audio);
        self.repair_stages(&mut audio);
        self.voice_tick(&mut audio);
    }

    /// Who gets a meeting's roster: every socket seated in it, and every
    /// socket of a person who has its loca open.
    pub(in crate::hub) fn roster_audience(&self, audio: &AudioBook, room: &str) -> Vec<SocketId> {
        let mut sockets: BTreeSet<SocketId> =
            audio.meeting.book.here_sockets(room).into_iter().collect();
        if let Some(watching) = audio.meeting.view.watchers.get(room) {
            sockets.extend(watching.iter().copied());
        }
        sockets.into_iter().collect()
    }
}
