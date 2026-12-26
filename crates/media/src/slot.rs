//! One receive slot of one seat: the sequence and timestamp rewrite that keeps the slot one unbroken
//! stream.
//!
//! The seats a slot carries may come and go. A viewer's video line is a slot too, on video's clock.
//!
//! The slot's SSRC is the slot's own send stream, so it never changes. When a new source starts on the
//! slot (a seat's first packet, or a new occupant of that seat) the sequence continues from the last one
//! written and the timestamp advances by the wall-clock gap, so the browser sees no reset.
use std::time::Instant;

/// Who a slot is carrying: the sender's seat, its admit number and the SSRC it sends with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Source {
    pub seat: u8,
    pub n: u32,
    pub ssrc: u32,
    /// How many times the seat has been unmuted: speech after a mute starts afresh on the slot.
    pub epoch: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Slot {
    /// The stream's timestamp units a millisecond.
    units_per_ms: u64,
    src: Option<Source>,
    /// The first sequence number of the current source on this slot: an older one is a packet reordered
    /// across a handover, which would land on the previous occupant's numbers.
    first_in: i64,
    /// The newest sequence number of the current source on this slot.
    last_in: i64,
    seq_off: i64,
    ts_off: u32,
    last_out_seq: u64,
    last_out_ts: u32,
    /// `last_out_ts` extended past the 32-bit wrap, and the slot's wall-clock line: where its
    /// timestamps stood at its first packet. A re-anchor may not run the slot more than
    /// [`AHEAD_MS`] ahead of that line.
    ext_ts: i64,
    line: Option<(Instant, i64)>,
    last_write: Option<Instant>,
}

/// Opus runs at 48 kHz, video at 90 kHz.
const SOUND_UNITS_PER_MS: u64 = 48;
const VIDEO_UNITS_PER_MS: u64 = 90;
/// Where a slot's first sequence number and timestamp fall. Below 65,536 the SRTP rollover counter
/// starts at 0, which a browser assumes without being told. Tests start every slot a few dozen packets
/// short of both the 16-bit sequence wrap and the 32-bit timestamp wrap, so every test crosses both.
const FIRST_SEQ: std::ops::Range<i64> = if cfg!(test) {
    65_480..65_500
} else {
    1_000..20_000
};
const FIRST_TS: std::ops::RangeInclusive<u32> = if cfg!(test) {
    u32::MAX - 40 * 960..=u32::MAX - 20 * 960
} else {
    0..=u32::MAX
};
/// The largest forward jump of one source's sequence numbers taken as plain loss. A larger one (packets
/// media dropped, or a long outage) starts the source afresh, as a handover does: past 2^15 a browser's
/// SRTP would guess the wrong rollover counter and drop the slot for good.
const MAX_FORWARD_GAP: i64 = 1_000;
/// The largest step a re-anchor takes: an hour. Past a few seconds a browser needs only "forward".
const MAX_GAP_MS: u64 = 3_600_000;
/// How far ahead of its wall-clock line a re-anchor may put a slot: one second.
const AHEAD_MS: u64 = 1_000;
/// The smallest gap a handover counts: one 20 ms packet.
const MIN_GAP_MS: u64 = 20;

impl Default for Slot {
    /// A slot for a seat's sound.
    fn default() -> Self {
        Slot::at(SOUND_UNITS_PER_MS)
    }
}

impl Slot {
    /// The slot of a viewer's video line.
    pub(crate) fn video() -> Self {
        Slot::at(VIDEO_UNITS_PER_MS)
    }

    fn at(units_per_ms: u64) -> Self {
        Slot {
            units_per_ms,
            src: None,
            first_in: 0,
            last_in: 0,
            seq_off: 0,
            ts_off: 0,
            last_out_seq: 0,
            last_out_ts: 0,
            ext_ts: 0,
            line: None,
            last_write: None,
        }
    }

