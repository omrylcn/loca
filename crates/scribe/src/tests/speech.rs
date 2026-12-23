//! Fixtures: synthetic speech (voiced syllables in words and sentences), Opus-encoded as a browser sends it.
//!
//! No recording is used: each "voice" is harmonics of a gliding pitch under a vowel-like spectral
//! shape, cut into syllables with attacks and releases, words and pauses. It is not speech a model could
//! read; it has what a voice detector, an endpointer and an echo gate judge: level, onsets and pauses.
use opus_pure::{Application, OpusEncoder, MAX_PACKET_BYTES};
use protocol::media::tap::TapPacket;
use protocol::media::CallId;

pub(crate) const RATE48: usize = 48_000;
/// One 20 ms packet at 48 kHz.
pub(crate) const FRAME48: usize = 960;

/// A track at 48 kHz built piece by piece; `at` is where the next piece goes.
pub(crate) struct Track {
    pub pcm: Vec<f32>,
    rng: fastrand::Rng,
    /// The level voiced parts are made at, as dBFS of their RMS.
    pub level_db: f32,
    /// Where each sentence was spoken: start and end, in ms from the track's start.
    pub spoken: Vec<(u64, u64)>,
}

fn ms(samples: usize) -> u64 {
    (samples * 1000 / RATE48) as u64
}

impl Track {
    pub(crate) fn new(seed: u64, level_db: f32) -> Track {
        Track {
            pcm: Vec::new(),
            rng: fastrand::Rng::with_seed(seed),
            level_db,
            spoken: Vec::new(),
        }
    }

    pub(crate) fn silence(&mut self, millis: u64) -> &mut Self {
        let n = millis as usize * RATE48 / 1000;
        self.pcm.extend(std::iter::repeat_n(0.0, n));
        self
    }

    /// Silence until the track is `millis` long.
    pub(crate) fn until(&mut self, millis: u64) -> &mut Self {
        let now = ms(self.pcm.len());
        if millis > now {
            self.silence(millis - now);
        }
        self
    }

    /// A sentence of `words` words, two to four syllables each.
    pub(crate) fn sentence(&mut self, words: usize) -> &mut Self {
        let start = ms(self.pcm.len());
        let gain = 10f32.powf(self.level_db / 20.0) * std::f32::consts::SQRT_2;
        let f0 = 110.0 + self.rng.f32() * 80.0;
        for w in 0..words {
            if w > 0 {
                let pause = 90 + self.rng.u64(0..90);
                self.silence(pause);
            }
            for s in 0..self.rng.usize(2..=4) {
                if s > 0 {
                    let dip = 20 + self.rng.u64(0..40);
                    self.silence(dip);
                }
                self.syllable(f0, gain);
            }
        }
        let end = ms(self.pcm.len());
        self.spoken.push((start, end));
        self
    }

    /// A short back-channel ("hı hı"): one or two syllables.
    pub(crate) fn backchannel(&mut self) -> &mut Self {
        let start = ms(self.pcm.len());
        let gain = 10f32.powf(self.level_db / 20.0) * std::f32::consts::SQRT_2;
        let f0 = 120.0 + self.rng.f32() * 60.0;
        self.syllable(f0, gain);
        self.silence(60);
        self.syllable(f0, gain);
        self.spoken.push((start, ms(self.pcm.len())));
        self
    }

