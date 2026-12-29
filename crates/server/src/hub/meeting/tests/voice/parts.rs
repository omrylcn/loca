//! An answer in parts (`more`, MEET-13): one question is one speech, with one limit, one Stop and one text for the echo.
use super::super::super::book::voice::{MORE_LIMIT_MS, MORE_PARTS};
use super::*;

const FIRST: &str = "Checking the last run.";
const ANSWER: &str = "Two tests failed, both in Calls.";

fn part(to: u64, id: u64, from: &str, text: &str) -> Message {
    Message {
        more: true,
        ..replying(to, id, from, text)
    }
}

fn hand_up(message: u64) -> State {
    State {
        hands: vec![message],
        ..State::default()
    }
}

impl Desk {
    /// Both pages read `message`, which speaks now, for `ms`.
    fn read(&mut self, message: u64, ms: u64) {
        assert_eq!(self.state().speaking, Some(message));
        self.page(1, message, true);
        self.page(2, message, true);
        self.pass(ms);
        self.page(1, message, false);
        self.page(2, message, false);
    }

    /// The pause before an answer, and what of it is needed to settle.
    fn pause(&mut self) {
        self.pass(PAUSE_MS.max(SETTLE_MS) + 250);
    }

    /// The first part (11) of the answer to 10 was read; the agent works on.
    fn working() -> Self {
        let mut desk = Desk::new();
        desk.asks(10, BOT);
        desk.says(part(10, 11, BOT, FIRST));
        desk.pause();
        desk.read(11, 1_500);
        assert_eq!(desk.state(), working(11, "read"));
        desk
    }

    /// The Outbox holds a message of [`BOT`] that replies to `to`.
    fn holds(&mut self, to: Option<u64>) {
        let line: protocol::OutboxLine = serde_json::from_value(serde_json::json!({
            "id": 1, "agent": BOT, "approver": "deniz", "approver_is_master": false,
            "since": T0, "state": "waiting", "reply_to": to,
        }))
        .expect("a line");
        let out = self.book.voice_held(self.now(), "desk", &line);
        self.take(out);
    }

    /// `ada` said the name of [`BOT`], who said a part (11) and works on.
    fn named_and_working() -> Self {
        let mut desk = Desk::new();
        desk.named(BOT);
        desk.says(to_ada(11, FIRST, true));
        desk.pause();
        desk.read(11, 1_500);
        assert_eq!(desk.state(), working(11, "read"));
        desk
    }

    fn stops(&mut self, message: u64) {
        let out = self.book.voice_stop(self.now(), 2, ("desk", message));
        self.take(out.expect("seated"));
    }
}

/// What the agent answers to a spoken name: to its asker, replying to nothing.
fn to_ada(id: u64, text: &str, more: bool) -> Message {
    Message {
        more,
        ..message(id, BOT, Some("ada"), text)
    }
}

fn working(message: u64, why: &'static str) -> State {
    State {
        working: vec![message],
        ..ended(message, why, None)
    }
}

fn silent(desk: &mut Desk, what: &str) {
    let before = desk.limits.len();
    desk.pass(3_000);
    assert_eq!(desk.limits.len(), before, "{what}");
    assert_eq!(desk.state().speaking, None, "{what}");
}

#[test]
fn a_part_is_read_and_the_answer_after_it_too() {
    let mut desk = Desk::working();
    desk.pass(40_000);
    // The row says so until the answer comes, however long the work takes.
    assert_eq!(desk.state(), working(11, "read"));
    desk.says(replying(10, 12, BOT, ANSWER));
    assert_eq!(
        (desk.state().waiting, desk.state().working),
        (vec![12], vec![])
    );
    desk.pause();
    desk.read(12, 2_000);
    assert_eq!(desk.state(), ended(12, "read", None));
    let read: Vec<_> = desk.words.iter().flatten().collect();
    assert_eq!(read, [FIRST, ANSWER]);
    // The answer closed the question.
    desk.says(replying(10, 13, BOT, "One more thing."));
    silent(&mut desk, "after the answer");
}

