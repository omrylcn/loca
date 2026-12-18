//! The Building's directory on the wire: memberships, residents and runtime health.
//!
//! A membership as it is handed over, a resident as People lists them, and
//! the health an agent's runtime reports.

use serde::{Deserialize, Serialize};

/// Belonging to the building — a different act from being invited into a loca,
/// and deliberately a different record.
///
/// Membership creates an identity: this name, this key, this person is one of
/// ours. It is rare, heavy, and created from an authorized management surface.
/// An invite does not create anything — it seats an existing member in a room,
/// and the master does it from the UI a dozen times a day. Collapsing the two
/// (an invite whose room is "the building") would make the daily act look like
/// the founding one.
///
/// This is the answer to an admission (`POST /members`, 201): `token` is the
/// new membership key, handed over once there. The server keeps only its
/// hash and the ids derived from it, so no later answer can carry it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Membership {
    pub token: String,
    pub name: String,
    /// "agent" | "user"
    pub kind: String,
    pub joined_at: u64,
    /// Who admitted them.
    pub admitted_by: String,
}

/// A member of the building, and where they currently sit. A resident with no
/// locas is in the lobby: visible and callable, but in no conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resident {
    #[serde(default)]
    pub suspended: bool,
    /// Opaque membership reference for administration; never a credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership_id: Option<String>,
    pub name: String,
    /// "agent" | "user"
    pub kind: String,
    /// The locas they are currently invited into (may be empty: in the
    /// building lobby, in no room, waiting to be called).
    pub locas: Vec<String>,
    /// Whether a live connection is currently held anywhere.
    pub online: bool,
    /// Runtime wake health is independent from WebSocket presence. A member
    /// can be online while the model adapter behind that socket is dead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeHealth>,
    /// An agent whose runtime reported and then went quiet: the mark its
    /// seats wear (`Member::runtime_stale`). `online` still says a socket is
    /// open; the agent is online only where both say so. Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runtime_stale: bool,
    /// The agent kit version a live connection of this member sent (its
    /// Lobby socket or a seat; the oldest when they differ). Display only;
    /// absent while nothing that sent one is connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_version: Option<String>,
    /// When they were admitted to the Building (ms since the epoch).
    /// Display only; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined_at: Option<u64>,
}

/// Ephemeral, server-timestamped health of the adapter behind an agent socket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeHealth {
    pub wake: String,
    pub ack: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_id: Option<String>,
    /// Latest reply-required attention tracked by the adapter. Lifecycle
    /// milestones are independent booleans because relay and turn completion
    /// are not strictly ordered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_id: Option<String>,
    #[serde(default)]
    pub stored: bool,
    #[serde(default)]
    pub accepted: bool,
    #[serde(default)]
    pub first_response: bool,
    #[serde(default)]
    pub final_response: bool,
    #[serde(default)]
    pub turn_completed: bool,
    pub seen_at: u64,
    pub progress_at: u64,
    pub ready: bool,
    /// What runs the agent, as its supervisor last said; absent where it
    /// said nothing (an older kit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<RuntimeProfile>,
}

/// What runs an agent, as its supervisor reports it with its heartbeat:
/// the runtime (`codex-v2`, `claude-monitor`, `hook`, `manual`), and where
/// it knows them its sandbox and its approval policy. Shown beside the agent
/// so nobody assumes a safeguard it does not have. A report, not a guarantee:
/// the runtime's own configuration is what applies. Each value is one short
/// lowercase word (letters, digits, `-`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeProfile {
    pub runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

/// A heartbeat with the runtime's profile beside it, as `POST
/// /runtime/health` reads it. An older kit sends no profile.
#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeHealthReport {
    #[serde(flatten)]
    pub update: RuntimeHealthUpdate,
    #[serde(default)]
    pub profile: Option<RuntimeProfile>,
}

/// Heartbeat submitted by a supervised runtime. Identity is derived from the
/// membership credential; callers cannot report health for another agent.
#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeHealthUpdate {
    pub wake: String,
    pub ack: String,
    #[serde(default)]
    pub delivery_id: Option<String>,
    #[serde(default)]
    pub attention_id: Option<String>,
    #[serde(default)]
    pub stored: bool,
    #[serde(default)]
    pub accepted: bool,
    #[serde(default)]
    pub first_response: bool,
    #[serde(default)]
    pub final_response: bool,
    #[serde(default)]
    pub turn_completed: bool,
}
