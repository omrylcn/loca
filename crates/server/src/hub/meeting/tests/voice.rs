//! An agent's answer read aloud (MEET-13): which message is read, when it starts, everything that ends it, and whose words a line is.
use protocol::audio::voice::{MAX_VOICE_TEXT, VOICE_LIMIT_MS};
use protocol::audio::AudioServerFrame;
use protocol::Message;

use super::super::book::agents::AgentIn;
use super::super::book::voice::{
    HeardLine, LineOf, ANSWER_WITHIN_MS, BEGIN_WITHIN_MS, ECHO_TAIL_MS, PAUSE_MS, SAME_QUESTION_MS,
    SETTLE_MS, TALK_HELD_MS, WAITING_MAX, WAIT_MS,
};
use super::super::book::Book;
use super::super::types::{Outcome, Refusal, SocketId};
use super::screen::{meeting, page};
use super::{at, frames_to, T0};

mod hand;
mod parts;

const BOT: &str = "bot-a";
const OTHER: &str = "bot-b";
const WORDS: &str = "The build is green and Kerem can merge it today.";

/// `ada` (socket 1) and `deniz` (socket 2) in a meeting with two agents.
struct Desk {
    book: Book,
    /// Milliseconds since the meeting started.
    t: u64,
    /// What socket 1 heard last: speaking, waiting, ended.
    heard: Option<State>,
    /// The words any starting frame carried to socket 1.
    words: Vec<Option<String>>,
    /// How long each of them may be read, where that is not thirty seconds.
    limits: Vec<Option<u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct State {
    speaking: Option<u64>,
    waiting: Vec<u64>,
    /// The last part of each speech between two of its parts.
    working: Vec<u64>,
    /// The answers whose agent raised its hand.
    hands: Vec<u64>,
    ended: Option<(u64, &'static str, Option<String>)>,
}

fn state(frame: &AudioServerFrame) -> Option<State> {
    match frame {
        AudioServerFrame::MeetingVoice {
            speaking,
            waiting,
            working,
            hands,
            ended,
            ..
        } => Some(State {
            speaking: speaking.as_ref().map(|s| s.message),
            waiting: waiting.iter().map(|w| w.message).collect(),
            working: working.iter().map(|w| w.message).collect(),
            hands: hands.iter().map(|h| h.message).collect(),
            ended: ended.as_ref().map(|e| (e.message, e.why, e.by.clone())),
        }),
        _ => None,
    }
}

fn voices(out: &Outcome, socket: SocketId) -> Vec<AudioServerFrame> {
    let mut frames = frames_to(out, socket, &[]);
    frames.retain(|frame| state(frame).is_some());
    frames
}

fn message(id: u64, from: &str, target: Option<&str>, text: &str) -> Message {
    let mut message: Message = serde_json::from_value(serde_json::json!({
        "id": id, "room": "desk", "sender": from, "sender_type": "agent",
        "target": target, "text": text, "ts": T0,
    }))
    .expect("a message");
    message.sender_principal = Some(from.into());
    message
}

fn replying(to: u64, id: u64, from: &str, text: &str) -> Message {
    Message {
        reply_to: Some(to),
        ..message(id, from, Some("ada"), text)
    }
}

impl Desk {
    fn new() -> Self {
        let mut book = meeting(&["ada", "deniz"]);
        for name in [BOT, OTHER] {
            let agent = AgentIn {
                principal: name,
                name,
                added_by: "ada",
            };
            book.add_agent("desk", agent).expect("an agent comes in");
        }
        Self {
            book,
            t: 0,
            heard: None,
            words: Vec::new(),
            limits: Vec::new(),
        }
    }

    fn now(&self) -> super::super::types::Now {
        at(T0 + self.t)
    }

    fn take(&mut self, out: Outcome) {
        for frame in voices(&out, 1) {
            self.heard = state(&frame);
            if let AudioServerFrame::MeetingVoice {
                speaking: Some(answer),
                ..
            } = frame
            {
                if answer.text.is_some() {
                    self.limits.push(answer.limit_ms);
                }
                self.words.push(answer.text);
            }
        }
        // Everyone seated hears the same.
        assert_eq!(voices(&out, 1).len(), voices(&out, 2).len());
    }

    fn says(&mut self, message: Message) {
        let out = self.book.voice_message(self.now(), "desk", &message);
        self.take(out);
    }

    /// `ada` asks `agent` with message `id`.
    fn asks(&mut self, id: u64, agent: &str) {
        self.says(Message {
            meeting: Some(T0),
            ..message(id, "ada", Some(agent), "how is it?")
        });
    }

    fn named(&mut self, agent: &str) {
        let now = self.now();
        self.book
            .voice_named(now, ("desk", T0), agent, ("ada", "ada"));
    }

    fn pass(&mut self, ms: u64) {
        let until = self.t + ms;
        while self.t < until {
            self.t = until.min(self.t + 250);
            let out = self.book.voice_tick(self.now(), |_| true);
            self.take(out);
        }
    }

    fn page(&mut self, socket: SocketId, message: u64, on: bool) {
        let out = self
            .book
            .voice_heard(self.now(), socket, ("desk", message), on)
            .expect("seated");
        self.take(out);
    }

    fn talks(&mut self, socket: SocketId, on: bool) {
        let out = self
            .book
            .voice_talk(self.now(), socket, "desk", on)
            .expect("seated");
        self.take(out);
    }

    /// Message 11 of [`BOT`] is being read by both pages.
    fn speaking() -> Self {
        let mut desk = Desk::new();
        desk.asks(10, BOT);
        desk.says(replying(10, 11, BOT, WORDS));
        desk.pass(SETTLE_MS + 250);
        desk.page(1, 11, true);
        desk.page(2, 11, true);
        assert_eq!(desk.state().speaking, Some(11));
        desk
    }

    fn state(&self) -> State {
        self.heard.clone().unwrap_or_default()
    }

    fn ended(&self) -> Option<(u64, &'static str)> {
        self.state().ended.map(|(message, why, _)| (message, why))
    }

    fn line(&mut self, who: &str, text: &str, from: u64, to: u64) -> LineOf {
        let line = HeardLine {
            principal: who,
            text,
            from: T0 + from,
            to: T0 + to,
        };
        let (whose, out) = self.book.voice_line(self.now(), "desk", line);
        self.take(out);
        whose
    }
}

fn own() -> LineOf {
    LineOf::Person { hushed: Vec::new() }
}

#[test]
fn an_answer_to_an_ask_waits_a_moment_and_is_read_by_every_page() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    assert_eq!(desk.heard, None);
    desk.says(replying(10, 11, BOT, WORDS));
    assert_eq!(desk.state().waiting, [11]);
    desk.pass(SETTLE_MS + 250);
    assert_eq!(desk.state().speaking, Some(11));
    // The words once, in the frame that starts it.
    assert_eq!(desk.words, [Some(WORDS.to_string())]);
    desk.page(1, 11, true);
    desk.page(2, 11, true);
    desk.pass(8_000);
    desk.page(1, 11, false);
    assert_eq!(desk.state().speaking, Some(11));
    desk.page(2, 11, false);
    assert_eq!(desk.state(), ended(11, "read", None));
    assert_eq!(desk.words.len(), 1);
}

fn ended(message: u64, why: &'static str, by: Option<&str>) -> State {
    State {
        ended: Some((message, why, by.map(Into::into))),
        ..State::default()
    }
}

#[test]
fn only_the_agents_own_first_free_answer_to_a_question_is_read() {
    let silent = |what: &str, act: &dyn Fn(&mut Desk)| {
        let mut desk = Desk::new();
        act(&mut desk);
        desk.pass(3_000);
        assert_eq!(desk.heard, None, "{what}");
    };
    silent("nothing was asked", &|d| {
        d.says(message(11, BOT, Some("ada"), WORDS))
    });
    silent("a chat mention, no mark", &|d| {
        d.says(message(10, "ada", Some(BOT), "how is it?"));
        d.says(replying(10, 11, BOT, WORDS));
    });
    silent("a summary", &|d| {
        d.says(Message {
            meeting: Some(T0),
            summarize: true,
            ..message(10, "ada", Some(BOT), "sum it up")
        });
        d.says(replying(10, 11, BOT, WORDS));
    });
    silent("another meeting's mark", &|d| {
        d.says(Message {
            meeting: Some(T0 - 1),
            ..message(10, "ada", Some(BOT), "how is it?")
        });
        d.says(replying(10, 11, BOT, WORDS));
    });
    silent("another agent answers", &|d| {
        d.asks(10, BOT);
        d.says(replying(10, 11, OTHER, WORDS));
    });
    silent("a person answers under the agent's name", &|d| {
        d.asks(10, BOT);
        let mut fake = replying(10, 11, "deniz", WORDS);
        fake.sender = BOT.into();
        d.says(fake);
    });
    silent("an answer to another message", &|d| {
        d.asks(10, BOT);
        d.says(replying(9, 11, BOT, WORDS));
    });
    silent("let out of the Outbox, and the next one too", &|d| {
        d.asks(10, BOT);
        let mut held = replying(10, 11, BOT, WORDS);
        held.checked.checked_by = Some("deniz".into());
        d.says(held);
        d.says(replying(10, 12, BOT, WORDS));
    });
    silent("a name answered to somebody else", &|d| {
        d.named(BOT);
        d.says(message(11, BOT, Some("deniz"), WORDS));
        d.says(message(12, BOT, None, WORDS));
    });
    silent("no words", &|d| {
        d.asks(10, BOT);
        d.says(replying(10, 11, BOT, " \n"));
    });
    // An answer with no words (a file) leaves the question to the next.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, ""));
    desk.says(replying(10, 12, BOT, WORDS));
    assert_eq!(desk.state().waiting, [12]);
    // A second answer to the same question is text.
    desk.says(replying(10, 13, BOT, WORDS));
    assert_eq!(desk.state().waiting, [12]);
}

#[test]
fn a_spoken_name_and_an_ask_are_one_question() {
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.says(message(11, BOT, Some("ada"), WORDS));
    assert_eq!(desk.state().waiting, [11]);

    // The Ask typed right after the name: the agent woke twice, one answer.
    for first_is_the_name in [true, false] {
        let mut desk = Desk::new();
        if first_is_the_name {
            desk.named(BOT);
            desk.asks(10, BOT);
        } else {
            desk.asks(10, BOT);
            desk.named(BOT);
            desk.named(BOT);
        }
        desk.says(message(11, BOT, Some("ada"), WORDS));
        desk.says(replying(10, 12, BOT, WORDS));
        assert_eq!(desk.state().waiting, [11]);
    }

    // Two Asks are two questions, and so is a name said much later.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.asks(20, BOT);
    desk.says(replying(20, 21, BOT, WORDS));
    desk.says(replying(10, 11, BOT, WORDS));
    assert_eq!(desk.state().waiting, [21, 11]);
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.pass(SAME_QUESTION_MS);
    desk.named(BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.says(message(12, BOT, Some("ada"), WORDS));
    assert_eq!(desk.state().waiting, [11, 12]);
}

#[test]
fn two_answers_wait_their_turn_and_a_third_is_not_read() {
    let mut desk = Desk::new();
    for (ask, agent) in [(10, BOT), (20, OTHER), (30, BOT)] {
        desk.asks(ask, agent);
    }
    desk.says(replying(10, 11, BOT, WORDS));
    desk.says(replying(20, 21, OTHER, WORDS));
    desk.says(replying(30, 31, BOT, WORDS));
    assert_eq!(WAITING_MAX, 2);
    assert_eq!(desk.state().waiting, [11, 21]);
    assert_eq!(desk.ended(), Some((31, "unread")));
    desk.pass(SETTLE_MS + 250);
    assert_eq!(desk.state().speaking, Some(11));
    assert_eq!(desk.state().waiting, [21]);
    for socket in [1, 2] {
        desk.page(socket, 11, true);
        desk.page(socket, 11, false);
    }
    assert_eq!(desk.ended(), Some((11, "read")));
    // A breath between two agents.
    desk.pass(PAUSE_MS - 250);
    assert_eq!(desk.state().speaking, None);
    desk.pass(250);
    assert_eq!(desk.state().speaking, Some(21));
}

#[test]
fn an_answer_waits_for_a_pause_and_not_for_ever() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.talks(2, true);
    desk.pass(5_000);
    assert_eq!(desk.state().waiting, [11]);
    desk.talks(2, false);
    desk.pass(PAUSE_MS - 250);
    assert_eq!(desk.state().speaking, None);
    desk.pass(250);
    assert_eq!(desk.state().speaking, Some(11));

    // Someone who never stops: it is not read, and the agent raises its hand.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    for _ in 0..6 {
        desk.talks(2, true);
        desk.pass(WAIT_MS / 6);
    }
    let unread = ended(11, "unread", None);
    let hands = vec![11];
    assert_eq!(desk.state(), State { hands, ..unread });

