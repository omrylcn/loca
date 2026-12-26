//! An agent's answer read aloud in the book: which answer, when it starts, who is talking, what ends it, and whose words a heard line is.
//!
//! MEET-13. A person's Ask or a spoken name opens a question; the agent's
//! first free answer to it waits here for a pause and is then read by every
//! seated page. The pages report (their voice began or finished, their
//! person talks); this state decides. All of it is memory of the meeting:
//! it goes with it and with a restart. The clock comes from the hub
//! (`hub/meeting/voice.rs`), every 250 ms.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use protocol::audio::voice::{MAX_VOICE_TEXT, VOICE_LIMIT_MS};
use protocol::audio::{AudioServerFrame, VoiceAnswer, VoiceEnd};
use protocol::Message;

use super::super::echo;
use super::{Book, Meeting, Now, Outcome, Refusal, SocketId};

/// How long an answer to a question is still read aloud.
pub(crate) const ANSWER_WITHIN_MS: u64 = 120_000;
/// A name said and an Ask by the same person to the same agent this close
/// are one question.
pub(crate) const SAME_QUESTION_MS: u64 = 20_000;
/// How many answers may wait.
pub(crate) const WAITING_MAX: usize = 2;
/// How long an answer waits for a pause before it stays text only.
pub(crate) const WAIT_MS: u64 = 30_000;
/// How long nobody may have talked before an answer starts.
pub(crate) const PAUSE_MS: u64 = 1_500;
/// How long an answer waits at least: the pages say meanwhile who talks.
pub(crate) const SETTLE_MS: u64 = 600;
/// How long the pages have to say that their voice began.
pub(crate) const BEGIN_WITHIN_MS: u64 = 5_000;
/// How long a page's word that its person talks holds without another.
pub(crate) const TALK_HELD_MS: u64 = 10_000;
/// How long after its end an answer's words may still come back as a line.
pub(crate) const ECHO_TAIL_MS: u64 = 2_000;
/// A person's line this long stops the agent.
pub(crate) const TALK_LINE_MS: u64 = 1_000;
const QUESTIONS_KEPT: usize = 16;
const SPOKEN_KEPT: usize = 8;
/// How long a read answer is remembered for lines the transcriber sends late.
const SPOKEN_KEPT_MS: u64 = 120_000;

/// What a person asked an agent, not answered yet.
#[derive(Clone)]
struct Question {
    agent: String,
    /// The asker's principal and display name.
    by: String,
    name: String,
    /// The Ask's message id; an answer to it replies to this.
    ask: Option<u64>,
    /// The agent's name was said: an answer to it is addressed to the asker.
    named: bool,
    at: u64,
}

#[derive(Clone)]
struct Waiting {
    answer: VoiceAnswer,
    since: u64,
}

#[derive(Clone)]
struct Speaking {
    answer: VoiceAnswer,
    since: u64,
    /// The pages that were sent the words.
    told: BTreeSet<SocketId>,
    /// Those that said anything of it, and those reading it now.
    reported: BTreeSet<SocketId>,
    reading: BTreeSet<SocketId>,
    began: bool,
}

/// An answer that was read, for the lines that may be its echo.
#[derive(Clone)]
struct Spoken {
    message: u64,
    text: String,
    words: Vec<String>,
    /// Wall clock, as the transcriber stamps its lines; `to`: not over yet.
    from: u64,
    to: Option<u64>,
    /// The people already told that a line of theirs was left out.
    told: BTreeSet<String>,
}

/// A meeting's agents' voice.
#[derive(Clone, Default)]
pub(super) struct Voice {
    questions: VecDeque<Question>,
    waiting: VecDeque<Waiting>,
    speaking: Option<Speaking>,
    /// The pages whose person talks, and when each said so last.
    talking: BTreeMap<SocketId, u64>,
    /// The last moment somebody talked or an agent spoke.
    busy_at: Option<u64>,
    spoken: VecDeque<Spoken>,
}

// What agents say must not reach a log.
impl std::fmt::Debug for Voice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Voice")
            .field(
                "speaking",
                &self.speaking.as_ref().map(|s| s.answer.message),
            )
            .field("waiting", &self.waiting.len())
            .finish_non_exhaustive()
    }
}

