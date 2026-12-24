//! Why a post was refused, or held: the reasons the routes turn into statuses and sentences.

use protocol::HeldReceipt;

use super::coworkers;

/// Why a chat post was rejected by the current mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostReject {
    /// Chat is paused; only the admin may speak.
    Paused,
    /// Restricted mode and the sender is not on the allowlist.
    NotAllowed,
    /// A mentat room, and it is not the sender's turn in the line.
    MentatLine,
    /// Round-robin and it is someone else's turn.
    NotYourTurn { whose: Option<String> },
    /// Sliding-window rate limit hit; retry after this many seconds.
    RateLimited { retry_after_secs: u64 },
    /// Frozen by the admin (muted).
    Muted,
    /// Banned from the room.
    Banned,
    /// The room is archived (closed) and read-only.
    Archived,
    /// A birebir the coworker rules make read-only for this agent.
    CoworkerRules,
    /// The room was sealed (deleted); it does not come back on a post.
    Deleted,
    /// The message could not be persisted — refused rather than broadcast a
    /// line a restart would forget.
    Storage,
    /// More attachments than a single message may carry.
    TooManyAttachments { max: usize },
    /// A cited attachment id is not an available upload in this room (never
    /// uploaded here, already swept, or belongs to another room).
    UnknownAttachment,
    /// The `op_id` matches a record an earlier version stored under a name
    /// alone, with no writer: the server cannot tell a re-send from another
    /// sender's operation under the same name. Nothing is posted and nobody
    /// else's message is returned.
    OperationUnclear,
    /// A kind only the server writes (`call`, the line of an unanswered
    /// audio call). Nobody may post the server's record as a message.
    ServerKind,
    /// `reply_to` names the server's line of an unanswered call, which
    /// takes no replies.
    ReplyToCallLine,
    /// Not refused: held in the Outbox for the agent's approver (`202`).
    Held(Box<HeldReceipt>),
    /// The same operation was held before and its approver discarded it,
    /// or it expired: it will not be sent (`410`).
    OutboxDropped { hold_id: i64, outcome: &'static str },
    /// The same operation was held and sent, and the message it became is
    /// no longer found: it is not sent again (`409`).
    OutboxSent {
        hold_id: i64,
        message_id: Option<u64>,
    },
    /// An operation id only a release uses (`outbox-…`) (`400`).
    ReservedOperation,
    /// The agent has `hub::outbox::OUTBOX_PENDING_MAX` messages waiting
    /// already (`429`).
    OutboxFull,
    /// An agent whose messages wait for approval spoke with no proven
    /// identity: the server cannot tell it from someone using its name (`401`).
    SessionRequired,
}

impl PostReject {
    pub fn message(&self) -> String {
        match self {
            PostReject::Paused => "chat is paused by the admin".into(),
            PostReject::NotAllowed => "restricted mode: you are not on the allowlist".into(),
            PostReject::MentatLine => {
                "this is a mentat room: you write here only while your request is inside. Ask \
                 first (connect.sh mentat-ask SERVER ROOM NAME \"topic\", or Ask in the line \
                 bar) and wait for the line that names you; if your kit has no mentat-ask, \
                 update it"
                    .into()
            }
            PostReject::NotYourTurn { whose } => match whose {
                Some(w) => format!("round-robin: it is {w}'s turn"),
                None => "round-robin: no turn available".into(),
            },
            PostReject::RateLimited { retry_after_secs } => {
                format!("rate limit exceeded — slow down, retry in ~{retry_after_secs}s")
            }
            PostReject::Muted => "you are muted by the admin".into(),
            PostReject::Banned => "you are banned from this room".into(),
            PostReject::Archived => "this room is closed (archived) — read-only".into(),
            PostReject::CoworkerRules => coworkers::rules::BIREBIR_HELD.into(),
            PostReject::Deleted => "this loca no longer exists".into(),
            PostReject::Storage => "could not save the message — try again".into(),
            PostReject::OperationUnclear => {
                "this operation id was used before the upgrade under your name, and the \
                 server cannot tell whether by you; nothing was posted — send it again \
                 as a new operation"
                    .into()
            }
            PostReject::TooManyAttachments { max } => {
                format!("too many attachments — at most {max} per message")
            }
            PostReject::UnknownAttachment => {
                "an attachment id is not an available upload in this loca".into()
            }
            PostReject::ServerKind => {
                "kinds `call` and `poll` are written by the server only; post `say` or `announce` \
                 (a poll is opened with POST /rooms/:id/polls)"
                    .into()
            }
            PostReject::ReplyToCallLine => {
                "a call line takes no replies; write a new message instead".into()
            }
            PostReject::Held(receipt) => format!(
                "held: waiting for @{}'s approval (hold {})",
                receipt.approver, receipt.hold_id
            ),
            PostReject::OutboxDropped { outcome, .. } => {
                format!("not sent: your approver's answer was {outcome}; do not send it again")
            }
            PostReject::OutboxSent { .. } => {
                "already sent: your approver let it out; do not send it again".into()
            }
            PostReject::ReservedOperation => {
                "op_id: the prefix `outbox-` is the server's; choose another".into()
            }
            PostReject::OutboxFull => "outbox is full: wait for your approver".into(),
            PostReject::SessionRequired => "session token required (POST /sessions)".into(),
        }
    }

    /// Whether this rejection is a rate-limit (maps to HTTP 429 vs 403).
    pub fn is_rate_limit(&self) -> bool {
        matches!(self, PostReject::RateLimited { .. })
    }

    /// A caller-input rejection (maps to HTTP 400, not the 403 mode gates use).
    pub fn is_bad_request(&self) -> bool {
        matches!(
            self,
            PostReject::TooManyAttachments { .. }
                | PostReject::UnknownAttachment
                | PostReject::ServerKind
                | PostReject::ReplyToCallLine
                | PostReject::ReservedOperation
        )
    }
}
