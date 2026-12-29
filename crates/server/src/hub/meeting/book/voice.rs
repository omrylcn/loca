//! An agent's answer read aloud in the book: which answer, when it starts, who is talking, and what ends it.
//!
//! MEET-13. A person's Ask or a spoken name opens a question; the agent's
//! first free answer to it waits here for a pause and is then read by every
//! seated page. One question is one speech: a message marked `more` is a part
//! of it, and the question stays open for the next until the answer without
//! the mark. The pages report (their voice began or finished, their
//! person talks); this state decides. All of it is memory of the meeting:
//! it goes with it and with a restart. The clock comes from the hub
//! (`hub/meeting/voice.rs`), every 250 ms. Whose words a line heard
//! meanwhile is: `voice/heard_line.rs`; an answer that was not read in time
//! raises its agent's hand: `voice/hand.rs`.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use protocol::audio::voice::{MAX_VOICE_TEXT, VOICE_LIMIT_MS};
use protocol::audio::{AudioServerFrame, VoiceAnswer, VoiceEnd};
use protocol::{Message, OutboxLine};

use super::super::echo;
use super::{Book, Meeting, Now, Outcome, Refusal, SocketId};

mod hand;
mod heard_line;
use hand::Hands;
#[cfg(test)]
pub(crate) use hand::{HANDS_OF_ONE, LATE_KEPT, WORD_WAIT_MS};
#[cfg(test)]
pub(crate) use heard_line::ECHO_TAIL_MS;
pub(crate) use heard_line::{HeardLine, LineOf};

/// How long an answer to a question, or the next part of one, is still read
/// aloud: from the question, then from the last message that answered it.
pub(crate) const ANSWER_WITHIN_MS: u64 = 120_000;
/// A name said and an Ask by the same person to the same agent this close
/// are one question.
pub(crate) const SAME_QUESTION_MS: u64 = 20_000;
/// How many speeches that have not begun may wait.
pub(crate) const WAITING_MAX: usize = 2;
/// How many parts marked `more` one speech has: with the answer itself, four.
/// One too many stays text, so the answer keeps its place; it is read if it
/// comes within [`ANSWER_WITHIN_MS`] of the last part that was taken.
pub(crate) const MORE_PARTS: usize = 3;
/// How long the parts marked `more` are read, all together: the rest of the
/// thirty seconds is the answer's.
pub(crate) const MORE_LIMIT_MS: u64 = VOICE_LIMIT_MS / 2;
/// A part with less time than this left stays text.
pub(crate) const MIN_PART_MS: u64 = 2_000;
/// How long an answer waits for a pause before its agent raises its hand.
pub(crate) const WAIT_MS: u64 = 30_000;
/// How long nobody may have talked before an answer starts.
pub(crate) const PAUSE_MS: u64 = 1_500;
/// How long an answer waits at least: the pages say meanwhile who talks.
pub(crate) const SETTLE_MS: u64 = 600;
/// How long the pages have to say that their voice began.
pub(crate) const BEGIN_WITHIN_MS: u64 = 5_000;
/// How long a page's word that its person talks holds without another.
pub(crate) const TALK_HELD_MS: u64 = 10_000;
const QUESTIONS_KEPT: usize = 16;
const SPOKEN_KEPT: usize = 16;
/// How long a read answer is remembered for lines the transcriber sends late.
const SPOKEN_KEPT_MS: u64 = 120_000;

/// What a person asked an agent, and the speech that answers it, until its
/// last part is over.
#[derive(Clone, Default)]
struct Question {
    id: u64,
    agent: String,
    /// The asker's principal and display name.
    by: String,
    name: String,
    /// The Ask's message id; an answer to it replies to this.
    ask: Option<u64>,
    /// The agent's name was said: an answer to it is addressed to the asker.
    named: bool,
    at: u64,
    /// When the agent last answered it, at first when it was asked.
    heard: u64,
    /// The parts taken to be read, without their words.
    parts: Vec<VoiceAnswer>,
    /// The answer itself came: no part follows.
    answered: bool,
    /// Its speech was ended before the answer came. The answer is still on
    /// its way and stays text: a question by spoken name is kept to take it,
    /// or it would pass for the answer to the asker's next one.
    over: bool,
    /// How long its parts were read, in milliseconds.
    spent: u64,
}

#[derive(Clone)]
struct Waiting {
    answer: VoiceAnswer,
    question: u64,
    /// Marked `more`: another part follows.
    more: bool,
    /// It goes before the speeches that have not begun: its own has, or it
    /// was given the word.
    ahead: bool,
    since: u64,
    /// When it has waited long enough.
    until: u64,
}

