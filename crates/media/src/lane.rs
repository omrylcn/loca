//! One viewer's lane for the shared screen: starts at a key frame, is paced, and gives way when the viewer's path is full.
//!
//! The sound shares each viewer's path with the screen and is never queued here: when the path loses packets
//! or its delay grows, the lane is held for a while and only the sound goes on. A lane that restarts begins
//! at the next key frame, on an unbroken sequence, so the browser sees one stream and asks for nothing lost
//! on purpose.
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::slot::{Slot, Source};

/// The payload types of VP8 and of its resends in an offer with video lines. VP8 is the one codec every
/// Chromium, Firefox and Safari both sends and shows, so one stream serves every viewer as it is.
pub(crate) const VP8_PT: u8 = 96;
pub(crate) const VP8_RTX_PT: u8 = 97;

/// How fast a lane drains: 8 Mbit/s, over three times what a sharer sends, so a key frame of 100 KB takes a
/// tenth of a second and never leaves as one burst ahead of the sound.
const BYTES_PER_SEC: f64 = 1_000_000.0;
/// What a rested lane may send at once: six packets.
const BURST: f64 = 8_000.0;
/// What may wait in a lane, in bytes and in time; past either its path is full.
const MAX_QUEUED: usize = 768 * 1024;
const MAX_WAIT: Duration = Duration::from_millis(1_500);
/// How soon a lane tries again after the network had no room for it.
const CROWDED_RETRY: Duration = Duration::from_millis(5);

/// The share of a seat's packets lost from which its path counts as full. The loss the browser reports is of
/// the last second, so it is judged once a second, and only of a second with enough packets in it: on a
/// screen that stands still while nobody speaks, one lost packet can be all there was.
const LOSS_IS_FULL: f32 = 0.10;
const LOSS_EVERY: Duration = Duration::from_secs(1);
const LOSS_SAMPLE: u32 = 25;
/// How far its round trip may grow over the shortest one seen before the path counts as full: the screen
/// is filling a queue the sound waits in.
const DELAY_IS_FULL: Duration = Duration::from_millis(400);
/// Signs in a row, of loss or of delay, that hold a lane; one is enough right after a hold.
const BAD_SIGNS: u8 = 2;
const TRIAL: Duration = Duration::from_secs(3);
/// The first hold, doubled each time the path is still full after one, up to the longest; a lane that ran
/// this long without trouble starts from the first again.
const FIRST_HOLD: Duration = Duration::from_secs(5);
const LONGEST_HOLD: Duration = Duration::from_secs(60);
const RECOVERED_AFTER: Duration = Duration::from_secs(30);

/// Whether an RTP payload is the first packet of a VP8 key frame (RFC 7741): the start of partition 0,
/// whose frame header has its inverse-key-frame bit clear.
pub(crate) fn starts_key_frame(payload: &[u8]) -> bool {
    let Some(&first) = payload.first() else {
        return false;
    };
    if first & 0x17 != 0x10 {
        return false;
    }
    let mut at = 1;
    if first & 0x80 != 0 {
        let Some(&ext) = payload.get(1) else {
            return false;
        };
        at = 2;
        if ext & 0x80 != 0 {
            let long = payload.get(at).is_some_and(|id| id & 0x80 != 0);
            at += if long { 2 } else { 1 };
        }
        at += usize::from(ext & 0x40 != 0) + usize::from(ext & 0x30 != 0);
    }
    payload.get(at).is_some_and(|header| header & 1 == 0)
}

/// One packet of the shared screen.
#[derive(Clone)]
pub(crate) struct Piece {
    pub src: Source,
    pub seq: u64,
    pub ts: u32,
    pub marker: bool,
    pub payload: Arc<[u8]>,
}

/// A packet as it goes to the viewer, with the lane's own numbers.
pub(crate) struct Numbered {
    pub seq: u64,
    pub ts: u32,
    pub marker: bool,
    pub payload: Arc<[u8]>,
}

/// How the viewer's path fares while the screen runs on it.
struct Health {
    lossy: u8,
    slow: u8,
    /// The second whose loss is judged next: its start, and the packets that went to the viewer in it.
    second: Instant,
    in_second: u32,
    /// Whether anything went to the viewer since the last report: without it the round trip is an old one.
    fresh: bool,
    held_until: Option<Instant>,
    next_hold: Duration,
    /// When the last hold ended.
    resumed: Option<Instant>,
    least_rtt: Option<Duration>,
}

