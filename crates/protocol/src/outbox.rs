//! The Outbox on the wire: a held message's receipt, the hold its approver reads, the wordless line a loca shows, and the policy.
//!
//! An agent whose coworker asked for it has its messages wait for that
//! coworker's approval (the Master's when it has none) before anyone else
//! reads them. None of these types carries a held message's words except
//! [`Hold::text`], which only its approver reads, and only while it waits.

use serde::{Deserialize, Serialize};

use crate::{Attachment, MessageKind};

/// Who approved a released message, set by the server on the post it
/// releases (`PostMessage::checked`); never read from a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The approver's name at the decision.
    pub by: String,
    /// The approver changed the words before they went out.
    pub edited: bool,
    /// The Outbox model let it out (its name): `by` is the approver it was for.
    pub model: Option<String>,
    /// A person let it out after the model's verdict on it.
    pub advised: bool,
}

/// What only the server says about a post (`PostMessage::server`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerPost {
    /// Set when an approver releases a held message.
    pub checked: Option<Checked>,
    /// The caretaker's answer to this summons (its signal id): held, it is
    /// released by that path's own rule, not a loca's door.
    pub care_summons: Option<String>,
}

/// The `202` an agent's post gets when it is held: what waits, and for whom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldReceipt {
    /// Always `true`: tells the receipt from a delivered `Message`.
    pub held: bool,
    pub hold_id: i64,
    pub room: String,
    /// The agent's name.
    pub sender: String,
    /// The approver's name (the coworker's, else the Master's).
    pub approver: String,
    pub approver_is_master: bool,
    pub op_id: Option<String>,
    /// Unix milliseconds after which it is dropped unread.
    pub expires_at: u64,
}

/// Where a waiting line stands, on the `outbox` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutboxLineState {
    /// The message waits for its approver.
    Waiting,
    /// It was approved (or edited) and is being delivered now.
    Sent,
    /// It was discarded, or expired.
    Dropped,
}

/// The wordless line a loca shows while an agent's message waits there:
/// who waits for whom, and since when. Never the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxLine {
    /// The hold's id.
    pub id: i64,
    pub agent: String,
    pub approver: String,
    pub approver_is_master: bool,
    /// When the message was held, Unix milliseconds.
    pub since: u64,
    pub state: OutboxLineState,
    /// The message the held one answers (its `reply_to`), so a page can
    /// show that an answer waits (a Meeting's Ask); never its words.
    /// Absent when it answers nothing or its body is no longer kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
}

/// How many principals other than the agent sit in a held message's loca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HoldReaders {
    pub people: u32,
    pub agents: u32,
}

/// One held message as its approver reads it (`GET /outbox`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub id: i64,
    pub room: String,
    pub room_title: String,
    /// The loca's kind: `ordinary`, `group`, `birebir`, `own`, `lobby`, `care`.
    pub room_kind: String,
    /// The agent's name now.
    pub agent: String,
    pub agent_principal: String,
    /// `pending`, `approved`, `edited`, `discarded` or `expired`.
    pub state: String,
    /// The words, while pending; `null` once decided (they are not kept).
    pub text: Option<String>,
    pub target: Option<String>,
    pub reply_to: Option<u64>,
    pub reply_to_sender: Option<String>,
    pub kind: MessageKind,
    pub attachments: Vec<Attachment>,
    pub readers: HoldReaders,
    pub text_len: u64,
    pub attachment_count: u64,
    pub created_at: u64,
    pub expires_at: u64,
    pub decided_by: Option<String>,
    pub decided_at: Option<u64>,
    pub message_id: Option<u64>,
    /// The oldest pending hold of its agent in its loca: only it may be
    /// approved or edited, so the messages go out in the order written.
    pub head: bool,
    /// The Outbox model's check of it; `null` when it was never checked.
    #[serde(default)]
    pub judge: Option<crate::HoldJudge>,
}

/// What an agent's coworker asked of its messages, ordered from the least
/// strict to the strictest: the order is the rule "at least" compares by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutboxPolicy {
    /// Send freely (no review).
    #[default]
    Free,
    /// Ask me outside our places: everywhere but the coworker's Birebir
    /// with the agent and the coworker's own loca.
    Outside,
    /// Ask me always.
    Always,
}

impl OutboxPolicy {
    /// The stored word, `None` for `Free` (which is the absence of a row).
    pub fn stored(self) -> Option<&'static str> {
        match self {
            OutboxPolicy::Free => None,
            OutboxPolicy::Outside => Some("outside"),
            OutboxPolicy::Always => Some("always"),
        }
    }

    /// A stored word read back; anything unknown reads as the strictest.
    pub fn from_stored(word: &str) -> Self {
        match word {
            "outside" => OutboxPolicy::Outside,
            _ => OutboxPolicy::Always,
        }
    }

    /// Does it hold a message in a loca? `outside`: the loca is not one of
    /// the agent's and its approver's own places.
    pub fn holds(self, outside: bool) -> bool {
        match self {
            OutboxPolicy::Free => false,
            OutboxPolicy::Outside => outside,
            OutboxPolicy::Always => true,
        }
    }
}

/// `GET`/`PUT /people/{principal_id}/outbox-policy`: the policy, who set
/// it, and who approves now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxPolicyView {
    /// The policy in force: the stored one, at least the Building's least.
    pub policy: OutboxPolicy,
    /// Its name and what it does.
    pub choice: crate::PolicyChoice,
    /// A level chosen for one of its locas holds its messages there,
    /// whatever `policy` says of the others.
    pub held_somewhere: bool,
    /// How many locas keep a level of their own, which this setting does
    /// not reach; only its approver reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_levels: Option<u32>,
    /// The name of who set it; `null` while free.
    pub set_by: Option<String>,
    pub set_at: Option<u64>,
    pub approver: Option<String>,
    pub approver_is_master: bool,
    /// The reader's own person session is the approver now (and so may
    /// change it); never true for a rank's key alone.
    pub you_approve: bool,
    /// `false` in a Building where who writes is not proven: there no
    /// policy can be set (`PUT` answers 409).
    pub available: bool,
    /// How its held messages are checked; only its approver reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<crate::OutboxCheck>,
    /// The agent's own rules (the Building's apply too); only its approver
    /// reads them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<String>>,
}
