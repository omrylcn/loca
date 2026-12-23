//! A caretaker answers a summons in the loca it came from (PRINCIPLES
//! "loca-care"). Someone who writes `@loca-care` in a loca expects the answer
//! there: the agents and people of that loca cannot enter Care, so an answer
//! written in Care never reaches them.
//!
//! The answer is one message, a reply to the summoning message, written by
//! the caretaker into the summons' source loca. It takes no seat, opens no
//! history and is allowed only for a direct summons the server itself
//! delivered to this caretaker (the Care outbox row), not older than a day,
//! once per summons. A reply to the answer summons the caretaker again, so a
//! conversation goes on one summons at a time. A direct message never
//! summons a caretaker, so it never receives an answer either; a group loca
//! and a person's own loca do, and get their answer like any other.

use protocol::{CareReason, Message, MessageKind, PostMessage, SenderType, ServerPost};

use crate::hub::{Hub, OperationScope, PostRank, PostReject};
use crate::sync::RecoverMutex;

/// The operation id a caretaker's answer is posted under (`care-<signal
/// id>`): one summons, one operation. A client may not use it.
pub const CARE_ANSWER_OP_PREFIX: &str = "care-";

/// How long after a summons its caretaker may still answer it in the source
/// loca. Later, the caller asks again.
pub const SUMMONS_ANSWER_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;

/// Two answers to one summons racing each other: the second must see the
/// first. Answers are rare, so one lock for the whole server is enough.
static ANSWERING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Why a caretaker's answer to a summons was refused.
#[derive(Debug)]
pub enum SummonsAnswerError {
    /// No direct summons with this id was delivered to this caretaker.
    NotFound,
    /// The summons is older than `SUMMONS_ANSWER_WINDOW_MS`.
    Expired,
    /// The caretaker has answered this summons already.
    Answered,
    /// The source loca is closed or gone.
    Closed,
    Storage,
    /// The source loca refused the message (mode, mute, rate limit, …).
    Post(PostReject),
}

/// The summons an answer goes to: where, and to which message.
pub struct OpenSummons {
    pub source_room: String,
    pub message_id: u64,
}

impl Hub {
    /// The direct summons `signal_id` delivered to `caretaker` (whose
    /// principal is `principal_id`), if it can still be answered in its
    /// source loca.
    pub fn open_summons(
        &self,
        caretaker: &str,
        principal_id: Option<&str>,
        signal_id: &str,
    ) -> Result<OpenSummons, SummonsAnswerError> {
        // The route proved the caretaker's identity; this name is the one
        // that identity wears now, so the summons was addressed to it.
        if !self.is_caretaker_name(caretaker) {
            return Err(SummonsAnswerError::NotFound);
        }
        let signal = self
            .store
            .care_delivery(signal_id, caretaker, principal_id)
            .map_err(|_| SummonsAnswerError::Storage)?
            .ok_or(SummonsAnswerError::NotFound)?;
        let source_room = signal.source_room.clone();
        if signal.reason != CareReason::DirectSummon
            || source_room.is_empty()
            || !self.loca_policy(&source_room).caretaker_summons
        {
            return Err(SummonsAnswerError::NotFound);
        }
        let message_id = signal
            .context
            .first()
            .filter(|message| message.room == source_room)
            .map(|message| message.id)
            .ok_or(SummonsAnswerError::NotFound)?;
        if (self.now_ms)().saturating_sub(signal.at) > SUMMONS_ANSWER_WINDOW_MS {
            return Err(SummonsAnswerError::Expired);
        }
        if self.is_deleted(&source_room) || !self.is_writable(&source_room) {
            return Err(SummonsAnswerError::Closed);
        }
        Ok(OpenSummons {
            source_room,
            message_id,
        })
    }

    /// The summons `signal_id`, if `caretaker` may answer it now: open in
    /// its source loca (`open_summons`) and not answered by it yet. The one
    /// check an answer passes, when it is posted and when the Outbox
    /// releases one it held.
    pub(in crate::hub) fn summons_answerable(
        &self,
        caretaker: &str,
        principal_id: Option<&str>,
        signal_id: &str,
    ) -> Result<OpenSummons, SummonsAnswerError> {
        let summons = self.open_summons(caretaker, principal_id, signal_id)?;
        if self
            .store
            .has_reply_from(&summons.source_room, summons.message_id, caretaker)
            .map_err(|_| SummonsAnswerError::Storage)?
        {
            return Err(SummonsAnswerError::Answered);
        }
        Ok(summons)
    }

    /// Write `text` as `caretaker`'s answer to summons `signal_id`: a reply
    /// to the summoning message, in the loca the summons came from.
    pub fn answer_summons(
        &self,
        caretaker: &str,
        principal_id: Option<&str>,
        signal_id: &str,
        text: String,
        scope: &OperationScope,
    ) -> Result<Message, SummonsAnswerError> {
        let _one_at_a_time = ANSWERING.lock_or_recover();
        let summons = self.summons_answerable(caretaker, principal_id, signal_id)?;
        let body = PostMessage {
            kind: MessageKind::default(),
            sender: caretaker.to_string(),
            sender_type: SenderType::Agent,
            target: None,
            text,
            reply_to: Some(summons.message_id),
            // One summons, one operation: an answer the Outbox holds is
            // answered with its receipt when the caretaker sends it again.
            op_id: Some(format!("{CARE_ANSWER_OP_PREFIX}{signal_id}")),
            attachments: Vec::new(),
            voice: false,
            more: false,
            meeting: protocol::MeetingClaim::None,
            server: ServerPost {
                checked: None,
                care_summons: Some(signal_id.to_string()),
            },
        };
        self.post_ranked(
            &summons.source_room,
            body,
            PostRank::Member,
            scope,
            principal_id,
            None,
        )
        .map_err(SummonsAnswerError::Post)
    }
}
