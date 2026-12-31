//! A loca's pin in the hub: pinning one of its messages for everyone, taking the pin down, reading it, and the `pin` frame.
//!
//! The route has already checked who may act (the loca's Operator, the
//! Master or a Smaster: `routes/extensions.rs` `may_manage`, as for
//! Routines). Here the rest is checked: the loca can be written, and the
//! message is one of its own. Nothing is kept in the hub: the store is the
//! one copy. A pin says nothing in the chat and wakes nobody: the `pin`
//! frame reaches the pages that have the loca open (filter=all only).

use protocol::{LocaPin, ServerFrame};

use super::Hub;
use crate::store::messages::loca_pins::PinRecord;
use crate::sync::RecoverMutex;

/// Why a loca's pin was not set, taken down or read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinError {
    /// The loca holds no message with that id (another loca's included).
    NoSuchMessage,
    /// The loca is closed (read-only) or sealed.
    NotWritable,
    /// No database: a pin is kept only in one.
    NoStorage,
    Storage,
}

impl PinError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NoSuchMessage => "no such message in this loca",
            Self::NotWritable => "this loca is closed — read-only",
            Self::NoStorage => "a pin for everyone needs the Building's database",
            Self::Storage => "could not save the pin — try again",
        }
    }

    /// The HTTP status a route answers with.
    pub fn status(self) -> u16 {
        match self {
            Self::NoSuchMessage => 404,
            Self::NotWritable => 409,
            Self::NoStorage | Self::Storage => 503,
        }
    }
}

fn shown(record: PinRecord) -> LocaPin {
    LocaPin {
        message: record.message,
        by: record.by,
        at: record.at,
    }
}

impl Hub {
    /// The message pinned for everyone in `room`, if any.
    pub fn loca_pin(&self, room: &str) -> Result<Option<LocaPin>, PinError> {
        self.store
            .loca_pin(room)
            .map(|pin| pin.map(shown))
            .map_err(|_| PinError::Storage)
    }

    /// Pin message `message_id` of `room` for everyone, in place of the pin
    /// before, as `by` (the verified name) and `principal`.
    pub fn pin_for_everyone(
        &self,
        room: &str,
        message_id: u64,
        by: &str,
        principal: Option<&str>,
    ) -> Result<LocaPin, PinError> {
        self.pin_place(room)?;
        // Under the rooms lock, so two pins at once reach every page in the
        // order they were kept.
        let rooms = self.rooms.lock_or_recover();
        let set = self
            .store
            .set_loca_pin(room, message_id, by, principal, (self.now_ms)())
            .map_err(|_| PinError::Storage)?;
        if !set {
            return Err(PinError::NoSuchMessage);
        }
        let pin = self
            .store
            .loca_pin(room)
            .map_err(|_| PinError::Storage)?
            .map(shown)
            .ok_or(PinError::NoSuchMessage)?;
        if let Some(r) = rooms.get(room) {
            let _ = r.tx.send(ServerFrame::Pin {
                pin: Some(pin.clone()),
            });
        }
        Ok(pin)
    }

    /// Take down the pin of `room`. Nothing pinned is no error, and sends
    /// no frame.
    pub fn unpin_for_everyone(&self, room: &str) -> Result<(), PinError> {
        self.pin_place(room)?;
        let rooms = self.rooms.lock_or_recover();
        let cleared = self
            .store
            .clear_loca_pin(room)
            .map_err(|_| PinError::Storage)?;
        if let (true, Some(r)) = (cleared, rooms.get(room)) {
            let _ = r.tx.send(ServerFrame::Pin { pin: None });
        }
        Ok(())
    }

    fn pin_place(&self, room: &str) -> Result<(), PinError> {
        if !self.store.is_persistent() {
            return Err(PinError::NoStorage);
        }
        if !self.is_writable(room) {
            return Err(PinError::NotWritable);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/loca_pin.rs"]
mod tests;