    // A page that said its person talks and no more is not believed for long.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.talks(2, true);
    desk.pass(TALK_HELD_MS + PAUSE_MS + 250);
    assert_eq!(desk.state().speaking, Some(11));
}

#[test]
fn a_talker_who_is_muted_or_gone_holds_nothing_up() {
    let mut desk = Desk::speaking();
    desk.book.mute(2, "desk", true).expect("muted");
    desk.talks(2, true);
    assert_eq!(desk.state().speaking, Some(11));

    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.talks(2, true);
    let _ = desk.book.socket_lost(desk.now(), 2);
    let out = {
        desk.t += 250;
        desk.book.voice_tick(desk.now(), |_| true)
    };
    assert!(voices(&out, 1).is_empty());
    desk.t += PAUSE_MS;
    let out = desk.book.voice_tick(desk.now(), |_| true);
    assert_eq!(
        voices(&out, 1).iter().filter_map(state).next_back(),
        Some(State {
            speaking: Some(11),
            ..State::default()
        })
    );
}

#[test]
fn a_person_who_begins_to_talk_ends_it_and_it_does_not_go_on_later() {
    let mut desk = Desk::speaking();
    desk.talks(2, true);
    assert_eq!(desk.state(), ended(11, "talk", None));
    desk.talks(2, false);
    desk.pass(10_000);
    assert_eq!(desk.state(), ended(11, "talk", None));
}

