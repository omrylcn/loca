//! One call: its seats by number, and forwarding each seat's packets, as they are, to the slot every other
//! seat hears it on.
//!
//! Seats are admitted and removed here. A muted seat's packets go nowhere, nor do packets over its
//! ingress budget. A tapped call also hands a copy of each packet it forwards back to the media loop.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use protocol::media::slot_of;
use str0m::rtp::RtpPacket;
use str0m::Input;

use crate::net::Net;
use crate::seat::{Seat, SeatFault, OPUS_PT};
use crate::slot::Source;
use crate::tap::Copy;

/// What one step of a call changed that room-server must hear of.
#[derive(Default)]
pub(crate) struct Outcome {
    /// Seats whose connection ended on media's side; they are already gone from the call.
    pub lost: Vec<(u8, SeatFault)>,
    pub connected: Vec<u8>,
    /// Copies for the tap of what this step forwarded, when the call is tapped.
    pub copies: Vec<Copy>,
}

pub(crate) struct Answer<'a> {
    pub n: u32,
    pub sdp: &'a str,
    pub at: Instant,
}

pub(crate) enum Answered {
    Taken(Outcome),
    /// An answer to an older offer, or to one already answered: nothing changed.
    Stale,
    NoSeat,
}

#[derive(Default)]
pub(crate) struct Counts {
    pub muted_drops: u64,
    /// Packets over a seat's ingress budget, or too large to be audio.
    pub ingress_drops: u64,
    pub slot_misses: u64,
}

pub(crate) struct Call {
    pub cap: u8,
    /// Whether room-server tapped the call: its forwarded packets are copied for the transcriber.
    pub tapped: bool,
    seats: BTreeMap<u8, Seat>,
    /// When the call last became empty (or was opened empty), while it holds no seat.
    emptied_at: Option<Instant>,
}

impl Call {
    pub(crate) fn new(cap: u8, now: Instant) -> Self {
        Call {
            cap,
            tapped: false,
            seats: BTreeMap::new(),
            emptied_at: Some(now),
        }
    }

    /// Notes whether the call holds a seat now: an empty call keeps the moment it became empty.
    pub(crate) fn note_seats(&mut self, now: Instant) {
        if self.seats.is_empty() {
            self.emptied_at.get_or_insert(now);
        } else {
            self.emptied_at = None;
        }
    }

    /// Since when the call has held no seat, if it holds none.
    pub(crate) fn empty_since(&self) -> Option<Instant> {
        self.emptied_at
    }

    pub(crate) fn holds(&self, seat: u8) -> bool {
        (1..=self.cap).contains(&seat)
    }

    /// Gives `seat` a fresh connection with offer number `n`, replacing any it had, and returns its ICE
    /// ufrag and the offer's SDP.
    pub(crate) fn admit(
        &mut self,
        seat: u8,
        n: u32,
        muted: bool,
        net: &Net,
        now: Instant,
    ) -> Result<(String, String), SeatFault> {
        self.seats.remove(&seat);
        let (fresh, sdp) = Seat::offer(self.cap, n, muted, net, now)?;
        let ufrag = sdp
            .lines()
            .find_map(|l| l.strip_prefix("a=ice-ufrag:"))
            .map(|u| u.trim().to_string())
            .ok_or(SeatFault::Failed("the offer has no ICE ufrag"))?;
        self.seats.insert(seat, fresh);
        Ok((ufrag, sdp))
    }

    pub(crate) fn seat(&self, seat: u8) -> Option<&Seat> {
        self.seats.get(&seat)
    }

    pub(crate) fn seat_mut(&mut self, seat: u8) -> Option<&mut Seat> {
        self.seats.get_mut(&seat)
    }

    pub(crate) fn remove(&mut self, seat: u8) -> Option<Seat> {
        self.seats.remove(&seat)
    }

    pub(crate) fn seats(&self) -> impl Iterator<Item = (u8, &Seat)> {
        self.seats.iter().map(|(n, s)| (*n, s))
    }

    /// Hands one datagram to `seat`, then sends on whatever it produced.
    pub(crate) fn deliver(
        &mut self,
        seat: u8,
        input: Input,
        at: Instant,
        net: &mut Net,
        counts: &mut Counts,
    ) -> Outcome {
        let mut out = Outcome::default();
        let Some(target) = self.seats.get_mut(&seat) else {
            return out;
        };
        if let Err(fault) = target.receive(input) {
            self.lose(seat, fault, &mut out);
            return out;
        }
        self.pump(seat, at, net, counts, &mut out);
        out
    }

    /// Takes the browser's answer for `seat`, then sends on whatever the seat produced.
    pub(crate) fn answer(
        &mut self,
        seat: u8,
        answer: Answer<'_>,
        net: &mut Net,
        counts: &mut Counts,
    ) -> Answered {
        let Some(target) = self.seats.get_mut(&seat) else {
            return Answered::NoSeat;
        };
        let mut out = Outcome::default();
        match target.answer(answer.n, answer.sdp) {
            Ok(true) => self.pump(seat, answer.at, net, counts, &mut out),
            Ok(false) => return Answered::Stale,
            Err(fault) => self.lose(seat, fault, &mut out),
        }
        Answered::Taken(out)
    }

