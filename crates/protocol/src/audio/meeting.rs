//! A loca's Meeting on `/audio/ws`: the parts of its frames, its limits and the one line it leaves.
//!
//! The frames themselves are variants of [`super::AudioClientFrame`] and
//! [`super::AudioServerFrame`] whose tag starts with `meeting`, so no Birebir
//! frame changes meaning. Audio flows through the media process
//! (`crate::media`); the server only relays an offer and its answer per seat.
use serde::Serialize;

/// The most seats a meeting holds; a seat held away counts.
pub const MEETING_CAP: u8 = crate::media::MAX_CAP;
/// The largest `meeting_answer` session description.
pub const MAX_MEETING_SDP: usize = 16 * 1024;
/// The feature `ready.features` carries while a media process is connected.
pub const MEETING_FEATURE: &str = "meeting";
/// Beside it, where the media process carries a shared screen.
pub const MEETING_SCREEN_FEATURE: &str = "meeting_screen";

/// One meeting in `meetings`: no names, only that one runs and how full it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingSummary {
    pub room: String,
    pub count: u32,
    /// When the meeting started, Unix time in milliseconds.
    pub started_at: u64,
    pub full: bool,
    /// How many agents sit in it (a count, no names); not among the twelve.
    pub agents: u32,
    /// Its transcript is on, or a pause of it not confirmed yet: a newcomer
    /// is told before joining.
    pub transcript: bool,
    /// People may be called into it: the loca's `meeting` extension is on.
    pub calls: bool,
}

/// One person on `meeting_callable`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingCallee {
    pub principal_id: String,
    pub name: String,
    /// They hold a seat in the loca already.
    pub seated: bool,
    /// The asker's own call to them rings now.
    pub calling: bool,
}

/// The most agents one meeting holds, outside the twelve seats.
pub const MEETING_AGENT_CAP: usize = 3;

/// An agent brought into a meeting (`meeting_roster.agents`): a seat with no
/// sound, no seat number and no media connection. It is written to and
/// answers in writing, in the loca.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingAgent {
    pub principal_id: String,
    pub name: String,
    /// The display name of the person who brought it in.
    pub added_by: String,
}

/// A seat's state on the roster.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingSeatState {
    /// Seated; the media connection is not up yet (or is being rebuilt).
    Connecting,
    /// The media process reports the seat's connection up.
    Connected,
    /// The person's channel is gone; the seat is held for them.
    Away,
}

/// One person on `meeting_roster`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingPerson {
    pub principal_id: String,
    pub name: String,
    pub seat: u8,
    /// Their moderation rank in this loca: 0 none, 1 Operator, 2 Smaster,
    /// 3 Master (the numbers of `started_by_rank`). The page offers acts on
    /// others by it; the server still decides each.
    pub rank: u8,
    pub state: MeetingSeatState,
    pub muted: bool,
    /// Who muted this person, while the mute is someone else's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted_by: Option<String>,
    /// When the hand went up (unix ms); the queue is ordered by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hand_at: Option<u64>,
}

/// The line a meeting leaves in its loca when its last seat goes:
/// `Meeting · 4 people · 12 min`, `Meeting · 1 person · 3 min` (a meeting of
/// one person leaves a line only when it had a transcript). `peak` is the
/// most seats it ever held and `minutes` its whole minutes, at least one.
pub fn meeting_line_text(peak: u32, minutes: u64) -> String {
    let people = if peak == 1 { "person" } else { "people" };
    format!("Meeting · {peak} {people} · {} min", minutes.max(1))
}

/// The line a call into a meeting leaves in the loca when it gave a seat:
/// who has it, and at whose call.
pub fn called_in_line_text(name: &str, by: &str) -> String {
    format!("Meeting · @{name} has a seat, called in by @{by}")
}

/// Whether a `call` line's text is [`meeting_line_text`]'s.
pub fn is_meeting_line_text(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("Meeting · ") else {
        return false;
    };
    let Some((people, minutes)) = rest
        .split_once(" people · ")
        .filter(|(people, _)| *people != "1")
        .or_else(|| rest.split_once(" person · ").filter(|(one, _)| *one == "1"))
    else {
        return false;
    };
    let Some(minutes) = minutes.strip_suffix(" min") else {
        return false;
    };
    let number = |part: &str| {
        !part.is_empty()
            && !part.starts_with('0')
            && part.len() <= 9
            && part.bytes().all(|b| b.is_ascii_digit())
    };
    number(people) && number(minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_the_server_takes_is_one_media_takes() {
        const { assert!(MAX_MEETING_SDP <= crate::media::MAX_ANSWER_SDP_BYTES) };
    }

    #[test]
    fn the_line_says_people_then_minutes_and_is_told_apart() {
        assert_eq!(meeting_line_text(4, 12), "Meeting · 4 people · 12 min");
        assert_eq!(meeting_line_text(2, 0), "Meeting · 2 people · 1 min");
        assert_eq!(meeting_line_text(1, 3), "Meeting · 1 person · 3 min");
        for text in [
            "Meeting · 4 people · 12 min",
            "Meeting · 12 people · 1 min",
            "Meeting · 2 people · 600 min",
            "Meeting · 1 person · 1 min",
        ] {
            assert!(is_meeting_line_text(text), "{text}");
        }
        for text in [
            "Meeting · 4 people · 12",
            "Meeting ·  people · 12 min",
            "Meeting · 04 people · 12 min",
            "meeting · 4 people · 12 min",
            "Meeting · 4 people · 12 min extra",
            "Meeting · 4 people · 0 min",
            "Audio call · 3:12",
            "Meeting · 1 people · 1 min",
            "Meeting · 2 person · 1 min",
            &called_in_line_text("ada", "deniz"),
        ] {
            assert!(!is_meeting_line_text(text), "{text}");
        }
    }
}
