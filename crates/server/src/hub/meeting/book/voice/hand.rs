//! An agent's raised hand: an answer that was not read in time, until somebody gives it the word or lowers it.
//!
//! MEET-13. A hand rises for the answer to a question asked in this meeting
//! and for nothing else: one that came too late, that found no pause, or
//! that was one too many in line. Anyone seated gives it the word, and it is
//! read as any answer is, or lowers it; it is the loca's message either way.
//! Nobody is woken for it.
use std::collections::VecDeque;

use protocol::audio::voice::VOICE_LIMIT_MS;
use protocol::audio::{VoiceAnswer, VoiceHand};
use protocol::Message;

use super::super::super::{echo, stage};
use super::super::{Book, Now, Outcome, Refusal, SocketId};
use super::{bounded, Question, Waiting, WAIT_MS};

/// How many hands of one agent stand; the oldest goes.
pub(crate) const HANDS_OF_ONE: usize = 3;
/// How many questions past their time are kept for their answer.
pub(crate) const LATE_KEPT: usize = 16;
/// The most characters of an answer a hand shows.
pub(crate) const TOPIC_MAX: usize = 80;
/// How long an answer that was given the word waits for a pause before its
/// hand goes up again: another agent may just have begun its thirty seconds.
pub(crate) const WORD_WAIT_MS: u64 = VOICE_LIMIT_MS + WAIT_MS;

#[derive(Clone)]
struct Hand {
    answer: VoiceAnswer,
    topic: String,
}

/// The hands of a meeting's agents, in the order they were raised.
#[derive(Clone, Default)]
pub(super) struct Hands {
    up: Vec<Hand>,
    /// The questions whose time went by: their answer raises a hand.
    late: VecDeque<Question>,
}

impl Hands {
    pub(super) fn none_up(&self) -> bool {
        self.up.is_empty()
    }

    pub(super) fn none_late(&self) -> bool {
        self.late.is_empty()
    }

    pub(super) fn shown(&self) -> Vec<VoiceHand> {
        let hand = |hand: &Hand| VoiceHand {
            agent: hand.answer.agent.clone(),
            name: hand.answer.name.clone(),
            message: hand.answer.message,
            topic: hand.topic.clone(),
        };
        self.up.iter().map(hand).collect()
    }

    /// The time of `question` went by. One by a spoken name is kept only
    /// where its agent began to answer: a name is often only mentioned, and
    /// the agent's next message to that person would pass for the answer.
    pub(super) fn keep_late(&mut self, question: &Question) {
        let named = question.named && !question.parts.is_empty();
        if question.over || question.answered || !(named || question.ask.is_some()) {
            return;
        }
        if self.late.len() >= LATE_KEPT {
            self.late.pop_front();
        }
        self.late.push_back(Question {
            named,
            ..question.clone()
        });
    }

    /// `agent` says something to `by` for a later question by name, or a part
    /// of its answer: what `by` asked by name before is not waited for any
    /// more, or the next message to them would pass for its answer.
    pub(super) fn named_again(&mut self, agent: &str, by: &str) {
        self.late.retain_mut(|q| {
            q.named &= q.agent != agent || q.by != by;
            q.named || q.ask.is_some()
        });
    }

    /// `message` of the agent `(principal, name)`, which answers no open
    /// question: true where it raises a hand. A part marked `more` raises
    /// none; what an Outbox model let out is the answer, and stays text.
    pub(super) fn answered(&mut self, (agent, name): (&str, String), message: &Message) -> bool {
        let Some(at) = self.late.iter().position(|q| q.takes(agent, message)) else {
            return false;
        };
        let wordless = message.text.trim().is_empty();
        if message.more || (wordless && self.late[at].parts.is_empty()) {
            return false;
        }
        self.late.remove(at);
        if wordless || message.checked.checked_by.is_some() {
            return false;
        }
        self.raise(VoiceAnswer {
            agent: agent.to_string(),
            name,
            message: message.id,
            text: Some(bounded(&message.text)),
            limit_ms: None,
        })
    }

    /// The hand goes up for `answer`, which has its words; false where there
    /// is nothing in them to read, as in one that is only code.
    pub(super) fn raise(&mut self, answer: VoiceAnswer) -> bool {
        let topic = topic(answer.text.as_deref().unwrap_or_default());
        if topic.is_empty() {
            return false;
        }
        let theirs = |(at, hand): (usize, &Hand)| (hand.answer.agent == answer.agent).then_some(at);
        let theirs: Vec<usize> = self.up.iter().enumerate().filter_map(theirs).collect();
        if theirs.len() >= HANDS_OF_ONE {
            self.up.remove(theirs[0]);
        }
        self.up.push(Hand { answer, topic });
        true
    }

