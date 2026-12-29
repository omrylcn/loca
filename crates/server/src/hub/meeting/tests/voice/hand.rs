//! An agent's raised hand (MEET-13): which answers raise one, who gives the word or lowers it, and what takes it down.
use super::super::super::book::voice::{HANDS_OF_ONE, LATE_KEPT, WORD_WAIT_MS};
use super::*;

/// The hands socket 1 was shown last: message, name and what it is about.
type Shown = Vec<(u64, String, String)>;

fn shown(frame: &AudioServerFrame) -> Shown {
    match frame {
        AudioServerFrame::MeetingVoice { hands, .. } => hands
            .iter()
            .map(|h| (h.message, h.name.clone(), h.topic.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

fn part(to: u64, id: u64, text: &str) -> Message {
    Message {
        more: true,
        ..replying(to, id, BOT, text)
    }
}

impl Desk {
    /// [`BOT`] answered Ask 10 with message 11 after its time: its hand is up.
    fn hand_up() -> Self {
        let mut desk = Desk::new();
        desk.asks(10, BOT);
        desk.pass(ANSWER_WITHIN_MS);
        desk.says(replying(10, 11, BOT, WORDS));
        assert_eq!(desk.state(), hands(&[11]));
        assert!(desk.words.is_empty());
        desk
    }

    fn word(&mut self, socket: SocketId, message: u64) {
        let out = self
            .book
            .voice_word(self.now(), socket, ("desk", message))
            .expect("seated");
        self.take(out);
    }

    fn lowers(&mut self, socket: SocketId, message: u64) {
        let out = self
            .book
            .voice_stop(self.now(), socket, ("desk", message))
            .expect("seated");
        self.take(out);
    }

    /// [`BOT`] tells ada that it is at it, for a question by its name; no
    /// page could read that.
    fn at_it(&mut self, id: u64) {
        self.says(Message {
            more: true,
            ..message(id, BOT, Some("ada"), "Running them.")
        });
        self.pass(SETTLE_MS + PAUSE_MS);
        self.page(1, id, false);
        self.page(2, id, false);
    }

    /// Somebody talks for `ms`, without a pause.
    fn talked(&mut self, ms: u64) {
        for _ in 0..ms / 5_000 {
            self.talks(2, true);
            self.pass(5_000);
        }
    }

    fn now_shown(&self) -> Shown {
        let frame = self.book.voice_now("desk", 1).expect("seated");
        shown(&frame)
    }
}

fn hands(up: &[u64]) -> State {
    State {
        hands: up.to_vec(),
        ..State::default()
    }
}

#[test]
fn a_late_answer_raises_a_hand_and_is_read_when_somebody_gives_it_the_word() {
    let mut desk = Desk::hand_up();
    let one = vec![(11, BOT.to_string(), WORDS.to_string())];
    assert_eq!(desk.now_shown(), one);
    // It does not go by itself.
    desk.pass(20 * 60_000);
    assert_eq!(desk.now_shown(), one);
    // Not the person who asked: anyone in the meeting.
    desk.word(2, 11);
    let waits = State {
        waiting: vec![11],
        ..State::default()
    };
    assert_eq!(desk.state(), waits);
    // Pressed by somebody else too: nothing changes.
    desk.heard = None;
    desk.word(1, 11);
    assert_eq!(desk.heard, None);
    desk.pass(SETTLE_MS + 250);
    assert_eq!(desk.state().speaking, Some(11));
    assert_eq!(desk.words, [Some(WORDS.to_string())]);
    assert_eq!(desk.limits, [None]);
    desk.page(1, 11, true);
    desk.page(2, 11, true);
    desk.pass(3_000);
    desk.page(1, 11, false);
    desk.page(2, 11, false);
    assert_eq!(desk.state(), ended(11, "read", None));
    desk.word(1, 11);
    assert_eq!(desk.state(), ended(11, "read", None));
}

#[test]
fn an_answer_that_found_no_pause_or_was_third_in_line_raises_a_hand() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(replying(10, 11, BOT, WORDS));
    desk.talked(WAIT_MS);
    let unread = ended(11, "unread", None);
    let up = |up: &[u64], state: &State| State {
        hands: up.to_vec(),
        ..state.clone()
    };
    assert_eq!(desk.state(), up(&[11], &unread));

    let mut desk = Desk::new();
    for ask in [10, 20, 30] {
        desk.asks(ask, BOT);
        desk.says(replying(ask, ask + 1, BOT, WORDS));
    }
    let third = State {
        waiting: vec![11, 21],
        ..ended(31, "unread", None)
    };
    assert_eq!(desk.state(), up(&[31], &third));
}

#[test]
fn a_spoken_name_raises_a_hand_only_where_its_agent_began_to_answer() {
    // Only mentioned; much later the agent writes to that person.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.pass(ANSWER_WITHIN_MS);
    desk.says(message(11, BOT, Some("ada"), WORDS));
    assert_eq!(desk.heard, None);

    // It said that it is at it: what it writes to that person is the answer.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.at_it(11);
    desk.pass(ANSWER_WITHIN_MS);
    desk.says(message(12, BOT, Some("deniz"), WORDS));
    assert_eq!(desk.state(), State::default());
    desk.says(message(13, BOT, Some("ada"), WORDS));
    assert_eq!(desk.state(), hands(&[13]));
    // One question, one hand.
    desk.says(message(14, BOT, Some("ada"), WORDS));
    assert_eq!(desk.state(), hands(&[13]));
}

#[test]
fn an_answer_to_a_spoken_name_answers_what_the_same_person_asked_before() {
    // Never answered; asked again, the agent answers once and is read.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.at_it(11);
    desk.pass(ANSWER_WITHIN_MS);
    desk.named(BOT);
    desk.says(message(12, BOT, Some("ada"), WORDS));
    assert_eq!(desk.state().waiting, [12]);
    desk.lowers(1, 12);
    // What it writes to that person an hour later is a message.
    desk.says(message(13, BOT, Some("ada"), WORDS));
    assert_eq!(desk.now_shown(), Vec::new());

    // Begun and late both times: the one answer raises the one hand.
    let mut desk = Desk::new();
    for part in [11, 12] {
        desk.named(BOT);
        desk.at_it(part);
        desk.pass(ANSWER_WITHIN_MS);
    }
    for answer in [13, 14] {
        desk.says(message(answer, BOT, Some("ada"), WORDS));
    }
    assert_eq!(desk.state(), hands(&[13]));

    // The name said again with an Ask beside it is one question by name too.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.at_it(11);
    desk.pass(ANSWER_WITHIN_MS);
    desk.named(BOT);
    desk.asks(10, BOT);
    desk.says(replying(10, 12, BOT, WORDS));
    desk.says(message(13, BOT, Some("ada"), WORDS));
    assert_eq!(desk.now_shown(), Vec::new());

    // An Ask nobody answered, with the name said beside it: only what
    // replies to it is its answer.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.asks(10, BOT);
    desk.pass(ANSWER_WITHIN_MS);
    desk.says(message(12, BOT, Some("ada"), WORDS));
    assert_eq!(desk.now_shown(), Vec::new());
    desk.says(replying(10, 11, BOT, WORDS));
    assert_eq!(desk.state(), hands(&[11]));

    // Not what somebody asked with Ask: that answer replies to it.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.pass(ANSWER_WITHIN_MS);
    desk.named(BOT);
    desk.says(message(12, BOT, Some("ada"), WORDS));
    desk.says(replying(10, 11, BOT, WORDS));
    assert_eq!(desk.state().hands, [11]);
}

#[test]
fn what_was_stopped_never_comes_back_as_a_hand() {
    // Its first question is late, its second was stopped after a part.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.at_it(11);
    desk.pass(ANSWER_WITHIN_MS);
    desk.named(BOT);
    desk.at_it(12);
    desk.lowers(1, 12);
    assert_eq!(desk.ended(), Some((12, "stopped")));
    desk.pass(ANSWER_WITHIN_MS);
    desk.says(message(13, BOT, Some("ada"), WORDS));
    assert_eq!(desk.now_shown(), Vec::new());
}

#[test]
fn what_was_heard_ended_or_is_no_answer_raises_no_hand() {
    let none = |what: &str, act: &dyn Fn(&mut Desk)| {
        let mut desk = Desk::new();
        desk.asks(10, BOT);
        act(&mut desk);
        assert_eq!(desk.now_shown(), Vec::new(), "{what}");
    };
    let late = |d: &mut Desk| d.pass(ANSWER_WITHIN_MS);
    let read = |d: &mut Desk| {
        d.says(replying(10, 11, BOT, WORDS));
        d.pass(SETTLE_MS + 250);
        assert_eq!(d.state().speaking, Some(11));
    };
    none("no page could read it", &|d| {
        read(d);
        d.page(1, 11, false);
        d.page(2, 11, false);
        assert_eq!(d.ended(), Some((11, "unread")));
    });
    none("no page said anything", &|d| {
        read(d);
        d.pass(BEGIN_WITHIN_MS);
        assert_eq!(d.ended(), Some((11, "unread")));
    });
    none("its thirty seconds were up", &|d| {
        read(d);
        d.page(1, 11, true);
        d.pass(VOICE_LIMIT_MS);
        assert_eq!(d.ended(), Some((11, "limit")));
    });
    none("talked over", &|d| {
        read(d);
        d.talks(2, true);
        assert_eq!(d.ended(), Some((11, "talk")));
    });
    none("stopped after a part, and answered long after", &|d| {
        d.says(part(10, 11, "Reading the log."));
        d.lowers(1, 11);
        assert_eq!(d.ended(), Some((11, "stopped")));
        late(d);
        d.says(replying(10, 12, BOT, WORDS));
    });
    none("a part of a late answer", &|d| {
        late(d);
        d.says(part(10, 11, "Reading the log."));
    });
    none("a part that found no pause", &|d| {
        d.says(part(10, 11, "Reading the log."));
        d.talked(WAIT_MS);
        assert_eq!(d.ended(), Some((11, "unread")));
    });
    none("nothing to read in it", &|d| {
        late(d);
        d.says(replying(10, 11, BOT, "```\ncargo test\n```"));
    });
    none("another agent's", &|d| {
        late(d);
        d.says(replying(10, 11, OTHER, WORDS));
    });
    none("no words", &|d| {
        late(d);
        d.says(replying(10, 11, BOT, " \n"));
    });
    none("let out of the Outbox, and the next one too", &|d| {
        late(d);
        let mut held = replying(10, 11, BOT, WORDS);
        held.checked.checked_by = Some("deniz".into());
        d.says(held);
        d.says(replying(10, 12, BOT, WORDS));
    });
}

#[test]
fn a_part_of_a_late_answer_leaves_the_answer_its_hand() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.pass(ANSWER_WITHIN_MS);
    desk.says(part(10, 11, "Still at it."));
    // A file without words is not the answer either.
    desk.says(replying(10, 12, BOT, " "));
    desk.says(replying(10, 13, BOT, WORDS));
    assert_eq!(desk.state(), hands(&[13]));
}

#[test]
fn anyone_seated_lowers_a_hand_for_everyone_and_nobody_else_does() {
    let mut desk = Desk::hand_up();
    let now = desk.now();
    let not_seated = Some(Refusal::NotSeated);
    assert_eq!(desk.book.voice_word(now, 9, ("desk", 11)).err(), not_seated);
    assert_eq!(desk.book.voice_stop(now, 9, ("desk", 11)).err(), not_seated);
    assert_eq!(desk.now_shown().len(), 1);
    desk.lowers(2, 11);
    assert_eq!(desk.state(), ended(11, "lowered", Some("deniz")));
    // Who gives it the word a moment later finds it down.
    desk.heard = None;
    desk.word(1, 11);
    desk.pass(5_000);
    assert_eq!(desk.heard, None);
    // The question had its answer: the agent's next message is a message.
    desk.says(replying(10, 12, BOT, WORDS));
    assert_eq!(desk.heard, None);
}

#[test]
fn a_given_word_goes_before_answers_that_have_not_begun_and_takes_no_place() {
    let mut desk = Desk::hand_up();
    for ask in [20, 30] {
        desk.asks(ask, OTHER);
        desk.says(replying(ask, ask + 1, OTHER, WORDS));
    }
    desk.word(1, 11);
    assert_eq!(desk.state().waiting, [11, 21, 31]);
    // Stop takes out this one alone.
    desk.lowers(1, 11);
    assert_eq!(desk.state().waiting, [21, 31]);
    assert_eq!(desk.ended(), Some((11, "stopped")));
}

#[test]
fn a_given_word_outlasts_another_agents_thirty_seconds_and_is_never_lost() {
    let mut desk = Desk::hand_up();
    desk.asks(20, OTHER);
    desk.says(replying(20, 21, OTHER, WORDS));
    desk.pass(SETTLE_MS + 250);
    desk.page(1, 21, true);
    desk.word(1, 11);
    desk.pass(VOICE_LIMIT_MS);
    assert_eq!(desk.ended(), Some((21, "limit")));
    assert_eq!(desk.state().waiting, [11]);
    desk.pass(PAUSE_MS);
    assert_eq!(desk.state().speaking, Some(11));

    // Nobody stops talking: the hand is up again, with its words.
    let mut desk = Desk::hand_up();
    desk.word(1, 11);
    desk.talked(WORD_WAIT_MS);
    let unread = ended(11, "unread", None);
    let hands = vec![11];
    assert_eq!(desk.state(), State { hands, ..unread });
    desk.talks(2, false);
    desk.word(1, 11);
    desk.pass(PAUSE_MS + 250);
    assert_eq!(desk.state().speaking, Some(11));
    assert_eq!(desk.words, [Some(WORDS.to_string())]);
}

#[test]
fn an_agent_has_a_few_hands_and_the_oldest_goes() {
    let mut desk = Desk::new();
    let asks: Vec<u64> = (1..=HANDS_OF_ONE as u64 + 1).map(|n| n * 10).collect();
    for ask in &asks {
        desk.asks(*ask, BOT);
    }
    desk.asks(90, OTHER);
    desk.pass(ANSWER_WITHIN_MS);
    desk.says(replying(90, 91, OTHER, WORDS));
    for ask in &asks {
        desk.says(replying(*ask, ask + 1, BOT, WORDS));
    }
    assert_eq!(desk.state().hands, [91, 21, 31, 41]);
}

#[test]
fn only_so_many_late_questions_are_kept() {
    let mut desk = Desk::new();
    let last = LATE_KEPT as u64;
    for n in 0..=last {
        desk.asks(100 + n, BOT);
        desk.pass(ANSWER_WITHIN_MS);
    }
    desk.says(replying(100, 500, BOT, WORDS));
    assert_eq!(desk.heard, None);
    desk.says(replying(101, 501, BOT, WORDS));
    assert_eq!(desk.state().hands, [501]);
}

#[test]
fn a_hand_goes_with_its_agent_and_with_the_extension_and_follows_a_rename() {
    let mut desk = Desk::hand_up();
    let out = desk.book.rename_agent("desk", BOT, "backend");
    desk.take(out);
    desk.pass(250);
    assert_eq!(desk.now_shown()[0].1, "backend");
    let out = desk.book.remove_agent("desk", BOT).expect("a meeting");
    desk.take(out);
    desk.pass(250);
    assert_eq!(desk.state(), State::default());

    // Given the word in the moment it left.
    let mut desk = Desk::hand_up();
    let out = desk.book.remove_agent("desk", BOT).expect("a meeting");
    desk.take(out);
    desk.word(1, 11);
    desk.pass(250);
    assert_eq!(desk.state(), ended(11, "left", None));

    let mut desk = Desk::hand_up();
    desk.asks(20, BOT);
    desk.pass(ANSWER_WITHIN_MS);
    let out = desk.book.voice_tick(desk.now(), |_| false);
    desk.take(out);
    assert_eq!(desk.state(), State::default());
    // The late question went too: turned on again, its answer is a message.
    desk.heard = None;
    desk.says(replying(20, 21, BOT, WORDS));
    assert_eq!(desk.heard, None);

    // Also where no hand was up.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.pass(ANSWER_WITHIN_MS);
    let out = desk.book.voice_tick(desk.now(), |_| false);
    desk.take(out);
    desk.says(replying(10, 11, BOT, WORDS));
    assert_eq!(desk.heard, None);
}

#[test]
fn a_page_that_comes_in_hears_whose_hand_is_up() {
    let mut desk = Desk::hand_up();
    let now = desk.now();
    let out = desk.book.join(now, &page("kerem", "kerem", 3));
    let out = out.expect("a seat");
    let told: Vec<Shown> = frames_to(&out, 3, &[]).iter().map(shown).collect();
    let one = vec![(11, BOT.to_string(), WORDS.to_string())];
    assert!(told.contains(&one), "{told:?}");
}
