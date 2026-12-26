//! What goes into the meeting book and what comes out of it, as plain values.
use std::collections::BTreeSet;

use protocol::audio::AudioServerFrame;
use protocol::media::{CallId, ToMedia};
use protocol::scribe::ToScribe;

use crate::store::messages::meeting_text::NewLine;

/// A personal audio socket, as numbered by the audio channel.
pub(crate) type SocketId = u64;

/// The moment of a change, in two clocks. `mono` (milliseconds from an
/// `Instant` the caller holds) times every wait; `wall` (unix milliseconds)
/// is only stamped on what is shown: a meeting's start, a hand, the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Now {
    pub mono: u64,
    pub wall: u64,
}

/// A join as the channel hands it over, after it checked who may join.
pub(crate) struct JoinRequest<'a> {
    pub room: &'a str,
    pub principal: &'a str,
    /// Display name for the roster.
    pub name: &'a str,
    pub conn: &'a str,
    pub socket: SocketId,
    /// Take the seat over from this person's other page.
    pub replace: bool,
    /// The joiner's moderation rank, recorded when the join starts a meeting.
    pub rank: u8,
    /// The media call a meeting this join starts gets.
    pub call: CallId,
    /// What a returning page says of its seat.
    pub claim: Option<Claim>,
    /// The page takes a shared screen: its offer may have the video lines.
    pub screen: bool,
}

/// A returning page's seat, the key it was given for it, and its own
/// microphone and hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Claim {
    pub seat: u8,
    pub key: String,
    pub muted: bool,
    pub hand: bool,
}

/// Why a frame was refused; `code` is the `meeting_error` frame's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    Full,
    NotSeated,
    Forbidden,
    Off,
    Unavailable,
    Elsewhere,
    Busy,
    Rate,
    BadAnswer,
    /// Another person shares their screen, or an agent has the stage.
    Sharing,
    /// The agent is not connected to the loca now.
    Away,
    /// The agent's messages wait for approval here (its Outbox).
    Held,
    /// The loca has no free seat to give the person called.
    NoSeat,
    /// The meeting calls as many people as it may at a time.
    TooMany,
}

impl Refusal {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::NotSeated => "not_seated",
            Self::Forbidden => "forbidden",
            Self::Off => "off",
            Self::Unavailable => "unavailable",
            Self::Elsewhere => "elsewhere",
            Self::Busy => "busy",
            Self::Rate => "rate",
            Self::BadAnswer => "bad_answer",
            Self::Sharing => "sharing",
            Self::Away => "away",
            Self::Held => "held",
            Self::NoSeat => "no_seat",
            Self::TooMany => "too_many",
        }
    }
}

/// Why a person is out (`meeting_left.reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftReason {
    Left,
    Replaced,
    EligibilityChanged,
    Ended,
    Lost,
    Evicted,
}

impl LeftReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Replaced => "replaced",
            Self::EligibilityChanged => "eligibility_changed",
            Self::Ended => "ended",
            Self::Lost => "lost",
            Self::Evicted => "evicted",
        }
    }
}

/// Something the caller does with the book's answer, in the order given.
/// Not Debug: a frame may carry a relay credential (`AudioServerFrame`).
#[derive(Clone)]
pub(crate) enum Effect {
    /// One frame to one socket.
    Send {
        to: SocketId,
        frame: AudioServerFrame,
    },
    /// The meeting's new roster: to every socket seated in it and every
    /// person of the loca who has it open (`sweep.rs`).
    Roster {
        room: String,
        frame: AudioServerFrame,
    },
    /// One message to the media process.
    Media(ToMedia),
    /// One message to the transcriber (`loca-scribe`).
    Scribe(ToScribe),
}

/// A meeting that ended, for its one line in the loca. `ended_at` is the
/// last moment (wall clock) anybody was present in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    pub room: String,
    pub started_at: u64,
    pub ended_at: u64,
    pub peak: usize,
    /// It had a transcript: its line is written whatever its length or size,
    /// and names it (D11).
    pub transcribed: bool,
}

/// What a change did.
#[derive(Default)]
pub(crate) struct Outcome {
    /// Calls closed that had evictions: their stored rows go. A call with
    /// none is not asked to delete anything (review 3, S4).
    pub closed: Vec<CallId>,
    pub effects: Vec<Effect>,
    /// Locas whose `meetings` summary changed: a meeting started or ended,
    /// or its count changed.
    pub changed: BTreeSet<String>,
    pub ended: Vec<Ended>,
    /// Transcript event lines to write under the lock and show (MEET-9).
    pub lines: Vec<NewLine>,
}

impl Outcome {
    pub(crate) fn send(&mut self, to: SocketId, frame: AudioServerFrame) {
        self.effects.push(Effect::Send { to, frame });
    }

    pub(crate) fn media(&mut self, message: ToMedia) {
        self.effects.push(Effect::Media(message));
    }

    pub(crate) fn scribe(&mut self, message: ToScribe) {
        self.effects.push(Effect::Scribe(message));
    }

    pub(crate) fn merge(&mut self, other: Outcome) {
        self.closed.extend(other.closed);
        self.effects.extend(other.effects);
        self.changed.extend(other.changed);
        self.ended.extend(other.ended);
        self.lines.extend(other.lines);
    }
}

/// One seat, for the channel's checks of who may stay and who may act.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Participant {
    pub room: String,
    pub principal: String,
    pub name: String,
    pub conn: String,
    pub seat: u8,
    /// `None` while the seat is held away.
    pub socket: Option<SocketId>,
}

/// A meeting a starting server takes back from the media process: its call
/// id named this loca, this start and this starter's rank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Adopted {
    pub room: String,
    pub started_at: u64,
    pub started_by_rank: u8,
    /// Who was evicted from it before the restart (the one stored thing).
    pub evicted: std::collections::BTreeSet<String>,
    /// Those rows could not be read: nobody not seated may come in until
    /// they are (review 4, S1).
    pub evictions_unread: bool,
    /// It has transcript lines: it comes back with its transcript paused.
    pub transcribed: bool,
}