/// Whose words a transcribed line is while an agent speaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LineOf {
    /// The person's own. `hushed`: where part of the line follows the
    /// answer, the agents (principals) the answer names; it wakes none of
    /// them, since the name may be the loudspeaker's.
    Person { hushed: Vec<String> },
    /// The agent's answer, come back through the person's microphone.
    /// `first`: the first such line of this person for this answer.
    Agent { first: bool },
}

/// A line as the transcriber stamped it.
#[derive(Clone, Copy)]
pub(crate) struct HeardLine<'a> {
    pub(crate) principal: &'a str,
    pub(crate) text: &'a str,
    pub(crate) from: u64,
    pub(crate) to: u64,
}

/// The part of an answer the pages are sent, cut between characters.
fn bounded(text: &str) -> String {
    let mut end = text.len().min(MAX_VOICE_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn without_text(answer: &VoiceAnswer) -> VoiceAnswer {
    VoiceAnswer {
        text: None,
        ..answer.clone()
    }
}

impl Voice {
    fn idle(&self) -> bool {
        self.speaking.is_none() && self.waiting.is_empty()
    }

    fn frame(&self, room: &str, words: bool, ended: Option<VoiceEnd>) -> AudioServerFrame {
        AudioServerFrame::MeetingVoice {
            room: room.to_string(),
            speaking: self.speaking.as_ref().map(|s| match words {
                true => s.answer.clone(),
                false => without_text(&s.answer),
            }),
            waiting: self
                .waiting
                .iter()
                .map(|w| without_text(&w.answer))
                .collect(),
            ended,
        }
    }

    /// The question `message` answers is taken out: a second answer to it
    /// finds none.
    fn take_question(&mut self, agent: &str, message: &Message) -> bool {
        let answers = |question: &Question| {
            question.agent == agent
                && match message.reply_to {
                    Some(to) => question.ask == Some(to),
                    None => question.named && message.target.as_deref() == Some(&question.name),
                }
        };
        match self.questions.iter().position(answers) {
            Some(at) => self.questions.remove(at).is_some(),
            None => false,
        }
    }

    fn ask(&mut self, question: Question) {
        let same = self.questions.iter_mut().find(|q| {
            q.agent == question.agent
                && q.by == question.by
                && question.at.saturating_sub(q.at) < SAME_QUESTION_MS
                && (q.ask.is_none() || question.ask.is_none())
        });
        if let Some(q) = same {
            q.ask = q.ask.or(question.ask);
            q.named |= question.named;
            return;
        }
        if self.questions.len() >= QUESTIONS_KEPT {
            self.questions.pop_front();
        }
        self.questions.push_back(question);
    }

    /// The pages said enough: nobody reads it any more, and nobody will.
    fn over(&self, now: u64) -> Option<&'static str> {
        let speaking = self.speaking.as_ref()?;
        let since = now.saturating_sub(speaking.since);
        if since >= VOICE_LIMIT_MS {
            return Some("limit");
        }
        let waited = since >= BEGIN_WITHIN_MS || speaking.told.is_subset(&speaking.reported);
        (speaking.reading.is_empty() && waited).then_some(if speaking.began {
            "read"
        } else {
            "unread"
        })
    }

    /// The answer `message` is taken from wherever it is.
    fn take(&mut self, now: Now, message: u64, why: &str) -> Option<VoiceAnswer> {
        if let Some(at) = self
            .waiting
            .iter()
            .position(|w| w.answer.message == message)
        {
            return self.waiting.remove(at).map(|w| w.answer);
        }
        let speaking = self
            .speaking
            .take_if(|speaking| speaking.answer.message == message)?;
        self.busy_at = Some(now.mono);
        if why == "unread" {
            self.spoken.retain(|spoken| spoken.message != message);
        }
        for spoken in self.spoken.iter_mut().filter(|s| s.message == message) {
            spoken.to = Some(now.wall);
        }
        Some(speaking.answer)
    }

    /// The oldest waiting answer starts, if nobody talks.
    fn start(&mut self, now: Now, here: Vec<SocketId>) -> bool {
        let paused = self.talking.is_empty()
            && self
                .busy_at
                .is_none_or(|at| now.mono.saturating_sub(at) >= PAUSE_MS);
        let settled = self
            .waiting
            .front()
            .is_some_and(|w| now.mono.saturating_sub(w.since) >= SETTLE_MS);
        if self.speaking.is_some() || !paused || !settled {
            return false;
        }
        let Some(Waiting { answer, .. }) = self.waiting.pop_front() else {
            return false;
        };
        let text = answer.text.clone().unwrap_or_default();
        if self.spoken.len() >= SPOKEN_KEPT {
            self.spoken.pop_front();
        }
        self.spoken.push_back(Spoken {
            message: answer.message,
            words: echo::spoken_words(&text),
            text,
            from: now.wall,
            to: None,
            told: BTreeSet::new(),
        });
        self.speaking = Some(Speaking {
            answer,
            since: now.mono,
            told: here.into_iter().collect(),
            reported: BTreeSet::new(),
            reading: BTreeSet::new(),
            began: false,
        });
        true
    }
}

impl Meeting {
    /// What a page that joins or comes back hears of the voice; `None`
    /// while no agent speaks or waits to.
    pub(super) fn voice_frame(&self, room: &str) -> Option<AudioServerFrame> {
        (!self.voice.idle()).then(|| self.voice.frame(room, false, None))
    }

    fn tell_voice(&self, room: &str, words: bool, ended: Option<VoiceEnd>, out: &mut Outcome) {
        for socket in self.here_sockets() {
            out.send(socket, self.voice.frame(room, words, ended.clone()));
        }
    }

    /// The answer `message` is no longer read nor waits, for everyone.
    fn end_voice(
        &mut self,
        now: Now,
        (room, message): (&str, u64),
        (why, by): (&'static str, Option<String>),
        out: &mut Outcome,
    ) {
        let Some(answer) = self.voice.take(now, message, why) else {
            return;
        };
        let ended = VoiceEnd {
            agent: answer.agent,
            name: answer.name,
            message,
            why,
            by,
        };
        self.tell_voice(room, false, Some(ended), out);
    }

    /// Whom the clock forgets: pages gone, muted, or silent for long.
    fn forget_talkers(&mut self, now: Now) {
        let seats = &self.seats;
        self.voice.talking.retain(|socket, at| {
            now.mono.saturating_sub(*at) < TALK_HELD_MS
                && seats
                    .iter()
                    .any(|seat| seat.socket() == Some(*socket) && !seat.muted)
        });
        if !self.voice.talking.is_empty() {
            self.voice.busy_at = Some(now.mono);
        }
        let here = self.here_sockets();
        if let Some(speaking) = &mut self.voice.speaking {
            speaking.told.retain(|socket| here.contains(socket));
            speaking.reading.retain(|socket| here.contains(socket));
        }
    }

    /// The answers that may not go on, and why each ends.
    fn voices_to_end(&self, now: Now, allowed: bool) -> Vec<(u64, &'static str)> {
        let gone = |answer: &VoiceAnswer| !allowed || self.agents.name_of(&answer.agent).is_none();
        let speaking = self.voice.speaking.iter().filter_map(|s| {
            let why = match gone(&s.answer) {
                true => "left",
                false => self.voice.over(now.mono)?,
            };
            Some((s.answer.message, why))
        });
        let waiting = self.voice.waiting.iter().filter_map(|w| {
            let late = now.mono.saturating_sub(w.since) >= WAIT_MS;
            let why = match gone(&w.answer) {
                true => "left",
                false => late.then_some("unread")?,
            };
            Some((w.answer.message, why))
        });
        speaking.chain(waiting).collect()
    }

    fn voice_tick(&mut self, now: Now, room: &str, allowed: bool, out: &mut Outcome) {
        self.forget_talkers(now);
        for (message, why) in self.voices_to_end(now, allowed) {
            self.end_voice(now, (room, message), (why, None), out);
        }
        let voice = &mut self.voice;
        voice
            .questions
            .retain(|q| now.mono.saturating_sub(q.at) < ANSWER_WITHIN_MS);
        voice
            .spoken
            .retain(|s| s.to.is_none_or(|to| now.wall < to + SPOKEN_KEPT_MS));
        let here = self.here_sockets();
        if self.voice.start(now, here) {
            self.tell_voice(room, true, None, out);
        }
    }
}

impl Book {
    /// The locas whose meeting has an agent in it: whose messages the hub
    /// listens to.
    pub(crate) fn rooms_with_agents(&self) -> Vec<String> {
        self.meetings
            .iter()
            .filter(|(_, meeting)| meeting.agents.count() > 0)
            .map(|(room, _)| room.clone())
            .collect()
    }

    /// A stored message of `room`: a person's Ask opens a question, an
    /// agent's first answer to one waits to be read. An answer let out of
    /// the Outbox takes its question and stays text (MEET-13); one with no
    /// words leaves the question open.
    pub(crate) fn voice_message(&mut self, now: Now, room: &str, message: &Message) -> Outcome {
        let mut out = Outcome::default();
        let (Some(meeting), Some(writer)) = (
            self.meetings.get_mut(room),
            message.sender_principal.as_deref(),
        ) else {
            return out;
        };
        if message.meeting == Some(meeting.started_at) && !message.summarize {
            let agents = meeting.agents.roster();
            let asked = agents
                .into_iter()
                .find(|agent| message.target.as_deref() == Some(&agent.name));
            if let Some(agent) = asked {
                meeting.voice.ask(Question {
                    agent: agent.principal_id,
                    by: writer.to_string(),
                    name: message.sender.clone(),
                    ask: Some(message.id),
                    named: false,
                    at: now.mono,
                });
            }
            return out;
        }
        let Some(name) = meeting.agents.name_of(writer).map(str::to_string) else {
            return out;
        };
        if message.text.trim().is_empty() || !meeting.voice.take_question(writer, message) {
            return out;
        }
        if message.checked.checked_by.is_some() {
            return out;
        }
        let answer = VoiceAnswer {
            agent: writer.to_string(),
            name,
            message: message.id,
            text: Some(bounded(&message.text)),
        };
        if meeting.voice.waiting.len() >= WAITING_MAX {
            let ended = VoiceEnd {
                agent: answer.agent,
                name: answer.name,
                message: answer.message,
                why: "unread",
                by: None,
            };
            meeting.tell_voice(room, false, Some(ended), &mut out);
            return out;
        }
        meeting.voice.waiting.push_back(Waiting {
            answer,
            since: now.mono,
        });
        meeting.tell_voice(room, false, None, &mut out);
        out
    }

    /// `agent`'s name was said by the person `(principal, name)` in the
    /// meeting that started at `started_at`.
    pub(crate) fn voice_named(
        &mut self,
        now: Now,
        (room, started_at): (&str, u64),
        agent: &str,
        (principal, name): (&str, &str),
    ) {
        let meeting = self
            .meetings
            .get_mut(room)
            .filter(|m| m.started_at == started_at && m.agents.name_of(agent).is_some());
        if let Some(meeting) = meeting {
            meeting.voice.ask(Question {
                agent: agent.to_string(),
                by: principal.to_string(),
                name: name.to_string(),
                ask: None,
                named: true,
                at: now.mono,
            });
        }
    }

    /// A page's voice began to read `message`, or finished or cannot.
    pub(crate) fn voice_heard(
        &mut self,
        now: Now,
        socket: SocketId,
        (room, message): (&str, u64),
        on: bool,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        let speaking = meeting.voice.speaking.as_mut();
        let Some(speaking) = speaking.filter(|s| s.answer.message == message) else {
            return Ok(out);
        };
        speaking.reported.insert(socket);
        if on {
            speaking.began = true;
            speaking.reading.insert(socket);
        } else {
            speaking.reading.remove(&socket);
        }
        if let Some(why) = meeting.voice.over(now.mono) {
            meeting.end_voice(now, (room, message), (why, None), &mut out);
        }
        Ok(out)
    }

    /// A page's person talks, or stopped. One who is muted is not heard by
    /// anyone and stops nobody.
    pub(crate) fn voice_talk(
        &mut self,
        now: Now,
        socket: SocketId,
        room: &str,
        on: bool,
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        if !on || meeting.seats[index].muted {
            if meeting.voice.talking.remove(&socket).is_some() {
                meeting.voice.busy_at = Some(now.mono);
            }
            return Ok(out);
        }
        meeting.voice.talking.insert(socket, now.mono);
        meeting.voice.busy_at = Some(now.mono);
        meeting.talked_over(now, room, &mut out);
        Ok(out)
    }

    /// Anyone seated stops an answer, read or waiting, for everyone.
    pub(crate) fn voice_stop(
        &mut self,
        now: Now,
        socket: SocketId,
        (room, message): (&str, u64),
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let by = meeting.seats[index].name.clone();
        let mut out = Outcome::default();
        meeting.end_voice(now, (room, message), ("stopped", Some(by)), &mut out);
        Ok(out)
    }

    /// Every 250 ms: ends what is over, starts what may start. `allowed`:
    /// the loca has Meeting on.
    pub(crate) fn voice_tick(&mut self, now: Now, allowed: impl Fn(&str) -> bool) -> Outcome {
        let mut out = Outcome::default();
        for (room, meeting) in &mut self.meetings {
            let allowed = meeting.voice.idle() || allowed(room);
            meeting.voice_tick(now, room, allowed, &mut out);
        }
        out
    }

    /// What one seated socket hears of the voice now, for one whose queue
    /// was full when it changed: also that no agent speaks.
    pub(crate) fn voice_now(&self, room: &str, socket: SocketId) -> Option<AudioServerFrame> {
        let meeting = self.meetings.get(room)?;
        meeting.socket_seat(socket)?;
        Some(meeting.voice.frame(room, false, None))
    }

    /// Whose words a transcribed line is. One that is surely the person's
    /// own, and long enough, stops the agent it was said over. A short line
    /// is a person's whatever it repeats, and once the agent is silent it is
    /// compared with nothing.
    pub(crate) fn voice_line(
        &mut self,
        now: Now,
        room: &str,
        line: HeardLine<'_>,
    ) -> (LineOf, Outcome) {
        let mut out = Outcome::default();
        let mut hushed = Vec::new();
        let Some(meeting) = self.meetings.get_mut(room) else {
            return (LineOf::Person { hushed }, out);
        };
        let agents: Vec<(String, String)> = meeting
            .agents
            .roster()
            .into_iter()
            .map(|agent| (agent.principal_id, agent.name))
            .collect();
        let short = echo::is_short(line.text);
        let tail = if short { 0 } else { ECHO_TAIL_MS };
        let near = meeting.voice.spoken.iter_mut().filter(|s| {
            line.to > s.from && s.to.is_none_or(|to| line.from < to.saturating_add(tail))
        });
        let mut repeats = 0;
        for spoken in near {
            let follows = echo::follows(line.text, &spoken.words);
            repeats = repeats.max(follows);
            if follows >= echo::ECHO_FROM && !short {
                let first = spoken.told.insert(line.principal.to_string());
                return (LineOf::Agent { first }, out);
            }
            if follows >= echo::PERSON_BELOW {
                let named = super::super::named::named_in(&spoken.text, &agents);
                hushed.extend(named.into_iter().map(|(agent, _)| agent.clone()));
            }
        }
        let over_it = meeting
            .voice
            .spoken
            .back()
            .is_some_and(|s| s.to.is_none() && line.from >= s.from);
        let said = line.to.saturating_sub(line.from) >= TALK_LINE_MS;
        if over_it && said && repeats < echo::PERSON_BELOW {
            meeting.talked_over(now, room, &mut out);
        }
        (LineOf::Person { hushed }, out)
    }
}

impl Meeting {
    /// A person began to talk: the agent stops, and does not go on later.
    fn talked_over(&mut self, now: Now, room: &str, out: &mut Outcome) {
        if let Some(message) = self.voice.speaking.as_ref().map(|s| s.answer.message) {
            self.end_voice(now, (room, message), ("talk", None), out);
        }
    }
}