    /// The sequence number and timestamp to write for one packet of `src`, or `None` for a packet older
    /// than its source's first one on this slot.
    pub(crate) fn rewrite(
        &mut self,
        src: Source,
        in_seq: u64,
        in_ts: u32,
        now: Instant,
    ) -> Option<(u64, u32)> {
        let in_seq = in_seq as i64;
        if self.src == Some(src) && in_seq < self.first_in {
            return None;
        }
        let jumped = self.src == Some(src) && in_seq > self.last_in + MAX_FORWARD_GAP;
        if self.src != Some(src) || jumped {
            self.anchor(in_seq, in_ts, now);
            self.src = Some(src);
        }
        self.last_in = self.last_in.max(in_seq);
        let out_seq = (in_seq + self.seq_off) as u64;
        let out_ts = in_ts.wrapping_add(self.ts_off);
        if self.last_write.is_none() {
            self.ext_ts = i64::from(out_ts);
            self.line = Some((now, self.ext_ts));
            (self.last_out_seq, self.last_out_ts) = (out_seq, out_ts);
        } else if out_seq > self.last_out_seq {
            self.ext_ts += i64::from(out_ts.wrapping_sub(self.last_out_ts) as i32);
            (self.last_out_seq, self.last_out_ts) = (out_seq, out_ts);
        }
        self.last_write = Some(now);
        Some((out_seq, out_ts))
    }

    /// How far a re-anchor moves the slot's timestamp after `gap` of silence: the gap itself, at least one
    /// packet's worth and at most [`MAX_GAP_MS`] (past 2^31 units, about 12.4 hours, it would read as
    /// backwards), and never more than [`AHEAD_MS`] ahead of the slot's wall-clock line, so a seat
    /// forcing re-anchors cannot run its slot ahead of time; then one unit, still forward.
    fn step(&self, gap: std::time::Duration, now: Instant) -> u32 {
        let gap_ms = (gap.as_millis() as u64).clamp(MIN_GAP_MS, MAX_GAP_MS);
        let step = (gap_ms * self.units_per_ms) as i64;
        let Some((origin, origin_ts)) = self.line else {
            return step as u32;
        };
        let line_now = origin_ts
            + (now.saturating_duration_since(origin).as_millis() as u64 * self.units_per_ms) as i64;
        let room = line_now + (AHEAD_MS * self.units_per_ms) as i64 - self.ext_ts;
        step.min(room).max(1) as u32
    }

    /// Starts the current source's packets on this slot at `in_seq`: the next sequence number after the
    /// slot's last, and a timestamp advanced by the wall-clock gap, so the browser sees one stream.
    fn anchor(&mut self, in_seq: i64, in_ts: u32, now: Instant) {
        self.first_in = in_seq;
        self.last_in = in_seq;
        match self.last_write {
            Some(last) => {
                let step = self.step(now.saturating_duration_since(last), now);
                self.ts_off = self.last_out_ts.wrapping_add(step).wrapping_sub(in_ts);
                self.seq_off = self.last_out_seq as i64 + 1 - in_seq;
            }
            None => {
                self.seq_off = fastrand::i64(FIRST_SEQ) - in_seq;
                self.ts_off = fastrand::u32(FIRST_TS).wrapping_sub(in_ts);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const A: Source = Source {
        seat: 2,
        n: 1,
        ssrc: 0xaaaa,
        epoch: 0,
    };
    const B: Source = Source {
        seat: 2,
        n: 2,
        ssrc: 0xbbbb,
        epoch: 0,
    };

    #[test]
    fn one_source_keeps_its_spacing() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (s0, ts0) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
        let (s1, ts1) = slot
            .rewrite(A, 501, 9_960, t0 + Duration::from_millis(20))
            .expect("in order");
        assert_eq!(s1, s0 + 1);
        assert_eq!(ts1.wrapping_sub(ts0), 960);
    }

    #[test]
    fn a_new_occupant_continues_the_slot_without_a_reset() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (s0, ts0) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
        let later = t0 + Duration::from_millis(1_000);
        let (s1, ts1) = slot.rewrite(B, 40_000, 7, later).expect("in order");
        assert_eq!(s1, s0 + 1);
        assert_eq!(ts1.wrapping_sub(ts0), 48_000);
        let (s2, _) = slot
            .rewrite(B, 40_001, 967, later + Duration::from_millis(20))
            .expect("in order");
        assert_eq!(s2, s1 + 1);
    }

    #[test]
    fn both_counters_wrap_inside_one_source_and_across_a_handover() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (mut seq, mut ts) = slot
            .rewrite(A, 65_530, u32::MAX - 959, t0)
            .expect("in order");
        for i in 1..20u64 {
            let (s, t) = slot
                .rewrite(
                    A,
                    65_530 + i,
                    (u32::MAX - 959).wrapping_add(960 * i as u32),
                    t0,
                )
                .expect("in order");
            assert_eq!(s, seq + 1);
            assert_eq!(t.wrapping_sub(ts), 960);
            (seq, ts) = (s, t);
        }
        let (s, t) = slot
            .rewrite(B, 3, u32::MAX, t0 + Duration::from_millis(20))
            .expect("in order");
        assert_eq!(s, seq + 1);
        assert_eq!(t.wrapping_sub(ts), 960);
        let (s2, _) = slot
            .rewrite(B, 4, 959, t0 + Duration::from_millis(40))
            .expect("in order");
        assert_eq!(s2, s + 1);
    }

