//! One seat's WebRTC connection: its str0m `Rtc` (ICE-lite, RTP mode, no trickle) and its one offer.
//!
//! The offer has a microphone line and one receive slot for every other seat. Every touch of the `Rtc`
//! is guarded, so a panic ends this seat only.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::format::{Codec, FormatParams};
use str0m::media::{Direction, Frequency, MediaKind, Mid};
use str0m::net::TcpType;
use str0m::rtp::{Extension, ExtensionMap, ExtensionValues, RtpPacket, RtpWrite, SeqNo};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

use protocol::media::MAX_ANSWER_SDP_BYTES;

use crate::ingress::Ingress;
use crate::net::Net;
use crate::slot::{Slot, Source};

/// The payload type of Opus in every offer: the only one media forwards.
pub(crate) const OPUS_PT: u8 = 111;

/// Why a seat's connection ended on media's side.
#[derive(Debug)]
pub(crate) enum SeatFault {
    Panicked,
    /// What failed, and only that: str0m's own error text can quote the browser's SDP, whose candidate
    /// lines carry participants' addresses, so it never reaches the log.
    Failed(&'static str),
    Disconnected,
    /// Admitted, but the browser's connection never came up in time.
    NeverConnected,
}

impl std::fmt::Display for SeatFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SeatFault::Panicked => f.write_str("panic caught"),
            SeatFault::Failed(e) => f.write_str(e),
            SeatFault::Disconnected => f.write_str("ICE disconnected"),
            SeatFault::NeverConnected => f.write_str("never connected"),
        }
    }
}

/// Runs `f` on a seat's state; a panic inside becomes this seat's fault instead of the process's end.
fn guard<T>(f: impl FnOnce() -> Result<T, SeatFault>) -> Result<T, SeatFault> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(Err(SeatFault::Panicked))
}

/// What one poll of a seat produced besides its transmits, which went straight to the network.
#[derive(Default)]
pub(crate) struct Polled {
    pub packets: Vec<RtpPacket>,
    pub connected_now: bool,
}

pub(crate) struct Seat {
    rtc: Rtc,
    /// The admit number of this occupant: its offer's `n`.
    pub n: u32,
    muted: bool,
    /// How many times the seat was unmuted; part of the source its packets carry on a slot.
    epoch: u32,
    pub connected: bool,
    pub admitted: Instant,
    /// What media still forwards from this seat this second.
    pub ingress: Ingress,
    slot_mids: Vec<Mid>,
    slots: Vec<Slot>,
    pending: Option<SdpPendingOffer>,
    next_timeout: Instant,
}