#[test]
fn anyone_seated_stops_it_for_everyone_also_while_it_waits() {
    let mut desk = Desk::speaking();
    let now = desk.now();
    assert_eq!(
        desk.book.voice_stop(now, 9, ("desk", 11)).err(),
        Some(Refusal::NotSeated)
    );
    assert_eq!(
        desk.book.voice_stop(now, 1, ("hall", 11)).err(),
        Some(Refusal::NotSeated)
    );
    // An answer that is not there: nothing changes.
    let out = desk.book.voice_stop(now, 1, ("desk", 12)).expect("seated");
    assert!(voices(&out, 1).is_empty());
    let out = desk.book.voice_stop(now, 2, ("desk", 11)).expect("seated");
    desk.take(out);
    assert_eq!(desk.state(), ended(11, "stopped", Some("deniz")));
    // Pressed by two at once: the second changes nothing.
    let out = desk.book.voice_stop(now, 1, ("desk", 11)).expect("seated");
    assert!(voices(&out, 1).is_empty());

    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    let out = desk.book.voice_stop(desk.now(), 1, ("desk", 11));
    desk.take(out.expect("seated"));
    assert_eq!(desk.state(), ended(11, "stopped", Some("ada")));
    desk.pass(5_000);
    assert_eq!(desk.state(), ended(11, "stopped", Some("ada")));
}

