//! A meeting's transcript in the book: on, paused, left out; what media and scribe are told; the agents' stretches; whose words a line is.
//!
//! Memory only (a room-server restart brings a transcribed meeting back
//! paused, with a line saying so). One function, [`Book::follow_transcripts`],
//! makes media's tap and scribe's `listen` match this state after every
//! change, so there is one path from a rule to the tap: a pause, the
//! extension going off, a meeting's end, a media or scribe restart all end
//! up there. What a person asked takes effect in the book at once (the
//! fence); the roster calls it in force only once scribe confirmed it
//! (`held.rs`): until then a leave-out is `leaving_out` and a pause
//! `pausing`. Event lines (`on`, `paused`, `resumed`, `agent_in`,
//! `agent_out`, a `gap` of a scribe restart) leave the book in
//! [`Outcome::lines`], to be written under the `audio` lock (DATA-10,
//! MEET-5). Spoken lines are mapped here ([`Book::speaker`]) and written by
//! the scribe link without the lock.
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use protocol::audio::transcript::{
    MeetingLineKind, MeetingTranscript, TranscriberState, TranscriptState,
};
use protocol::media::{CallId, ToMedia};
use protocol::scribe::{SttState, ToScribe, MAX_HOTWORDS, MAX_HOTWORD_BYTES};

use super::{Book, Link, Now, Outcome, Refusal, SocketId};
use crate::store::messages::meeting_text::NewLine;

pub(crate) mod held;
use held::{Held, Holding};

/// How many offers of one occupant are remembered: a line names one of them.
const OFFERS_KEPT: usize = 4;
/// At most this many named wakes of one agent in [`NAMED_WINDOW_MS`] (2b).
pub(crate) const NAMED_PER_HOUR: usize = 30;
const NAMED_WINDOW_MS: u64 = 60 * 60 * 1000;

/// Whether a transcriber can be reached, as the two links last said.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reach {
    /// Scribe's control connection is up.
    pub(crate) scribe: bool,
    /// Its engine, as scribe last said.
    pub(crate) stt: SttState,
    /// Media speaks control version 2 (`tap`).
    pub(crate) tap: bool,
    /// Scribe's connection ended while an ask waited past its time: what
    /// scribe holds stays unknown until its next `hello` names its calls.
    unsure: bool,
    /// The number of the last `listen` or `stop` scribe was asked.
    asked: u64,
}

impl Default for Reach {
    fn default() -> Self {
        Self {
            scribe: false,
            stt: SttState::Down,
            tap: false,
            unsure: false,
            asked: 0,
        }
    }
}

impl Reach {
    /// The number of the next `listen` or `stop`.
    pub(crate) fn next_ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    fn state(self) -> TranscriberState {
        match (self.scribe && self.tap, self.stt) {
            (false, _) | (true, SttState::Down) => TranscriberState::Down,
            (true, SttState::Busy) => TranscriberState::Busy,
            (true, SttState::Up) => TranscriberState::Up,
        }
    }
}

/// What scribe is asked to do for one call.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Listen {
    out: Vec<u8>,
    hotwords: Vec<String>,
}

/// A meeting's transcript.
#[derive(Debug, Clone)]
pub(crate) struct Transcript {
    state: TranscriptState,
    /// Who turned it on, paused or resumed it last; `None` when the server did.
    by: Option<String>,
    /// The people whose words never reach the engine, by principal.
    left_out: BTreeSet<String>,
    /// What media was last told of the tap; `None`: not known, tell it.
    tapped: Option<bool>,
    /// What scribe was last told; `None`: not known, tell it.
    listening: Option<Option<Listen>>,
    /// What scribe holds for the call as far as this side knows.
    held: Held,
    /// The agents whose `agent_in` line is written and their `agent_out` not.
    agents_in: BTreeMap<String, String>,
    /// When (monotonic) each agent was woken by name (2b), for the cap.
    named: HashMap<String, VecDeque<u64>>,
}

impl Default for Transcript {
    /// A new call: media copies nothing, scribe listens to nothing.
    fn default() -> Self {
        Self {
            state: TranscriptState::Off,
            by: None,
            left_out: BTreeSet::new(),
            tapped: Some(false),
            listening: Some(None),
            held: Held::default(),
            agents_in: BTreeMap::new(),
            named: HashMap::new(),
        }
    }
}

/// The person a spoken line is from, and the meeting it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Speaker {
    pub(crate) room: String,
    pub(crate) started_at: u64,
    pub(crate) principal: String,
    pub(crate) name: String,
}