impl Seat {
    /// A new seat and its one offer: a receive line for its microphone, then `cap - 1` send lines, the
    /// slots on which it hears the others, in slot order.
    pub(crate) fn offer(
        cap: u8,
        n: u32,
        muted: bool,
        net: &Net,
        now: Instant,
    ) -> Result<(Seat, String), SeatFault> {
        guard(|| {
            let mut exts = ExtensionMap::empty();
            exts.set(1, Extension::AudioLevel);
            exts.set(3, Extension::TransportSequenceNumber);
            exts.set(4, Extension::RtpMid);
            let mut builder = Rtc::builder()
                .set_ice_lite(true)
                .set_rtp_mode(true)
                .clear_codecs()
                .set_extension_map(exts);
            let opus = FormatParams {
                min_p_time: Some(10),
                use_inband_fec: Some(true),
                use_dtx: Some(true),
                ..Default::default()
            };
            builder.codec_config().add_config(
                OPUS_PT.into(),
                None,
                Codec::Opus,
                Frequency::FORTY_EIGHT_KHZ,
                Some(2),
                opus,
            );
            let mut rtc = builder.build(now);
            let udp = Candidate::host(net.advertised, "udp")
                .map_err(|_| SeatFault::Failed("UDP candidate"))?;
            rtc.add_local_candidate(udp);
            let tcp = Candidate::builder()
                .tcp()
                .host(net.advertised)
                .tcptype(TcpType::Passive)
                .build()
                .map_err(|_| SeatFault::Failed("TCP candidate"))?;
            rtc.add_local_candidate(tcp);
            let mut api = rtc.sdp_api();
            api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
            let slot_mids: Vec<Mid> = (1..cap)
                .map(|_| api.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None))
                .collect();
            let (offer, pending) = api
                .apply()
                .ok_or(SeatFault::Failed("the offer has no lines"))?;
            let slots = vec![Slot::default(); slot_mids.len()];
            let seat = Seat {
                rtc,
                n,
                muted,
                epoch: 0,
                connected: false,
                admitted: now,
                ingress: Ingress::new(now),
                slot_mids,
                slots,
                pending: Some(pending),
                next_timeout: now,
            };
            Ok((seat, offer.to_sdp_string()))
        })
    }

    /// Takes the browser's answer to offer `n`. `Ok(false)`: the answer is to an older offer, or the offer
    /// was already answered, and changes nothing.
    pub(crate) fn answer(&mut self, n: u32, sdp: &str) -> Result<bool, SeatFault> {
        if n != self.n || self.pending.is_none() {
            return Ok(false);
        }
        if sdp.len() > MAX_ANSWER_SDP_BYTES {
            return Err(SeatFault::Failed("answer SDP too large"));
        }
        guard(|| {
            let answer =
                SdpAnswer::from_sdp_string(sdp).map_err(|_| SeatFault::Failed("answer SDP"))?;
            let pending = self
                .pending
                .take()
                .ok_or(SeatFault::Failed("no offer pending"))?;
            self.rtc
                .sdp_api()
                .accept_answer(pending, answer)
                .map_err(|_| SeatFault::Failed("accept answer"))?;
            Ok(true)
        })
    }

    /// Whether a datagram from an address no seat holds yet is this seat's (by its ICE ufrag).
    pub(crate) fn accepts(&self, input: &Input) -> Result<bool, SeatFault> {
        guard(|| Ok(self.rtc.accepts(input)))
    }

    pub(crate) fn receive(&mut self, input: Input) -> Result<(), SeatFault> {
        guard(|| {
            self.rtc
                .handle_input(input)
                .map_err(|_| SeatFault::Failed("input"))
        })
    }

    pub(crate) fn next_timeout(&self) -> Instant {
        self.next_timeout
    }

    pub(crate) fn tick(&mut self, now: Instant) -> Result<(), SeatFault> {
        self.receive(Input::Timeout(now))
    }

    pub(crate) fn muted(&self) -> bool {
        self.muted
    }

    /// Sets the seat's self-mute. Unmuting starts a new epoch, so the first packet after it is anchored
    /// afresh on every slot, however long the seat was muted.
    pub(crate) fn set_muted(&mut self, muted: bool) {
        if self.muted && !muted {
            self.epoch += 1;
        }
        self.muted = muted;
    }

    pub(crate) fn epoch(&self) -> u32 {
        self.epoch
    }

    /// Whether the seat hears others: connected, and its answer taken.
    pub(crate) fn hears(&self) -> bool {
        self.connected && self.pending.is_none()
    }

    /// Drains the seat's output: transmits go to `net` at once, its incoming RTP is returned.
    pub(crate) fn poll(&mut self, net: &mut Net) -> Result<Polled, SeatFault> {
        if !self.rtc.is_alive() {
            return Err(SeatFault::Failed("connection closed"));
        }
        guard(|| {
            let mut polled = Polled::default();
            loop {
                match self
                    .rtc
                    .poll_output()
                    .map_err(|_| SeatFault::Failed("output"))?
                {
                    Output::Timeout(at) => {
                        self.next_timeout = at;
                        return Ok(polled);
                    }
                    Output::Transmit(t) => net.send(t.proto, t.destination, &t.contents),
                    Output::Event(Event::Connected) => {
                        self.connected = true;
                        polled.connected_now = true;
                    }
                    Output::Event(Event::IceConnectionStateChange(
                        IceConnectionState::Disconnected,
                    )) => {
                        return Err(SeatFault::Disconnected);
                    }
                    Output::Event(Event::RtpPacket(packet)) => {
                        #[cfg(test)]
                        crate::tests::faults::panic_on_poison(&packet.payload);
                        polled.packets.push(packet);
                    }
                    Output::Event(_) => {}
                }
            }
        })
    }

    /// Writes one packet of `src` on `slot`, rewritten to continue that slot's stream. `Ok(false)`: the
    /// browser's answer left that slot without a stream.
    pub(crate) fn write(
        &mut self,
        slot: usize,
        src: Source,
        packet: &RtpPacket,
        at: Instant,
    ) -> Result<bool, SeatFault> {
        let (Some(&mid), Some(state)) = (self.slot_mids.get(slot), self.slots.get_mut(slot)) else {
            return Ok(false);
        };
        let Some((seq, ts)) = state.rewrite(src, *packet.seq_no, packet.header.timestamp, at)
        else {
            return Ok(false);
        };
        let exts = ExtensionValues {
            audio_level: packet.header.ext_vals.audio_level,
            voice_activity: packet.header.ext_vals.voice_activity,
            ..ExtensionValues::default()
        };
        let payload = packet.payload.clone();
        guard(|| {
            let mut api = self.rtc.direct_api();
            let Some(tx) = api.stream_tx_by_mid(mid, None) else {
                return Ok(false);
            };
            tx.write_rtp(
                RtpWrite::new(OPUS_PT.into(), SeqNo::from(seq), ts, at, payload).ext_vals(exts),
            );
            Ok(true)
        })
    }
}
