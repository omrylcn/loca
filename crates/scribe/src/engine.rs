//! Scribe's loop: one task owns every listened call, the waiting utterances and room-server's link.
//!
//! It takes tap frames, control frames, the workers' answers and a 20 ms tick one at a time. Utterances
//! wait in a queue of at most [`QUEUE_UTTERANCES`] or [`QUEUE_SECONDS`] of audio; past that the oldest
//! becomes a `gap busy`. At most two are at the endpoint. Audio held in memory, open utterances and the
//! queue together, stays under [`AUDIO_BUDGET_SAMPLES`]: past it the longest open utterance is cut early.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use protocol::media::tap::TapFrame;
use protocol::media::CallId;
use protocol::scribe::{
    negotiate, FromScribe, GapWhy, SttState, ToScribe, MAX_LISTENED_CALLS, SCRIBE_PROTO,
};
use tokio::sync::{mpsc, oneshot};

use crate::call::{FrameCounts, Listened, Spoken};
use crate::control::{Hello, Link};
use crate::cut::SILENCE_FRAMES;
use crate::status::Status;
use crate::stream::{RATE, REORDER};
use crate::stt::{clean_hotwords, Answer, Done, Job};
use crate::workers::IN_FLIGHT;
use crate::Settings;

/// Events waiting for the engine; a tap reader past this waits, and media's own queue takes the rest.
pub(crate) const EVENT_QUEUE: usize = 4096;
pub(crate) const QUEUE_UTTERANCES: usize = 8;
pub(crate) const QUEUE_SECONDS: usize = 10;
/// The longest an utterance waits for the endpoint before it is a `gap busy`.
const QUEUE_WAIT: Duration = Duration::from_secs(10);
/// About 4 MB of 16-bit audio.
pub(crate) const AUDIO_BUDGET_SAMPLES: usize = 2 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(20);
/// How long a busy answer or a failure colours the engine's state.
const STATE_MEMORY: Duration = Duration::from_secs(30);
/// A tap outage shorter than this is not reported.
const SHORTEST_MEDIA_GAP_MS: u64 = 1000;

pub(crate) enum Event {
    Hello(Hello),
    Control { link: u64, msg: ToScribe },
    ControlGone { link: u64, why: String },
    TapUp { media_boot: u64 },
    Tap(TapFrame),
    TapDown,
    Done(Done),
    Health(bool),
    Status(oneshot::Sender<Status>),
}

/// Where an utterance came from, kept beside it while it waits and while it is at the endpoint.
struct Origin {
    call: CallId,
    generation: u64,
    seat: u8,
    n: u32,
    from_ms: u64,
    to_ms: u64,
}

struct Waiting {
    origin: Origin,
    pcm: Vec<i16>,
    queued: Instant,
}

#[derive(Default)]
struct Counts {
    packets: u64,
    unlistened: u64,
    utterances: u64,
    said: u64,
    empty: u64,
    gaps_busy: u64,
    gaps_down: u64,
    gaps_refused: u64,
    gaps_media: u64,
    dropped: u64,
    budget_cuts: u64,
    frames: FrameCounts,
    gone_streams: crate::stream::StreamCounts,
}

pub(crate) struct Engine {
    calls: BTreeMap<CallId, Listened>,
    next_generation: u64,
    queue: VecDeque<Waiting>,
    in_flight: BTreeMap<u64, Origin>,
    next_job: u64,
    jobs: std::sync::mpsc::Sender<Job>,
    link: Option<Link>,
    tap_up: bool,
    tap_down_since: Option<u64>,
    media_boot: Option<u64>,
    healthy: Option<bool>,
    busy_at: Option<Instant>,
    down_at: Option<Instant>,
    told: Option<SttState>,
    counts: Counts,
    lang: String,
    model: String,
    scribe_boot: u64,
    started: Instant,
}