    /// The hand for `message` goes down; its answer.
    pub(super) fn lower(&mut self, message: u64) -> Option<VoiceAnswer> {
        let at = self.up.iter().position(|h| h.answer.message == message)?;
        Some(self.up.remove(at).answer)
    }

    /// The hands and questions of agents who are not here any more go, and a
    /// renamed one's hand follows it. True where a hand changed.
    pub(super) fn follow<'a>(&mut self, name_of: impl Fn(&str) -> Option<&'a str>) -> bool {
        self.late.retain(|q| name_of(&q.agent).is_some());
        let mut changed = false;
        self.up.retain_mut(|hand| {
            let name = name_of(&hand.answer.agent);
            changed |= name != Some(hand.answer.name.as_str());
            hand.answer.name = name.unwrap_or_default().to_string();
            name.is_some()
        });
        changed
    }
}

impl Book {
    /// Anyone seated gives the word to the agent whose hand is up for
    /// `message`: it is read at the next pause, before the answers whose
    /// speech has not begun. A hand that is down already changes nothing.
    pub(crate) fn voice_word(
        &mut self,
        now: Now,
        socket: SocketId,
        (room, message): (&str, u64),
    ) -> Result<Outcome, Refusal> {
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let mut out = Outcome::default();
        if let Some(answer) = meeting.voice.hands.lower(message) {
            meeting.voice.asked += 1;
            let question = meeting.voice.asked;
            meeting.voice.wait(Waiting {
                answer,
                question,
                more: false,
                ahead: true,
                since: now.mono,
                until: now.mono + WORD_WAIT_MS,
            });
            meeting.tell_voice(room, false, None, &mut out);
        }
        Ok(out)
    }
}

/// What an answer is about, for its hand: its first line that would be read
/// aloud and has a word in it, without its Markdown, whom it addresses and
/// characters nobody sees; cut at [`TOPIC_MAX`]. Empty where there is none.
fn topic(text: &str) -> String {
    let line = echo::read_lines(text)
        .map(said)
        .find(|line| line.chars().any(char::is_alphanumeric))
        .unwrap_or_default();
    if line.chars().count() <= TOPIC_MAX {
        return line;
    }
    let cut: String = line.chars().take(TOPIC_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

fn said(line: &str) -> String {
    let line = stage::without_hidden(line);
    let marks = ["- ", "* ", "+ ", "# ", "## ", "### ", "#### "];
    let bare = marks.iter().find_map(|mark| line.strip_prefix(mark));
    let line = unlinked(bare.unwrap_or(&line));
    let line = line.replace("**", "").replace("__", "").replace('`', "");
    line.split_whitespace()
        .skip_while(|word| word.starts_with('@'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `[words](address)` as its words.
fn unlinked(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some((before, link)) = rest.split_once("](") {
        let parts = before.rsplit_once('[').zip(link.split_once(')'));
        let Some(((lead, words), (_, after))) = parts else {
            break;
        };
        out.push_str(lead);
        out.push_str(words);
        rest = after;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_says_what_its_answer_is_about() {
        for (text, shown) in [
            ("@ada, the build is green.", "the build is green."),
            ("## Tests\n\n214 passed", "Tests"),
            ("```\ncargo test\n```\n> how is it?\n- **Green**, see [the run](https://x.example/1) of `main`", "Green, see the run of main"),
            ("@ada @kerem\nIt is done", "It is done"),
            ("a[0] is [open](and never closed", "a[0] is [open](and never closed"),
            ("[x] done, see [it](https://x.example)", "[x] done, see it"),
            ("-5 degrees\tin the rack", "-5 degrees in the rack"),
            ("safe\u{202E}txt.exe\u{200B} is ready", "safetxt.exe is ready"),
            ("```\nonly code\n```", ""),
            ("🎉", ""),
        ] {
            assert_eq!(topic(text), shown, "{text}");
        }
        let long = topic(&"ağaç ".repeat(40));
        assert_eq!(long.chars().count(), TOPIC_MAX);
        assert!(long.ends_with('…'), "{long}");
    }
}
