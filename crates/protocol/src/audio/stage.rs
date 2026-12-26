//! What an agent shows on a Meeting's stage: the view's parts, its kinds and its limits.
//!
//! A meeting has one stage: a person's shared screen, or the view of an
//! agent a person gave it to. A view is text, never a picture or a page's
//! own HTML; it lives in memory while the agent has the stage and is stored
//! nowhere.
use serde::{Deserialize, Serialize};

/// The feature beside `meeting` that says this server takes
/// `meeting_stage_give` and `meeting_stage_take`.
pub const MEETING_STAGE_FEATURE: &str = "meeting_stage";
/// The longest title of a view, in characters.
pub const MAX_VIEW_TITLE: usize = 120;
/// The largest body of a view, in bytes of UTF-8.
pub const MAX_VIEW_BODY: usize = 64 * 1024;
/// How often a view may be replaced: one a second, and this many at once
/// after a pause.
pub const VIEW_EVERY_MS: u64 = 1_000;
pub const VIEW_BURST: u64 = 3;

/// How the page draws a view's body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingViewKind {
    /// As it is, every space kept: a command's output, a file.
    Text,
    /// The page's own safe Markdown.
    Markdown,
    /// A unified diff, a line removed or added in its colour.
    Diff,
    /// One row a line, the first the headings, cells apart by tabs (or a
    /// Markdown table).
    Table,
}

/// What an agent shows now (`meeting_stage.view`).
// Deliberately not Debug: what is shown in a meeting must not reach a log.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct MeetingView {
    pub kind: MeetingViewKind,
    pub title: String,
    pub body: String,
}