#[test]
fn a_spoken_name_is_answered_in_parts_as_an_ask_is() {
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.says(to_ada(11, FIRST, true));
    desk.pause();
    desk.read(11, 1_000);
    // Another question of the same person within 20 s is not this one.
    desk.named(BOT);
    desk.says(message(12, BOT, Some("ada"), ANSWER));
    desk.pause();
    desk.read(12, 1_000);
    desk.says(message(13, BOT, Some("ada"), "And the linter is clean."));
    desk.pause();
    assert_eq!(desk.state().speaking, Some(13));
}

#[test]
fn a_part_that_comes_while_another_waits_or_speaks_is_read_after_it() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, FIRST));
    desk.says(replying(10, 12, BOT, ANSWER));
    assert_eq!(desk.state().waiting, [11, 12]);
    desk.pause();
    desk.read(11, 1_000);
    assert_eq!(desk.state().waiting, [12]);
    assert!(desk.state().working.is_empty(), "nothing more follows");
    desk.pause();
    desk.read(12, 1_000);
    assert_eq!(desk.state(), ended(12, "read", None));
}

#[test]
fn a_speech_has_four_parts_at_most_and_the_answer_is_always_one_of_them() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    for id in 11..40 {
        desk.says(part(10, id, BOT, FIRST));
        desk.pause();
        if desk.state().speaking == Some(id) {
            desk.read(id, 500);
        }
    }
    assert_eq!(desk.limits.len(), MORE_PARTS);
    assert_eq!(desk.state().working, [10 + MORE_PARTS as u64]);
    desk.says(replying(10, 40, BOT, ANSWER));
    desk.pause();
    desk.read(40, 500);
    assert_eq!(desk.limits.len(), MORE_PARTS + 1);
    assert_eq!(desk.state(), ended(40, "read", None));
}

#[test]
fn all_parts_together_are_read_for_thirty_seconds_half_of_them_kept_for_the_answer() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, FIRST));
    desk.pause();
    desk.read(11, 5_000);
    // Pages that never finish by themselves: only the limit ends a part.
    desk.says(part(10, 12, BOT, FIRST));
    desk.pause();
    desk.page(1, 12, true);
    desk.pass(MORE_LIMIT_MS - 5_000 - 500);
    assert_eq!(desk.state().speaking, Some(12));
    desk.pass(500);
    assert_eq!(desk.state(), working(12, "limit"));
    // Nothing is left for a third; the answer has the other half.
    desk.says(part(10, 13, BOT, FIRST));
    desk.pause();
    assert_eq!(desk.state(), working(13, "limit"));
    desk.says(replying(10, 14, BOT, ANSWER));
    desk.pause();
    desk.page(1, 14, true);
    // 15,250 ms are left: a voice's own beginning is not counted. The answer
    // has been the one that speaks for a second already.
    desk.pass(14_000);
    assert_eq!(desk.state().speaking, Some(14));
    desk.pass(500);
    assert_eq!(desk.state(), ended(14, "limit", None));
    // And the pages were told each time.
    let half = MORE_LIMIT_MS;
    assert_eq!(desk.limits[..2], [Some(half), Some(half - 5_000)]);
    assert!(desk.limits[2] >= Some(half) && desk.limits.len() == 3);
}

#[test]
fn an_answer_in_one_part_keeps_the_whole_thirty_seconds() {
    let desk = Desk::speaking();
    assert_eq!(desk.limits, [None]);
}

#[test]
fn a_stop_ends_the_whole_speech_wherever_it_is_pressed() {
    // While a part is read, while one waits, between two parts, and on a
    // part that was over as the button was pressed.
    let asked = || {
        let mut desk = Desk::new();
        desk.asks(10, BOT);
        desk.says(part(10, 11, BOT, FIRST));
        desk
    };
    let mut speaking = asked();
    speaking.pause();
    speaking.page(1, 11, true);
    speaking.says(part(10, 12, BOT, FIRST));
    speaking.stops(11);
    assert_eq!(speaking.state(), ended(11, "stopped", Some("deniz")));

    let mut waiting = asked();
    waiting.stops(11);
    assert_eq!(waiting.state(), ended(11, "stopped", Some("deniz")));

    let mut between = Desk::working();
    between.stops(11);
    assert_eq!(between.state(), ended(11, "stopped", Some("deniz")));

    let mut late = Desk::working();
    late.says(part(10, 12, BOT, FIRST));
    late.pause();
    assert_eq!(late.state().speaking, Some(12));
    late.stops(11);
    assert_eq!(late.state(), ended(12, "stopped", Some("deniz")));

    for (mut desk, at) in [
        (speaking, "while it was read"),
        (waiting, "while it waited"),
        (between, "between two parts"),
        (late, "on the part before"),
    ] {
        desk.says(part(10, 13, BOT, FIRST));
        desk.says(replying(10, 14, BOT, ANSWER));
        silent(&mut desk, at);
    }
}

