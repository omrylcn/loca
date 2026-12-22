//! Whether a 20 ms frame is voice: its level against the seat's own noise floor, never against an absolute dBFS level.
//!
//! The floor falls at once to a quieter frame, rises slowly on frames that are not voice (the rig's rule,
//! measured on six meetings), and is never below the quietest frame of the last three seconds, so a noise
//! that starts and stays is learned even while it is taken for voice. A voice frame is more than
//! [`MARGIN_DB`] above the floor. The only fixed number is [`DIGITAL_FLOOR_DB`], below 16-bit
//! quantisation: a decoder's digital silence is not a level any microphone gives. The rig showed that a
//! fixed −48 dBFS floor deletes whole sentences of quiet human recordings; this one keeps −62 dBFS speech.
use std::collections::VecDeque;

/// How far above the noise floor a voice frame is.
pub(crate) const MARGIN_DB: f32 = 15.0;
/// The floor is never taken below this: under one 16-bit step, only digital silence.
pub(crate) const DIGITAL_FLOOR_DB: f32 = -90.0;
/// The window whose quietest frame bounds the floor from below: three seconds of frames.
const WINDOW: usize = 150;

/// The level of a frame, in dB relative to full scale.
pub(crate) fn frame_db(pcm: &[f32]) -> f32 {
    let energy: f32 = pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32;
    10.0 * (energy + 1e-10).log10()
}

pub(crate) struct Vad {
    floor: f32,
    recent: VecDeque<f32>,
}

impl Vad {
    pub(crate) fn new() -> Vad {
        Vad {
            floor: -80.0,
            recent: VecDeque::with_capacity(WINDOW),
        }
    }

    /// Judges one frame of level `db`. A made-up frame (silence filled in by scribe) is never voice and
    /// teaches the floor nothing.
    pub(crate) fn voice(&mut self, db: f32, synthetic: bool) -> bool {
        if synthetic {
            return false;
        }
        if self.recent.len() == WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(db);
        let window_min = self.recent.iter().copied().fold(f32::INFINITY, f32::min);
        let floor = self.floor.max(window_min).max(DIGITAL_FLOOR_DB);
        let voice = db > floor + MARGIN_DB;
        if !voice {
            self.floor = if db > self.floor {
                0.95 * self.floor + 0.05 * db
            } else {
                db
            };
        }
        voice
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voiced(vad: &mut Vad, levels: &[f32]) -> Vec<bool> {
        levels.iter().map(|d| vad.voice(*d, false)).collect()
    }

    #[test]
    fn speech_far_below_minus_48_dbfs_is_voice_over_a_quiet_floor() {
        let mut vad = Vad::new();
        let quiet = vec![-92.0; 50];
        voiced(&mut vad, &quiet);
        let speech = [-62.0, -60.0, -64.0, -61.0];
        assert!(voiced(&mut vad, &speech).iter().all(|v| *v));
    }

    #[test]
    fn a_noise_that_starts_and_stays_is_learned_within_the_window() {
        let mut vad = Vad::new();
        voiced(&mut vad, &[-92.0; 50]);
        let fan = voiced(&mut vad, &[-55.0; 400]);
        assert!(fan[0], "a new noise is taken for voice at first");
        assert!(
            fan[200..].iter().all(|v| !v),
            "but not for longer than the window"
        );
    }

    #[test]
    fn a_made_up_frame_is_never_voice_and_moves_no_floor() {
        let mut vad = Vad::new();
        voiced(&mut vad, &[-70.0; 50]);
        for _ in 0..100 {
            assert!(!vad.voice(-100.0, true));
        }
        assert!(
            !vad.voice(-68.0, false),
            "the floor stayed at the real noise"
        );
    }
}
