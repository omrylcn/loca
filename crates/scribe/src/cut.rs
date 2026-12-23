//! The endpointer: one seat's frames into utterances, ended by 500 ms of silence or cut at 15 s.
//!
//! An utterance opens on two voice frames in a row and keeps the 200 ms before them. It ends after
//! [`SILENCE_FRAMES`] without voice, keeping [`POST_FRAMES`] after the last voice frame, and counts only
//! if it held at least [`MIN_VOICE_FRAMES`] of voice. One that reaches [`CAP_FRAMES`] is cut at the
//! quietest frame of its last three seconds and goes on from there. The numbers are the rig's (500 ms
//! was the best of 300, 500 and 800 ms on six meetings).
use std::collections::VecDeque;

use crate::stream::{Frame, FRAME};

/// 500 ms of silence ends an utterance.
pub(crate) const SILENCE_FRAMES: usize = 25;
/// 15 s at most.
pub(crate) const CAP_FRAMES: usize = 750;
/// 300 ms of voice at least.
pub(crate) const MIN_VOICE_FRAMES: usize = 15;
/// Kept before the first voice frame: 200 ms.
const PRE_FRAMES: usize = 10;
/// Kept after the last voice frame: 140 ms.
const POST_FRAMES: usize = 7;
/// Where a capped utterance is cut: the quietest frame of its last three seconds.
const CUT_SEARCH_FRAMES: usize = 150;

/// One finished utterance: its voiced span in wall time and its audio, 16 kHz, 16-bit.
#[derive(Debug, Clone)]
pub(crate) struct Utterance {
    pub from_ms: u64,
    pub to_ms: u64,
    pub pcm: Vec<i16>,
}

struct Held {
    at_ms: u64,
    pcm: Vec<i16>,
    db: f32,
    voice: bool,
}

#[derive(Default)]
pub(crate) struct Cutter {
    pre: VecDeque<Held>,
    run: usize,
    open: Vec<Held>,
    quiet: usize,
}

fn to_i16(pcm: &[f32]) -> Vec<i16> {
    pcm.iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect()
}

impl Cutter {
    /// Samples held now, open utterance and lead-in together.
    pub(crate) fn held_samples(&self) -> usize {
        (self.open.len() + self.pre.len()) * FRAME
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.open.is_empty()
    }

    /// Takes one frame judged `voice`; returns an utterance when this frame ended or cut one.
    pub(crate) fn push(&mut self, frame: &Frame, db: f32, voice: bool) -> Option<Utterance> {
        let held = Held {
            at_ms: frame.at_ms,
            pcm: to_i16(&frame.pcm),
            db,
            voice,
        };
        if self.open.is_empty() {
            self.run = if voice { self.run + 1 } else { 0 };
            self.pre.push_back(held);
            if self.pre.len() > PRE_FRAMES + 2 {
                self.pre.pop_front();
            }
            if self.run >= 2 {
                self.open = self.pre.drain(..).collect();
                self.quiet = 0;
                self.run = 0;
            }
            return None;
        }
        self.quiet = if voice { 0 } else { self.quiet + 1 };
        self.open.push(held);
        if self.quiet >= SILENCE_FRAMES {
            return self.close();
        }
        if self.open.len() >= CAP_FRAMES {
            return self.cap();
        }
        None
    }

    /// Ends an open utterance as silence would, when no frame came for as long.
    pub(crate) fn close(&mut self) -> Option<Utterance> {
        let open = std::mem::take(&mut self.open);
        self.quiet = 0;
        self.run = 0;
        self.pre.clear();
        utterance(open)
    }

    /// Forgets everything held: nothing of it is sent.
    pub(crate) fn drop_all(&mut self) {
        self.open.clear();
        self.pre.clear();
        self.quiet = 0;
        self.run = 0;
    }

    fn cap(&mut self) -> Option<Utterance> {
        let start = self.open.len().saturating_sub(CUT_SEARCH_FRAMES);
        let quietest = (start..self.open.len())
            .min_by(|a, b| self.open[*a].db.total_cmp(&self.open[*b].db))
            .unwrap_or(self.open.len() - 1);
        let rest = self.open.split_off(quietest + 1);
        let head = std::mem::replace(&mut self.open, rest);
        self.quiet = self.open.iter().rev().take_while(|h| !h.voice).count();
        if self.open.iter().all(|h| !h.voice) {
            self.open.clear();
        }
        utterance(head)
    }
}

