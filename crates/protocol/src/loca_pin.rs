//! A loca's pin: the one message everyone in the loca sees at the top of its chat, and the body that sets it.
use serde::{Deserialize, Serialize};

use crate::Message;

/// The message pinned for everyone in a loca, as the server keeps it: one
/// per loca, a new pin replaces it. Set and taken down only by the loca's
/// Operator, the Master and Smasters (`PUT`/`DELETE /rooms/:id/pin`). A
/// person's own pin is the page's, never the server's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocaPin {
    /// The pinned message as it is stored, always one of this loca's.
    pub message: Message,
    /// The name the server verified for whoever pinned it.
    pub by: String,
    /// When it was pinned (Unix milliseconds).
    pub at: u64,
}

/// Body of `PUT /rooms/:id/pin`: which of the loca's messages to pin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetLocaPin {
    pub message_id: u64,
}