/// An event line of `room`'s meeting at `now`.
fn event(
    room: &str,
    started_at: u64,
    now: Now,
    kind: MeetingLineKind,
    who: Option<(&str, &str)>,
    text: &str,
) -> NewLine {
    NewLine {
        room: room.to_string(),
        started_at,
        kind,
        principal: who.map(|(principal, _)| principal.to_string()),
        name: who.map(|(_, name)| name.to_string()),
        from: now.wall,
        to: now.wall,
        text: text.to_string(),
        named: Vec::new(),
    }
}

/// Remember an occupant's offer number (`book/media.rs`).
pub(crate) fn note_offer(offers: &mut Vec<u32>, n: u32) {
    if !offers.contains(&n) {
        offers.push(n);
    }
    if offers.len() > OFFERS_KEPT {
        offers.remove(0);
    }
}

/// The names scribe favours: the people and agents seated, as shown (an
/// agent also as it is said, `named.rs`), each once, within voxserve's
/// limits.
fn hotwords(seats: &[super::Seat], agents: &[protocol::audio::MeetingAgent]) -> Vec<String> {
    let spoken: Vec<String> = agents
        .iter()
        .flat_map(|agent| super::super::named::spoken_forms(&agent.name))
        .collect();
    let mut seen = BTreeSet::new();
    seats
        .iter()
        .map(|seat| seat.name.as_str())
        .chain(spoken.iter().map(String::as_str))
        .map(|name: &str| name.trim())
        .filter(|name| !name.is_empty() && name.len() <= MAX_HOTWORD_BYTES)
        .filter(|name| seen.insert(name.to_lowercase()))
        .take(MAX_HOTWORDS)
        .map(str::to_string)
        .collect()
}

impl Transcript {
    /// A meeting taken back after a restart of this server. One that had
    /// lines comes back paused, with a line saying so, and its tap is told
    /// again (media may still be copying it). One that had none was never
    /// tapped: a transcript turned on writes its line first.
    pub(crate) fn restarted(
        room: &str,
        started_at: u64,
        now: Now,
        transcribed: bool,
        out: &mut Outcome,
    ) -> Self {
        let mut transcript = Self::default();
        if transcribed {
            transcript.state = TranscriptState::Paused;
            transcript.tapped = None;
            out.lines.push(event(
                room,
                started_at,
                now,
                MeetingLineKind::Paused,
                None,
                "restart",
            ));
        }
        transcript
    }

    /// A person turned it on in this meeting, whatever it is now.
    pub(crate) fn exists(&self) -> bool {
        self.state != TranscriptState::Off
    }

    /// Words are being turned into text now.
    pub(crate) fn on(&self) -> bool {
        self.state == TranscriptState::On
    }

    /// A pause asked that scribe has not confirmed: it may still listen.
    pub(crate) fn pausing(&self) -> bool {
        self.state == TranscriptState::Paused && !self.held.stopped()
    }

    /// Words may be turned into text now, as `meetings` says it: on, or a
    /// pause not in force yet.
    pub(crate) fn shown_on(&self) -> bool {
        self.on() || self.pausing()
    }

    /// The roster's `transcript`: a person is `left_out`, and the
    /// transcript `paused`, only once scribe holds it (`held.rs`); until
    /// then they are `leaving_out` and `pausing`, with the state still `on`.
    pub(super) fn roster(
        &self,
        seats: &[super::Seat],
        transcriber: TranscriberState,
    ) -> MeetingTranscript {
        let seat_of = |principal: &String| {
            seats
                .iter()
                .find(|seat| seat.principal == *principal)
                .map(|seat| seat.seat)
        };
        let (left_out, leaving_out) = self
            .left_out
            .iter()
            .cloned()
            .partition(|principal| self.held.seat_out(seat_of(principal)));
        let pausing = self.pausing();
        MeetingTranscript {
            state: if pausing {
                TranscriptState::On
            } else {
                self.state
            },
            by: self.by.clone(),
            left_out,
            leaving_out,
            pausing,
            transcriber,
        }
    }

    /// The meeting ends: scribe stops now (media's tap goes with the call).
    /// `ask` numbers the `stop`; nothing waits for its answer.
    pub(crate) fn close(&self, call: &CallId, ask: u64, out: &mut Outcome) {
        if self.listening != Some(None) {
            out.scribe(ToScribe::Stop {
                call: call.clone(),
                ask,
            });
        }
    }
}

