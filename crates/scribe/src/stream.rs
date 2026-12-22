//! One seat's packets into 20 ms frames of 16 kHz audio: reordering (60 ms), Opus decode, FEC or concealment.
//!
//! Packets arrive from the tap in media's order, which is the network's. A gap waits at most
//! [`REORDER`] after the next packet arrived (scribe's clock) for the missing one; a single lost packet is rebuilt from the next one's in-band FEC, a
//! longer loss is concealed for up to [`CONCEAL_FRAMES`] and then filled with silence. A timestamp jump
//! with no missing sequence number is the sender's DTX (it stopped sending in silence): it is filled with
//! silence, marked as made up, up to a second. Each frame carries its wall time, mapped from the RTP
//! timestamp at the start of a talkspurt.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use opus_pure::OpusDecoder;
use protocol::media::tap::TapPacket;

/// The rate scribe decodes at: what the engine takes. Opus decodes to it directly, so no resampler is
/// needed (the decoder's own SILK and CELT paths render 16 kHz).
pub(crate) const RATE: usize = 16_000;
/// One frame: 20 ms.
pub(crate) const FRAME: usize = RATE / 50;
/// How long a packet waits for an earlier missing one.
pub(crate) const REORDER: Duration = Duration::from_millis(60);
/// Lost frames concealed in a row before the rest of a loss is silence.
pub(crate) const CONCEAL_FRAMES: u64 = 5;
/// A sequence jump this large is a restarted sender, not a loss: the stream starts over.
const RESTART_GAP: u64 = 50;
/// The longest silence filled in for DTX; a longer pause also starts a new talkspurt.
const DTX_FILL_MS: u64 = 1000;
/// Packets held at most; past this the oldest gap is given up at once.
const MAX_HELD: usize = 16;
/// The longest packet Opus makes, in samples at 16 kHz (120 ms).
const MAX_PACKET_SAMPLES: usize = RATE * 120 / 1000;

/// 20 ms of decoded audio.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    /// Wall time of its first sample, Unix milliseconds.
    pub at_ms: u64,
    pub pcm: Vec<f32>,
    /// Made up by scribe (silence for DTX or past concealment), not decoded from the seat.
    pub synthetic: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StreamCounts {
    pub late: u64,
    pub fec: u64,
    pub concealed: u64,
    pub silenced: u64,
    pub decode_errors: u64,
}

/// Why a decoder call gave no audio: an error it returned, or a panic caught (already counted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caught {
    Error,
    Panic,
}

struct Held {
    ts: u32,
    at_ms: u64,
    arrived: Instant,
    payload: Vec<u8>,
}

pub(crate) struct Stream {
    /// The occupant this stream decodes; a new one gets a new stream.
    pub n: u32,
    decoder: OpusDecoder,
    held: BTreeMap<u64, Held>,
    next_seq: Option<u64>,
    /// The RTP timestamp just past the last audio produced, and the wall time it maps to.
    next_ts: Option<u32>,
    anchor: Option<(u32, u64)>,
    /// Samples (at 16 kHz) of the last decoded packet: the size of a frame to conceal.
    last_samples: usize,
    pcm: Vec<f32>,
    pcm_at_ms: u64,
    pcm_synthetic: bool,
    /// When the last packet came in, on scribe's clock.
    pub last_heard: Instant,
    pub counts: StreamCounts,
}

impl Stream {
    pub(crate) fn new(n: u32, now: Instant) -> Stream {
        Stream {
            n,
            // A mono decoder at 16 kHz always exists: both are valid Opus settings.
            decoder: OpusDecoder::new(RATE as i32, 1).expect("a 16 kHz mono Opus decoder"),
            held: BTreeMap::new(),
            next_seq: None,
            next_ts: None,
            anchor: None,
            last_samples: FRAME,
            pcm: Vec::with_capacity(FRAME * 2),
            pcm_at_ms: 0,
            pcm_synthetic: false,
            last_heard: now,
            counts: StreamCounts::default(),
        }
    }

