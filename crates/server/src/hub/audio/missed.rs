//! The one line a Birebir call leaves when nobody answered it, so that a
//! person who was away learns they were called. A call that was answered
//! leaves nothing.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use protocol::audio::{AudioPeer, DECLINED_CALL_TEXT, UNANSWERED_CALL_TEXT};
use protocol::{Message, MessageKind, ServerFrame};

use super::super::{Hub, RecoverMutex, SenderType, HISTORY_LIMIT};
use super::AudioBook;

/// At most one call line per caller per Birebir in this time: someone
/// redialling a person who is away or in another call leaves one line, not
/// one per attempt, each raising the unread count and the chime.
pub(super) const LINE_GAP: Duration = Duration::from_secs(60);

#[cfg(test)]
mod tests;

/// How a call that was never answered ended, in the words its line uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unanswered {
    /// It rang out, the caller gave up, or it could not reach the other
    /// person (no device connected, or already in another call).
    NotAnswered,
    /// The person called said no.
    Declined,
}

impl Unanswered {
    /// The end reason (`AudioServerFrame::Ended`) of a call that rang and was
    /// never accepted. `eligibility_changed` leaves nothing: one side lost
    /// the right to this conversation, and the server does not write in it
    /// for them. A call that was accepted never comes here.
    pub(super) fn from_reason(reason: &str) -> Option<Self> {
        match reason {
            "declined" => Some(Self::Declined),
            "timeout" | "cancelled" | "disconnected" | "rate_limited" => Some(Self::NotAnswered),
            _ => None,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::NotAnswered => UNANSWERED_CALL_TEXT,
            Self::Declined => DECLINED_CALL_TEXT,
        }
    }
}

impl Hub {
    /// Write the `call` line for a call `caller` placed in `room` that was
    /// never answered, and send it to the room like any message. It is the
    /// server's record, not speech: no rate limit, mode, wait, care or
    /// mentat rule applies, it advances no turn, and `last_msg_ms` (the
    /// time of the last word, which Live and silence care read) stays.
    /// Nothing is written where the caller could no longer write: a closed,
    /// sealed or read-only conversation, or a caller who left the Building;
    /// nor when this caller got a line in this Birebir less than
    /// [`LINE_GAP`] ago.
    pub(super) fn write_unanswered_call(
        &self,
        book: &mut AudioBook,
        room: &str,
        caller: &AudioPeer,
        how: Unanswered,
    ) {
        let key = (caller.principal_id.clone(), room.to_string());
        let at = Instant::now();
        if book
            .call_lines
            .get(&key)
            .is_some_and(|then| at.duration_since(*then) < LINE_GAP)
        {
            return;
        }
        let Some(dm) = self.dm(room) else {
            return;
        };
        if dm.other(&caller.principal_id).is_none()
            || self.dm_read_only(&dm)
            || self.is_deleted(room)
        {
            return;
        }
        // The caller's name now, as their other lines are labelled.
        let Some(sender) = self
            .store
            .active_principal(&caller.principal_id)
            .map(|p| p.display_name)
        else {
            return;
        };
        let now = (self.now_ms)();
        let mut rooms = self.rooms.lock_or_recover();
        let r = Self::room_mut(&mut rooms, room, &self.default_settings);
        if r.settings.archived {
            return;
        }
        let msg = Message {
            attachments: Vec::new(),
            kind: MessageKind::Call,
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            room: room.to_string(),
            sender,
            sender_type: SenderType::User,
            target: None,
            text: how.text().to_string(),
            reply_to: None,
            reply_to_sender: None,
            ts: self.next_condition_generation(now, r.last_msg_ms),
            sender_principal: Some(caller.principal_id.clone()),
        };
        // Durable before it is shown, as every message is.
        if let Err(error) = self.store.insert_server_record(&msg) {
            tracing::error!(%error, %room, "could not record an unanswered call");
            return;
        }
        book.call_lines.insert(key, at);
        r.history.push(msg.clone());
        if r.history.len() > HISTORY_LIMIT {
            let overflow = r.history.len() - HISTORY_LIMIT;
            r.history.drain(0..overflow);
        }
        let _ = r.tx.send(ServerFrame::Msg { message: msg });
    }
}