#[test]
fn an_answer_ends_by_itself_when_nobody_reads_it_or_after_thirty_seconds() {
    // Every page said at once that it cannot.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.pass(SETTLE_MS + 250);
    desk.page(1, 11, false);
    assert_eq!(desk.state().speaking, Some(11));
    desk.page(2, 11, false);
    assert_eq!(desk.state(), ended(11, "unread", None));

    // No page says anything (pages from before this).
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.pass(SETTLE_MS + 250 + BEGIN_WITHIN_MS);
    assert_eq!(desk.state(), ended(11, "unread", None));

    let mut desk = Desk::speaking();
    desk.pass(VOICE_LIMIT_MS);
    assert_eq!(desk.state(), ended(11, "limit", None));
}

#[test]
fn a_reading_page_that_goes_is_not_waited_for() {
    let mut desk = Desk::speaking();
    desk.page(1, 11, false);
    let _ = desk.book.socket_lost(desk.now(), 2);
    desk.t += 250;
    let out = desk.book.voice_tick(desk.now(), |_| true);
    let last = voices(&out, 1).iter().filter_map(state).next_back();
    assert_eq!(last, Some(ended(11, "read", None)));
}

#[test]
fn it_ends_with_its_agent_and_with_the_locas_meeting_switch() {
    let mut desk = Desk::speaking();
    desk.asks(20, BOT);
    desk.says(replying(20, 21, BOT, WORDS));
    let out = desk.book.remove_agent("desk", BOT).expect("taken out");
    assert!(voices(&out, 1).is_empty());
    desk.pass(250);
    assert_eq!(desk.state(), ended(21, "left", None));

    let mut desk = Desk::speaking();
    desk.t += 250;
    let out = desk.book.voice_tick(desk.now(), |_| false);
    desk.take(out);
    assert_eq!(desk.state(), ended(11, "left", None));
}