    /// Takes one packet that came in at `now`; a packet older than one already played is late and
    /// dropped.
    pub(crate) fn push(&mut self, p: TapPacket, now: Instant) {
        self.last_heard = self.last_heard.max(now);
        if self.next_seq.is_some_and(|next| p.seq < next) || self.held.contains_key(&p.seq) {
            self.counts.late += 1;
            return;
        }
        self.held.insert(
            p.seq,
            Held {
                ts: p.ts,
                at_ms: p.at_ms,
                arrived: now,
                payload: p.payload,
            },
        );
    }

    /// Whether packets wait to be played.
    pub(crate) fn holds(&self) -> bool {
        !self.held.is_empty()
    }

    /// Plays every packet whose turn has come by `now` into `out`; `None` plays everything held.
    pub(crate) fn drain(&mut self, now: Option<Instant>, out: &mut Vec<Frame>) {
        while let Some((&seq, first)) = self.held.first_key_value() {
            let waited =
                now.is_none_or(|now| now.saturating_duration_since(first.arrived) >= REORDER);
            let crowded = self.held.len() >= MAX_HELD;
            let Some(next) = self.next_seq else {
                // The first packet waits its reorder time, so an earlier one can still come first.
                if !waited && self.held.len() < 4 && !crowded {
                    return;
                }
                self.next_seq = Some(seq);
                continue;
            };
            if seq == next {
                let packet = self.held.remove(&seq).expect("the first held packet");
                self.next_seq = Some(seq + 1);
                self.play(&packet, out);
                continue;
            }
            // A gap: wait for the missing packets until the first held one has waited its time.
            if !waited && self.held.len() < 4 && !crowded {
                return;
            }
            let missing = seq - next;
            if missing >= RESTART_GAP {
                self.restart(seq, out);
                continue;
            }
            let fec_from = self.held.get(&seq).map(|h| h.payload.clone());
            self.lose(missing, fec_from.as_deref(), out);
            self.next_seq = Some(seq);
        }
    }

    /// Ends the stream: whatever is held is played as far as it goes, and the last partial frame padded.
    pub(crate) fn finish(&mut self, out: &mut Vec<Frame>) {
        self.drain(None, out);
        if !self.pcm.is_empty() {
            self.pcm.resize(FRAME, 0.0);
            self.emit(out);
        }
    }

    fn restart(&mut self, seq: u64, out: &mut Vec<Frame>) {
        self.finish_partial(out);
        if let Err(e) = self.decoder.reset_state() {
            eprintln!("loca-scribe: a decoder reset failed: {e}");
        }
        self.next_seq = Some(seq);
        self.next_ts = None;
        self.anchor = None;
    }

    fn finish_partial(&mut self, out: &mut Vec<Frame>) {
        if !self.pcm.is_empty() {
            self.pcm.resize(FRAME, 0.0);
            self.emit(out);
        }
    }

    /// Wall time of RTP timestamp `ts` on the current talkspurt's anchor.
    fn wall(&self, ts: u32) -> u64 {
        match self.anchor {
            Some((ts0, at0)) => at0 + u64::from(ts.wrapping_sub(ts0)) / 48,
            None => 0,
        }
    }

