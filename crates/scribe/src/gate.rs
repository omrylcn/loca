//! The echo gate across a call's seats: a seat's frame is not voice while another seat was much louder just before.
//!
//! A participant without headphones whose echo cancellation fails sends the others' words back on their
//! own seat, under their own name. The rig measured 697 such lines in six meetings at −30 dB echo, and
//! none with this gate: a frame of a seat is ignored when any other seat of the call, a left-out one
//! included, was more than [`MARGIN_DB`] louder within the last [`WINDOW_MS`]. Its cost there was 2–3 of
//! 21 quiet back-channels under a loud speaker.
use std::collections::{BTreeMap, VecDeque};

pub(crate) const MARGIN_DB: f32 = 10.0;
pub(crate) const WINDOW_MS: u64 = 200;

#[derive(Default)]
pub(crate) struct Gate {
    /// Each seat's recent frames: start time and level.
    recent: BTreeMap<u8, VecDeque<(u64, f32)>>,
}

impl Gate {
    /// Whether `seat`'s frame at `at_ms` of level `db` is another seat's echo; the frame is then kept for
    /// judging the others.
    pub(crate) fn echo(&mut self, seat: u8, at_ms: u64, db: f32) -> bool {
        let from = at_ms.saturating_sub(WINDOW_MS);
        let louder = self
            .recent
            .iter()
            .filter(|(s, _)| **s != seat)
            .flat_map(|(_, frames)| frames.iter())
            .any(|(t, d)| *t >= from && *t <= at_ms && *d > db + MARGIN_DB);
        let mine = self.recent.entry(seat).or_default();
        mine.push_back((at_ms, db));
        while mine
            .front()
            .is_some_and(|(t, _)| *t + 2 * WINDOW_MS < at_ms)
        {
            mine.pop_front();
        }
        louder
    }

    pub(crate) fn forget(&mut self, seat: u8) {
        self.recent.remove(&seat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_under_a_much_louder_seat_is_echo_and_an_equal_one_is_not() {
        let mut gate = Gate::default();
        for k in 0..10u64 {
            assert!(!gate.echo(1, 1_000 + 20 * k, -20.0));
        }
        assert!(
            gate.echo(2, 1_150, -45.0),
            "25 dB under seat 1, 150 ms later"
        );
        assert!(
            !gate.echo(3, 1_150, -24.0),
            "a back-channel near seat 1's level"
        );
        assert!(
            !gate.echo(2, 1_600, -45.0),
            "seat 1 quiet for longer than the window"
        );
    }
}
