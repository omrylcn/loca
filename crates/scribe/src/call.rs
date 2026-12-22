//! One listened call: its seats' streams, the echo gate across them, who is left out, and the names to favour.
//!
//! Each frame of a seat is judged by the gate first, with every seat of the call, a left-out one
//! included. A left-out seat stops there: it feeds the gate and nothing of it is held. Any other goes
//! through its voice detector and endpointer into utterances.
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use crate::cut::{Cutter, Utterance};
use crate::gate::Gate;
use crate::stream::{Frame, Stream, StreamCounts};
use crate::vad::{frame_db, Vad};

pub(crate) struct Seat {
    pub stream: Stream,
    vad: Vad,
    pub cutter: Cutter,
}

impl Seat {
    fn new(n: u32, now: Instant) -> Seat {
        Seat {
            stream: Stream::new(n, now),
            vad: Vad::new(),
            cutter: Cutter::default(),
        }
    }
}

/// An utterance of one occupant of one seat.
pub(crate) struct Spoken {
    pub seat: u8,
    pub n: u32,
    pub utterance: Utterance,
}

#[derive(Default)]
pub(crate) struct FrameCounts {
    pub echo: u64,
}

pub(crate) struct Listened {
    /// Bumped by every new listen after a stop: an answer for an older one is dropped.
    pub generation: u64,
    pub out: BTreeSet<u8>,
    pub hotwords: Vec<String>,
    pub lang: String,
    /// When room-server asked for it, Unix milliseconds.
    pub since_ms: u64,
    gate: Gate,
    pub seats: BTreeMap<u8, Seat>,
    /// What the streams of seats that left counted.
    pub gone_counts: StreamCounts,
}

impl Listened {
    pub(crate) fn new(generation: u64, lang: String, since_ms: u64) -> Listened {
        Listened {
            generation,
            out: BTreeSet::new(),
            hotwords: Vec::new(),
            lang,
            since_ms,
            gate: Gate::default(),
            seats: BTreeMap::new(),
            gone_counts: StreamCounts::default(),
        }
    }

    /// Seat `seat`'s state for occupant `n`; a different occupant's is finished first, into `spoken`.
    pub(crate) fn seat_for(
        &mut self,
        seat: u8,
        n: u32,
        now: Instant,
        counts: &mut FrameCounts,
        spoken: &mut Vec<Spoken>,
    ) -> &mut Seat {
        if self.seats.get(&seat).is_some_and(|s| s.stream.n != n) {
            self.finish_seat(seat, counts, spoken);
        }
        self.seats.entry(seat).or_insert_with(|| Seat::new(n, now))
    }

    /// Plays what each seat holds by `now`, and ends utterances whose seat fell silent without packets
    /// (muted, gone, or DTX with nothing after) for longer than `idle`.
    pub(crate) fn step(
        &mut self,
        now: Instant,
        idle: std::time::Duration,
        counts: &mut FrameCounts,
        spoken: &mut Vec<Spoken>,
    ) {
        let seats: Vec<u8> = self.seats.keys().copied().collect();
        for seat in seats {
            let mut frames = Vec::new();
            if let Some(s) = self.seats.get_mut(&seat) {
                s.stream.drain(Some(now), &mut frames);
            }
            self.frames(seat, &frames, counts, spoken);
            let Some(s) = self.seats.get_mut(&seat) else {
                continue;
            };
            if s.cutter.is_open()
                && !s.stream.holds()
                && now.saturating_duration_since(s.stream.last_heard) >= idle
            {
                let n = s.stream.n;
                if let Some(utterance) = s.cutter.close() {
                    spoken.push(Spoken { seat, n, utterance });
                }
            }
        }
    }

    /// Judges `frames` of `seat`, in order.
    fn frames(
        &mut self,
        seat: u8,
        frames: &[Frame],
        counts: &mut FrameCounts,
        spoken: &mut Vec<Spoken>,
    ) {
        for frame in frames {
            let db = frame_db(&frame.pcm);
            let echo = !frame.synthetic && self.gate.echo(seat, frame.at_ms, db);
            if self.out.contains(&seat) {
                continue;
            }
            let Some(s) = self.seats.get_mut(&seat) else {
                return;
            };
            let heard = s.vad_voice(db, frame.synthetic);
            if heard && echo {
                counts.echo += 1;
            }
            if let Some(utterance) = s.cutter.push(frame, db, heard && !echo) {
                spoken.push(Spoken {
                    seat,
                    n: s.stream.n,
                    utterance,
                });
            }
        }
    }

    /// Ends `seat`'s occupant: what it held is played and its last utterance closed.
    pub(crate) fn finish_seat(
        &mut self,
        seat: u8,
        counts: &mut FrameCounts,
        spoken: &mut Vec<Spoken>,
    ) {
        let mut frames = Vec::new();
        if let Some(s) = self.seats.get_mut(&seat) {
            s.stream.finish(&mut frames);
        }
        self.frames(seat, &frames, counts, spoken);
        if let Some(mut s) = self.seats.remove(&seat) {
            if let Some(utterance) = s.cutter.close() {
                spoken.push(Spoken {
                    seat,
                    n: s.stream.n,
                    utterance,
                });
            }
            add(&mut self.gone_counts, &s.stream.counts);
        }
        self.gate.forget(seat);
    }

    /// Ends every seat, as at the end of the tap.
    pub(crate) fn finish_all(&mut self, counts: &mut FrameCounts, spoken: &mut Vec<Spoken>) {
        let seats: Vec<u8> = self.seats.keys().copied().collect();
        for seat in seats {
            self.finish_seat(seat, counts, spoken);
        }
    }

    /// Takes a new `out`; a seat that is now left out loses what it held at once.
    pub(crate) fn leave_out(&mut self, out: BTreeSet<u8>) {
        for seat in out.difference(&self.out) {
            if let Some(s) = self.seats.get_mut(seat) {
                s.cutter.drop_all();
            }
        }
        self.out = out;
    }

    /// Every stream's counts, of seats here and gone.
    pub(crate) fn stream_counts(&self) -> StreamCounts {
        let mut total = self.gone_counts;
        for s in self.seats.values() {
            add(&mut total, &s.stream.counts);
        }
        total
    }

    pub(crate) fn held_samples(&self) -> usize {
        self.seats.values().map(|s| s.cutter.held_samples()).sum()
    }
}

impl Seat {
    fn vad_voice(&mut self, db: f32, synthetic: bool) -> bool {
        self.vad.voice(db, synthetic)
    }
}

fn add(total: &mut StreamCounts, c: &StreamCounts) {
    total.late += c.late;
    total.fec += c.fec;
    total.concealed += c.concealed;
    total.silenced += c.silenced;
    total.decode_errors += c.decode_errors;
}