    fn play(&mut self, packet: &Held, out: &mut Vec<Frame>) {
        match self.next_ts {
            None => self.anchor = Some((packet.ts, packet.at_ms)),
            Some(expected) => {
                // A timestamp ahead of where the audio ended, with nothing lost: DTX. Behind it, or
                // far ahead: the sender's clock started over.
                let ahead = packet.ts.wrapping_sub(expected);
                let ahead_ms = u64::from(ahead) / 48;
                if ahead > 0 && ahead < u32::MAX / 2 {
                    // Silence as long as the pause, up to a second: enough to end an utterance.
                    self.silence(ahead_ms.min(DTX_FILL_MS), out);
                    if ahead_ms > DTX_FILL_MS {
                        self.finish_partial(out);
                        self.anchor = Some((packet.ts, packet.at_ms));
                    }
                } else if ahead != 0 {
                    self.finish_partial(out);
                    self.anchor = Some((packet.ts, packet.at_ms));
                }
            }
        }
        let mut pcm = vec![0f32; MAX_PACKET_SAMPLES];
        match self.decode(Some(&packet.payload), false, MAX_PACKET_SAMPLES, &mut pcm) {
            Ok(samples) => {
                self.last_samples = samples.clamp(FRAME / 2, MAX_PACKET_SAMPLES);
                pcm.truncate(samples);
                self.append(packet.ts, &pcm, false, out);
                self.next_ts = Some(packet.ts.wrapping_add((samples * 3) as u32));
            }
            Err(caught) => {
                if caught == Caught::Error {
                    self.counts.decode_errors += 1;
                }
                self.conceal(1, packet.ts, out);
                self.next_ts = Some(packet.ts.wrapping_add((self.last_samples * 3) as u32));
            }
        }
    }

    /// `missing` packets were lost: the last is rebuilt from `fec` (the packet after them, which carries
    /// it in a SILK or hybrid stream), the others concealed, and past [`CONCEAL_FRAMES`] silence.
    fn lose(&mut self, missing: u64, fec: Option<&[u8]>, out: &mut Vec<Frame>) {
        let Some(mut ts) = self.next_ts else {
            return;
        };
        let step = (self.last_samples * 3) as u32;
        for k in 0..missing {
            let last = k + 1 == missing;
            if last {
                if let Some(next) = fec {
                    let mut pcm = vec![0f32; self.last_samples];
                    if let Ok(samples) = self.decode(Some(next), true, self.last_samples, &mut pcm)
                    {
                        pcm.truncate(samples);
                        self.counts.fec += 1;
                        self.append(ts, &pcm, false, out);
                        ts = ts.wrapping_add(step);
                        continue;
                    }
                }
            }
            if k < CONCEAL_FRAMES {
                self.conceal(1, ts, out);
            } else {
                let silent = vec![0f32; self.last_samples];
                self.counts.silenced += 1;
                self.append(ts, &silent, true, out);
            }
            ts = ts.wrapping_add(step);
        }
        self.next_ts = Some(ts);
    }

