//! A loca's lessons on the wire: a lesson proposed for the Vault, where it came from and where it stands.

use serde::{Deserialize, Serialize};

/// Where a proposed lesson came from (the Vault's Lessons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LessonSource {
    /// A reviewer sent a task back with a reason.
    Nogo,
    /// A finished task was reopened.
    Reopen,
    /// A person wrote it.
    Person,
    /// An agent wrote it about its own work.
    Agent,
}

/// Where a lesson stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LessonStatus {
    Proposed,
    /// Written into the Vault's Lessons section.
    Accepted,
    Dismissed,
}

/// A lesson proposed for a loca's Vault: what went wrong once, in a line,
/// waiting for those who run the loca. Nothing is learned without them:
/// only an accepted lesson is written into the Vault, and agents read it
/// there with the rest of the rules. The server never reads it for meaning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonProposal {
    pub id: u64,
    pub room: String,
    pub text: String,
    pub source: LessonSource,
    /// The task it came from (no-go, reopen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<u64>,
    pub proposed_by: String,
    pub proposed_at: u64,
    pub status: LessonStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<u64>,
    /// The Vault revision that took it in, when accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_rev: Option<u64>,
}
