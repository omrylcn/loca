//! An agent's answer read aloud in a Meeting: the parts of `meeting_voice`, the feature that says it, and its limits.
//!
//! The server decides when an answer is read, by whom it is stopped and when
//! it is over; every page reads it with its own browser's voice. Nothing here
//! is stored: an answer is an ordinary message of the loca, and what is said
//! of its reading lives in memory with the meeting.
use serde::Serialize;

/// The feature beside `meeting` that says this server sends `meeting_voice`
/// and takes `meeting_voice_heard`, `meeting_voice_talk` and
/// `meeting_voice_stop`.
pub const MEETING_VOICE_FEATURE: &str = "meeting_voice";
/// The longest an answer is read aloud.
pub const VOICE_LIMIT_MS: u64 = 30_000;
/// The most of an answer's text a page is sent to read, in bytes of UTF-8;
/// the whole answer is the loca's message.
pub const MAX_VOICE_TEXT: usize = 4 * 1024;

/// An answer that is read aloud, or waits to be.
// Deliberately not Debug: an answer's words must not reach a log.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct VoiceAnswer {
    /// The agent's principal id and its name.
    pub agent: String,
    pub name: String,
    /// The answer's message id in the loca.
    pub message: u64,
    /// The words to read: only in the frame that starts the reading. A page
    /// that gets the answer without them shows that it is read and reads
    /// nothing itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// An answer whose reading, or waiting, is over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VoiceEnd {
    pub agent: String,
    pub name: String,
    pub message: u64,
    /// `read`, `unread` (nobody's page read it, or it waited too long),
    /// `limit`, `stopped`, `talk` (a person began to talk), `left` (the agent
    /// or the loca's Meeting went).
    pub why: &'static str,
    /// The person who stopped it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}