/// The utterance an open span makes: trimmed to [`POST_FRAMES`] after its last voice frame, and only if
/// it held enough voice.
fn utterance(mut open: Vec<Held>) -> Option<Utterance> {
    let first = open.iter().position(|h| h.voice)?;
    let last = open.iter().rposition(|h| h.voice)?;
    if open.iter().filter(|h| h.voice).count() < MIN_VOICE_FRAMES {
        return None;
    }
    open.truncate((last + 1 + POST_FRAMES).min(open.len()));
    let from_ms = open[first].at_ms;
    let to_ms = open[last].at_ms + 20;
    let mut pcm = Vec::with_capacity(open.len() * FRAME);
    for h in &open {
        pcm.extend_from_slice(&h.pcm);
    }
    Some(Utterance {
        from_ms,
        to_ms,
        pcm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(k: u64) -> Frame {
        Frame {
            at_ms: 10_000 + 20 * k,
            pcm: vec![0.1; FRAME],
            synthetic: false,
        }
    }

    /// Feeds `pattern` (true = voice) from frame `start`; returns the utterances it made.
    fn feed(cut: &mut Cutter, start: u64, pattern: &[bool]) -> Vec<Utterance> {
        pattern
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                cut.push(&frame(start + i as u64), if *v { -20.0 } else { -60.0 }, *v)
            })
            .collect()
    }

    fn talk(voice: usize, silence: usize) -> Vec<bool> {
        let mut p = vec![true; voice];
        p.extend(vec![false; silence]);
        p
    }

    #[test]
    fn five_hundred_ms_of_silence_ends_an_utterance_and_a_shorter_pause_does_not() {
        let mut cut = Cutter::default();
        let mut pattern = talk(50, 20);
        pattern.extend(talk(40, 30));
        let utts = feed(&mut cut, 0, &pattern);
        assert_eq!(utts.len(), 1, "a 400 ms pause joins, 600 ms ends");
        let u = &utts[0];
        assert_eq!(u.from_ms, 10_000);
        assert_eq!(u.to_ms, 10_000 + 20 * 110);
        assert_eq!(u.pcm.len(), (110 + POST_FRAMES) * FRAME);
    }

    #[test]
    fn less_than_300_ms_of_voice_is_no_utterance() {
        let mut cut = Cutter::default();
        assert!(feed(&mut cut, 0, &talk(14, 40)).is_empty());
        assert_eq!(feed(&mut cut, 100, &talk(15, 40)).len(), 1);
    }

    #[test]
    fn fifteen_seconds_of_talk_is_cut_at_its_quietest_frame_and_goes_on() {
        let mut cut = Cutter::default();
        let mut utts = Vec::new();
        for k in 0..(CAP_FRAMES as u64 + 200) {
            // Voice all along, one frame quieter than the rest 2 s before the cap.
            let db = if k == CAP_FRAMES as u64 - 100 {
                -30.0
            } else {
                -20.0
            };
            utts.extend(cut.push(&frame(k), db, true));
        }
        utts.extend(feed(&mut cut, CAP_FRAMES as u64 + 200, &talk(0, 30)));
        assert_eq!(utts.len(), 2);
        assert_eq!(utts[0].to_ms, 10_000 + 20 * (CAP_FRAMES as u64 - 99));
        assert_eq!(utts[1].from_ms, utts[0].to_ms);
        assert!(utts.iter().all(|u| u.pcm.len() <= CAP_FRAMES * FRAME));
    }

    #[test]
    fn closing_by_time_gives_what_was_said_and_dropping_gives_nothing() {
        let mut cut = Cutter::default();
        assert!(feed(&mut cut, 0, &talk(30, 0)).is_empty());
        assert!(cut.is_open());
        assert!(cut.close().is_some());
        feed(&mut cut, 100, &talk(30, 0));
        cut.drop_all();
        assert!(!cut.is_open());
        assert!(cut.close().is_none());
    }
}
