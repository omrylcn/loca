//! A Meeting's transcript on the wire: its lines, its state on the roster, and the limits of what is kept and read.
//!
//! A line is what a seat said (`said`), speech not turned into text and why
//! (`gap`), or an event of the transcript itself (`on`, `paused`, `resumed`)
//! and of the agents in the meeting (`agent_in`, `agent_out`). Lines are
//! stored before they are shown and kept [`TRANSCRIPT_KEEP_MS`] from the
//! meeting's start. Sound is never kept; only room-server maps a seat to a
//! person.
use serde::{Deserialize, Serialize};

/// How long a meeting's text is kept, counted from the meeting's start.
pub const TRANSCRIPT_KEEP_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// The extension that lets people in a loca's Meeting turn its transcript on.
pub const TRANSCRIPT_EXTENSION: &str = "transcript";
/// The most bytes of line text one read returns (about 1.5k tokens); `more`
/// says there is the rest.
pub const TRANSCRIPT_READ_BYTES: usize = 6 * 1024;
/// The most lines one read returns.
pub const TRANSCRIPT_READ_LINES: usize = 500;
/// How long a speaker may strike their own line (2b).
pub const STRIKE_WITHIN_MS: u64 = 24 * 60 * 60 * 1000;

/// What a line of a transcript is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingLineKind {
    /// A seat's words, under the name of the person seated there.
    Said,
    /// Speech not turned into text; `text` says why (`busy`, `down`,
    /// `refused`, `media`, `restart`, `echo`: it was an agent's answer read
    /// aloud, heard through the microphone).
    Gap,
    /// A person turned the transcript on.
    On,
    /// Paused by a person (named), or by the server (`text`: `restart`,
    /// `extension_off`).
    Paused,
    /// A person resumed it.
    Resumed,
    /// An agent was brought into the meeting (named).
    AgentIn,
    /// An agent left the meeting.
    AgentOut,
}

impl MeetingLineKind {
    pub const ALL: [MeetingLineKind; 7] = [
        Self::Said,
        Self::Gap,
        Self::On,
        Self::Paused,
        Self::Resumed,
        Self::AgentIn,
        Self::AgentOut,
    ];

    /// The stored and wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Said => "said",
            Self::Gap => "gap",
            Self::On => "on",
            Self::Paused => "paused",
            Self::Resumed => "resumed",
            Self::AgentIn => "agent_in",
            Self::AgentOut => "agent_out",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }

    /// Speech (`said`, `gap`), as opposed to an event of the transcript.
    pub fn spoken(self) -> bool {
        matches!(self, Self::Said | Self::Gap)
    }
}

/// One line of a meeting's transcript. `id` rises across the Building: it
/// is the cursor of a reader. `from` and `to` are Unix milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingLine {
    pub id: u64,
    /// The meeting (its `started_at`); one runs per loca at a time.
    pub started_at: u64,
    pub kind: MeetingLineKind,
    /// The speaker of `said`, the person of `on`, `paused` and `resumed`,
    /// or the agent of `agent_in` and `agent_out`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_id: Option<String>,
    /// That principal's display name when the line was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub from: u64,
    pub to: u64,
    /// The words of `said` (empty once struck), the reason of `gap` and of
    /// a `paused` the server made; empty otherwise.
    pub text: String,
    /// The agents this line woke by name, as `@name` chips show it (2b).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<String>,
    /// Its speaker struck it: its words are gone (2b).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub struck: bool,
}

/// Whether the transcript reaches a speech-to-text engine now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriberState {
    /// The engine answers.
    Up,
    /// The engine turned speech away a moment ago; lines may be missing.
    Busy,
    /// No transcriber: none connected, a media process too old to copy
    /// sound, or an engine that does not answer.
    Down,
}

/// Where a meeting's transcript stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptState {
    /// Never turned on in this meeting.
    Off,
    On,
    Paused,
}

/// `meeting_roster.transcript`: always present.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingTranscript {
    pub state: TranscriptState,
    /// The display name of the person who turned it on, paused or resumed
    /// it last; absent while off, or when the server paused it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The people whose words are left out, by principal id: the
    /// transcriber confirmed that nothing of theirs reaches it.
    pub left_out: Vec<String>,
    /// The people who asked to be left out whose words the transcriber has
    /// not confirmed leaving out yet: what they say may still be turned into
    /// text (and is not shown). Absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leaving_out: Vec<String>,
    /// A person paused it and the transcriber has not confirmed it yet:
    /// `state` stays `on` until it has. Absent when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pausing: bool,
    pub transcriber: TranscriberState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_kind_reads_back_from_its_name() {
        for kind in MeetingLineKind::ALL {
            assert_eq!(MeetingLineKind::parse(kind.as_str()), Some(kind));
            let wire = serde_json::to_value(kind).expect("kind");
            assert_eq!(wire, kind.as_str());
        }
        assert_eq!(MeetingLineKind::parse("note"), None);
        assert!(MeetingLineKind::Said.spoken() && MeetingLineKind::Gap.spoken());
        assert!(!MeetingLineKind::On.spoken());
    }

    #[test]
    fn a_line_leaves_out_what_it_does_not_have() {
        let line = MeetingLine {
            id: 3,
            started_at: 10,
            kind: MeetingLineKind::Gap,
            principal_id: None,
            name: None,
            from: 11,
            to: 12,
            text: "busy".into(),
            named: Vec::new(),
            struck: false,
        };
        assert_eq!(
            serde_json::to_value(&line).expect("line"),
            serde_json::json!({"id": 3, "started_at": 10, "kind": "gap", "from": 11, "to": 12, "text": "busy"})
        );
    }
}