    fn syllable(&mut self, f0: f32, gain: f32) {
        let len = (140 + self.rng.usize(0..140)) * RATE48 / 1000;
        // A vowel: two formant peaks weighting the harmonics.
        let vowels = [
            (700.0, 1200.0),
            (400.0, 2000.0),
            (300.0, 800.0),
            (500.0, 1500.0),
        ];
        let (f1, f2) = vowels[self.rng.usize(0..vowels.len())];
        let glide = 1.0 + (self.rng.f32() - 0.5) * 0.2;
        let attack = 25 * RATE48 / 1000;
        let release = 40 * RATE48 / 1000;
        let mut phase = 0f32;
        let mut norm = 0f32;
        let weights: Vec<f32> = (1..=12)
            .map(|h| {
                let f = f0 * h as f32;
                let peak = |fc: f32| 1.0 / (1.0 + ((f - fc) / 150.0).powi(2));
                let w = (peak(f1) + 0.6 * peak(f2)) / h as f32;
                norm += w * w;
                w
            })
            .collect();
        let norm = (norm / 2.0).sqrt();
        for i in 0..len {
            let t = i as f32 / len as f32;
            let pitch = f0 * (1.0 + (glide - 1.0) * t);
            phase += 2.0 * std::f32::consts::PI * pitch / RATE48 as f32;
            let env = if i < attack {
                0.5 - 0.5 * (std::f32::consts::PI * i as f32 / attack as f32).cos()
            } else if i + release > len {
                0.5 - 0.5 * (std::f32::consts::PI * (len - i) as f32 / release as f32).cos()
            } else {
                1.0
            };
            let s: f32 = weights
                .iter()
                .enumerate()
                .map(|(h, w)| w * (phase * (h + 1) as f32).sin())
                .sum();
            self.pcm.push(gain * env * s / norm);
        }
    }

    /// Adds `other` (another seat's track) at `level_db` relative and `delay_ms` later: its echo.
    pub(crate) fn add_echo(&mut self, other: &[f32], level_db: f32, delay_ms: u64) {
        let g = 10f32.powf(level_db / 20.0);
        let d = delay_ms as usize * RATE48 / 1000;
        if self.pcm.len() < other.len() + d {
            self.pcm.resize(other.len() + d, 0.0);
        }
        for (i, s) in other.iter().enumerate() {
            self.pcm[i + d] += g * s;
        }
    }

    /// Adds steady noise at `db` dBFS from start to end.
    pub(crate) fn add_noise(&mut self, db: f32) {
        let g = 10f32.powf(db / 20.0) * 3f32.sqrt();
        for s in &mut self.pcm {
            *s += g * (self.rng.f32() * 2.0 - 1.0);
        }
    }
}

/// What the path does to a seat's packets.
#[derive(Clone, Copy, Default)]
pub(crate) struct Path {
    /// A chance from 0 to 1 that a packet is lost on its own.
    pub loss: f64,
    /// A chance that a packet is held and sent after the next one.
    pub reorder: f64,
}

/// One seat's packets as a browser sends them: 20 ms Opus at 32 kb/s, VoIP, FEC on, DTX on (a DTX packet
/// is not sent, as WebRTC does). `start_ms` is the Unix time of the first packet.
pub(crate) fn packets(
    pcm: &[f32],
    call: &CallId,
    seat: u8,
    n: u32,
    start_ms: u64,
    path: Path,
    seed: u64,
) -> Vec<TapPacket> {
    let mut enc = OpusEncoder::new(RATE48 as i32, 1, Application::Voip).expect("encoder");
    enc.bitrate_bps = 32_000;
    enc.complexity = 5;
    enc.use_inband_fec = true;
    enc.use_dtx = true;
    // What a browser's encoder is told after a little loss: it spends bits on FEC.
    enc.packet_loss_perc = 10;
    let mut rng = fastrand::Rng::with_seed(seed);
    let mut out = Vec::new();
    let mut buf = vec![0u8; MAX_PACKET_BYTES];
    let mut seq = 1_000u64;
    let mut held: Option<TapPacket> = None;
    for (k, frame) in pcm.chunks(FRAME48).enumerate() {
        let mut frame = frame.to_vec();
        frame.resize(FRAME48, 0.0);
        let len = enc.encode(&frame, FRAME48, &mut buf).expect("encode");
        if len <= 2 {
            continue;
        }
        let packet = TapPacket {
            call: call.clone(),
            seat,
            n,
            seq,
            ts: 5_000 + (k * FRAME48) as u32,
            at_ms: start_ms + 20 * k as u64,
            payload: buf[..len].to_vec(),
        };
        seq += 1;
        if rng.f64() < path.loss {
            continue;
        }
        if let Some(prev) = held.take() {
            out.push(packet);
            out.push(prev);
            continue;
        }
        if rng.f64() < path.reorder {
            held = Some(packet);
            continue;
        }
        out.push(packet);
    }
    out.extend(held);
    out
}
