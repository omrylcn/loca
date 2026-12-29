//! The one line a Birebir call leaves. A call nobody answered leaves one so
//! that a person who was away learns they were called; a call whose audio
//! connected (a device in it sent `connected`) leaves one with its length,
//! measured from that frame, so the conversation shows that the two talked,
//! and for how long. A call accepted that never connected leaves nothing,
//! and so does one still open when the server stops: calls live in memory.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use protocol::audio::{talked_call_text, AudioPeer, DECLINED_CALL_TEXT, UNANSWERED_CALL_TEXT};
use protocol::{Message, MessageKind, ServerFrame};

use super::super::{Hub, RecoverMutex, SenderType, HISTORY_LIMIT};
use super::AudioBook;

/// At most one unanswered line per caller per Birebir in this time: someone
/// redialling a person who is away or in another call leaves one line, not
/// one per attempt, each raising the unread count and the chime. A talked
/// line is neither held back by it nor holds another back.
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
}

/// What a call's line says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CallLine {
    /// It was never answered, in one of two ways.
    Unanswered(Unanswered),
    /// It was connected, for this long.
    Talked(Duration),
}

impl CallLine {
    fn text(self) -> String {
        match self {
            Self::Unanswered(Unanswered::NotAnswered) => UNANSWERED_CALL_TEXT.to_string(),
            Self::Unanswered(Unanswered::Declined) => DECLINED_CALL_TEXT.to_string(),
            Self::Talked(length) => talked_call_text(length.as_secs()),
        }
    }
}

impl Hub {
    /// Write the `call` line for a call `caller` placed in `room`, and send it
    /// to the room like any message. It is the
    /// server's record, not speech: no rate limit, mode, wait, care or
    /// mentat rule applies, it advances no turn, and `last_msg_ms` (the
    /// time of the last word, which Live and silence care read) stays.
    /// Nothing is written where the caller could no longer write: a closed,
    /// sealed or read-only conversation, or a caller who left the Building;
    /// nor, for an unanswered call, when this caller got an unanswered line
    /// in this Birebir less than [`LINE_GAP`] ago.
    pub(super) fn write_call_line(
        &self,
        book: &mut AudioBook,
        room: &str,
        caller: &AudioPeer,
        line: CallLine,
    ) {
        let key = (caller.principal_id.clone(), room.to_string());
        let at = Instant::now();
        let unanswered = matches!(line, CallLine::Unanswered(_));
        if unanswered
            && book
                .call_lines
                .get(&key)
                .is_some_and(|then| at.duration_since(*then) < LINE_GAP)
        {
            return;
        }
        let Some(dm) = self.dm(room) else {
            return;
        };
        let Some(other) = dm.other(&caller.principal_id) else {
            return;
        };
        if self.is_deleted(room) {
            return;
        }
        // Under the caller's name as the call carried it (read three-state
        // when it rang). A conversation one of whose people is gone is
        // read-only: the write itself asks, in its own transaction, so the
        // audio lock waits on no read before it (review 5, S3).
        let sender = caller.name.clone();
        let people = [caller.principal_id.as_str(), other];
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
            text: line.text(),
            reply_to: None,
            reply_to_sender: None,
            ts: self.next_condition_generation(now, r.last_msg_ms),
            sender_principal: Some(caller.principal_id.clone()),
            voice: false,
            more: false,
            meeting: None,
            checked: Default::default(),
            summarize: false,
            parts: false,
        };
        // Durable before it is shown, as every message is.
        match self.store.insert_server_record_among(&msg, &people) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::error!(%error, %room, "could not record a call line");
                return;
            }
        }
        if unanswered {
            book.call_lines.insert(key, at);
        }
        r.history.push(msg.clone());
        if r.history.len() > HISTORY_LIMIT {
            let overflow = r.history.len() - HISTORY_LIMIT;
            r.history.drain(0..overflow);
        }
        let _ = r.tx.send(ServerFrame::Msg { message: msg });
    }
}