/// Unix milliseconds now.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Engine {
    pub(crate) fn new(settings: &Settings, jobs: std::sync::mpsc::Sender<Job>) -> Engine {
        Engine {
            calls: BTreeMap::new(),
            next_generation: 1,
            queue: VecDeque::new(),
            in_flight: BTreeMap::new(),
            next_job: 1,
            jobs,
            link: None,
            tap_up: false,
            tap_down_since: Some(now_ms()),
            media_boot: None,
            healthy: None,
            busy_at: None,
            down_at: None,
            told: None,
            counts: Counts::default(),
            lang: settings.lang.clone(),
            model: settings.endpoint.model.clone(),
            scribe_boot: fastrand::u64(..),
            started: Instant::now(),
        }
    }

    pub(crate) async fn run(
        mut self,
        mut events: mpsc::Receiver<Event>,
        shutdown: impl std::future::Future<Output = ()>,
    ) {
        tokio::pin!(shutdown);
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = &mut shutdown => return,
                event = events.recv() => match event {
                    Some(event) => self.event(event),
                    None => return,
                },
                _ = tick.tick() => self.tick(),
            }
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Hello(hello) => self.hello(hello),
            Event::Control { link, msg } => {
                if self.link.as_ref().is_some_and(|l| l.id == link) {
                    self.command(msg);
                }
            }
            Event::ControlGone { link, why } => {
                if self.link.as_ref().is_some_and(|l| l.id == link) {
                    eprintln!("loca-scribe: control: room-server disconnected: {why}");
                    self.lose_link();
                }
            }
            Event::TapUp { media_boot } => self.tap_came(media_boot),
            Event::Tap(frame) => self.tap_frame(frame),
            Event::TapDown => self.tap_went(),
            Event::Done(done) => self.done(done),
            Event::Health(up) => {
                self.healthy = Some(up);
                self.tell_state();
            }
            Event::Status(reply) => {
                // The status reader may have hung up; it asked for nothing else.
                let _gone = reply.send(self.status());
            }
        }
    }

    fn hello(&mut self, hello: Hello) {
        if self.link.is_some() {
            eprintln!("loca-scribe: control: a second room-server refused");
            let _closed = hello.accepted.send(false);
            return;
        }
        let reply = FromScribe::Hello {
            proto: SCRIBE_PROTO,
            scribe_boot: self.scribe_boot,
            calls: self.calls.keys().cloned().collect(),
            engine: self.model.clone(),
        };
        let told = hello.writer.try_send(reply).is_ok();
        let (proto, boot) = (hello.proto, hello.boot);
        if negotiate(proto).is_none() {
            eprintln!(
                "loca-scribe: control: version {proto} is not spoken here (up to {SCRIBE_PROTO})"
            );
            let _closed = hello.accepted.send(false);
            return;
        }
        let kept = if told { Link::keep(hello) } else { None };
        let Some(link) = kept else {
            return eprintln!("loca-scribe: control: room-server left during the handshake");
        };
        eprintln!("loca-scribe: control: room-server connected (boot {boot}, version {proto})");
        self.link = Some(link);
        self.told = None;
        self.tell_state();
    }

    /// Room-server is gone: nobody hears what scribe would say, so every call stops now.
    fn lose_link(&mut self) {
        self.link = None;
        let calls: Vec<CallId> = self.calls.keys().cloned().collect();
        for call in calls {
            self.stop(&call);
        }
    }

    fn send(&mut self, msg: FromScribe) {
        let Some(link) = &self.link else { return };
        if let Err(e) = link.writer.try_send(msg) {
            eprintln!("loca-scribe: control: room-server is not reading ({e}); disconnecting it");
            self.lose_link();
        }
    }

    /// One message from room-server, applied, then confirmed when room-server numbered it (version 2).
    fn command(&mut self, msg: ToScribe) {
        let asked = msg.asked().map(|(call, ask)| (call.clone(), ask));
        self.apply(msg);
        if let Some((call, ask)) = asked.filter(|(call, _)| call.is_valid()) {
            self.confirm(call, ask);
        }
    }

    /// Tells room-server what this engine holds for `call` now that its `ask` is applied: the seats left
    /// out of a call listened to (nothing of theirs is held, queued or sent from here on, and an answer
    /// of theirs still at the endpoint is dropped), or that the call is not listened to.
    fn confirm(&mut self, call: CallId, ask: u64) {
        let msg = match self.calls.get(&call) {
            Some(listened) => FromScribe::Listening {
                call,
                ask,
                out: listened.out.iter().copied().collect(),
            },
            None => FromScribe::Stopped { call, ask },
        };
        self.send(msg);
    }

    fn apply(&mut self, msg: ToScribe) {
        if let Err(why) = msg.check() {
            // Fail closed: a `listen` that cannot be applied may have carried a seat to leave out.
            // Its call stops rather than go on transcribing that seat; the next valid `listen`
            // starts it again.
            if let ToScribe::Listen { call, .. } = &msg {
                if call.is_valid() && self.calls.contains_key(call) {
                    eprintln!("loca-scribe: control: a listen refused ({why}); call {call} stops");
                    return self.stop(call);
                }
            }
            return eprintln!("loca-scribe: control: a message ignored: {why}");
        }
        match msg {
            ToScribe::Hello { .. } => {
                eprintln!("loca-scribe: control: a second hello on one connection is ignored")
            }
            ToScribe::Listen {
                call,
                out,
                hotwords,
                lang,
                ..
            } => self.listen(call, out.into_iter().collect(), &hotwords, lang),
            ToScribe::Stop { call, .. } => self.stop(&call),
        }
    }

    fn listen(
        &mut self,
        call: CallId,
        out: BTreeSet<u8>,
        hotwords: &[String],
        lang: Option<String>,
    ) {
        if !self.calls.contains_key(&call) {
            if self.calls.len() >= MAX_LISTENED_CALLS {
                return eprintln!("loca-scribe: listen to call {call} refused: {MAX_LISTENED_CALLS} calls are listened to");
            }
            let generation = self.next_generation;
            self.next_generation += 1;
            let listened = Listened::new(generation, self.lang.clone(), now_ms());
            self.calls.insert(call.clone(), listened);
            eprintln!("loca-scribe: call {call} listened to");
        }
        let default_lang = self.lang.clone();
        let Some(listened) = self.calls.get_mut(&call) else {
            return;
        };
        listened.leave_out(out.clone());
        listened.hotwords = clean_hotwords(hotwords);
        listened.lang = lang.unwrap_or(default_lang);
        // Nothing of a left-out seat waits for the endpoint either.
        let before = self.queue.len();
        self.queue
            .retain(|w| !(w.origin.call == call && out.contains(&w.origin.seat)));
        self.counts.dropped += (before - self.queue.len()) as u64;
    }

    fn stop(&mut self, call: &CallId) {
        if let Some(listened) = self.calls.remove(call) {
            let counts = listened.stream_counts();
            add_stream_counts(&mut self.counts.gone_streams, &counts);
            eprintln!("loca-scribe: call {call} no longer listened to");
        }
        let before = self.queue.len();
        self.queue.retain(|w| &w.origin.call != call);
        self.counts.dropped += (before - self.queue.len()) as u64;
    }

    fn tap_came(&mut self, media_boot: u64) {
        self.tap_up = true;
        if self.media_boot.is_some_and(|b| b != media_boot) {
            // Media started over: every seat's numbers did too.
            self.finish_everything();
        }
        self.media_boot = Some(media_boot);
        let now = now_ms();
        if let Some(down) = self.tap_down_since.take() {
            let gaps: Vec<(CallId, u64)> = self
                .calls
                .iter()
                .map(|(c, l)| (c.clone(), down.max(l.since_ms)))
                .filter(|(_, from)| now.saturating_sub(*from) >= SHORTEST_MEDIA_GAP_MS)
                .collect();
            for (call, from_ms) in gaps {
                self.counts.gaps_media += 1;
                self.send(FromScribe::Gap {
                    call,
                    seat: None,
                    n: None,
                    from_ms,
                    to_ms: now,
                    why: GapWhy::Media,
                });
            }
        }
    }

    fn tap_went(&mut self) {
        self.tap_up = false;
        self.tap_down_since = Some(now_ms());
        self.finish_everything();
    }

    fn finish_everything(&mut self) {
        let mut spoken = Vec::new();
        for (call, listened) in &mut self.calls {
            let mut mine = Vec::new();
            listened.finish_all(&mut self.counts.frames, &mut mine);
            spoken.extend(
                mine.into_iter()
                    .map(|s| (call.clone(), listened.generation, s)),
            );
        }
        self.enqueue_all(spoken);
    }

    fn tap_frame(&mut self, frame: TapFrame) {
        let now = Instant::now();
        let mut spoken = Vec::new();
        match frame {
            TapFrame::Hello { .. } => {}
            TapFrame::Packet(packet) => {
                self.counts.packets += 1;
                let Some(listened) = self.calls.get_mut(&packet.call) else {
                    self.counts.unlistened += 1;
                    return;
                };
                let call = packet.call.clone();
                let mut mine = Vec::new();
                let seat = listened.seat_for(
                    packet.seat,
                    packet.n,
                    now,
                    &mut self.counts.frames,
                    &mut mine,
                );
                seat.stream.push(packet, now);
                let generation = listened.generation;
                spoken.extend(mine.into_iter().map(|s| (call.clone(), generation, s)));
            }
            TapFrame::Gone { call, seat } => {
                if let Some(listened) = self.calls.get_mut(&call) {
                    let mut mine = Vec::new();
                    listened.finish_seat(seat, &mut self.counts.frames, &mut mine);
                    let generation = listened.generation;
                    spoken.extend(mine.into_iter().map(|s| (call.clone(), generation, s)));
                }
            }
            TapFrame::Closed { call } => {
                if let Some(listened) = self.calls.get_mut(&call) {
                    let mut mine = Vec::new();
                    listened.finish_all(&mut self.counts.frames, &mut mine);
                    let generation = listened.generation;
                    spoken.extend(mine.into_iter().map(|s| (call.clone(), generation, s)));
                }
            }
        }
        self.enqueue_all(spoken);
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let idle = TICK * SILENCE_FRAMES as u32 + REORDER;
        let mut spoken = Vec::new();
        for (call, listened) in &mut self.calls {
            let mut mine = Vec::new();
            listened.step(now, idle, &mut self.counts.frames, &mut mine);
            spoken.extend(
                mine.into_iter()
                    .map(|s| (call.clone(), listened.generation, s)),
            );
        }
        self.enqueue_all(spoken);
        self.keep_budget();
        self.age_queue(now);
        self.tell_state();
    }

    /// Cuts the longest open utterance while audio held is over its bound.
    fn keep_budget(&mut self) {
        loop {
            let held: usize = self
                .calls
                .values()
                .map(Listened::held_samples)
                .sum::<usize>()
                + self.queue.iter().map(|w| w.pcm.len()).sum::<usize>();
            if held <= AUDIO_BUDGET_SAMPLES {
                return;
            }
            let longest = self
                .calls
                .iter()
                .flat_map(|(c, l)| {
                    l.seats
                        .iter()
                        .map(move |(s, seat)| (c, *s, seat.cutter.held_samples()))
                })
                .max_by_key(|(_, _, held)| *held)
                .map(|(c, s, _)| (c.clone(), s));
            let Some((call, seat)) = longest else { return };
            if self
                .calls
                .get(&call)
                .and_then(|l| l.seats.get(&seat))
                .map_or(0, |s| s.cutter.held_samples())
                == 0
            {
                return;
            }
            let Some(listened) = self.calls.get_mut(&call) else {
                return;
            };
            let generation = listened.generation;
            let Some(s) = listened.seats.get_mut(&seat) else {
                return;
            };
            let n = s.stream.n;
            self.counts.budget_cuts += 1;
            match s.cutter.close() {
                Some(utterance) => self.enqueue(call, generation, Spoken { seat, n, utterance }),
                None => s.cutter.drop_all(),
            }
        }
    }

    fn age_queue(&mut self, now: Instant) {
        while self
            .queue
            .front()
            .is_some_and(|w| now.saturating_duration_since(w.queued) >= QUEUE_WAIT)
        {
            if let Some(w) = self.queue.pop_front() {
                self.gap(w.origin, GapWhy::Busy);
            }
        }
    }

    fn enqueue_all(&mut self, spoken: Vec<(CallId, u64, Spoken)>) {
        for (call, generation, s) in spoken {
            self.enqueue(call, generation, s);
        }
    }

    /// Puts one utterance in the queue, making room by turning the oldest into gaps, then hands work to
    /// free workers.
    fn enqueue(&mut self, call: CallId, generation: u64, spoken: Spoken) {
        let Some(listened) = self.calls.get(&call) else {
            self.counts.dropped += 1;
            return;
        };
        if listened.generation != generation || listened.out.contains(&spoken.seat) {
            self.counts.dropped += 1;
            return;
        }
        self.counts.utterances += 1;
        let samples = spoken.utterance.pcm.len();
        let limit = QUEUE_SECONDS * RATE;
        while self.queue.len() >= QUEUE_UTTERANCES
            || (!self.queue.is_empty()
                && self.queue.iter().map(|w| w.pcm.len()).sum::<usize>() + samples > limit)
        {
            let Some(oldest) = self.queue.pop_front() else {
                break;
            };
            self.busy_at = Some(Instant::now());
            self.gap(oldest.origin, GapWhy::Busy);
        }
        self.queue.push_back(Waiting {
            origin: Origin {
                call,
                generation,
                seat: spoken.seat,
                n: spoken.n,
                from_ms: spoken.utterance.from_ms,
                to_ms: spoken.utterance.to_ms,
            },
            pcm: spoken.utterance.pcm,
            queued: Instant::now(),
        });
        self.dispatch();
    }

    fn dispatch(&mut self) {
        while self.in_flight.len() < IN_FLIGHT {
            let Some(waiting) = self.queue.pop_front() else {
                return;
            };
            let Some(listened) = self
                .calls
                .get(&waiting.origin.call)
                .filter(|l| l.generation == waiting.origin.generation)
            else {
                self.counts.dropped += 1;
                continue;
            };
            let id = self.next_job;
            self.next_job += 1;
            let job = Job {
                id,
                pcm: waiting.pcm,
                hotwords: listened.hotwords.clone(),
                lang: listened.lang.clone(),
            };
            if self.jobs.send(job).is_err() {
                eprintln!("loca-scribe: no speech-to-text worker runs");
                self.down_at = Some(Instant::now());
                self.gap(waiting.origin, GapWhy::Down);
                continue;
            }
            self.in_flight.insert(id, waiting.origin);
        }
    }

    fn done(&mut self, done: Done) {
        let Some(origin) = self.in_flight.remove(&done.id) else {
            return;
        };
        let now = Instant::now();
        if done.busy {
            self.busy_at = Some(now);
        }
        if done.down {
            self.down_at = Some(now);
        }
        let current = self
            .calls
            .get_mut(&origin.call)
            .filter(|l| l.generation == origin.generation);
        match current {
            None => self.counts.dropped += 1,
            Some(listened) if listened.out.contains(&origin.seat) => self.counts.dropped += 1,
            Some(listened) => {
                if done.hotwords_refused && !listened.hotwords.is_empty() {
                    eprintln!("loca-scribe: the endpoint refused call {}'s names; they are no longer sent", origin.call);
                    listened.hotwords.clear();
                }
                match done.answer {
                    Answer::Text(text) => {
                        self.counts.said += 1;
                        self.send(FromScribe::Said {
                            call: origin.call,
                            seat: origin.seat,
                            n: origin.n,
                            from_ms: origin.from_ms,
                            to_ms: origin.to_ms,
                            text,
                        });
                    }
                    Answer::Nothing => self.counts.empty += 1,
                    Answer::Gap(why) => self.gap(origin, why),
                }
            }
        }
        self.dispatch();
        self.tell_state();
    }

    fn gap(&mut self, origin: Origin, why: GapWhy) {
        match why {
            GapWhy::Busy => self.counts.gaps_busy += 1,
            GapWhy::Down => self.counts.gaps_down += 1,
            GapWhy::Refused => self.counts.gaps_refused += 1,
            GapWhy::Media => self.counts.gaps_media += 1,
        }
        self.send(FromScribe::Gap {
            call: origin.call,
            seat: Some(origin.seat),
            n: Some(origin.n),
            from_ms: origin.from_ms,
            to_ms: origin.to_ms,
            why,
        });
    }

    fn state(&self) -> SttState {
        let recent = |at: Option<Instant>| at.is_some_and(|t| t.elapsed() < STATE_MEMORY);
        if self.healthy != Some(true) || recent(self.down_at) {
            SttState::Down
        } else if recent(self.busy_at) {
            SttState::Busy
        } else {
            SttState::Up
        }
    }

    /// Tells room-server the engine's state when it changed.
    fn tell_state(&mut self) {
        let state = self.state();
        if self.link.is_some() && self.told != Some(state) {
            self.told = Some(state);
            self.send(FromScribe::Stt { state });
        }
    }

    fn status(&self) -> Status {
        let mut streams = self.counts.gone_streams;
        for l in self.calls.values() {
            add_stream_counts(&mut streams, &l.stream_counts());
        }
        let held: usize = self
            .calls
            .values()
            .map(Listened::held_samples)
            .sum::<usize>()
            + self.queue.iter().map(|w| w.pcm.len()).sum::<usize>();
        Status {
            uptime_secs: self.started.elapsed().as_secs(),
            controller: self.link.is_some(),
            tap: self.tap_up,
            stt: match self.state() {
                SttState::Up => "up",
                SttState::Busy => "busy",
                SttState::Down => "down",
            }
            .into(),
            calls: self.calls.len(),
            seats: self.calls.values().map(|l| l.seats.len()).sum(),
            packets: self.counts.packets,
            unlistened_packets: self.counts.unlistened,
            late_packets: streams.late,
            fec_frames: streams.fec,
            concealed_frames: streams.concealed,
            silence_fills: streams.silenced,
            decode_errors: streams.decode_errors,
            echo_frames: self.counts.frames.echo,
            utterances: self.counts.utterances,
            said: self.counts.said,
            empty: self.counts.empty,
            gaps_busy: self.counts.gaps_busy,
            gaps_down: self.counts.gaps_down,
            gaps_refused: self.counts.gaps_refused,
            gaps_media: self.counts.gaps_media,
            dropped: self.counts.dropped,
            queued: self.queue.len(),
            in_flight: self.in_flight.len(),
            audio_bytes: held * 2,
            budget_cuts: self.counts.budget_cuts,
        }
    }
}

fn add_stream_counts(total: &mut crate::stream::StreamCounts, c: &crate::stream::StreamCounts) {
    total.late += c.late;
    total.fec += c.fec;
    total.concealed += c.concealed;
    total.silenced += c.silenced;
    total.decode_errors += c.decode_errors;
}