    /// One call into the decoder: a packet (`fec`: the lost one before it, rebuilt from it), or
    /// concealment (`None`). A panic inside the decoder (a packet it cannot take) is caught: the
    /// seat's decoder starts over, the error is counted, and the seat goes on; scribe never dies of
    /// one seat's packet.
    fn decode(
        &mut self,
        payload: Option<&[u8]>,
        fec: bool,
        samples: usize,
        pcm: &mut [f32],
    ) -> Result<usize, Caught> {
        let decoder = &mut self.decoder;
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            if tests::PANIC_NEXT.with(|next| next.replace(false)) {
                panic!("injected: the decoder panics");
            }
            match (payload, fec) {
                (Some(data), true) => decoder.decode_fec(data, samples, pcm),
                (Some(data), false) => decoder.decode(data, samples, pcm),
                (None, _) => decoder.decode(&[], samples, pcm),
            }
        }));
        match run {
            Ok(Ok(samples)) => Ok(samples),
            Ok(Err(_)) => Err(Caught::Error),
            Err(_) => {
                eprintln!("loca-scribe: the Opus decoder panicked on a packet; that seat's decoder starts over");
                self.counts.decode_errors += 1;
                self.decoder =
                    OpusDecoder::new(RATE as i32, 1).expect("a 16 kHz mono Opus decoder");
                Err(Caught::Panic)
            }
        }
    }

    fn conceal(&mut self, frames: u64, ts: u32, out: &mut Vec<Frame>) {
        for _ in 0..frames {
            let mut pcm = vec![0f32; self.last_samples];
            match self.decode(None, false, self.last_samples, &mut pcm) {
                Ok(samples) => pcm.truncate(samples),
                Err(Caught::Error) => self.counts.decode_errors += 1,
                // A decoder that panicked may have written part of the frame: it is silence.
                Err(Caught::Panic) => pcm.fill(0.0),
            }
            self.counts.concealed += 1;
            self.append(ts, &pcm, false, out);
        }
    }

    fn silence(&mut self, ms: u64, out: &mut Vec<Frame>) {
        let Some(ts) = self.next_ts else { return };
        let samples = (ms as usize) * RATE / 1000;
        self.counts.silenced += 1;
        self.append(ts, &vec![0f32; samples], true, out);
        self.next_ts = Some(ts.wrapping_add((samples * 3) as u32));
    }

    /// Adds decoded (or made-up) samples that start at RTP time `ts`, cutting whole frames off.
    fn append(&mut self, ts: u32, pcm: &[f32], synthetic: bool, out: &mut Vec<Frame>) {
        if self.pcm.is_empty() {
            self.pcm_at_ms = self.wall(ts);
            self.pcm_synthetic = synthetic;
        }
        // A frame is made up only if all of it is.
        self.pcm_synthetic &= synthetic;
        let mut rest = pcm;
        while !rest.is_empty() {
            let take = (FRAME - self.pcm.len()).min(rest.len());
            self.pcm.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.pcm.len() == FRAME {
                self.emit(out);
                self.pcm_at_ms += 20;
                self.pcm_synthetic = synthetic;
            }
        }
    }

    fn emit(&mut self, out: &mut Vec<Frame>) {
        out.push(Frame {
            at_ms: self.pcm_at_ms,
            pcm: std::mem::replace(&mut self.pcm, Vec::with_capacity(FRAME)),
            synthetic: self.pcm_synthetic,
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use opus_pure::{Application, OpusEncoder, MAX_PACKET_BYTES};
    use protocol::media::CallId;

    thread_local! {
        /// The next decoder call on this thread panics (a packet the decoder cannot take).
        pub(crate) static PANIC_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn packets(count: usize) -> Vec<TapPacket> {
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Voip).expect("encoder");
        let mut buf = vec![0u8; MAX_PACKET_BYTES];
        (0..count)
            .map(|k| {
                let frame: Vec<f32> = (0..960)
                    .map(|i| 0.1 * ((k * 960 + i) as f32 * 0.05).sin())
                    .collect();
                let len = encoder.encode(&frame, 960, &mut buf).expect("encode");
                TapPacket {
                    call: CallId("c-1".into()),
                    seat: 1,
                    n: 1,
                    seq: 10 + k as u64,
                    ts: (k * 960) as u32,
                    at_ms: 1_000 + 20 * k as u64,
                    payload: buf[..len].to_vec(),
                }
            })
            .collect()
    }

    /// Review 2a: a decoder that panics on one packet costs that packet, not scribe: the seat's
    /// decoder starts over, the error is counted, and the next packets decode.
    #[test]
    fn a_panicking_decoder_is_caught_counted_and_started_over() {
        let now = Instant::now();
        let mut stream = Stream::new(1, now);
        let mut out = Vec::new();
        for (k, packet) in packets(10).into_iter().enumerate() {
            if k == 3 {
                PANIC_NEXT.with(|next| next.set(true));
            }
            stream.push(packet, now);
            stream.drain(None, &mut out);
        }
        assert_eq!(stream.counts.decode_errors, 1);
        assert_eq!(
            out.len(),
            10,
            "every packet's 20 ms is there, the lost one concealed"
        );
        assert!(
            out[5..]
                .iter()
                .any(|frame| frame.pcm.iter().any(|s| s.abs() > 0.001)),
            "the packets after it decode"
        );
    }
}