#[derive(Clone)]
struct Speaking {
    answer: VoiceAnswer,
    question: u64,
    since: u64,
    /// How long it may be read.
    limit: u64,
    /// The pages that were sent the words.
    told: BTreeSet<SocketId>,
    /// Those that said anything of it, and those reading it now.
    reported: BTreeSet<SocketId>,
    reading: BTreeSet<SocketId>,
    /// When the first voice began.
    began: Option<u64>,
}

/// An answer that was read, for the lines that may be its echo.
#[derive(Clone)]
struct Spoken {
    message: u64,
    question: u64,
    /// What was read of its speech up to and with this part: a line may
    /// begin in one part and end in the next.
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
    /// The number the last question got.
    asked: u64,
    waiting: VecDeque<Waiting>,
    speaking: Option<Speaking>,
    /// The pages whose person talks, and when each said so last.
    talking: BTreeMap<SocketId, u64>,
    /// The last moment somebody talked or an agent spoke.
    busy_at: Option<u64>,
    spoken: VecDeque<Spoken>,
    hands: Hands,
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
        limit_ms: None,
        ..answer.clone()
    }
}

impl Question {
    /// `message` of `agent` can be an answer to it.
    fn takes(&self, agent: &str, message: &Message) -> bool {
        self.agent == agent
            && !self.answered
            && match message.reply_to {
                Some(to) => self.ask == Some(to),
                None => self.named && message.target.as_deref() == Some(&self.name),
            }
    }
}

impl Voice {
    fn idle(&self) -> bool {
        self.speaking.is_none()
            && self.waiting.is_empty()
            && self.working().is_empty()
            && self.hands.none_up()
    }

    /// Nothing is asked either: the clock has nothing to end or to forget.
    fn unused(&self) -> bool {
        self.idle() && self.questions.is_empty() && self.hands.none_late()
    }