pub(crate) struct Lane {
    queue: VecDeque<(Instant, Piece)>,
    queued: usize,
    started: bool,
    /// Counts the lane's starts: part of the source its packets carry, so each start continues the numbers.
    run: u32,
    slot: Slot,
    tokens: f64,
    filled: Instant,
    not_before: Option<Instant>,
    health: Health,
    /// Held, and no key frame has started it since: the viewer's picture stands still because of its path.
    paused: bool,
    pub holds: u64,
}

impl Lane {
    pub(crate) fn new(now: Instant) -> Self {
        Lane {
            queue: VecDeque::new(),
            queued: 0,
            started: false,
            run: 0,
            slot: Slot::video(),
            tokens: BURST,
            filled: now,
            not_before: None,
            health: Health {
                lossy: 0,
                slow: 0,
                second: now,
                in_second: 0,
                fresh: false,
                held_until: None,
                next_hold: FIRST_HOLD,
                resumed: None,
                least_rtt: None,
            },
            paused: false,
            holds: 0,
        }
    }

    /// Whether the viewer's picture stands still because its path is full.
    pub(crate) fn paused(&self) -> bool {
        self.paused
    }

    /// Another screen begins: that the last one stood still says nothing of it, unless the path is still full.
    pub(crate) fn forget_pause(&mut self) {
        self.paused &= self.health.held_until.is_some();
    }

    /// Counts a packet of the sound that went to the viewer: its loss is told with the screen's.
    pub(crate) fn beside(&mut self) {
        self.health.in_second = self.health.in_second.saturating_add(1);
        self.health.fresh = true;
    }

    /// Whether the viewer is being sent the screen.
    pub(crate) fn running(&self) -> bool {
        self.started
    }

    /// Lets go of what waits; the next packet to go in is a key frame's first.
    pub(crate) fn restart(&mut self) {
        self.queue.clear();
        self.queued = 0;
        self.started = false;
        (self.health.lossy, self.health.slow) = (0, 0);
    }