    /// Gives every seat whose timer is due its tick, and loses every seat admitted longer than
    /// `connect_within` ago that never connected.
    pub(crate) fn tick(
        &mut self,
        now: Instant,
        connect_within: Duration,
        net: &mut Net,
        counts: &mut Counts,
    ) -> Outcome {
        let mut out = Outcome::default();
        let late: Vec<u8> = self
            .seats
            .iter()
            .filter(|(_, s)| {
                !s.connected && now.saturating_duration_since(s.admitted) >= connect_within
            })
            .map(|(n, _)| *n)
            .collect();
        for seat in late {
            self.lose(seat, SeatFault::NeverConnected, &mut out);
        }
        let due: Vec<u8> = self
            .seats
            .iter()
            .filter(|(_, s)| s.next_timeout() <= now)
            .map(|(n, _)| *n)
            .collect();
        for seat in due {
            let Some(target) = self.seats.get_mut(&seat) else {
                continue;
            };
            if let Err(fault) = target.tick(now) {
                self.lose(seat, fault, &mut out);
                continue;
            }
            self.pump(seat, now, net, counts, &mut out);
        }
        out
    }

    /// When the call next needs a tick: its earliest seat timer, the moment a seat that never connected
    /// runs out of `connect_within`, or the moment an empty call has been empty for `empty_for`.
    pub(crate) fn next_wake(
        &self,
        connect_within: Duration,
        empty_for: Duration,
    ) -> Option<Instant> {
        let emptied = self.emptied_at.map(|at| at + empty_for);
        let deadlines = self
            .seats
            .values()
            .filter(|s| !s.connected)
            .map(|s| s.admitted + connect_within);
        self.seats
            .values()
            .map(Seat::next_timeout)
            .chain(deadlines)
            .chain(emptied)
            .min()
    }

    fn lose(&mut self, seat: u8, fault: SeatFault, out: &mut Outcome) {
        self.seats.remove(&seat);
        out.lost.push((seat, fault));
    }

    /// Polls `first` and forwards its packets; a receiver's own poll can yield packets of its own, which
    /// are forwarded in turn.
    fn pump(
        &mut self,
        first: u8,
        at: Instant,
        net: &mut Net,
        counts: &mut Counts,
        out: &mut Outcome,
    ) {
        let mut queue = vec![first];
        while let Some(from) = queue.pop() {
            let Some(sender) = self.seats.get_mut(&from) else {
                continue;
            };
            let polled = match sender.poll(net) {
                Ok(polled) => polled,
                Err(fault) => {
                    self.lose(from, fault, out);
                    continue;
                }
            };
            if polled.connected_now {
                out.connected.push(from);
            }
            if polled.packets.is_empty() {
                continue;
            }
            if sender.muted() {
                counts.muted_drops += polled.packets.len() as u64;
                continue;
            }
            let mut packets = polled.packets;
            let arrived = packets.len();
            packets.retain(|p| {
                *p.header.payload_type == OPUS_PT && sender.ingress.take(p.payload.len(), at)
            });
            counts.ingress_drops += (arrived - packets.len()) as u64;
            let (n, epoch) = (sender.n, sender.epoch());
            if self.tapped {
                out.copies.extend(packets.iter().map(|p| Copy {
                    seat: from,
                    n,
                    seq: *p.seq_no,
                    ts: p.header.timestamp,
                    payload: p.payload.to_vec(),
                }));
            }
            for packet in &packets {
                self.forward(
                    Source {
                        seat: from,
                        n,
                        ssrc: *packet.header.ssrc,
                        epoch,
                    },
                    packet,
                    at,
                    counts,
                    out,
                );
            }
            for (&seat, held) in &self.seats {
                if seat != from && held.hears() && !queue.contains(&seat) {
                    queue.push(seat);
                }
            }
        }
    }

    /// Writes one packet of `src` into the slot of every other seat that hears. Writing only queues the
    /// packet in the receiver's own state (str0m serialises and encrypts it in the receiver's poll), so a
    /// fault there is the receiver's. What keeps a sender's packet from harming its receivers is that it
    /// is rebuilt: Opus only, two audio extensions, media's own numbers, a bounded payload.
    fn forward(
        &mut self,
        src: Source,
        packet: &RtpPacket,
        at: Instant,
        counts: &mut Counts,
        out: &mut Outcome,
    ) {
        let receivers: Vec<u8> = self
            .seats
            .iter()
            .filter(|(s, seat)| **s != src.seat && seat.hears())
            .map(|(s, _)| *s)
            .collect();
        for to in receivers {
            let Some(slot) = slot_of(src.seat, to) else {
                continue;
            };
            let Some(receiver) = self.seats.get_mut(&to) else {
                continue;
            };
            match receiver.write(slot, src, packet, at) {
                Ok(true) => {}
                Ok(false) => counts.slot_misses += 1,
                Err(fault) => self.lose(to, fault, out),
            }
        }
    }
}
