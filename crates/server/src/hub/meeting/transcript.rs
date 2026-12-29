//! A Meeting's transcript, the channel's side: turning it on, pausing, leaving oneself out, a line from scribe, what follows a change.
//!
//! MEET-9. The rules of state live in the book (`book/transcript.rs`); here
//! they meet the store and the sockets. After every change the book's
//! answer passes [`Hub::follow_transcripts`] first (`meeting_deliver`): the
//! tap and scribe's `listen` are made to match, and event lines are written
//! under the `audio` lock (one INSERT each, DATA-10) and then shown. A
//! spoken line (`said`, `gap`) takes the lock only to be mapped to its
//! person and meeting ([`Hub::transcript_heard`]): it is written without
//! the lock, then shown (DATA-1), and, in 2b, wakes the agents it names.
//! The loca's `transcript` extension is asked from memory: off, nothing
//! turns on, and a transcript that is on is paused by the next sweep.
use protocol::audio::transcript::{MeetingLineKind, TRANSCRIPT_EXTENSION};
use protocol::audio::{AudioServerFrame, MeetingLine};
use protocol::media::ToMedia;
use protocol::scribe::{FromScribe, GapWhy};
use protocol::ServerFrame;

use super::super::super::{Hub, RecoverMutex};
use super::super::AudioBook;
use super::book::transcript::Speaker;
use super::book::voice::{HeardLine, LineOf};
use super::types::{Effect, Now, Outcome, Refusal, SocketId};
use crate::store::messages::meeting_text::{LinePage, NewLine, Strike};

/// How often one person may turn the transcript on, pause or resume it, or
/// leave themselves out.
const TRANSCRIPT_ACT_EVERY_MS: u64 = 1_000;
/// How far back a named wake carries what was said before its line (2b).
const NAMED_BEFORE_MS: u64 = 120_000;

/// One `meeting_transcript` or `meeting_leave_out` frame.
pub(super) struct TranscriptAct<'a> {
    pub(super) socket: SocketId,
    pub(super) principal: &'a str,
    pub(super) room: &'a str,
    pub(super) now: Now,
}

/// What scribe heard from a seat, its person known.
struct Said {
    speaker: Speaker,
    from: u64,
    to: u64,
    text: String,
}

/// A person's line left out because it was an agent's answer, heard through
/// their microphone (MEET-13).
const GAP_ECHO: &str = "echo";

fn gap_why(why: GapWhy) -> &'static str {
    match why {
        GapWhy::Busy => "busy",
        GapWhy::Down => "down",
        GapWhy::Refused => "refused",
        GapWhy::Media => "media",
    }
}

impl Hub {
    /// The loca lets its people turn a transcript on, from memory (`rooms`,
    /// which DATA-10 lets the channel take under `audio`).
    pub(crate) fn transcript_allowed(&self, room: &str) -> bool {
        self.rooms
            .lock_or_recover()
            .get(room)
            .is_some_and(|r| r.settings.extension_enabled(TRANSCRIPT_EXTENSION))
    }