#[test]
fn a_name_said_over_a_part_does_not_have_the_old_answer_read() {
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.says(to_ada(11, FIRST, true));
    desk.pause();
    desk.page(1, 11, true);
    desk.talks(1, true);
    assert_eq!(desk.state(), ended(11, "talk", None));
    desk.talks(1, false);
    // "Backend, stop": the transcriber's line names the agent once more.
    desk.named(BOT);
    for (id, more) in [(12, true), (13, true), (14, false)] {
        desk.says(to_ada(id, ANSWER, more));
        silent(&mut desk, "what the agent was still at");
    }
    // That turn is over: what follows answers the new words.
    desk.says(to_ada(15, "Stopped.", false));
    assert_eq!(desk.state().waiting, [15]);
}

#[test]
fn a_name_said_again_and_then_stop_does_not_have_the_old_answer_read() {
    for more_first in [false, true] {
        let mut desk = Desk::named_and_working();
        desk.named(BOT);
        desk.stops(11);
        assert_eq!(desk.state(), ended(11, "stopped", Some("deniz")));
        // Pressed again: nothing is left to stop.
        desk.heard = None;
        desk.stops(11);
        assert_eq!(desk.heard, None);
        if more_first {
            desk.pass(ANSWER_WITHIN_MS - 10_000);
            desk.says(to_ada(12, FIRST, true));
        }
        // More than two minutes after the stop, not after that part.
        desk.pass(15_000);
        desk.named(BOT);
        desk.pass(15_000);
        desk.says(to_ada(13, ANSWER, false));
        silent(&mut desk, "the answer to what was stopped");
    }
}

#[test]
fn the_old_answer_stays_text_for_as_long_as_the_name_said_again_is_open() {
    // The name again a minute after the stop, the old answer after two.
    let mut desk = Desk::named_and_working();
    desk.stops(11);
    desk.pass(60_000);
    desk.named(BOT);
    desk.pass(90_000);
    // A file without words is not that answer.
    desk.says(to_ada(12, " ", false));
    desk.says(to_ada(13, ANSWER, false));
    silent(&mut desk, "the old answer");
    desk.says(to_ada(14, "Yes, still here.", false));
    assert_eq!(desk.state().waiting, [14]);

    // Two minutes from the stop, not from the part that was read last.
    let mut desk = Desk::named_and_working();
    desk.pass(ANSWER_WITHIN_MS - 10_000);
    desk.stops(11);
    desk.pass(15_000);
    desk.named(BOT);
    desk.says(to_ada(12, ANSWER, false));
    silent(&mut desk, "the old answer after a late stop");
}

#[test]
fn many_questions_do_not_push_out_the_one_that_takes_the_old_answer() {
    let mut desk = Desk::named_and_working();
    desk.stops(11);
    for ask in (100..250).step_by(10) {
        desk.asks(ask, BOT);
        desk.says(part(ask, ask + 1, BOT, FIRST));
        desk.pause();
        desk.read(ask + 1, 500);
    }
    desk.named(BOT);
    let working = desk.state().working;
    desk.says(to_ada(12, ANSWER, false));
    silent(&mut desk, "the old answer");
    // As many as are kept: the one that was stopped and fifteen that work.
    assert_eq!(working.len(), 15);
}