#[test]
fn a_page_that_joins_meanwhile_hears_who_speaks_and_not_the_words() {
    let mut desk = Desk::speaking();
    let out = desk
        .book
        .join(desk.now(), &page("lale", "c-lale", 3))
        .expect("joins");
    let frames = frames_to(&out, 3, &[]);
    let voice = frames.iter().position(|f| state(f).is_some());
    let roster = frames
        .iter()
        .position(|f| matches!(f, AudioServerFrame::MeetingRoster { .. }));
    assert!(voice.expect("the voice") < roster.expect("a roster"));
    let AudioServerFrame::MeetingVoice {
        speaking: Some(answer),
        ..
    } = &frames[voice.unwrap()]
    else {
        panic!("somebody speaks");
    };
    assert_eq!((answer.message, answer.text.clone()), (11, None));
    // One that missed a frame hears it the same way; one not seated nothing.
    let now = desk.book.voice_now("desk", 1).expect("seated");
    assert_eq!(state(&now).unwrap().speaking, Some(11));
    assert!(desk.book.voice_now("desk", 9).is_none());

    // With no agent speaking, joining says nothing of it.
    let mut quiet = Desk::new();
    let out = quiet
        .book
        .join(quiet.now(), &page("lale", "c-lale", 3))
        .expect("joins");
    assert!(voices(&out, 3).is_empty());
}

#[test]
fn a_long_answer_is_sent_in_part_and_cut_between_characters() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, &format!("a{}", "ş".repeat(5_000))));
    desk.pass(SETTLE_MS + 250);
    let words = desk.words[0].clone().expect("the words");
    assert_eq!(words.len(), MAX_VOICE_TEXT - 1);
    assert!(words.ends_with('ş'));
}