impl Book {
    /// The transcriber's state, as rosters show it.
    pub(crate) fn transcriber(&self) -> TranscriberState {
        self.reach.state()
    }

    /// Change what the links said; every roster follows a change of state.
    fn reach_changed(&mut self, before: TranscriberState, out: &mut Outcome) {
        if self.reach.state() != before {
            for room in self.rooms() {
                self.roster(&room, out);
            }
        }
    }

    /// What scribe holds for these meetings changed (told, confirmed, its
    /// connection gone or back): their rosters and `meetings` say again what
    /// is in force. The one place a change of `held` reaches the page.
    fn held_changed(&mut self, rooms: Vec<String>, out: &mut Outcome) {
        for room in rooms {
            self.roster(&room, out);
            out.changed.insert(room);
        }
    }

    /// Media said `hello`: whether it copies (version 2), and the tap of
    /// every meeting that has had a transcript is told again (media may have
    /// restarted). A meeting that never had one was never tapped.
    pub(crate) fn transcript_media_hello(&mut self, tap: bool) -> Outcome {
        let mut out = Outcome::default();
        let before = self.reach.state();
        self.reach.tap = tap;
        for meeting in self.meetings.values_mut() {
            if meeting.transcript.exists() {
                meeting.transcript.tapped = None;
            }
        }
        self.reach_changed(before, &mut out);
        out
    }

    /// Scribe said `hello`, listening to `calls`: each meeting is told
    /// again, and one transcribing that scribe dropped (a scribe restart)
    /// gets a `gap restart` line. What scribe holds is known again: a call
    /// it still listens to counts as leaving nobody out until it confirms
    /// otherwise.
    pub(crate) fn scribe_up(&mut self, now: Now, calls: &[CallId]) -> Outcome {
        let mut out = Outcome::default();
        let before = self.reach.state();
        self.reach.scribe = true;
        self.reach.unsure = false;
        let mut held = Vec::new();
        for (room, meeting) in &mut self.meetings {
            let listened = calls.contains(&meeting.call);
            meeting.transcript.held.reset(listened.then(BTreeSet::new));
            if meeting.transcript.exists() {
                meeting.transcript.listening = None;
                held.push(room.clone());
            }
            if meeting.transcript.on() && !calls.contains(&meeting.call) {
                out.lines.push(event(
                    room,
                    meeting.started_at,
                    now,
                    MeetingLineKind::Gap,
                    None,
                    "restart",
                ));
            }
        }
        self.held_changed(held, &mut out);
        self.reach_changed(before, &mut out);
        out
    }

    /// Scribe's connection ended: it drops every call. If it ended while an
    /// ask waited past its time (the link was let go), a stalled scribe may
    /// still send what it queued before it sees the end: what it holds stays
    /// as it was, asks pending, until its next `hello`.
    pub(crate) fn scribe_down(&mut self, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let before = self.reach.state();
        self.reach.scribe = false;
        self.reach.unsure |= self.scribe_overdue(now);
        let unsure = self.reach.unsure;
        let mut held = Vec::new();
        for (room, meeting) in &mut self.meetings {
            meeting.transcript.listening = Some(None);
            if !unsure {
                meeting.transcript.held.reset(None);
                if meeting.transcript.exists() {
                    held.push(room.clone());
                }
            }
        }
        self.held_changed(held, &mut out);
        self.reach_changed(before, &mut out);
        out
    }

    /// Scribe confirmed the `listen` or `stop` numbered `ask` of `call`, and
    /// holds `holding` now: the roster follows what is in force.
    pub(crate) fn scribe_confirmed(
        &mut self,
        call: &CallId,
        ask: u64,
        holding: Holding,
    ) -> Outcome {
        let mut out = Outcome::default();
        let Some((room, meeting)) = self
            .meetings
            .iter_mut()
            .find(|(_, meeting)| meeting.call == *call)
        else {
            return out;
        };
        if meeting.transcript.held.confirm(ask, holding) {
            let room = room.clone();
            self.held_changed(vec![room], &mut out);
        }
        out
    }

    /// An ask scribe has not confirmed in time: its connection is let go.
    pub(crate) fn scribe_overdue(&self, now: Now) -> bool {
        self.meetings
            .values()
            .any(|meeting| meeting.transcript.held.overdue(now.mono))
    }

    /// Scribe's engine changed state.
    pub(crate) fn scribe_stt(&mut self, stt: SttState) -> Outcome {
        let mut out = Outcome::default();
        let before = self.reach.state();
        self.reach.stt = stt;
        self.reach_changed(before, &mut out);
        out
    }