#[test]
fn a_question_asked_after_a_stop_is_answered_aloud() {
    // An Ask is known by its id, whatever the stopped turn still says.
    let mut desk = Desk::named_and_working();
    desk.stops(11);
    desk.asks(20, BOT);
    desk.says(replying(20, 21, BOT, WORDS));
    assert_eq!(desk.state().waiting, [21]);
    desk.says(to_ada(12, ANSWER, false));
    assert_eq!(desk.state().waiting, [21]);
    // Somebody else who says the name is somebody else's question.
    let mut desk = Desk::named_and_working();
    desk.stops(11);
    let now = desk.now();
    let deniz = ("deniz", "deniz");
    desk.book.voice_named(now, ("desk", T0), BOT, deniz);
    desk.says(message(12, BOT, Some("deniz"), WORDS));
    assert_eq!(desk.state().waiting, [12]);
    // Two minutes later nothing of the old turn is waited for.
    let mut desk = Desk::named_and_working();
    desk.stops(11);
    desk.pass(ANSWER_WITHIN_MS);
    desk.named(BOT);
    desk.says(to_ada(12, WORDS, false));
    assert_eq!(desk.state().waiting, [12]);
    // One whose answer had come leaves nothing behind.
    let mut desk = Desk::new();
    desk.named(BOT);
    desk.says(to_ada(11, WORDS, false));
    desk.stops(11);
    desk.named(BOT);
    desk.says(to_ada(12, WORDS, false));
    assert_eq!(desk.state().waiting, [12]);
}

#[test]
fn a_part_or_answer_the_outbox_holds_ends_the_speech_at_once() {
    let mut desk = Desk::working();
    // Of another message, or before anything was read: nothing ends.
    desk.holds(Some(9));
    desk.holds(None);
    assert_eq!(desk.state(), working(11, "read"));
    desk.holds(Some(10));
    assert_eq!(desk.state(), State::default());
    desk.says(replying(10, 12, BOT, ANSWER));
    silent(&mut desk, "after a held part");

    // To a spoken name, whose answers reply to nothing.
    let mut desk = Desk::named_and_working();
    desk.holds(None);
    assert_eq!(desk.state(), State::default());
    // Let out, it takes the place of its own question, not of the next.
    desk.named(BOT);
    let mut out = to_ada(12, ANSWER, false);
    out.checked.checked_by = Some("deniz".into());
    desk.says(out);
    desk.says(to_ada(13, WORDS, false));
    assert_eq!(desk.state().waiting, [13]);

    // One that waits for a pause is not read either.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, FIRST));
    desk.holds(Some(10));
    assert_eq!(desk.state(), State::default());
    silent(&mut desk, "before a held part");

    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.holds(Some(10));
    desk.says(replying(10, 11, BOT, WORDS));
    assert_eq!(desk.state().waiting, [11], "no speech had begun");
}

#[test]
fn a_first_part_that_finds_two_waiting_is_text_and_leaves_its_question_open() {
    let mut desk = Desk::new();
    for (ask, agent) in [(20, OTHER), (30, OTHER)] {
        desk.asks(ask, agent);
        desk.says(replying(ask, ask + 1, agent, WORDS));
    }
    desk.asks(10, BOT);
    let before = desk.state();
    desk.says(part(10, 11, BOT, FIRST));
    // Not "unread": no page says that the agent answered in writing.
    assert_eq!(desk.state(), before);
    desk.stops(21);
    desk.says(replying(10, 12, BOT, ANSWER));
    assert_eq!(desk.state().waiting, [31, 12]);
}

#[test]
fn a_person_who_talks_over_a_part_ends_the_speech_and_one_between_parts_does_not() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, FIRST));
    desk.pause();
    desk.page(1, 11, true);
    desk.talks(2, true);
    assert_eq!(desk.state(), ended(11, "talk", None));
    desk.talks(2, false);
    desk.says(replying(10, 12, BOT, ANSWER));
    silent(&mut desk, "talked over");

    let mut desk = Desk::working();
    desk.talks(2, true);
    desk.says(replying(10, 12, BOT, ANSWER));
    desk.pass(5_000);
    assert_eq!(desk.state().waiting, [12]);
    desk.talks(2, false);
    desk.pause();
    assert_eq!(desk.state().speaking, Some(12));
}

