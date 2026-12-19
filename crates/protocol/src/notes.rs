//! A loca's notes on the wire: a note with the id that tells it from any other, and the bodies that write one.

use crate::SenderType;
use serde::{Deserialize, Serialize};

/// A living note: a keyed, editable piece of project state. Unlike a chat
/// message (append-only), a note is *updated in place* — "what changed about
/// the project" lives here. Keyed by `key`, unique within a room.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    /// Which note this is: 16 random hex characters given at creation, kept
    /// by every update and never reused. The key is only its name: a note
    /// made again under a key has another id. Absent on a past version.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Its name within the room, e.g. "api-schema", "deploy-status".
    pub key: String,
    pub title: String,
    /// Markdown/plain body — the current state of this note.
    pub body: String,
    /// Who may write it (empty: anyone); the operator's list, and soft: see server.
    #[serde(default)]
    pub can_write: Vec<String>,
    /// Who last wrote it, and when (unix ms).
    pub updated_by: String,
    pub updated_at: u64,
    /// Monotonic bump on every write; lets clients detect changes / order.
    pub rev: u64,
}

/// Body of `POST /rooms/{id}/notes` (create) — the note must not exist yet.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateNote {
    pub key: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Compatibility claim from older clients. Authenticated HTTP routes
    /// replace it with the actor derived from the session/invite credential.
    pub by: String,
    #[serde(default)]
    pub by_type: Option<SenderType>,
    #[serde(default)]
    pub can_write: Vec<String>,
}

/// Body of `PUT /rooms/{id}/notes/{key}` (update): `None` leaves a field; `can_write`
/// counts only with operator authority, from the credential, never the body.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateNote {
    /// The note this was written for (`Note::id`). Sent and not the living
    /// note's, nothing is written; not sent, the key alone decides.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// Compatibility claim; the route overwrites it with canonical identity.
    pub by: String,
    #[serde(default)]
    pub by_type: Option<SenderType>,
    /// Operator-only reassignment of who may write. `None` = leave as is.
    #[serde(default)]
    pub can_write: Option<Vec<String>>,
}