    /// The speeches between two parts, each by its last part: the agent said
    /// that more follows, and nothing of it is read or waits.
    fn working(&self) -> Vec<VoiceAnswer> {
        let open = self.questions.iter().filter(|q| !q.over).filter(|q| {
            let speaks = self.speaking.as_ref().is_some_and(|s| s.question == q.id);
            !q.answered && !speaks && !self.waiting.iter().any(|w| w.question == q.id)
        });
        open.filter_map(|q| q.parts.last().cloned()).collect()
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
            working: self.working(),
            hands: self.hands.shown(),
            ended,
        }
    }

    /// The place of the question `message` answers: the oldest it can be
    /// for, also one whose speech is over.
    fn question_of(&self, agent: &str, message: &Message) -> Option<usize> {
        self.questions.iter().position(|q| q.takes(agent, message))
    }

    fn ask(&mut self, question: Question) {
        let same = self.questions.iter_mut().find(|q| {
            q.agent == question.agent
                && q.by == question.by
                && !q.over
                && q.parts.is_empty()
                && question.at.saturating_sub(q.at) < SAME_QUESTION_MS
                && (q.ask.is_none() || question.ask.is_none())
        });
        if let Some(q) = same {
            q.ask = q.ask.or(question.ask);
            q.named |= question.named;
            return;
        }
        if self.questions.len() >= QUESTIONS_KEPT {
            // The oldest nothing was read of, else the oldest that is open.
            let first = |at: &usize| {
                (
                    self.questions[*at].over,
                    !self.questions[*at].parts.is_empty(),
                )
            };
            let oldest = (0..self.questions.len()).min_by_key(first);
            self.questions.remove(oldest.unwrap_or(0));
        }
        self.asked += 1;
        self.questions.push_back(Question {
            id: self.asked,
            heard: question.at,
            ..question
        });
    }

    /// A part waits behind its own speech's and, where it goes ahead, before
    /// the answers whose speech has not begun.
    fn wait(&mut self, part: Waiting) {
        let own = |w: &Waiting| w.question == part.question;
        let behind = self.waiting.iter().rposition(own).map_or(0, |at| at + 1);
        let before = self.waiting.iter().position(|w| part.ahead && !w.ahead);
        let at = before.unwrap_or(self.waiting.len()).max(behind);
        self.waiting.insert(at, part);
    }

    /// How long `part` may be read: what its speech has left.
    fn left(&self, part: &Waiting) -> u64 {
        let question = self.questions.iter().find(|q| q.id == part.question);
        let most = match part.more {
            true => MORE_LIMIT_MS,
            false => VOICE_LIMIT_MS,
        };
        most.saturating_sub(question.map_or(0, |q| q.spent))
    }

    /// The pages said enough: nobody reads it any more, and nobody will.
    fn over(&self, now: u64) -> Option<&'static str> {
        let speaking = self.speaking.as_ref()?;
        let since = now.saturating_sub(speaking.since);
        if since >= speaking.limit {
            return Some("limit");
        }
        let waited = since >= BEGIN_WITHIN_MS || speaking.told.is_subset(&speaking.reported);
        (speaking.reading.is_empty() && waited).then_some(if speaking.began.is_some() {
            "read"
        } else {
            "unread"
        })
    }

    /// The answer `message` is taken from wherever it is; its speech goes on
    /// where more of it follows or waits.
    fn take(&mut self, now: Now, message: u64, why: &str) -> Option<VoiceAnswer> {
        let waiting = self
            .waiting
            .iter()
            .position(|w| w.answer.message == message);
        let answer = match waiting.and_then(|at| self.waiting.remove(at)) {
            Some(waiting) => waiting.answer,
            None => {
                let theirs = |s: &mut Speaking| s.answer.message == message;
                let speaking = self.speaking.take_if(theirs)?;
                self.was_read(now, &speaking, why);
                speaking.answer
            }
        };
        self.settle();
        Some(answer)
    }

    /// The whole speech the answer `message` is a part of is over: what is
    /// read of it, what waits and what would follow.
    fn take_speech(&mut self, now: Now, message: u64, why: &str) -> Option<VoiceAnswer> {
        let speaking = self.speaking.iter().map(|s| (&s.answer, s.question));
        let waiting = self.waiting.iter().map(|w| (&w.answer, w.question));
        let parts = self.questions.iter().filter(|q| !q.over);
        let parts = parts.flat_map(|q| q.parts.iter().map(|part| (part, q.id)));
        let mut all = speaking.chain(waiting).chain(parts);
        let (answer, id) = all.find(|(answer, _)| answer.message == message)?;
        let answer = answer.clone();
        self.close(now, id);
        let Some(speaking) = self.speaking.take_if(|s| s.question == id) else {
            return Some(answer);
        };
        self.was_read(now, &speaking, why);
        Some(speaking.answer)
    }

    /// Nothing more is read of the speech that answers question `id`. What
    /// answers an Ask replies to it, and needs no question kept.
    fn close(&mut self, now: Now, id: u64) {
        self.waiting.retain(|w| w.question != id);
        self.questions
            .retain(|q| q.id != id || (q.named && !q.answered));
        if let Some(question) = self.questions.iter_mut().find(|q| q.id == id) {
            question.over = true;
            question.heard = now.mono;
        }
    }

    /// The ended speeches whose asker said the agent's name again since:
    /// while that question is open, the old answer could pass for its own.
    fn mistakable(&self) -> Vec<u64> {
        let again = |old: &Question| {
            self.questions.iter().any(|q| {
                q.named && !q.over && !q.answered && q.agent == old.agent && q.by == old.by
            })
        };
        let ended = self.questions.iter().filter(|q| q.over && again(q));
        ended.map(|q| q.id).collect()
    }

    /// `speaking` was read, and is over.
    fn was_read(&mut self, now: Now, speaking: &Speaking, why: &str) {
        let message = speaking.answer.message;
        self.busy_at = Some(now.mono);
        if why == "unread" {
            self.spoken.retain(|spoken| spoken.message != message);
        }
        for spoken in self.spoken.iter_mut().filter(|s| s.message == message) {
            spoken.to = Some(now.wall);
        }
        let question = self
            .questions
            .iter_mut()
            .find(|q| q.id == speaking.question);
        if let Some((question, began)) = question.zip(speaking.began) {
            question.spent += now.mono.saturating_sub(began);
        }
    }

    /// The answer `message` waited too long: its agent raises its hand,
    /// unless it is a part and more follows.
    fn found_no_pause(&mut self, message: u64) {
        let waiting = self.waiting.iter().filter(|w| !w.more);
        let answer = waiting.map(|w| &w.answer).find(|a| a.message == message);
        if let Some(answer) = answer.cloned() {
            self.hands.raise(answer);
        }
    }

    /// The questions whose answer is over, all of it, are forgotten.
    fn settle(&mut self) {
        let (speaking, waiting) = (&self.speaking, &self.waiting);
        self.questions.retain(|q| {
            !q.answered
                || speaking.iter().any(|s| s.question == q.id)
                || waiting.iter().any(|w| w.question == q.id)
        });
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
        let Some(part) = self.waiting.pop_front() else {
            return false;
        };
        let limit = self.left(&part);
        let Waiting {
            mut answer,
            question,
            ..
        } = part;
        answer.limit_ms = (limit < VOICE_LIMIT_MS).then_some(limit);
        let mut text = answer.text.clone().unwrap_or_default();
        let mut words = echo::spoken_words(&text);
        let before = self.spoken.iter().rev().find(|s| s.question == question);
        if let Some(before) = before {
            text = format!("{}\n{text}", before.text);
            words = [before.words.clone(), words].concat();
        }
        if self.spoken.len() >= SPOKEN_KEPT {
            self.spoken.pop_front();
        }
        self.spoken.push_back(Spoken {
            message: answer.message,
            question,
            words,
            text,
            from: now.wall,
            to: None,
            told: BTreeSet::new(),
        });
        self.speaking = Some(Speaking {
            answer,
            question,
            since: now.mono,
            limit,
            told: here.into_iter().collect(),
            reported: BTreeSet::new(),
            reading: BTreeSet::new(),
            began: None,
        });
        true
    }
}