    #[test]
    fn a_packet_reordered_across_a_handover_is_dropped_not_renumbered() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (last_a, _) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
        let (first_b, _) = slot.rewrite(B, 100, 7, t0).expect("in order");
        assert_eq!(first_b, last_a + 1);
        assert_eq!(
            slot.rewrite(B, 99, 0, t0),
            None,
            "a late packet took the previous occupant's number"
        );
        let (next_b, _) = slot.rewrite(B, 101, 967, t0).expect("in order");
        assert_eq!(next_b, first_b + 1);
    }

    #[test]
    fn a_source_jumping_far_ahead_continues_the_slot_by_one() {
        for jump in [40_000u64, 70_000] {
            let mut slot = Slot::default();
            let t0 = Instant::now();
            let (last, last_ts) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
            let later = t0 + Duration::from_secs(60);
            let ts = 9_000u32.wrapping_add((jump * 960) as u32);
            let (seq, out_ts) = slot.rewrite(A, 500 + jump, ts, later).expect("in order");
            assert_eq!(seq, last + 1, "a jump of {jump}");
            assert_eq!(
                out_ts.wrapping_sub(last_ts),
                60 * 48_000,
                "a jump of {jump}"
            );
            let (next, _) = slot
                .rewrite(A, 501 + jump, ts + 960, later)
                .expect("in order");
            assert_eq!(next, seq + 1);
        }
    }

    #[test]
    fn a_video_line_counts_its_own_clock() {
        let mut slot = Slot::video();
        let t0 = Instant::now();
        let (_, ts) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
        let later = t0 + Duration::from_millis(1_000);
        let (_, next) = slot.rewrite(B, 1, 7, later).expect("in order");
        assert_eq!(next.wrapping_sub(ts), 90_000);
    }

    #[test]
    fn plain_loss_keeps_its_gap() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (last, _) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
        let (seq, _) = slot
            .rewrite(A, 600, 9_000 + 100 * 960, t0)
            .expect("in order");
        assert_eq!(seq, last + 100);
    }

    #[test]
    fn a_handover_after_thirteen_hours_moves_time_forward_by_an_hour() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (_, last_ts) = slot.rewrite(A, 500, 9_000, t0).expect("in order");
        let later = t0 + Duration::from_secs(13 * 3600);
        let (_, ts) = slot.rewrite(B, 7, 1, later).expect("in order");
        let step = ts.wrapping_sub(last_ts);
        assert!((step as i32) > 0, "time went backwards after 13 hours");
        assert_eq!(u64::from(step), MAX_GAP_MS * SOUND_UNITS_PER_MS);
    }

    #[test]
    fn forcing_re_anchors_cannot_run_the_slot_ahead_of_the_wall_clock() {
        let mut slot = Slot::default();
        let t0 = Instant::now();
        let (_, first_ts) = slot.rewrite(A, 1, 0, t0).expect("in order");
        let mut ts = first_ts;
        for i in 1..=300u32 {
            let src = Source { ssrc: i, ..A };
            let now = t0 + Duration::from_micros(u64::from(i) * 3_333);
            ts = slot
                .rewrite(src, u64::from(i) + 1, i * 960, now)
                .expect("in order")
                .1;
        }
        let ahead = ts.wrapping_sub(first_ts) as i64 - 48_000;
        assert!(
            ahead <= (AHEAD_MS * SOUND_UNITS_PER_MS) as i64,
            "300 forced re-anchors in a second ran the slot {ahead} units ahead"
        );
        assert!(
            (ts.wrapping_sub(first_ts) as i32) > 0,
            "time went backwards"
        );
    }
}
