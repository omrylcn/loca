//! A poll in a loca's chat on the wire: opening one, adding an option, a ballot, the state the `poll` frame carries, and its lines.
//!
//! A poll is a message of kind `poll` whose text reads as a plain question
//! with numbered options, so a client that knows nothing of polls still
//! shows it. Its id is that message's id. Who voted for what is told only
//! in a named poll: an anonymous one shows counts, the number of voters and
//! each reader's own choice, to that reader alone.

use serde::{Deserialize, Serialize};

/// The longest question, in characters, after trimming.
pub const POLL_QUESTION_MAX: usize = 200;
/// The longest option, in characters, after trimming.
pub const POLL_OPTION_MAX: usize = 80;
/// A poll has at least this many options.
pub const POLL_OPTIONS_MIN: usize = 2;
/// A poll has at most this many options.
pub const POLL_OPTIONS_MAX: usize = 10;
/// The latest `closes_at` a poll may name: thirty days from its opening.
pub const POLL_LONGEST_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Body of `POST /rooms/{id}/polls`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPoll {
    pub question: String,
    pub options: Vec<String>,
    /// Several options may be chosen; one when false.
    #[serde(default)]
    pub multiple: bool,
    /// Nobody is shown who voted for what.
    #[serde(default)]
    pub anonymous: bool,
    /// Unix milliseconds at which the poll closes by itself; it stays open
    /// until someone closes it when absent.
    #[serde(default)]
    pub closes_at: Option<u64>,
}

impl OpenPoll {
    /// The poll as it is kept (question and options trimmed), or why it is
    /// refused, at `now`.
    pub fn checked(&self, now: u64) -> Result<OpenPoll, &'static str> {
        let question = self.question.trim();
        if question.is_empty() {
            return Err("a poll needs a question");
        }
        if question.chars().count() > POLL_QUESTION_MAX {
            return Err("a poll's question is at most 200 characters");
        }
        if !(POLL_OPTIONS_MIN..=POLL_OPTIONS_MAX).contains(&self.options.len()) {
            return Err("a poll has 2 to 10 options");
        }
        let mut options: Vec<String> = Vec::with_capacity(self.options.len());
        for option in &self.options {
            let option = checked_option(option)?;
            let folded = option.to_lowercase();
            if options.iter().any(|kept| kept.to_lowercase() == folded) {
                return Err("two options of a poll say the same");
            }
            options.push(option.to_string());
        }
        if let Some(at) = self.closes_at {
            if at <= now {
                return Err("a poll's closing time must be in the future");
            }
            if at - now > POLL_LONGEST_MS {
                return Err("a poll closes at most 30 days from now");
            }
        }
        Ok(OpenPoll {
            question: question.to_string(),
            options,
            multiple: self.multiple,
            anonymous: self.anonymous,
            closes_at: self.closes_at,
        })
    }
}

/// An option trimmed, or why it is refused: empty, or over `POLL_OPTION_MAX`.
fn checked_option(option: &str) -> Result<&str, &'static str> {
    let option = option.trim();
    if option.is_empty() {
        return Err("an option of a poll cannot be empty");
    }
    if option.chars().count() > POLL_OPTION_MAX {
        return Err("an option of a poll is at most 80 characters");
    }
    Ok(option)
}

/// Body of `POST /rooms/{id}/polls/{poll_id}/options`: one option more, added
/// to an open poll by whoever may vote in it, at the end of its list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddPollOption {
    pub text: String,
}

impl AddPollOption {
    /// The option as it is kept (trimmed), or why it is refused; whether the
    /// poll has room for it, or has it already, is the poll's to say.
    pub fn checked(&self) -> Result<String, &'static str> {
        checked_option(&self.text).map(str::to_string)
    }
}

/// Body of `POST /rooms/{id}/polls/{poll_id}/vote`: the indexes of the
/// options chosen (from 0). It replaces the caller's ballot; an empty list
/// takes it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollVote {
    pub choices: Vec<u32>,
}

/// One option of a poll, with how many chose it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOption {
    pub text: String,
    pub count: u32,
    /// Who chose it, by name; only in a named poll (absent in an anonymous one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voters: Option<Vec<String>>,
    /// Who added it after the poll opened, by name; only in a named poll
    /// (absent in an anonymous one, and on the opener's own options).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_by: Option<String>,
}

/// A poll as everyone in its loca sees it: the `poll` frame's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    /// The id of the poll's message.
    pub id: u64,
    pub room: String,
    pub question: String,
    pub options: Vec<PollOption>,
    pub multiple: bool,
    pub anonymous: bool,
    /// The opener's name.
    pub opened_by: String,
    pub opened_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closes_at: Option<u64>,
    /// When it closed; absent while it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
    /// Who closed it; absent while it is open and when its time closed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<String>,
    /// How many have a ballot in it.
    pub voters: u32,
}

/// A poll as one reader sees it (`GET /rooms/{id}/polls` and the answers
/// to opening, voting and closing): its state, and that reader's own ballot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollView {
    #[serde(flatten)]
    pub poll: Poll,
    /// The reader has a ballot in it.
    pub voted: bool,
    /// The options the reader chose (empty when not voted).
    pub mine: Vec<u32>,
    /// The reader has added an option to it (one each).
    #[serde(default)]
    pub added: bool,
}

/// An open poll the reader has not voted in (`GET /polls/unvoted`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnvotedPoll {
    pub id: u64,
    pub question: String,
    pub opened_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closes_at: Option<u64>,
}