impl Meeting {
    /// What a page that joins or comes back hears of the voice; `None`
    /// while no agent speaks, waits to, has more to say or raised its hand.
    pub(super) fn voice_frame(&self, room: &str) -> Option<AudioServerFrame> {
        (!self.voice.idle()).then(|| self.voice.frame(room, false, None))
    }

    fn tell_voice(&self, room: &str, words: bool, ended: Option<VoiceEnd>, out: &mut Outcome) {
        for socket in self.here_sockets() {
            out.send(socket, self.voice.frame(room, words, ended.clone()));
        }
    }

    /// The answer `message` is no longer read nor waits, for everyone. A
    /// Stop, a person who talks and an agent that goes end its whole speech.
    fn end_voice(
        &mut self,
        now: Now,
        (room, message): (&str, u64),
        (why, by): (&'static str, Option<String>),
        out: &mut Outcome,
    ) {
        let taken = match why {
            "stopped" | "talk" | "left" => self.voice.take_speech(now, message, why),
            _ => self.voice.take(now, message, why),
        };
        let Some(answer) = taken else {
            return;
        };
        let ended = VoiceEnd {
            agent: answer.agent,
            name: answer.name,
            // What was read, also where Stop was pressed on a part before it.
            message: answer.message,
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
            let late = now.mono >= w.until;
            let why = match gone(&w.answer) {
                true => "left",
                false if self.voice.left(w) < MIN_PART_MS => "limit",
                false => late.then_some("unread")?,
            };
            Some((w.answer.message, why))
        });
        speaking.chain(waiting).collect()
    }

    /// `message` of the agent `(principal, name)`: where it answers an open
    /// question it waits to be read, or ends the speech.
    fn voice_answer(
        &mut self,
        now: Now,
        room: &str,
        (agent, name): (&str, String),
        message: &Message,
        out: &mut Outcome,
    ) {
        let Some(at) = self.voice.question_of(agent, message) else {
            if self.voice.hands.answered((agent, name), message) {
                self.tell_voice(room, false, None, out);
            }
            return;
        };
        let wordless = message.text.trim().is_empty();
        let question = &self.voice.questions[at];
        if question.named && !wordless {
            self.voice.hands.named_again(agent, &question.by);
        }
        if self.voice.questions[at].over {
            if message.more {
                self.voice.questions[at].heard = now.mono;
            } else if !wordless {
                self.voice.questions.remove(at);
            }
            return;
        }
        let begun = !self.voice.questions[at].parts.is_empty();
        if wordless || message.checked.checked_by.is_some() {
            if !wordless {
                let question = &mut self.voice.questions[at];
                question.answered = !message.more;
                let id = question.id;
                self.voice.close(now, id);
            } else if begun && !message.more {
                self.voice.questions[at].answered = true;
                self.voice.settle();
            }
            if begun {
                self.tell_voice(room, false, None, out);
            }
            return;
        }
        let waiting = self.voice.waiting.iter().filter(|w| !w.ahead).count();
        let question = &mut self.voice.questions[at];
        if message.more && question.parts.len() >= MORE_PARTS {
            return;
        }
        let answer = VoiceAnswer {
            agent: agent.to_string(),
            name,
            message: message.id,
            text: Some(bounded(&message.text)),
            limit_ms: None,
        };
        if !begun && waiting >= WAITING_MAX {
            // A part leaves its question open: the answer may still be read.
            if message.more {
                return;
            }
            self.voice.questions.remove(at);
            let ended = VoiceEnd {
                agent: answer.agent.clone(),
                name: answer.name.clone(),
                message: answer.message,
                why: "unread",
                by: None,
            };
            self.voice.hands.raise(answer);
            self.tell_voice(room, false, Some(ended), out);
            return;
        }
        // Only what is taken keeps the question open: one too many does not.
        question.heard = now.mono;
        question.parts.push(without_text(&answer));
        question.answered = !message.more;
        let question = question.id;
        self.voice.wait(Waiting {
            answer,
            question,
            more: message.more,
            ahead: begun,
            since: now.mono,
            until: now.mono + WAIT_MS,
        });
        self.tell_voice(room, false, None, out);
    }