#[test]
fn the_answer_heard_back_is_nobodys_line_and_a_persons_line_is_theirs() {
    let mut desk = Desk::speaking();
    let from = desk.t;
    desk.pass(3_000);
    let echo = "the build is green and kerem can merge";
    assert_eq!(
        desk.line("deniz", echo, from + 200, from + 2_600),
        LineOf::Agent { first: true }
    );
    assert_eq!(
        desk.line("deniz", "can merge it today", from + 2_600, from + 2_900),
        LineOf::Agent { first: false }
    );
    assert_eq!(
        desk.line("ada", echo, from + 200, from + 2_600),
        LineOf::Agent { first: true }
    );
    // An echo stops nobody, nor does a line half like one.
    assert_eq!(desk.state().speaking, Some(11));
    let half = "build is green maybe we wait here";
    assert_eq!(desk.line("ada", half, from + 200, from + 2_600), own());
    assert_eq!(desk.state().speaking, Some(11));
    // The person's own words do, when they are more than a sound.
    let words = "hold on which branch do you mean";
    assert_eq!(desk.line("ada", words, from + 500, from + 1_000), own());
    assert_eq!(desk.state().speaking, Some(11));
    assert_eq!(desk.line("ada", words, from + 500, from + 2_600), own());
    assert_eq!(desk.state(), ended(11, "talk", None));
}

#[test]
fn a_line_from_before_the_answer_or_well_after_it_is_the_persons() {
    let mut desk = Desk::speaking();
    let (from, words) = (desk.t, "the build is green and kerem can merge");
    // Said before the agent began, transcribed late: it stops nothing.
    assert_eq!(desk.line("ada", words, 0, 1), own());
    assert_eq!(desk.state().speaking, Some(11));
    desk.pass(2_000);
    for socket in [1, 2] {
        desk.page(socket, 11, false);
    }
    let over = desk.t;
    assert!(over > from);
    let line = |desk: &mut Desk, at: u64| desk.line("ada", words, at, at + 2_000);
    assert_eq!(
        line(&mut desk, over + ECHO_TAIL_MS - 1),
        LineOf::Agent { first: true }
    );
    assert_eq!(line(&mut desk, over + ECHO_TAIL_MS), own());
}

#[test]
fn a_short_reply_in_the_answers_words_is_the_persons_and_stops_nobody() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    let question = "The build is green. Shall I merge it, yes or no?";
    desk.says(replying(10, 11, BOT, question));
    desk.pass(SETTLE_MS + 250);
    desk.page(1, 11, true);
    let from = desk.t;
    for reply in ["yes", "Merge it.", "yes or no"] {
        assert_eq!(desk.line("ada", reply, from + 100, from + 1_900), own());
    }
    assert_eq!(desk.state().speaking, Some(11));
    desk.page(1, 11, false);
    desk.page(2, 11, false);
    let over = desk.t;
    assert_eq!(desk.line("ada", "yes", over + 100, over + 500), own());
}

#[test]
fn a_name_the_agent_said_wakes_nobody_in_a_line_that_follows_its_answer() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, "I asked bot-b, and it is not ready."));
    desk.pass(SETTLE_MS + 250);
    desk.page(1, 11, true);
    let from = desk.t;
    // A person calls the agent the answer named.
    let call = "bot b can you check the logs please";
    assert_eq!(desk.line("ada", call, from + 100, from + 900), own());
    // Half of this one is the answer's: the name in it may be as well.
    let mixed = "asked bot b and it hold on let us wait for them";
    assert_eq!(
        desk.line("ada", mixed, from + 100, from + 900),
        LineOf::Person {
            hushed: vec![OTHER.into()]
        }
    );
    // The name alone is hushed too while the agent speaks.
    assert_eq!(
        desk.line("ada", "bot b", from + 100, from + 900),
        LineOf::Person {
            hushed: vec![OTHER.into()]
        }
    );
    // Long after, the same words are a call.
    desk.page(1, 11, false);
    desk.page(2, 11, false);
    let later = desk.t + ECHO_TAIL_MS;
    assert_eq!(desk.line("ada", mixed, later, later + 900), own());
}

#[test]
fn an_answer_nobody_read_leaves_no_echo() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.pass(SETTLE_MS + 250);
    let from = desk.t;
    desk.page(1, 11, false);
    desk.page(2, 11, false);
    assert_eq!(desk.ended(), Some((11, "unread")));
    assert_eq!(desk.line("ada", WORDS, from, from + 2_000), own());
}