/// The polls of one loca the reader has not voted in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnvotedLoca {
    pub room: String,
    pub polls: Vec<UnvotedPoll>,
}

/// How far away `ms` is, in the words a poll's line uses: `45 min`, `5 h`, `3 days`.
fn span(ms: u64) -> String {
    let minutes = ms.div_ceil(60_000).max(1);
    if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 48 * 60 {
        format!("{} h", minutes.div_ceil(60))
    } else {
        format!("{} days", minutes.div_ceil(24 * 60))
    }
}

/// The text of a poll's message: the question, the options numbered from 1,
/// and how it is answered. `closes_in` is the time left until `closes_at`.
pub fn poll_text(poll: &OpenPoll, closes_in: Option<u64>) -> String {
    let mut text = format!("Poll: {}", poll.question);
    for (n, option) in poll.options.iter().enumerate() {
        text.push_str(&format!("\n{}. {option}", n + 1));
    }
    text.push('\n');
    text.push_str(if poll.multiple {
        "Several choices"
    } else {
        "One choice"
    });
    text.push_str(if poll.anonymous {
        " · anonymous"
    } else {
        " · names shown"
    });
    if let Some(left) = closes_in {
        text.push_str(&format!(" · closes in {}", span(left)));
    }
    text
}

/// The quiet line an option added to a poll leaves in its loca: its number
/// from 1, as the poll's text numbers them, and its words. Never a name.
pub fn poll_option_added_text(number: usize, option: &str) -> String {
    format!("Option {number} added: {option}")
}

/// The line a poll leaves in its loca when it closes: the question, each
/// option with its count, and how many voted. Never a name.
pub fn poll_result_text(poll: &Poll) -> String {
    let mut text = format!("Poll closed: {}", poll.question);
    for (n, option) in poll.options.iter().enumerate() {
        text.push_str(&format!("\n{}. {} · {}", n + 1, option.text, option.count));
    }
    text.push('\n');
    text.push_str(&match poll.voters {
        0 => "Nobody voted".to_string(),
        1 => "1 voter".to_string(),
        n => format!("{n} voters"),
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn asked(options: &[&str]) -> OpenPoll {
        OpenPoll {
            question: "  Which day suits the release?  ".into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            multiple: false,
            anonymous: false,
            closes_at: None,
        }
    }

    #[test]
    fn a_poll_is_trimmed_and_held_to_its_bounds() {
        let kept = asked(&[" Monday ", "Tuesday"]).checked(NOW).unwrap();
        assert_eq!(kept.question, "Which day suits the release?");
        assert_eq!(kept.options, ["Monday", "Tuesday"]);
        assert!(asked(&["Monday"]).checked(NOW).is_err(), "one option");
        let eleven: Vec<String> = (0..11).map(|n| format!("day {n}")).collect();
        let eleven: Vec<&str> = eleven.iter().map(String::as_str).collect();
        assert!(asked(&eleven).checked(NOW).is_err(), "eleven options");
        assert!(
            asked(&["Monday", "monday "]).checked(NOW).is_err(),
            "same option twice"
        );
        assert!(
            asked(&["Monday", " "]).checked(NOW).is_err(),
            "an empty option"
        );
        let long = "x".repeat(81);
        assert!(
            asked(&["Monday", &long]).checked(NOW).is_err(),
            "a long option"
        );
        let mut blank = asked(&["Monday", "Tuesday"]);
        blank.question = "   ".into();
        assert!(blank.checked(NOW).is_err(), "no question");
        blank.question = "q".repeat(201);
        assert!(blank.checked(NOW).is_err(), "a long question");
        let mut timed = asked(&["Monday", "Tuesday"]);
        timed.closes_at = Some(NOW);
        assert!(timed.checked(NOW).is_err(), "closes now");
        timed.closes_at = Some(NOW + POLL_LONGEST_MS + 1);
        assert!(timed.checked(NOW).is_err(), "closes after 30 days");
        timed.closes_at = Some(NOW + POLL_LONGEST_MS);
        assert!(timed.checked(NOW).is_ok(), "closes in 30 days");
    }

    #[test]
    fn an_added_option_is_trimmed_and_held_to_an_options_bounds() {
        let add = |text: &str| AddPollOption { text: text.into() }.checked();
        assert_eq!(add("  Friday ").unwrap(), "Friday");
        assert!(add("   ").is_err(), "empty");
        assert!(add(&"x".repeat(81)).is_err(), "long");
        assert!(add(&"x".repeat(80)).is_ok());
        assert_eq!(
            poll_option_added_text(4, "Friday"),
            "Option 4 added: Friday"
        );
    }

    #[test]
    fn a_poll_reads_as_text_to_a_client_that_knows_no_polls() {
        let mut poll = asked(&["Monday", "Tuesday"]).checked(NOW).unwrap();
        assert_eq!(
            poll_text(&poll, None),
            "Poll: Which day suits the release?\n1. Monday\n2. Tuesday\nOne choice · names shown"
        );
        poll.multiple = true;
        poll.anonymous = true;
        assert_eq!(
            poll_text(&poll, Some(3 * 60 * 60 * 1000)),
            "Poll: Which day suits the release?\n1. Monday\n2. Tuesday\n\
             Several choices · anonymous · closes in 3 h"
        );
        assert!(poll_text(&poll, Some(90_000)).ends_with("closes in 2 min"));
        assert!(poll_text(&poll, Some(5 * 24 * 3_600_000)).ends_with("closes in 5 days"));
    }
}