    /// Media was asked to open `call` again (it may have closed it as
    /// empty, and its tap with it): a transcript's tap is told again.
    pub(crate) fn transcript_reopened(&mut self, call: &CallId) {
        if let Some(meeting) = self.meetings.values_mut().find(|m| m.call == *call) {
            if meeting.transcript.exists() {
                meeting.transcript.tapped = None;
            }
        }
    }

    /// `meeting_transcript`: a person seated here turns the transcript on
    /// (only while a transcriber can be reached), resumes it, or pauses it.
    /// The loca's extension is the caller's to ask.
    pub(crate) fn transcript_act(
        &mut self,
        now: Now,
        socket: SocketId,
        room: &str,
        on: bool,
    ) -> Result<Outcome, Refusal> {
        let reach = self.reach.state();
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let seat = &meeting.seats[index];
        let who = (seat.principal.clone(), seat.name.clone());
        let transcript = &mut meeting.transcript;
        let kind = match (transcript.state, on) {
            (TranscriptState::Off, true) if reach == TranscriberState::Down => {
                return Err(Refusal::Unavailable)
            }
            (TranscriptState::Off, true) => MeetingLineKind::On,
            (TranscriptState::Paused, true) => MeetingLineKind::Resumed,
            (TranscriptState::On, false) => MeetingLineKind::Paused,
            (TranscriptState::Off, false) => return Err(Refusal::Off),
            (TranscriptState::On, true) | (TranscriptState::Paused, false) => {
                return Ok(Outcome::default())
            }
        };
        transcript.state = if on {
            TranscriptState::On
        } else {
            TranscriptState::Paused
        };
        transcript.by = Some(who.1.clone());
        let mut out = Outcome::default();
        out.lines.push(event(
            room,
            meeting.started_at,
            now,
            kind,
            Some((&who.0, &who.1)),
            "",
        ));
        out.changed.insert(room.to_string());
        self.roster(room, &mut out);
        Ok(out)
    }

    /// `meeting_leave_out`: the sender's own words are left out (`out`) or
    /// put back. Only once a transcript exists.
    pub(crate) fn leave_out(
        &mut self,
        socket: SocketId,
        room: &str,
        leave: bool,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        if !meeting.transcript.exists() {
            return Err(Refusal::Off);
        }
        let principal = meeting.seats[index].principal.clone();
        let left_out = &mut meeting.transcript.left_out;
        let changed = if leave {
            left_out.insert(principal)
        } else {
            left_out.remove(&principal)
        };
        let mut out = Outcome::default();
        if changed {
            self.roster(room, &mut out);
        }
        Ok(out)
    }

    /// The server pauses a transcript that is on (`why`: `extension_off`).
    pub(crate) fn transcript_pause(&mut self, now: Now, room: &str, why: &str) -> Outcome {
        let mut out = Outcome::default();
        let Some(meeting) = self.meetings.get_mut(room) else {
            return out;
        };
        if !meeting.transcript.on() {
            return out;
        }
        meeting.transcript.state = TranscriptState::Paused;
        meeting.transcript.by = None;
        out.lines.push(event(
            room,
            meeting.started_at,
            now,
            MeetingLineKind::Paused,
            None,
            why,
        ));
        out.changed.insert(room.to_string());
        self.roster(room, &mut out);
        out
    }

    /// The locas whose transcript is on now.
    pub(crate) fn transcribing(&self) -> Vec<String> {
        self.meetings
            .iter()
            .filter(|(_, meeting)| meeting.transcript.on())
            .map(|(room, _)| room.clone())
            .collect()
    }

    /// The meeting `call` belongs to while its transcript is on:
    /// `(room, started_at)`. A line of any other call is dropped.
    pub(crate) fn transcribed_call(&self, call: &CallId) -> Option<(String, u64)> {
        self.meetings
            .iter()
            .find(|(_, meeting)| meeting.call == *call && meeting.transcript.on())
            .map(|(room, meeting)| (room.clone(), meeting.started_at))
    }