#[test]
fn the_next_part_goes_before_answers_that_have_not_begun() {
    let mut desk = Desk::working();
    for (ask, agent) in [(20, OTHER), (30, OTHER)] {
        desk.asks(ask, agent);
        desk.says(replying(ask, ask + 1, agent, WORDS));
    }
    // Two wait: the next part has its place all the same, and in front.
    desk.says(part(10, 12, BOT, FIRST));
    desk.says(replying(10, 13, BOT, ANSWER));
    assert_eq!(desk.state().waiting, [12, 13, 21, 31]);
    // Two that have not begun are still the most: a third stays text.
    desk.asks(40, OTHER);
    desk.says(replying(40, 41, OTHER, WORDS));
    assert_eq!(desk.ended(), Some((41, "unread")));
    desk.pause();
    desk.read(12, 500);
}

#[test]
fn between_two_parts_another_agent_may_speak_and_each_speech_is_its_own() {
    let mut desk = Desk::working();
    desk.asks(20, OTHER);
    desk.says(part(20, 21, OTHER, "Reading the log."));
    desk.pause();
    assert_eq!(
        (desk.state().speaking, desk.state().working),
        (Some(21), vec![11])
    );
    desk.read(21, 500);
    assert_eq!(desk.state().working, [11, 21]);
    // Stopping one leaves the other open.
    desk.stops(21);
    assert_eq!(desk.state().working, [11]);
    desk.says(replying(20, 22, OTHER, WORDS));
    desk.says(replying(10, 12, BOT, ANSWER));
    desk.pause();
    assert_eq!(desk.state().speaking, Some(12));
    assert!(desk.state().waiting.is_empty());
}

#[test]
fn the_question_closes_two_minutes_after_the_last_part_and_the_row_clears() {
    let mut desk = Desk::working();
    desk.pass(ANSWER_WITHIN_MS - 10_000);
    desk.says(part(10, 12, BOT, FIRST));
    desk.pause();
    desk.read(12, 500);
    // Long after the question, not long after the last part.
    desk.pass(ANSWER_WITHIN_MS - 10_000);
    assert_eq!(desk.state().working, [12]);
    desk.pass(10_000);
    assert_eq!(desk.state(), State::default());
    desk.says(replying(10, 13, BOT, ANSWER));
    assert_eq!(desk.state(), hand_up(13));
}

#[test]
fn parts_that_are_too_many_do_not_keep_the_question_open() {
    let mut desk = Desk::working();
    for id in 12..11 + MORE_PARTS as u64 {
        desk.says(part(10, id, BOT, FIRST));
        desk.pause();
        desk.read(id, 500);
    }
    let last = 10 + MORE_PARTS as u64;
    assert_eq!(desk.state(), working(last, "read"));
    for id in 20..26 {
        desk.pass(ANSWER_WITHIN_MS / 4);
        desk.says(part(10, id, BOT, FIRST));
    }
    assert_eq!(desk.state(), State::default());
    // Two minutes after the last part that was read.
    desk.says(replying(10, 30, BOT, ANSWER));
    assert_eq!(desk.state(), hand_up(30));
}

#[test]
fn a_part_the_outbox_let_out_ends_the_speech_and_is_not_read() {
    let held = |id: u64| {
        let mut held = part(10, id, BOT, "Held words.");
        held.checked.checked_by = Some("deniz".into());
        held
    };
    let mut desk = Desk::working();
    desk.says(held(12));
    assert_eq!(desk.state(), State::default());
    desk.says(replying(10, 13, BOT, ANSWER));
    silent(&mut desk, "after a held part");

    // A free part that waits is not read after it either.
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, FIRST));
    desk.says(held(12));
    assert_eq!(desk.state(), State::default());
    silent(&mut desk, "before a held part");
}

#[test]
fn a_file_without_words_ends_a_speech_and_a_wordless_part_does_not() {
    let mut desk = Desk::working();
    desk.says(part(10, 12, BOT, " "));
    assert_eq!(desk.state().working, [11]);
    desk.says(replying(10, 13, BOT, ""));
    assert_eq!(desk.state(), State::default());
}