    /// Takes one packet of the screen. True when the lane needs a key frame to go on.
    pub(crate) fn offer(&mut self, mut piece: Piece, now: Instant) -> bool {
        if self.health.held_until.is_some() {
            return false;
        }
        let late = self
            .queue
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > MAX_WAIT);
        if late || self.queued + piece.payload.len() > MAX_QUEUED {
            self.hold(now);
            return false;
        }
        if !self.started {
            if !starts_key_frame(&piece.payload) {
                return true;
            }
            self.started = true;
            self.paused = false;
            self.run = self.run.wrapping_add(1);
            (self.health.second, self.health.in_second) = (now, 0);
        }
        piece.src.epoch = self.run;
        self.queued += piece.payload.len();
        self.queue.push_back((now, piece));
        false
    }

    /// The next packet the pace lets go at `now`.
    pub(crate) fn take(&mut self, now: Instant) -> Option<Numbered> {
        let elapsed = now.saturating_duration_since(self.filled).as_secs_f64();
        self.filled = self.filled.max(now);
        self.tokens = (self.tokens + elapsed * BYTES_PER_SEC).min(BURST);
        loop {
            let len = self.queue.front()?.1.payload.len();
            if self.tokens < len as f64 {
                return None;
            }
            let (_, piece) = self.queue.pop_front()?;
            self.queued -= len;
            // A packet older than the lane's start has no number here: it is let go.
            let Some((seq, ts)) = self.slot.rewrite(piece.src, piece.seq, piece.ts, now) else {
                continue;
            };
            self.tokens -= len as f64;
            self.beside();
            return Some(Numbered {
                seq,
                ts,
                marker: piece.marker,
                payload: piece.payload,
            });
        }
    }

    /// The network has no room now: the lane waits, and the sound goes first.
    pub(crate) fn wait(&mut self, now: Instant) {
        self.not_before = Some(now + CROWDED_RETRY);
    }

    pub(crate) fn waits(&mut self, now: Instant) -> bool {
        self.not_before = self.not_before.filter(|at| *at > now);
        self.not_before.is_some()
    }

    /// When the lane next has something to do.
    pub(crate) fn next_at(&self) -> Option<Instant> {
        if let Some(until) = self.health.held_until {
            return Some(until);
        }
        let len = self.queue.front()?.1.payload.len() as f64;
        let short = (len - self.tokens).max(0.0) / BYTES_PER_SEC;
        let paced = self.filled + Duration::from_secs_f64(short);
        Some(self.not_before.map_or(paced, |at| at.max(paced)))
    }

    /// Ends a hold that ran out at `now`. True when it did: the lane needs a key frame to go on.
    pub(crate) fn resume(&mut self, now: Instant) -> bool {
        if self.health.held_until.is_none_or(|until| until > now) {
            return false;
        }
        self.health.held_until = None;
        self.health.resumed = Some(now);
        true
    }

    /// What the viewer's browser says of its path, four times a second: the share of packets lost over the
    /// last second, sound and screen together, and the round trip.
    pub(crate) fn report(&mut self, loss: Option<f32>, rtt: Option<Duration>, now: Instant) {
        if let Some(rtt) = rtt {
            let least = self.health.least_rtt.get_or_insert(rtt);
            *least = rtt.min(*least);
        }
        if !self.started {
            return;
        }
        let trial = self.ran(now).is_some_and(|ran| ran < TRIAL);
        let health = &mut self.health;
        if std::mem::take(&mut health.fresh) {
            let slow = rtt
                .zip(health.least_rtt)
                .is_some_and(|(rtt, least)| rtt > least + DELAY_IS_FULL);
            health.slow = if slow { health.slow + 1 } else { 0 };
        }
        // In a trial as soon as there are enough: what the path cannot take, the sound pays for meanwhile.
        let second = now.saturating_duration_since(health.second) >= LOSS_EVERY;
        if second || (trial && health.in_second >= LOSS_SAMPLE) {
            let enough = std::mem::take(&mut health.in_second) >= LOSS_SAMPLE;
            let lossy = enough && loss.is_some_and(|loss| loss >= LOSS_IS_FULL);
            health.second = now;
            health.lossy = if lossy { health.lossy + 1 } else { 0 };
        }
        let signs = health.slow.max(health.lossy);
        if signs == 0 {
            return;
        }
        if signs >= BAD_SIGNS || trial {
            self.hold(now);
        }
    }

    /// How long it is since the last hold ended.
    fn ran(&self, now: Instant) -> Option<Duration> {
        let resumed = self.health.resumed?;
        Some(now.saturating_duration_since(resumed))
    }

    /// The path is full: nothing of the screen goes on it for a while.
    fn hold(&mut self, now: Instant) {
        if self.ran(now).is_none_or(|ran| ran >= RECOVERED_AFTER) {
            self.health.next_hold = FIRST_HOLD;
        }
        // A little apart from viewer to viewer: behind one full link they do not all come back at once.
        let apart = 0.8 + 0.4 * fastrand::f64();
        self.health.held_until = Some(now + self.health.next_hold.mul_f64(apart));
        self.health.next_hold = (self.health.next_hold * 2).min(LONGEST_HOLD);
        self.holds += 1;
        self.paused = true;
        self.restart();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn piece(seq: u64, key: bool, len: usize) -> Piece {
        let mut payload = vec![0u8; len];
        payload[0] = 0x10;
        payload[1] = u8::from(!key);
        Piece {
            src: Source {
                seat: 1,
                n: 1,
                ssrc: 7,
                epoch: 0,
            },
            seq,
            ts: seq as u32 * 6_000,
            marker: true,
            payload: payload.into(),
        }
    }

    #[test]
    fn a_key_frame_is_told_by_its_first_packet_only() {
        assert!(starts_key_frame(&[0x10, 0x00]));
        assert!(!starts_key_frame(&[0x10, 0x01]), "a delta frame");
        assert!(!starts_key_frame(&[0x00, 0x00]), "not the frame's start");
        assert!(!starts_key_frame(&[0x11, 0x00]), "not partition 0");
        // X with a 15-bit picture id, TL0PICIDX and TID: the header is four bytes further on.
        assert!(starts_key_frame(&[0x90, 0xe0, 0x81, 0x02, 3, 4, 0x00]));
        assert!(!starts_key_frame(&[0x90, 0xe0, 0x81, 0x02, 3, 4, 0x01]));
        // X with a 7-bit picture id.
        assert!(starts_key_frame(&[0x90, 0x80, 0x01, 0x00]));
        for short in [
            &[][..],
            &[0x10],
            &[0x90],
            &[0x90, 0x80],
            &[0x90, 0x80, 0x81],
        ] {
            assert!(!starts_key_frame(short), "{short:?}");
        }
    }

    #[test]
    fn a_lane_starts_at_a_key_frame_and_says_it_needs_one() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        assert!(
            lane.offer(piece(5, false, 100), t0),
            "a delta frame started it"
        );
        assert!(lane.take(t0).is_none());
        assert!(!lane.offer(piece(6, true, 100), t0));
        assert!(!lane.offer(piece(7, false, 100), t0));
        let first = lane.take(t0).expect("the key frame");
        assert_eq!(lane.take(t0).expect("the next").seq, first.seq + 1);
    }

    #[test]
    fn a_restarted_lane_goes_on_with_the_next_number() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        lane.offer(piece(6, true, 100), t0);
        let last = lane.take(t0).expect("a packet").seq;
        lane.restart();
        assert!(lane.offer(piece(400, false, 100), t0));
        assert!(!lane.offer(piece(500, true, 100), t0));
        let next = lane.take(t0).expect("a packet").seq;
        assert_eq!(
            next,
            last + 1,
            "the browser would ask for the packets between"
        );
    }

    #[test]
    fn a_burst_leaves_at_the_lanes_pace() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        lane.offer(piece(1, true, 1_000), t0);
        for seq in 2..=100 {
            lane.offer(piece(seq, false, 1_000), t0);
        }
        let sent = |lane: &mut Lane, at| std::iter::from_fn(|| lane.take(at)).count();
        assert_eq!(sent(&mut lane, t0), 8, "the burst");
        let next = lane.next_at().expect("more waits");
        assert!(next > t0 && next <= t0 + 2 * MS, "{:?}", next - t0);
        assert_eq!(sent(&mut lane, t0 + 5 * MS), 5);
        lane.wait(t0 + 5 * MS);
        assert!(lane.waits(t0 + 6 * MS));
        assert!(lane.next_at().expect("more waits") >= t0 + 10 * MS);
        assert!(!lane.waits(t0 + 10 * MS));
    }

    #[test]
    fn a_lane_that_cannot_drain_is_held_instead_of_growing() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        lane.offer(piece(1, true, 1_000), t0);
        for seq in 2..=3_000 {
            // Held, it asks for no key frame: everyone would pay for this one path.
            assert!(!lane.offer(piece(seq, false, 1_000), t0));
            assert!(lane.queued <= MAX_QUEUED);
        }
        assert!(lane.paused() && lane.take(t0).is_none());
        let mut lane = Lane::new(t0);
        lane.offer(piece(1, true, 1_000), t0);
        lane.offer(piece(2, false, 1_000), t0 + MAX_WAIT);
        assert!(lane.running());
        lane.offer(piece(3, false, 1_000), t0 + 2 * MAX_WAIT);
        assert!(lane.paused(), "a picture seconds old was kept");
    }

    const SECOND: Duration = Duration::from_secs(1);

    /// A second in which `packets` went to the viewer and `loss` of them was lost, told as a browser tells it:
    /// in four reports, each of the last second.
    fn second(lane: &mut Lane, from: Instant, packets: u32, loss: f32) -> Instant {
        for _ in 0..packets {
            lane.beside();
        }
        for quarter in 1..=4 {
            lane.report(Some(loss), None, from + quarter * SECOND / 4);
        }
        from + SECOND
    }

    fn start(lane: &mut Lane, seq: u64, at: Instant) {
        assert!(!lane.offer(piece(seq, true, 100), at));
        assert!(lane.running() && !lane.paused());
    }

    #[test]
    fn a_full_path_holds_the_lane_longer_each_time_and_a_clean_one_forgets() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        start(&mut lane, 1, t0);
        let mut at = second(&mut lane, t0, 60, 0.3);
        assert!(lane.running(), "one bad second held it");
        at = second(&mut lane, at, 60, 0.02);
        at = second(&mut lane, at, 60, 0.3);
        assert!(lane.running(), "two bad seconds apart held it");
        at = second(&mut lane, at, 60, 0.3);
        assert!(!lane.running() && lane.paused());
        let first = lane.next_at().expect("a hold ends") - at;
        assert!(first >= FIRST_HOLD.mul_f64(0.79) && first <= FIRST_HOLD.mul_f64(1.21));
        assert!(
            !lane.offer(piece(2, false, 100), at),
            "a held lane asks for nothing"
        );
        assert!(!lane.resume(at + first - MS));
        let back = at + first;
        assert!(lane.resume(back));
        assert!(lane.paused(), "it runs again only from a key frame");
        start(&mut lane, 3, back);
        // Right after a hold one sign is enough, and the next hold is longer.
        second(&mut lane, back, 60, 0.3);
        let longer = lane.next_at().expect("a hold ends") - back;
        assert!(longer >= FIRST_HOLD.mul_f64(1.59), "{longer:?}");
        let clean = back + Duration::from_secs(15);
        assert!(lane.resume(clean));
        start(&mut lane, 4, clean);
        let later = second(&mut lane, clean + RECOVERED_AFTER, 60, 0.3);
        let later = second(&mut lane, later, 60, 0.3);
        let third = lane.next_at().expect("a hold ends") - later;
        assert!(third <= FIRST_HOLD.mul_f64(1.21), "{third:?}");
        assert_eq!(lane.holds, 3);
    }

    /// How many reports of a full path it takes to hold the lane, a moving screen's 75 packets a quarter second.
    fn reports_until_held(lane: &mut Lane, from: Instant) -> u32 {
        let mut reports = 0;
        while !lane.paused() {
            reports += 1;
            assert!(reports < 100, "never held");
            for _ in 0..75 {
                lane.beside();
            }
            lane.report(Some(0.3), None, from + reports * SECOND / 4);
        }
        reports
    }

    #[test]
    fn a_full_path_holds_the_lane_within_two_seconds_and_a_trial_at_its_first_report() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        start(&mut lane, 1, t0);
        assert!(reports_until_held(&mut lane, t0) <= 8);
        let back = lane.next_at().expect("a hold ends");
        assert!(lane.resume(back));
        start(&mut lane, 2, back);
        assert_eq!(reports_until_held(&mut lane, back), 1);
    }

    #[test]
    fn a_pause_ends_with_its_screen_unless_the_path_is_still_full() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        start(&mut lane, 1, t0);
        reports_until_held(&mut lane, t0);
        lane.forget_pause();
        assert!(lane.paused(), "the path is still full");
        assert!(lane.resume(lane.next_at().expect("a hold ends")));
        assert!(lane.paused());
        lane.forget_pause();
        assert!(!lane.paused());
    }

    #[test]
    fn a_packet_lost_on_a_still_screen_holds_nothing() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        start(&mut lane, 1, t0);
        // One picture a second and nobody speaking: a lost packet is a third of all, in second after second.
        let mut at = t0;
        for _ in 0..5 {
            at = second(&mut lane, at, 3, 0.33);
        }
        assert!(lane.running());
        // One bad second among many is told four times and counts once.
        at = second(&mut lane, at, 60, 0.0);
        at = second(&mut lane, at, 60, 0.12);
        second(&mut lane, at, 60, 0.0);
        assert!(lane.running());
        // The round trip of a packet from before is not a new sign of delay.
        lane.report(None, Some(40 * MS), at);
        lane.beside();
        for quarter in 0..8 {
            lane.report(None, Some(900 * MS), at + quarter * SECOND / 4);
        }
        assert!(lane.running(), "one late packet, told again and again");
    }

    #[test]
    fn a_growing_round_trip_holds_the_lane_before_anything_is_lost() {
        let t0 = Instant::now();
        let mut lane = Lane::new(t0);
        lane.report(None, Some(40 * MS), t0);
        lane.offer(piece(1, true, 100), t0);
        for _ in 0..4 {
            lane.beside();
            lane.report(Some(0.0), Some(300 * MS), t0);
        }
        assert!(lane.running());
        for _ in 0..2 {
            lane.beside();
            lane.report(Some(0.0), Some(600 * MS), t0);
        }
        assert!(!lane.running());
    }
}
