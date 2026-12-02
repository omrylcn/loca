//! The turn detector in virtual time: every clause of the rule, then seeded
//! interleavings checked against a plain model of the rule and the
//! invariants every detector must keep.

use super::{
    Fragment, Millis, Origin, QuietWindow, TurnDetector, TurnLimits, Verdict, TYPING_VALID_MS,
};

const QUIET: Millis = 1_500;
const AGENT: Millis = 5_000;
const HARD: Millis = 15_000;
const VALID: Millis = TYPING_VALID_MS;

fn limits(max_messages: usize) -> TurnLimits {
    TurnLimits {
        max_messages,
        quiet_ms: QUIET,
        agent_quiet_ms: AGENT,
        max_wait_ms: HARD,
    }
}

fn detector() -> QuietWindow<&'static str> {
    QuietWindow::new(limits(8))
}

fn said(sender: &str, origin: Origin, message: &'static str) -> Fragment<&'static str> {
    Fragment {
        message,
        sender: sender.to_string(),
        origin,
        announcement: false,
        complete: false,
    }
}

fn person(sender: &str, message: &'static str) -> Fragment<&'static str> {
    said(sender, Origin::Person, message)
}

fn agent(sender: &str, message: &'static str) -> Fragment<&'static str> {
    said(sender, Origin::Agent, message)
}

use Verdict::{Deliver, Idle, WaitUntil};

#[test]
fn a_lone_message_waits_for_the_quiet_window_only() {
    let mut d = detector();
    assert_eq!(d.fragment(0, person("ana", "hi")), WaitUntil(QUIET));
    assert_eq!(
        d.timer(QUIET - 1),
        WaitUntil(QUIET),
        "an early tick changes nothing"
    );
    assert_eq!(d.timer(QUIET), Deliver(vec!["hi"]));
    assert_eq!(d.timer(QUIET + 10), Idle);
}

#[test]
fn a_late_timer_still_delivers() {
    let mut d = detector();
    d.fragment(0, person("ana", "hi"));
    assert_eq!(d.timer(QUIET + 900), Deliver(vec!["hi"]));
}

#[test]
fn each_message_restarts_the_quiet_window() {
    let mut d = detector();
    d.fragment(0, person("ana", "one"));
    assert_eq!(
        d.fragment(1_000, person("ana", "two")),
        WaitUntil(1_000 + QUIET)
    );
    assert_eq!(d.timer(QUIET), WaitUntil(1_000 + QUIET));
    assert_eq!(d.timer(1_000 + QUIET), Deliver(vec!["one", "two"]));
}

#[test]
fn the_hard_deadline_is_anchored_to_the_first_message() {
    let mut d = QuietWindow::new(TurnLimits {
        max_wait_ms: 4_000,
        ..limits(16)
    });
    d.fragment(0, person("ana", "a"));
    d.fragment(1_200, person("ana", "b"));
    d.fragment(2_400, person("ana", "c"));
    // The quiet window alone would say 5,100; the first message says 4,000.
    assert_eq!(d.fragment(3_600, person("ana", "d")), WaitUntil(4_000));
    assert_eq!(d.timer(4_000), Deliver(vec!["a", "b", "c", "d"]));
}

#[test]
fn reaching_the_message_count_closes_at_once() {
    let mut d = QuietWindow::new(limits(3));
    d.fragment(0, person("ana", "a"));
    d.fragment(10, person("ana", "b"));
    assert_eq!(
        d.fragment(20, person("ana", "c")),
        Deliver(vec!["a", "b", "c"])
    );
    assert_eq!(d.timer(QUIET), Idle);
}

#[test]
fn an_announcement_closes_at_once_with_what_is_pending() {
    let mut d = detector();
    d.fragment(0, person("ana", "a"));
    let mut notice = agent("loca", "lead is bot");
    notice.announcement = true;
    assert_eq!(d.fragment(100, notice), Deliver(vec!["a", "lead is bot"]));

    // Alone, and even when this agent is its author.
    let mut own = said("bot", Origin::Myself, "bot joined");
    own.announcement = true;
    assert_eq!(d.fragment(200, own), Deliver(vec!["bot joined"]));
}

#[test]
fn the_agents_own_echo_is_ignored() {
    let mut d = detector();
    assert_eq!(d.fragment(0, said("bot", Origin::Myself, "mine")), Idle);
    d.fragment(100, person("ana", "a"));
    // Its own reply neither joins the turn nor moves the window.
    assert_eq!(
        d.fragment(1_000, said("bot", Origin::Myself, "mine")),
        WaitUntil(100 + QUIET)
    );
    assert_eq!(d.timer(100 + QUIET), Deliver(vec!["a"]));
}

#[test]
fn a_fragment_marked_complete_closes_at_once() {
    let mut d = detector();
    d.fragment(0, person("ana", "a"));
    let mut last = person("ana", "b");
    last.complete = true;
    assert_eq!(d.fragment(300, last), Deliver(vec!["a", "b"]));
}

#[test]
fn typing_by_a_writer_holds_the_turn_and_the_send_releases_it() {
    let mut d = detector();
    d.fragment(0, person("ana", "first"));
    assert_eq!(d.typing(500, "ana", true), WaitUntil(500 + VALID + QUIET));
    assert_eq!(
        d.timer(QUIET),
        WaitUntil(500 + VALID + QUIET),
        "no delivery while typing"
    );
    // Her next message, then the browser's `off` on send.
    d.fragment(3_000, person("ana", "second"));
    assert_eq!(d.typing(3_010, "ana", false), WaitUntil(3_010 + QUIET));
    assert_eq!(d.timer(3_010 + QUIET), Deliver(vec!["first", "second"]));
}

/// The reviewer's order: Enter on a2 sends `off`, the next key sends `on`, and
/// only then does a2's POST reach the room. The `on` must survive the message.
#[test]
fn a_message_does_not_end_its_senders_typing() {
    let mut d = detector();
    d.fragment(0, person("ana", "a1"));
    d.typing(1_000, "ana", false);
    d.typing(1_050, "ana", true);
    assert_eq!(
        d.fragment(1_100, person("ana", "a2")),
        WaitUntil(1_050 + VALID + QUIET)
    );
    assert_eq!(
        d.timer(2_600),
        WaitUntil(1_050 + VALID + QUIET),
        "she is writing a3"
    );
    assert_eq!(
        d.fragment(3_000, person("ana", "a3")),
        WaitUntil(1_050 + VALID + QUIET)
    );
    assert_eq!(d.typing(3_005, "ana", false), WaitUntil(3_005 + QUIET));
    assert_eq!(d.timer(3_005 + QUIET), Deliver(vec!["a1", "a2", "a3"]));
}

#[test]
fn the_window_counts_from_the_moment_typing_stops() {
    let mut d = detector();
    d.fragment(0, person("ana", "first"));
    d.typing(500, "ana", true);
    assert_eq!(d.typing(3_000, "ana", false), WaitUntil(3_000 + QUIET));
    assert_eq!(d.timer(3_000 + QUIET), Deliver(vec!["first"]));
}

/// A tab frozen in the background (or closed) after its `on`: the hold ends
/// when the `on` lapses, plus the quiet window, not at the hard deadline.
#[test]
fn an_on_without_news_lapses_after_four_seconds() {
    let mut d = detector();
    d.fragment(0, person("ana", "first"));
    assert_eq!(d.typing(100, "ana", true), WaitUntil(100 + VALID + QUIET));
    assert_eq!(
        d.timer(100 + VALID + QUIET - 1),
        WaitUntil(100 + VALID + QUIET)
    );
    assert_eq!(d.timer(100 + VALID + QUIET), Deliver(vec!["first"]));
}

#[test]
fn an_off_after_the_on_lapsed_is_stale() {
    let mut d = detector();
    d.fragment(0, person("ana", "first"));
    d.typing(100, "ana", true);
    assert_eq!(
        d.typing(100 + VALID + 200, "ana", false),
        WaitUntil(100 + VALID + QUIET)
    );
}

#[test]
fn the_browsers_heartbeat_keeps_a_live_writer_holding() {
    let mut d = detector();
    d.fragment(0, person("ana", "first"));
    for on_at in [100, 2_100, 4_100, 6_100] {
        assert_eq!(
            d.typing(on_at, "ana", true),
            WaitUntil(on_at + VALID + QUIET)
        );
    }
    // Past the first `on`'s lapse, the turn is still held.
    assert_eq!(
        d.timer(100 + VALID + QUIET),
        WaitUntil(6_100 + VALID + QUIET)
    );
    assert_eq!(d.timer(6_100 + VALID + QUIET), Deliver(vec!["first"]));
}

#[test]
fn typing_that_never_stops_ends_at_the_hard_deadline() {
    let mut d = detector();
    d.fragment(0, person("ana", "first"));
    let mut now = 100;
    while now < HARD - VALID {
        d.typing(now, "ana", true);
        now += 2_000;
    }
    assert_eq!(d.timer(HARD - 1), WaitUntil(HARD));
    assert_eq!(d.timer(HARD), Deliver(vec!["first"]));
}

#[test]
fn an_off_with_no_on_changes_nothing() {
    let mut d = detector();
    d.fragment(0, person("ana", "hi"));
    assert_eq!(d.typing(1_000, "ana", false), WaitUntil(QUIET));
}

#[test]
fn typing_by_a_bystander_changes_nothing() {
    let mut d = detector();
    d.fragment(0, person("ana", "hi"));
    assert_eq!(d.typing(500, "bo", true), WaitUntil(QUIET));
    assert_eq!(d.typing(900, "bo", false), WaitUntil(QUIET));
    assert_eq!(d.timer(QUIET), Deliver(vec!["hi"]));
    // Nor does typing with nothing pending.
    assert_eq!(d.typing(QUIET + 1, "ana", true), Idle);
}

#[test]
fn typing_said_before_a_message_counts_once_its_writer_writes() {
    let mut d = detector();
    d.typing(0, "ana", true);
    assert_eq!(
        d.fragment(800, person("ana", "hi")),
        WaitUntil(VALID + QUIET)
    );
    assert_eq!(d.typing(810, "ana", false), WaitUntil(810 + QUIET));
}

#[test]
fn an_agents_turn_uses_the_longer_window_and_its_replying_signal_never_holds() {
    let mut d = detector();
    assert_eq!(d.fragment(0, agent("helper", "part one")), WaitUntil(AGENT));
    assert_eq!(d.typing(200, "helper", true), WaitUntil(AGENT));
    assert_eq!(d.typing(4_000, "helper", false), WaitUntil(AGENT));
    assert_eq!(
        d.fragment(4_500, agent("helper", "part two")),
        WaitUntil(4_500 + AGENT)
    );
    assert_eq!(
        d.timer(4_500 + AGENT),
        Deliver(vec!["part one", "part two"])
    );
}

#[test]
fn a_turn_written_by_a_person_and_an_agent_uses_the_agent_window() {
    let mut d = detector();
    assert_eq!(d.fragment(0, person("ana", "a")), WaitUntil(QUIET));
    assert_eq!(
        d.fragment(500, agent("helper", "h")),
        WaitUntil(500 + AGENT)
    );
    assert_eq!(d.timer(500 + AGENT), Deliver(vec!["a", "h"]));
    // The next turn, by people only, is back on the people's window.
    assert_eq!(
        d.fragment(9_000, person("ana", "b")),
        WaitUntil(9_000 + QUIET)
    );
}

#[test]
fn two_people_writing_to_the_agent_share_one_turn() {
    let mut d = detector();
    d.fragment(0, person("ana", "a1"));
    d.fragment(500, person("bo", "b1"));
    // Ana is typing: Bo's quiet does not close the turn.
    assert_eq!(d.typing(600, "ana", true), WaitUntil(600 + VALID + QUIET));
    assert_eq!(d.timer(500 + QUIET), WaitUntil(600 + VALID + QUIET));
    assert_eq!(d.typing(2_000, "ana", false), WaitUntil(2_000 + QUIET));
    // Now Bo types and sends: the window counts from his `off`.
    assert_eq!(
        d.typing(2_500, "bo", true),
        WaitUntil(2_500 + VALID + QUIET)
    );
    d.fragment(3_000, person("bo", "b2"));
    assert_eq!(d.typing(3_000, "bo", false), WaitUntil(3_000 + QUIET));
    assert_eq!(d.timer(3_000 + QUIET), Deliver(vec!["a1", "b1", "b2"]));
}

#[test]
fn a_closed_turn_leaves_no_writer_behind() {
    let mut d = detector();
    d.fragment(0, agent("helper", "h"));
    assert_eq!(d.timer(AGENT), Deliver(vec!["h"]));
    // Neither the agent's longer window nor its activity carries over.
    assert_eq!(
        d.fragment(AGENT + 100, person("ana", "a")),
        WaitUntil(AGENT + 100 + QUIET)
    );
}

#[test]
fn discard_drops_what_is_pending() {
    let mut d = detector();
    d.fragment(0, person("ana", "a"));
    d.typing(100, "ana", true);
    d.discard();
    assert_eq!(d.timer(HARD), Idle);
    assert_eq!(
        d.fragment(HARD + 1, person("ana", "b")),
        WaitUntil(HARD + 1 + QUIET)
    );
}

#[test]
fn a_typing_signal_after_the_deadline_does_not_reopen_the_turn() {
    let mut d = detector();
    d.fragment(0, person("ana", "a"));
    // The tick for 1,500 has not run yet when her `on` arrives at 1,600.
    assert_eq!(d.typing(1_600, "ana", true), Deliver(vec!["a"]));
    assert_eq!(d.timer(1_600), Idle);
}

#[test]
fn a_message_after_the_deadline_opens_the_next_turn() {
    let mut d = detector();
    d.fragment(0, person("ana", "a1"));
    assert_eq!(d.fragment(1_700, person("ana", "a2")), Deliver(vec!["a1"]));
    assert_eq!(d.timer(1_700), WaitUntil(1_700 + QUIET));
    assert_eq!(d.timer(1_700 + QUIET), Deliver(vec!["a2"]));
}

/// A small deterministic generator, so a failing seed can be replayed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The rule written out plainly, as the specification the detector is
/// checked against.
struct Model {
    limits: TurnLimits,
    pending: Vec<u32>,
    opened_at: Millis,
    /// (name, person, last message or stop)
    writers: Vec<(String, bool, Millis)>,
    typing: std::collections::HashMap<String, Millis>,
}

impl Model {
    fn due(&self) -> Millis {
        let window = if self.writers.iter().any(|(_, person, _)| !person) {
            self.limits.agent_quiet_ms
        } else {
            self.limits.quiet_ms
        };
        let quiet_from = self
            .writers
            .iter()
            .map(|(name, person, last)| {
                let stops = match (person, self.typing.get(name)) {
                    (true, Some(on_at)) => on_at + VALID,
                    _ => 0,
                };
                (*last).max(stops)
            })
            .max()
            .unwrap();
        (quiet_from + window).min(self.opened_at + self.limits.max_wait_ms)
    }

    fn close(&mut self) -> Vec<u32> {
        self.writers.clear();
        std::mem::take(&mut self.pending)
    }
}

/// Run one seeded interleaving of messages, typing (with heartbeats, lost
/// `off`s and bystanders), stops and timer ticks, firing every timer exactly
/// when asked. After every answer: a turn is never empty, never later than
/// its hard deadline, never before its window unless a closing clause
/// applies, always by its window when nobody among its writers is typing
/// (liveness), holds exactly what is pending in arrival order, and nothing
/// from a closed turn shapes the next. Returns how many turns were delivered.
fn run_seed(seed: u64) -> usize {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let quiet_ms = 100 + rng.below(2_000);
    let limits = TurnLimits {
        max_messages: 2 + rng.below(5) as usize,
        quiet_ms,
        agent_quiet_ms: quiet_ms + rng.below(4_000),
        max_wait_ms: quiet_ms + rng.below(9_000),
    };
    let mut d: QuietWindow<u32> = QuietWindow::new(limits);
    let mut m = Model {
        limits,
        pending: Vec::new(),
        opened_at: 0,
        writers: Vec::new(),
        typing: Default::default(),
    };
    let mut now: Millis = 0;
    let mut wake: Option<Millis> = None;
    let mut next_id = 0u32;
    let turns = std::cell::Cell::new(0usize);
    let names = ["ana", "bo", "cem", "helper", "bot"];

    // Check what the detector answered against the model, at `now`.
    let check = |verdict: Verdict<u32>, now: Millis, m: &mut Model, wake: &mut Option<Millis>| {
        *wake = None;
        match verdict {
            Deliver(messages) => {
                assert!(!messages.is_empty(), "seed {seed}: empty turn");
                assert!(
                    now <= m.opened_at + limits.max_wait_ms,
                    "seed {seed}: delivered at {now}, after the hard deadline"
                );
                assert!(
                    now >= m.due(),
                    "seed {seed}: delivered at {now}, before {}",
                    m.due()
                );
                assert_eq!(
                    messages,
                    m.close(),
                    "seed {seed}: not what was pending, in order"
                );
                turns.set(turns.get() + 1);
            }
            WaitUntil(at) => {
                assert!(
                    !m.pending.is_empty(),
                    "seed {seed}: a timer with nothing pending"
                );
                assert!(at > now, "seed {seed}: asked to wait for the past");
                let nobody_typing = m.writers.iter().all(|(name, person, _)| {
                    !person || m.typing.get(name).is_none_or(|on_at| on_at + VALID <= now)
                });
                if nobody_typing {
                    // Liveness: by the window after the last activity, which
                    // is a message or a stop no later than now.
                    let last = m.writers.iter().map(|w| w.2).max().unwrap().max(now);
                    let window = if m.writers.iter().any(|w| !w.1) {
                        limits.agent_quiet_ms
                    } else {
                        limits.quiet_ms
                    };
                    let bound = (last + window).min(m.opened_at + limits.max_wait_ms);
                    assert!(at <= bound, "seed {seed}: waits for {at}, past {bound}");
                }
                assert_eq!(
                    at,
                    m.due(),
                    "seed {seed}: waits for {at}, the rule says {}",
                    m.due()
                );
                *wake = Some(at);
            }
            Idle => assert!(
                m.pending.is_empty(),
                "seed {seed}: idle with messages pending"
            ),
        }
    };

    for _ in 0..300 {
        let next = now + rng.below(900);
        while let Some(at) = wake.filter(|at| *at <= next) {
            now = at;
            let verdict = d.timer(now);
            check(verdict, now, &mut m, &mut wake);
        }
        now = next;
        let who = names[rng.below(names.len() as u64) as usize];
        let origin = match who {
            "bot" => Origin::Myself,
            "helper" => Origin::Agent,
            _ => Origin::Person,
        };
        match rng.below(20) {
            0..=7 => {
                let announcement = rng.below(25) == 0;
                let complete = rng.below(25) == 0;
                let id = next_id;
                next_id += 1;
                let fragment = Fragment {
                    message: id,
                    sender: who.to_string(),
                    origin,
                    announcement,
                    complete,
                };
                let verdict = d.fragment(now, fragment);
                let joins = announcement || origin != Origin::Myself;
                if joins {
                    if m.pending.is_empty() {
                        m.opened_at = now;
                    }
                    m.pending.push(id);
                }
                if origin != Origin::Myself && !announcement {
                    match m.writers.iter_mut().find(|w| w.0 == who) {
                        Some(writer) => writer.2 = now,
                        None => m
                            .writers
                            .push((who.to_string(), origin == Origin::Person, now)),
                    }
                }
                let closes = announcement
                    || (joins && complete)
                    || (joins && m.pending.len() >= limits.max_messages);
                if closes {
                    // A closing clause: at once, whatever the window says.
                    assert_eq!(verdict, Deliver(m.close()), "seed {seed}: closing clause");
                    turns.set(turns.get() + 1);
                    wake = None;
                } else {
                    check(verdict, now, &mut m, &mut wake);
                }
            }
            8..=18 => {
                let on = rng.below(3) != 0;
                let verdict = d.typing(now, who, on);
                if on {
                    m.typing.insert(who.to_string(), now);
                } else if let Some(on_at) = m.typing.remove(who) {
                    if let Some(w) = m.writers.iter_mut().find(|w| w.0 == who && w.1) {
                        w.2 = w.2.max(now.min(on_at + VALID));
                    }
                }
                check(verdict, now, &mut m, &mut wake);
            }
            _ => {
                d.discard();
                m.close();
                wake = None;
            }
        }
    }
    while let Some(at) = wake {
        now = at;
        let verdict = d.timer(now);
        check(verdict, now, &mut m, &mut wake);
    }
    assert!(
        m.pending.is_empty(),
        "seed {seed}: a turn was never delivered"
    );
    turns.get()
}

#[test]
fn seeded_interleavings_follow_the_rule_and_keep_the_invariants() {
    let turns: usize = (1..=400).map(run_seed).sum();
    assert!(
        turns > 1_000,
        "the interleavings must actually deliver turns"
    );
}