#[test]
fn a_speech_ends_with_its_agent_and_with_the_locas_meeting_switch() {
    let mut desk = Desk::working();
    desk.book.remove_agent("desk", BOT).expect("taken out");
    desk.pass(250);
    assert_eq!(desk.state(), State::default());

    let mut desk = Desk::working();
    desk.t += 250;
    let out = desk.book.voice_tick(desk.now(), |_| false);
    desk.take(out);
    assert_eq!(desk.state(), State::default());
    desk.says(replying(10, 12, BOT, ANSWER));
    silent(&mut desk, "the switch is off");
}

#[test]
fn a_page_that_joins_between_two_parts_hears_who_works() {
    let mut desk = Desk::working();
    let out = desk
        .book
        .join(desk.now(), &page("lale", "c-lale", 3))
        .expect("joins");
    let heard: Vec<State> = voices(&out, 3).iter().filter_map(state).collect();
    let still = State {
        working: vec![11],
        ..State::default()
    };
    assert_eq!(heard, [still]);
}

#[test]
fn the_asker_who_leaves_does_not_silence_the_answer_for_the_others() {
    let mut desk = Desk::working();
    let _ = desk.book.socket_lost(desk.now(), 1);
    let says = replying(10, 12, BOT, ANSWER);
    let out = desk.book.voice_message(desk.now(), "desk", &says);
    let heard: Vec<State> = voices(&out, 2).iter().filter_map(state).collect();
    assert_eq!(heard[0].waiting, [12]);
}

#[test]
fn a_line_that_repeats_two_parts_is_the_speechs_echo_and_told_once() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, "Checking the last run."));
    desk.pause();
    let from = desk.t;
    assert_eq!(
        {
            desk.page(1, 11, true);
            desk.pass(1_000);
            desk.line("ada", "checking the last run", from, from + 900)
        },
        LineOf::Agent { first: true }
    );
    desk.page(1, 11, false);
    desk.page(2, 11, false);
    // Between the parts a person's words are compared with nothing.
    desk.pass(ECHO_TAIL_MS);
    let quiet = desk.t;
    let same = desk.line("ada", "checking the last run", quiet, quiet + 900);
    assert_eq!(same, own());
    desk.says(replying(10, 12, BOT, "Two failed."));
    desk.pause();
    desk.page(1, 12, true);
    let from = desk.t;
    // The end of one part and the beginning of the next, in one line.
    assert_eq!(
        desk.line("ada", "checking the last run two failed", from, from + 900),
        LineOf::Agent { first: false }
    );
    assert_eq!(desk.state().speaking, Some(12));
}

#[test]
fn a_late_line_of_the_part_before_is_the_speechs_one_telling() {
    let mut desk = Desk::new();
    desk.asks(10, BOT);
    desk.says(part(10, 11, BOT, FIRST));
    desk.pause();
    let from = desk.t;
    desk.read(11, 1_000);
    desk.says(replying(10, 12, BOT, ANSWER));
    desk.pause();
    desk.page(1, 12, true);
    // The transcriber sends the first part's echo when the next is read.
    assert_eq!(
        desk.line("ada", "checking the last run", from, from + 900),
        LineOf::Agent { first: true }
    );
    let now = desk.t;
    assert_eq!(
        desk.line("ada", "two tests failed both in calls", now, now + 900),
        LineOf::Agent { first: false }
    );
}

#[test]
fn a_part_that_answers_no_open_question_is_text() {
    // Nothing was asked here: also what a restart between two parts leaves.
    let mut desk = Desk::new();
    desk.says(part(10, 11, BOT, FIRST));
    desk.says(replying(10, 12, BOT, ANSWER));
    silent(&mut desk, "nothing was asked");
    // Another agent's part, and a person's under the agent's name.
    desk.asks(10, BOT);
    desk.says(part(10, 13, OTHER, FIRST));
    let mut fake = part(10, 14, "deniz", FIRST);
    fake.sender = BOT.into();
    desk.says(fake);
    silent(&mut desk, "not the agent that was asked");
    assert_eq!(desk.heard, None);
}
