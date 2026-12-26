//! What each control message from room-server does to the calls: open, admit, answer, mute, drop, close,
//! tap, and whose screen is shared. A message about a call or seat media does not hold changes nothing.
use std::time::Instant;

use protocol::media::{CallId, FromMedia, SeatLink, ToMedia, MAX_CALLS, MAX_CAP};

use crate::call::{Answer, Answered, Call};
use crate::demux::SeatKey;
use crate::engine::Engine;
use crate::seat::Admit;

/// The call a message names, if it names one.
fn message_call(msg: &ToMedia) -> Option<&CallId> {
    match msg {
        ToMedia::Hello { .. } => None,
        ToMedia::Open { call, .. }
        | ToMedia::Admit { call, .. }
        | ToMedia::Answer { call, .. }
        | ToMedia::Muted { call, .. }
        | ToMedia::Drop { call, .. }
        | ToMedia::Close { call }
        | ToMedia::Tap { call, .. }
        | ToMedia::Screen { call, .. } => Some(call),
    }
}

impl Engine {
    /// Applies one control message, when it came on room-server's live connection.
    pub(crate) fn command(&mut self, link: u64, msg: ToMedia, now: Instant) {
        if !self.control.is_link(link) {
            return;
        }
        if let Some(call) = message_call(&msg).filter(|c| !c.is_valid()) {
            return eprintln!(
                "loca-media: a {}-byte call id that is not short printable ASCII; the message is ignored",
                call.0.len()
            );
        }
        let touched = message_call(&msg).cloned();
        self.apply(msg, now);
        if let Some(call) = touched {
            self.rewake(&call);
        }
    }

    fn apply(&mut self, msg: ToMedia, now: Instant) {
        match msg {
            ToMedia::Hello { .. } => {
                eprintln!("loca-media: control: a second hello on one connection is ignored")
            }
            ToMedia::Open { call, cap } => self.open(call, cap),
            ToMedia::Admit {
                call,
                seat,
                muted,
                screen,
            } => self.admit(call, seat, Admit { muted, screen }, now),
            ToMedia::Answer { call, seat, n, sdp } => self.answer(call, seat, n, &sdp, now),
            ToMedia::Muted { call, seat, muted } => {
                match self.calls.get_mut(&call).and_then(|c| c.seat_mut(seat)) {
                    Some(target) => target.set_muted(muted),
                    None => eprintln!(
                        "loca-media: mute for call {call} seat {seat}, which media does not hold"
                    ),
                }
            }
            ToMedia::Drop { call, seat } => {
                if self
                    .calls
                    .get_mut(&call)
                    .and_then(|c| c.drop_seat(seat))
                    .is_some()
                {
                    self.forget_seat(&call, seat);
                }
            }
            ToMedia::Close { call } => self.close_call(&call),
            ToMedia::Tap { call, on } => self.tap_call(call, on),
            ToMedia::Screen { call, seat } => match self.calls.get_mut(&call) {
                Some(held) => held.name_screen(seat),
                None => eprintln!("loca-media: screen for call {call}, which media does not hold"),
            },
        }
    }

    /// Starts or stops copying `call`'s packets to the tap; stopping tells the reader the call is over.
    fn tap_call(&mut self, call: CallId, on: bool) {
        let Some(held) = self.calls.get_mut(&call) else {
            return eprintln!("loca-media: tap for call {call}, which media does not hold");
        };
        let was = std::mem::replace(&mut held.tapped, on);
        if was && !on {
            self.tap.closed(&call);
        }
        if was != on {
            eprintln!(
                "loca-media: call {call} tap {}",
                if on { "on" } else { "off" }
            );
        }
    }

    fn open(&mut self, call: CallId, cap: u8) {
        if !(2..=MAX_CAP).contains(&cap) {
            return eprintln!(
                "loca-media: open of call {call} refused: a cap of {cap} is outside 2..={MAX_CAP}"
            );
        }
        match self.calls.get(&call) {
            None if self.calls.len() >= MAX_CALLS => {
                eprintln!("loca-media: open of call {call} refused: {MAX_CALLS} calls are open")
            }
            Some(open) if open.cap != cap => {
                eprintln!("loca-media: call {call} is open with cap {}; an open with cap {cap} is ignored", open.cap)
            }
            Some(_) => {}
            None => {
                self.calls.insert(call, Call::new(cap, Instant::now()));
            }
        }
    }

    fn admit(&mut self, call: CallId, seat: u8, with: Admit, now: Instant) {
        let Some(target) = self.calls.get_mut(&call).filter(|c| c.holds(seat)) else {
            eprintln!("loca-media: admit to call {call} seat {seat}, which is not open; refused");
            return self.control.send(
                FromMedia::SeatState {
                    call,
                    seat,
                    state: SeatLink::Lost,
                },
                now,
            );
        };
        self.offers += 1;
        let n = self.offers;
        let offered = target.admit(seat, n, with, &self.net, now);
        self.forget_seat(&call, seat);
        match offered {
            Ok((ufrag, sdp)) => {
                let key = SeatKey {
                    call: call.clone(),
                    seat,
                    n,
                };
                self.demux.admitted(ufrag, key);
                self.control
                    .send(FromMedia::Offer { call, seat, n, sdp }, now)
            }
            Err(fault) => self.seat_lost(&call, seat, fault, now),
        }
    }

    fn answer(&mut self, call: CallId, seat: u8, n: u32, sdp: &str, now: Instant) {
        let Some(target) = self.calls.get_mut(&call) else {
            return eprintln!("loca-media: answer for call {call}, which media does not hold");
        };
        match target.answer(
            seat,
            Answer { n, sdp, at: now },
            &mut self.net,
            &mut self.counts,
        ) {
            Answered::Taken(out) => self.report(&call, out, now),
            Answered::Stale => eprintln!(
                "loca-media: answer {n} for call {call} seat {seat} is not to its open offer"
            ),
            Answered::NoSeat => eprintln!(
                "loca-media: answer for call {call} seat {seat}, which media does not hold"
            ),
        }
    }
}
