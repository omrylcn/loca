//! A call's shared screen: whose it is (room-server's word), who is sent it, and when its sharer is asked for a key frame.
//!
//! One stream goes from the sharer to every other seat that has the video lines, as it is. Video from any
//! other seat goes nowhere. A key frame is asked for when a viewer's lane has to start and when a viewer
//! lost too much to go on, at most once in [`START_EVERY`] and [`REPAIR_EVERY`]: one viewer's bad path does
//! not spend the sharer's bit rate for everyone.
use std::time::{Duration, Instant};

use str0m::rtp::RtpPacket;

use super::{Call, Counts, Outcome};
use crate::lane::{starts_key_frame, Piece};
use crate::slot::Source;

/// How often, at most, the sharer is asked for a key frame while a viewer waits to start.
const START_EVERY: Duration = Duration::from_secs(1);
/// The same while viewers only report loss.
const REPAIR_EVERY: Duration = Duration::from_secs(3);

/// Whose screen the call carries, and the key frame it waits for.
#[derive(Default)]
pub(crate) struct Share {
    sharer: Option<u8>,
    /// A viewer cannot start without a key frame.
    start: bool,
    /// A viewer that runs asked for one.
    repair: bool,
    asked_at: Option<Instant>,
}

impl Share {
    fn name(&mut self, sharer: Option<u8>) {
        *self = Share {
            sharer,
            ..Share::default()
        };
    }

    fn next_ask(&self) -> Option<Instant> {
        self.sharer?;
        let every = match (self.start, self.repair) {
            (true, _) => START_EVERY,
            (false, true) => REPAIR_EVERY,
            (false, false) => return None,
        };
        Some(self.asked_at? + every)
    }

    /// The sharer to ask now, if one is due; it counts as asked.
    fn ask(&mut self, now: Instant) -> Option<u8> {
        let wanted = self.start || self.repair;
        let due = wanted && self.next_ask().is_none_or(|at| at <= now);
        let sharer = self.sharer.filter(|_| due)?;
        self.asked_at = Some(now);
        self.repair = false;
        Some(sharer)
    }
}

impl Call {
    /// Names the seat whose screen the call carries, or none. Every viewer starts afresh at a key frame.
    pub(crate) fn name_screen(&mut self, seat: Option<u8>) {
        let seat = seat.filter(|s| self.holds(*s));
        if self.share.sharer == seat {
            return;
        }
        self.share.name(seat);
        self.restart_lanes();
        // The sharer may have been sending already: its next key frame can be far off.
        self.share.start = self
            .seats
            .iter()
            .any(|(s, held)| Some(*s) != seat && held.hears() && held.screen.is_some());
    }

    pub(crate) fn sharer(&self) -> Option<u8> {
        self.share.sharer
    }

    /// `seat` has a fresh connection: its screen, if it is the sharer, comes as a new stream.
    pub(super) fn screen_readmitted(&mut self, seat: u8) {
        if self.share.sharer == Some(seat) {
            self.share.name(Some(seat));
            self.restart_lanes();
        }
    }

    fn restart_lanes(&mut self) {
        for seat in self.seats.values_mut() {
            if let Some(screen) = &mut seat.screen {
                screen.lane.restart();
                screen.lane.forget_pause();
            }
        }
    }

    /// `seat` connected: if a screen is shared it waits for a key frame of it, also when the screen stands
    /// still and no packet of it would come.
    pub(super) fn screen_viewer_up(&mut self, seat: u8) {
        let sees = self.seats.get(&seat).is_some_and(|s| s.screen.is_some());
        if sees && self.share.sharer.is_some_and(|sharer| sharer != seat) {
            self.share.start = true;
        }
    }

    /// `seat`'s browser asked for a key frame: passed on for a viewer that is being sent the screen.
    pub(super) fn screen_key_wanted(&mut self, seat: u8) {
        let runs = self
            .seats
            .get(&seat)
            .and_then(|s| s.screen.as_ref())
            .is_some_and(|screen| screen.lane.running());
        self.share.repair |= runs && self.share.sharer.is_some();
    }

    /// Notes every viewer whose picture came to a stand on a full path, or goes on, since it was last noted.
    pub(super) fn screen_pauses(&mut self, out: &mut Outcome) {
        for (seat, held) in &mut self.seats {
            if let Some(screen) = &mut held.screen {
                let paused = screen.lane.paused();
                if screen.told_paused.replace(paused) != Some(paused) {
                    out.paused.push((*seat, paused));
                }
            }
        }
    }