    /// Whether the meeting of `room` that started at `started_at` left
    /// transcript lines: taken back after a restart, it comes back paused.
    /// A store that cannot answer counts as not transcribed: the meeting
    /// comes back with its transcript off, which transcribes nothing either
    /// (scribe dropped every call when this server's link ended, and listens
    /// again only to a transcript a person turns on).
    pub(crate) fn transcribed_before(&self, room: &str, started_at: u64) -> bool {
        self.store
            .meeting_has_lines(room, started_at)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, room, "could not read whether a meeting taken back had a transcript; it comes back with none");
                false
            })
    }

    fn transcript_rate(
        &self,
        audio: &mut AudioBook,
        act: &TranscriptAct<'_>,
        what: &'static str,
    ) -> Result<(), Refusal> {
        let key = (act.principal.to_string(), act.room.to_string(), what);
        let acts = &mut audio.meeting.acts;
        if acts
            .get(&key)
            .is_some_and(|at| act.now.mono.saturating_sub(*at) < TRANSCRIPT_ACT_EVERY_MS)
        {
            return Err(Refusal::Rate);
        }
        acts.insert(key, act.now.mono);
        Ok(())
    }

    /// `meeting_transcript`: turn on (where the loca allows it and a
    /// transcriber can be reached), resume, or pause, for everyone.
    pub(super) fn meeting_transcript(
        &self,
        audio: &mut AudioBook,
        act: TranscriptAct<'_>,
        on: bool,
    ) -> Result<Outcome, Refusal> {
        if on && !self.transcript_allowed(act.room) {
            return Err(Refusal::Off);
        }
        self.transcript_rate(audio, &act, "transcript")?;
        audio
            .meeting
            .book
            .transcript_act(act.now, act.socket, act.room, on)
    }

    /// `meeting_leave_out`: the sender's own words left out, or put back.
    pub(super) fn meeting_leave_out(
        &self,
        audio: &mut AudioBook,
        act: TranscriptAct<'_>,
        out: bool,
    ) -> Result<Outcome, Refusal> {
        self.transcript_rate(audio, &act, "leave_out")?;
        audio.meeting.book.leave_out(act.socket, act.room, out)
    }

    /// From the sweep, under the lock: a transcript whose loca turned the
    /// extension off is paused, with a line saying so (DATA-8: its lines
    /// stay; nothing comes back on by itself).
    pub(super) fn transcript_sweep(&self, audio: &mut AudioBook, now: Now) {
        for room in audio.meeting.book.transcribing() {
            if !self.transcript_allowed(&room) {
                let out = audio
                    .meeting
                    .book
                    .transcript_pause(now, &room, "extension_off");
                self.meeting_deliver(audio, out);
            }
        }
    }

    /// The first step of every delivery: the tap and scribe follow the
    /// transcripts, and the event lines are written (under the lock: one
    /// INSERT each, DATA-10) and shown to the meeting's audience. A line the
    /// store refused is not shown (DATA-1).
    pub(in crate::hub) fn follow_transcripts(&self, audio: &mut AudioBook, out: &mut Outcome) {
        for effect in &out.effects {
            if let Effect::Media(ToMedia::Open { call, .. }) = effect {
                audio.meeting.book.transcript_reopened(call);
            }
        }
        let now = audio.meeting.now(self.now());
        audio.meeting.book.follow_transcripts(now, out);
        for line in std::mem::take(&mut out.lines) {
            let room = line.room.clone();
            match self.store.insert_meeting_line(line) {
                Ok(stored) => {
                    for to in self.roster_audience(audio, &room) {
                        out.send(to, text_frame(&room, vec![stored.clone()]));
                    }
                }
                Err(error) => {
                    tracing::error!(%error, room, "could not record a transcript line; it is not shown");
                }
            }
        }
    }

    /// The line a seat's words make, and the agents it wakes. An agent's
    /// answer heard back through the microphone (MEET-13) leaves a `gap`
    /// the first time and nothing after it; a person's own words may stop
    /// the agent they were said over.
    fn said_line(
        &self,
        audio: &mut AudioBook,
        now: Now,
        said: Said,
    ) -> Option<(NewLine, Vec<(String, String)>)> {
        let Said {
            speaker,
            from,
            to,
            text,
        } = said;
        let book = &mut audio.meeting.book;
        let heard = HeardLine {
            principal: &speaker.principal,
            text: &text,
            from,
            to,
        };
        let (whose, out) = book.voice_line(now, &speaker.room, heard);
        let (kind, text, named) = match whose {
            LineOf::Agent { first: false } => return None,
            LineOf::Agent { first: true } => {
                (MeetingLineKind::Gap, GAP_ECHO.to_string(), Vec::new())
            }
            LineOf::Person { hushed } => {
                let agents = book.transcript_agents(&speaker.room);
                let named: Vec<(String, String)> = super::named::named_in(&text, &agents)
                    .into_iter()
                    .filter(|(agent, _)| !hushed.contains(agent))
                    .filter(|(agent, _)| book.named_wake(now, &speaker.room, agent))
                    .cloned()
                    .collect();
                let text = protocol::scribe::bounded_said(text);
                (MeetingLineKind::Said, text, named)
            }
        };
        self.meeting_deliver(audio, out);
        let line = NewLine {
            room: speaker.room,
            started_at: speaker.started_at,
            kind,
            principal: Some(speaker.principal),
            name: Some(speaker.name),
            from,
            to,
            text,
            named: named.iter().map(|(_, name)| name.clone()).collect(),
        };
        Some((line, named))
    }

    /// One `said` or `gap` from scribe: mapped to its person and meeting
    /// under the lock (dropped while paused, for a seat that changed hands
    /// or a person left out), written without it, then shown; in 2b it
    /// wakes the agents it names.
    pub(super) fn transcript_heard(&self, message: FromScribe) {
        let (line, named) = {
            let mut guard = self.audio_lock();
            let audio = &mut *guard;
            let now = audio.meeting.now(self.now());
            let book = &mut audio.meeting.book;
            match message {
                FromScribe::Said {
                    call,
                    seat,
                    n,
                    from_ms,
                    to_ms,
                    text,
                } => {
                    let Some(speaker) = book.speaker(&call, seat, n) else {
                        return;
                    };
                    let said = Said {
                        speaker,
                        from: from_ms,
                        to: to_ms,
                        text,
                    };
                    match self.said_line(audio, now, said) {
                        Some(found) => found,
                        None => return,
                    }
                }
                FromScribe::Gap {
                    call,
                    seat,
                    n,
                    from_ms,
                    to_ms,
                    why,
                } => {
                    let (room, started_at, who) = match seat.zip(n) {
                        Some((seat, n)) => {
                            let Some(speaker) = book.speaker(&call, seat, n) else {
                                return;
                            };
                            let who = (speaker.principal, speaker.name);
                            (speaker.room, speaker.started_at, Some(who))
                        }
                        None => {
                            let Some((room, started_at)) = book.transcribed_call(&call) else {
                                return;
                            };
                            (room, started_at, None)
                        }
                    };
                    let (principal, name) = who.unzip();
                    let line = NewLine {
                        room,
                        started_at,
                        kind: MeetingLineKind::Gap,
                        principal,
                        name,
                        from: from_ms,
                        to: to_ms,
                        text: gap_why(why).to_string(),
                        named: Vec::new(),
                    };
                    (line, Vec::new())
                }
                FromScribe::Hello { .. }
                | FromScribe::Stt { .. }
                | FromScribe::Listening { .. }
                | FromScribe::Stopped { .. } => return,
            }
        };
        let room = line.room.clone();
        let stored = match self.store.insert_meeting_line(line) {
            Ok(stored) => stored,
            Err(error) => {
                tracing::error!(%error, room, "could not record what was said in a meeting; it is not shown");
                return;
            }
        };
        {
            let mut audio = self.audio_lock();
            let running = audio
                .meeting
                .book
                .meetings
                .get(&room)
                .is_some_and(|meeting| meeting.started_at == stored.started_at);
            if running {
                let mut out = Outcome::default();
                for to in self.roster_audience(&audio, &room) {
                    out.send(to, text_frame(&room, vec![stored.clone()]));
                }
                self.meeting_deliver(&mut audio, out);
            }
        }
        for (agent, _name) in &named {
            self.wake_named(&room, &stored, agent);
        }
    }

    /// 2b: tell the agent its name was said, on its own loca sockets only
    /// (`ws/wanted.rs` passes the frame by principal), with what was said
    /// in the two minutes before. Live only: one missed is in its next pull.
    fn wake_named(&self, room: &str, line: &MeetingLine, agent: &str) {
        let before = self
            .store
            .meeting_lines_before(
                room,
                line.started_at,
                line.from.saturating_sub(NAMED_BEFORE_MS),
                line.id,
            )
            .unwrap_or_else(|error| {
                tracing::warn!(%error, room, "a named wake goes without what was said before it");
                Vec::new()
            });
        let frame = ServerFrame::MeetingNamed {
            room: room.to_string(),
            started_at: line.started_at,
            agent: agent.to_string(),
            line: line.clone(),
            before,
            parts: true,
        };
        if let Some(r) = self.rooms.lock_or_recover().get(room) {
            let _ = r.tx.send(frame);
        }
    }

    /// One meeting's lines after the cursor (`GET .../transcript?meeting=`).
    pub(crate) fn transcript_of(
        &self,
        room: &str,
        started_at: u64,
        after: u64,
        limit: usize,
    ) -> rusqlite::Result<LinePage> {
        self.store
            .meeting_lines_of(room, Some(started_at), after, limit)
    }

    /// The loca's lines after the cursor: every one, or (`seated`) what was
    /// said while that agent sat in a meeting (`GET .../transcript`).
    pub(crate) fn transcript_after(
        &self,
        room: &str,
        after: u64,
        seated: Option<&str>,
        limit: usize,
    ) -> rusqlite::Result<LinePage> {
        match seated {
            Some(principal) => self.store.meeting_lines_seated(room, principal, after),
            None => self.store.meeting_lines_of(room, None, after, limit),
        }
    }

    /// A speaker strikes their own line; a meeting still running shows it.
    pub(crate) fn strike_transcript_line(
        &self,
        room: &str,
        id: u64,
        principal: &str,
    ) -> rusqlite::Result<Strike> {
        let strike = self
            .store
            .strike_meeting_line(room, id, principal, self.now())?;
        if let Strike::Struck(line) = &strike {
            self.transcript_struck(room, line);
        }
        Ok(strike)
    }

    /// The meeting of `room` that started at `started_at` runs now.
    pub(crate) fn meeting_running_at(&self, room: &str, started_at: u64) -> bool {
        self.audio_lock()
            .meeting
            .book
            .meetings
            .get(room)
            .is_some_and(|meeting| meeting.started_at == started_at)
    }

    /// A line was struck (2b): a meeting still running shows it struck.
    fn transcript_struck(&self, room: &str, line: &MeetingLine) {
        let mut audio = self.audio_lock();
        let running = audio
            .meeting
            .book
            .meetings
            .get(room)
            .is_some_and(|meeting| meeting.started_at == line.started_at);
        if running {
            let mut out = Outcome::default();
            for to in self.roster_audience(&audio, room) {
                out.send(to, text_frame(room, vec![line.clone()]));
            }
            self.meeting_deliver(&mut audio, out);
        }
    }

    /// The retention sweep (`hub/sweep.rs`): every meeting's lines go thirty
    /// days after it started, whether or not its loca has the extension on.
    pub(crate) fn expire_meeting_text(&self) {
        match self.store.expire_meeting_lines(self.now()) {
            Ok(0) => {}
            Ok(gone) => tracing::info!(
                gone,
                "meeting transcript lines past their thirty days were deleted"
            ),
            Err(error) => {
                tracing::warn!(%error, "could not delete meeting transcript lines past their thirty days; the sweep tries again")
            }
        }
    }
}

fn text_frame(room: &str, lines: Vec<MeetingLine>) -> AudioServerFrame {
    AudioServerFrame::MeetingText {
        room: room.to_string(),
        started_at: lines.first().map_or(0, |line| line.started_at),
        lines,
    }
}
