//! When Live switches itself off. Two rules, both decided here and applied by
//! `Hub::expire_live`:
//!
//! - **Silence:** nobody wrote for `live_timeout_secs`. Control frame
//!   `live-expired:<s>`, as it always was.
//! - **No person:** no person wrote for `live_people_idle_secs`, however much
//!   agents did. Without it two agents answering each other keep Live on with
//!   nobody there, and every exchange is model work for every agent at the
//!   table. Control frame `live-expired:<s>:people`: a client that reads only
//!   the first field still learns that Live ended and after how long.

use protocol::{Message, MessageKind, SenderType};

use super::Room;

/// Why Live ends now, with the setting (in seconds) that ended it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LiveEnd {
    Silence(u32),
    NoPerson(u32),
}

impl LiveEnd {
    /// The control frame that tells the loca.
    pub(super) fn control(self) -> String {
        match self {
            LiveEnd::Silence(secs) => format!("live-expired:{secs}"),
            LiveEnd::NoPerson(secs) => format!("live-expired:{secs}:people"),
        }
    }
}

/// Does this accepted message restart the people clock? A person speaking
/// does, in an ordinary line or an announcement. Agents do not, nor any kind
/// added later until it is named here: a row the server writes for a person
/// is not that person speaking.
fn spoken_by_person(msg: &Message) -> bool {
    msg.sender_type == SenderType::User
        && matches!(msg.kind, MessageKind::Say | MessageKind::Announce)
}

impl Room {
    /// Called for every accepted message (`Hub::post`).
    pub(super) fn note_live_speaker(&mut self, msg: &Message) {
        if spoken_by_person(msg) {
            self.last_person_ms = msg.ts;
        }
    }

    /// Should Live end now, and why. Silence is asked first, so a loca where
    /// nobody wrote at all ends with the frame older clients know.
    ///
    /// A people clock of 0 (a room loaded at start) starts now: the moment
    /// Live was switched on is not stored, and guessing it from history could
    /// end Live early.
    pub(super) fn live_end(&mut self, now: u64) -> Option<LiveEnd> {
        if !self.settings.live {
            return None;
        }
        let silence = self.settings.live_timeout_secs;
        if silence > 0
            && self.last_msg_ms > 0
            && now.saturating_sub(self.last_msg_ms) > u64::from(silence) * 1000
        {
            return Some(LiveEnd::Silence(silence));
        }
        if self.last_person_ms == 0 {
            self.last_person_ms = now;
        }
        let people = self.settings.live_people_idle_secs;
        if people > 0 && now.saturating_sub(self.last_person_ms) > u64::from(people) * 1000 {
            return Some(LiveEnd::NoPerson(people));
        }
        None
    }
}