    /// How every viewer's picture stands now, for a room-server that has just come: what changed while none
    /// was there was told to nobody.
    pub(crate) fn screen_pauses_afresh(&mut self) -> Outcome {
        for held in self.seats.values_mut() {
            if let Some(screen) = &mut held.screen {
                screen.told_paused = None;
            }
        }
        let mut out = Outcome::default();
        self.screen_pauses(&mut out);
        out
    }

    /// Lets a viewer's lane send what its pace allows. True when the seat still lives.
    pub(super) fn screen_flush(
        &mut self,
        seat: u8,
        at: Instant,
        net: &crate::net::Net,
        out: &mut Outcome,
    ) -> bool {
        let Some(viewer) = self.seats.get_mut(&seat) else {
            return false;
        };
        match viewer.flush_screen(net, at) {
            Ok(needs_key) => {
                self.share.start |= needs_key && self.share.sharer.is_some();
                true
            }
            Err(fault) => {
                self.lose(seat, fault, out);
                false
            }
        }
    }

    /// Hands the video `from` sent to every viewer's lane; returns the seats to poll. Only the named
    /// sharer's goes on, within its budget.
    pub(super) fn relay_screen(
        &mut self,
        from: u8,
        packets: Vec<RtpPacket>,
        at: Instant,
        counts: &mut Counts,
    ) -> Vec<u8> {
        let arrived = packets.len();
        let Some((sharer, n)) = self
            .seats
            .get_mut(&from)
            .filter(|_| self.share.sharer == Some(from))
            .and_then(|s| Some((s.screen.as_mut()?, s.n)))
        else {
            counts.screen_drops += arrived as u64;
            return Vec::new();
        };
        let packets: Vec<RtpPacket> = packets
            .into_iter()
            .filter(|p| sharer.ingress.take(p.payload.len(), at))
            .collect();
        counts.screen_drops += (arrived - packets.len()) as u64;
        for packet in &packets {
            if starts_key_frame(&packet.payload) {
                (self.share.start, self.share.repair) = (false, false);
            }
            let piece = Piece {
                src: Source {
                    seat: from,
                    n,
                    ssrc: *packet.header.ssrc,
                    epoch: 0,
                },
                seq: *packet.seq_no,
                ts: packet.header.timestamp,
                marker: packet.header.marker,
                payload: packet.payload.clone(),
            };
            for (_, viewer) in self.seats.iter_mut().filter(|(s, _)| **s != from) {
                if viewer.hears() {
                    if let Some(screen) = &mut viewer.screen {
                        self.share.start |= screen.lane.offer(piece.clone(), at);
                    }
                }
            }
        }
        if packets.is_empty() {
            return Vec::new();
        }
        self.seats
            .iter()
            .filter(|(s, seat)| **s != from && seat.hears() && seat.screen.is_some())
            .map(|(s, _)| *s)
            .collect()
    }

    /// Asks the sharer for a key frame when one is due; the seat to poll, so the request leaves.
    pub(super) fn screen_ask(&mut self, now: Instant, out: &mut Outcome) -> Option<u8> {
        let sharer = self.share.ask(now)?;
        let seat = self.seats.get_mut(&sharer)?;
        if let Err(fault) = seat.request_key_frame(now) {
            self.lose(sharer, fault, out);
            return None;
        }
        Some(sharer)
    }

    /// When a key frame is next asked for.
    pub(super) fn screen_wake(&self) -> Option<Instant> {
        self.share.next_ask()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many key frames are asked for in a minute in which viewers want one every 50 ms.
    fn asked(want: fn(&mut Share)) -> usize {
        let t0 = Instant::now();
        let mut share = Share::default();
        share.name(Some(1));
        let wants = (0..1_200).map(|n| t0 + n * Duration::from_millis(50));
        wants
            .filter(|now| {
                want(&mut share);
                share.ask(*now).is_some()
            })
            .count()
    }

    #[test]
    fn a_minute_of_viewers_asking_costs_the_sharer_few_key_frames() {
        assert_eq!(asked(|share| share.repair = true), 20);
        assert_eq!(asked(|share| share.start = true), 60);
        assert_eq!(asked(|_| ()), 0);
    }
}
