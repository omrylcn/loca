//! What one side of a call says about itself for the other to show: its
//! microphone muted, its screen shared. Each is kept with the call in memory
//! only, and passed on only when it changes. The picture itself travels
//! between the two browsers, on the call's own connection.
use protocol::audio::AudioServerFrame;

use super::{AudioBook, AudioCall};
use crate::hub::Hub;

impl AudioCall {
    fn other_side(&self, socket: u64) -> Option<u64> {
        if self.caller_socket == socket {
            self.callee_socket
        } else {
            Some(self.caller_socket)
        }
    }
    /// Who hears that `socket` muted or unmuted: the other side, and only
    /// when it is a change. Before the call is accepted there is nobody to
    /// tell and nothing is recorded: the caller says it again on `accepted`.
    fn mute_heard_by(&mut self, socket: u64, muted: bool) -> Option<u64> {
        let other = self.other_side(socket)?;
        (self.muted.insert(socket, muted) != Some(muted)).then_some(other)
    }
    /// Who hears that `socket` shares its screen or stopped: the other side,
    /// and only when it is a change. One screen at a time, the first; only
    /// over a connected call with both sides there. Stopping what one does
    /// not share changes nothing, whoever shares meanwhile.
    fn screen_heard_by(&mut self, socket: u64, on: bool) -> Result<Option<u64>, &'static str> {
        if !on {
            let mine = self.screen.take_if(|sharing| *sharing == socket);
            return Ok(mine.and_then(|_| self.other_side(socket)));
        }
        if !self.answered || self.connected_at.is_none() || self.away.is_some() {
            return Err("invalid_state");
        }
        match self.screen {
            Some(sharing) if sharing == socket => Ok(None),
            Some(_) => Err("screen_taken"),
            None => {
                self.screen = Some(socket);
                Ok(self.other_side(socket))
            }
        }
    }
}

impl AudioBook {
    /// `mute` from a side of the call.
    pub(super) fn said_muted(&mut self, hub: &Hub, id: &str, socket: u64, muted: bool) {
        let call = self.calls.get_mut(id);
        if let Some(target) = call.and_then(|call| call.mute_heard_by(socket, muted)) {
            let call_id = id.to_string();
            self.pass(
                hub,
                id,
                target,
                AudioServerFrame::PeerMuted { call_id, muted },
            );
        }
    }
    /// `screen` from a side of the call.
    pub(super) fn said_screen(&mut self, hub: &Hub, id: &str, socket: u64, on: bool) {
        let Some(call) = self.calls.get_mut(id) else {
            return;
        };
        let call_id = id.to_string();
        match call.screen_heard_by(socket, on) {
            Ok(Some(target)) => {
                self.pass(
                    hub,
                    id,
                    target,
                    AudioServerFrame::PeerScreen { call_id, on },
                );
            }
            Ok(None) => {}
            Err(code) => {
                self.deliver(socket, AudioServerFrame::error(code, Some(call_id)));
            }
        }
    }
}

#[cfg(test)]
#[path = "said/tests.rs"]
mod tests;