    /// Whose words occupant `n` of `seat` spoke in `call`, while its
    /// transcript is on: `None` when the seat changed hands (`n` is not its
    /// occupant's), or its person is left out. A seat taken back after a
    /// restart, connected before this server saw its offer, learns `n`
    /// from its first line.
    pub(crate) fn speaker(&mut self, call: &CallId, seat: u8, n: u32) -> Option<Speaker> {
        let (room, meeting) = self
            .meetings
            .iter_mut()
            .find(|(_, meeting)| meeting.call == *call)?;
        if !meeting.transcript.on() {
            return None;
        }
        let index = meeting.by_number(seat)?;
        let occupant = &mut meeting.seats[index];
        if !occupant.offers.contains(&n) {
            if !(occupant.offers.is_empty() && occupant.link == Link::Connected) {
                return None;
            }
            note_offer(&mut occupant.offers, n);
        }
        if meeting.transcript.left_out.contains(&occupant.principal) {
            return None;
        }
        Some(Speaker {
            room: room.clone(),
            started_at: meeting.started_at,
            principal: occupant.principal.clone(),
            name: occupant.name.clone(),
        })
    }

    /// The agents of `room`'s meeting a line may wake by name, with the
    /// names they are called by: `(principal, name)`.
    pub(crate) fn transcript_agents(&self, room: &str) -> Vec<(String, String)> {
        self.meetings.get(room).map_or_else(Vec::new, |meeting| {
            meeting
                .agents
                .roster()
                .into_iter()
                .map(|agent| (agent.principal_id, agent.name))
                .collect()
        })
    }

    /// One named wake of `agent` in `room`'s meeting, if its cap of
    /// [`NAMED_PER_HOUR`] allows (2b).
    pub(crate) fn named_wake(&mut self, now: Now, room: &str, agent: &str) -> bool {
        let Some(meeting) = self.meetings.get_mut(room) else {
            return false;
        };
        let times = meeting
            .transcript
            .named
            .entry(agent.to_string())
            .or_default();
        times.retain(|at| now.mono.saturating_sub(*at) < NAMED_WINDOW_MS);
        if times.len() >= NAMED_PER_HOUR {
            return false;
        }
        times.push_back(now.mono);
        true
    }

    /// Make media's tap, scribe's `listen` and the agents' stretches match
    /// every meeting's transcript: the one path from a rule to the tap.
    /// What media or scribe cannot be told now is told after its `hello`.
    pub(crate) fn follow_transcripts(&mut self, now: Now, out: &mut Outcome) {
        let reach = self.reach;
        let mut told = Vec::new();
        for (room, meeting) in &mut self.meetings {
            let transcript = &mut meeting.transcript;
            let on = transcript.on();
            if reach.tap && transcript.tapped != Some(on) {
                out.media(ToMedia::Tap {
                    call: meeting.call.clone(),
                    on,
                });
                transcript.tapped = Some(on);
            }
            let wanted = on.then(|| Listen {
                out: meeting
                    .seats
                    .iter()
                    .filter(|seat| transcript.left_out.contains(&seat.principal))
                    .map(|seat| seat.seat)
                    .collect(),
                hotwords: hotwords(&meeting.seats, &meeting.agents.roster()),
            });
            if reach.scribe && transcript.listening.as_ref() != Some(&wanted) {
                let ask = self.reach.next_ask();
                out.scribe(match &wanted {
                    Some(listen) => ToScribe::Listen {
                        call: meeting.call.clone(),
                        ask,
                        out: listen.out.clone(),
                        hotwords: listen.hotwords.clone(),
                        lang: None,
                    },
                    None => ToScribe::Stop {
                        call: meeting.call.clone(),
                        ask,
                    },
                });
                let holding = wanted
                    .as_ref()
                    .map(|listen| listen.out.iter().copied().collect());
                transcript.held.told(ask, now.mono, holding);
                transcript.listening = Some(wanted);
                told.push(room.clone());
            }
            if !transcript.exists() {
                continue;
            }
            let now_in: BTreeMap<String, String> = meeting
                .agents
                .roster()
                .into_iter()
                .map(|agent| (agent.principal_id, agent.name))
                .collect();
            for (principal, name) in &transcript.agents_in {
                if !now_in.contains_key(principal) {
                    out.lines.push(event(
                        room,
                        meeting.started_at,
                        now,
                        MeetingLineKind::AgentOut,
                        Some((principal, name)),
                        "",
                    ));
                }
            }
            for (principal, name) in &now_in {
                if !transcript.agents_in.contains_key(principal) {
                    out.lines.push(event(
                        room,
                        meeting.started_at,
                        now,
                        MeetingLineKind::AgentIn,
                        Some((principal, name)),
                        "",
                    ));
                }
            }
            transcript.agents_in = now_in;
        }
        self.held_changed(told, out);
    }
}
