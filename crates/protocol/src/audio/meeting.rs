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

/// One meeting in `meetings`: no names, only that one runs and how full it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingSummary {
    pub room: String,
    pub count: u32,
    /// When the meeting started, Unix time in milliseconds.
    pub started_at: u64,
    pub full: bool,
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
/// `Meeting · 4 people · 12 min`. `peak` is the most seats it ever held and
/// `minutes` its whole minutes, at least one.
pub fn meeting_line_text(peak: u32, minutes: u64) -> String {
    format!("Meeting · {peak} people · {} min", minutes.max(1))
}

/// Whether a `call` line's text is [`meeting_line_text`]'s.
pub fn is_meeting_line_text(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("Meeting · ") else {
        return false;
    };
    let Some((people, minutes)) = rest.split_once(" people · ") else {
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
        for text in [
            "Meeting · 4 people · 12 min",
            "Meeting · 12 people · 1 min",
            "Meeting · 2 people · 600 min",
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
        ] {
            assert!(!is_meeting_line_text(text), "{text}");
        }
    }
}