    fn voice_tick(&mut self, now: Now, room: &str, allowed: bool, out: &mut Outcome) {
        self.forget_talkers(now);
        for (message, why) in self.voices_to_end(now, allowed) {
            if why == "unread" {
                self.voice.found_no_pause(message);
            }
            self.end_voice(now, (room, message), (why, None), out);
        }
        let (voice, agents) = (&mut self.voice, &self.agents);
        let (worked, mistakable) = (voice.working(), voice.mistakable());
        let late = |q: &Question| now.mono.saturating_sub(q.heard) >= ANSWER_WITHIN_MS;
        for question in voice.questions.iter().filter(|q| late(q)) {
            voice.hands.keep_late(question);
        }
        voice.questions.retain(|q| {
            let kept = !late(q) || mistakable.contains(&q.id);
            allowed && kept && agents.name_of(&q.agent).is_some()
        });
        let name_of = |agent: &str| agents.name_of(agent).filter(|_| allowed);
        let hands = voice.hands.follow(name_of);
        if hands || voice.working() != worked {
            self.tell_voice(room, false, None, out);
        }
        self.voice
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
    /// agent's first answer to one waits to be read, and so does each part
    /// marked `more` before it. A message let out of the Outbox ends the
    /// speech and stays text (MEET-13); one with no words leaves a question
    /// open, and ends a speech that has begun unless more follows.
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
                    at: now.mono,
                    ..Question::default()
                });
            }
            return out;
        }
        let Some(name) = meeting.agents.name_of(writer).map(str::to_string) else {
            return out;
        };
        meeting.voice_answer(now, room, (writer, name), message, &mut out);
        out
    }

    /// A message of an agent of `room` waits in the Outbox: where it is the
    /// next part or the answer of a speech that has begun, the speech is
    /// over. `line` says whom it is of and which message it replies to; one
    /// that replies to none is taken for the answer to a spoken name.
    pub(crate) fn voice_held(&mut self, now: Now, room: &str, line: &OutboxLine) -> Outcome {
        let mut out = Outcome::default();
        let Some(meeting) = self.meetings.get_mut(room) else {
            return out;
        };
        let agents = &meeting.agents;
        let held = meeting.voice.questions.iter().find(|q| {
            agents.name_of(&q.agent) == Some(line.agent.as_str())
                && !(q.over || q.answered || q.parts.is_empty())
                && line.reply_to.map_or(q.named, |to| q.ask == Some(to))
        });
        if let Some(id) = held.map(|q| q.id) {
            meeting.voice.close(now, id);
            meeting.tell_voice(room, false, None, &mut out);
        }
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
                named: true,
                at: now.mono,
                ..Question::default()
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
            speaking.began.get_or_insert(now.mono);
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

    /// Anyone seated stops an answer, read or waiting, for everyone, or
    /// lowers the hand raised for it.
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
        if let Some(answer) = meeting.voice.hands.lower(message) {
            let ended = VoiceEnd {
                agent: answer.agent,
                name: answer.name,
                message,
                why: "lowered",
                by: Some(by),
            };
            meeting.tell_voice(room, false, Some(ended), &mut out);
            return Ok(out);
        }
        meeting.end_voice(now, (room, message), ("stopped", Some(by)), &mut out);
        Ok(out)
    }

    /// Every 250 ms: ends what is over, starts what may start. `allowed`:
    /// the loca has Meeting on.
    pub(crate) fn voice_tick(&mut self, now: Now, allowed: impl Fn(&str) -> bool) -> Outcome {
        let mut out = Outcome::default();
        for (room, meeting) in &mut self.meetings {
            let allowed = meeting.voice.unused() || allowed(room);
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
}

impl Meeting {
    /// A person began to talk: the agent stops, and does not go on later.
    fn talked_over(&mut self, now: Now, room: &str, out: &mut Outcome) {
        if let Some(message) = self.voice.speaking.as_ref().map(|s| s.answer.message) {
            self.end_voice(now, (room, message), ("talk", None), out);
        }
    }
}
