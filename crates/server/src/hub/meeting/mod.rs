//! Meeting: a loca's group voice call, at most twelve people, audio carried by the media process.
//!
//! The server keeps who sits in each meeting ([`book`]) under the `audio`
//! lock, beside the Birebir calls, so one person's one call is decided in
//! one place; it stores nothing about a meeting but its end line
//! ([`line`]). Signalling rides the personal audio channel ([`channel`]);
//! the media process is reached over its control socket ([`link`]) and is
//! reconciled with after either side restarts (`book/media.rs`). Who may be
//! in one is [`eligibility`]; the once-a-second re-check and the `meetings`
//! summaries are [`sweep`].
use std::collections::HashMap;
use std::time::{Duration, Instant};

use protocol::audio::AudioClientFrame;
use protocol::media::ToMedia;
use tokio::sync::mpsc;

use super::super::Hub;

pub(crate) mod agents;
pub(crate) mod ask;
pub(crate) mod book;
mod callee;
mod callid;
mod calls;
mod channel;
mod control;
mod echo;
pub(crate) mod eligibility;
mod line;
mod link;
mod mark;
pub(crate) mod named;
pub(crate) mod ring;
pub(crate) mod scribe;
pub(crate) mod stage;
mod sweep;
#[cfg(test)]
mod tests;
mod transcript;
pub(crate) mod types;
mod voice;

pub(in crate::hub) use channel::meeting_delivery;
use types::{Now, SocketId};

/// Frames one socket may send in ten seconds, and while it holds a seat
/// and for ten seconds after.
pub(crate) const FRAMES: usize = 160;
pub(crate) const FRAMES_SEATED: usize = 300;
/// How long the media link stays down before the pages hear that Meeting
/// went: a reconnect within it is not announced twice.
pub(crate) const AVAILABLE_SETTLE_MS: u64 = 2_000;
const SEATED_TAIL_MS: u64 = 10_000;

/// The media link as the book sees it.
#[derive(Default)]
pub(crate) struct LinkState {
    /// `LOCA_MEDIA_SOCKET` names a control socket.
    pub(crate) configured: bool,
    /// Where messages to media go, while a connection has said `hello`.
    pub(crate) tx: Option<mpsc::Sender<ToMedia>>,
    /// The last `media_boot` seen.
    pub(crate) media_boot: Option<u64>,
    /// Since when (monotonic) no connection has said `hello`.
    pub(crate) down_since: Option<u64>,
    /// A `hello` has been taken since this server started: later calls in
    /// media that this book does not hold are closed, never taken back.
    pub(crate) reconciled: bool,
    /// The features the audio sockets were last told (`meeting_available`).
    pub(crate) announced: &'static [&'static str],
    /// When (monotonic) media last said anything.
    pub(crate) heard_at: Option<u64>,
}

impl LinkState {
    pub(crate) fn up(&self) -> bool {
        self.tx.is_some()
    }

    /// Queue one message for media. A queue that is full means the
    /// connection stalled: it is let go, and the next one reconciles.
    pub(crate) fn send(&mut self, message: ToMedia) {
        let Some(tx) = &self.tx else {
            return;
        };
        if let Err(error) = tx.try_send(message) {
            tracing::warn!(%error, "the media control queue refused a message; reconnecting");
            self.go_down(None);
        }
    }

    /// The one way the link goes down: nothing more reaches media until the
    /// next `hello`. The pages are told by `Hub::announce_media`, once the
    /// link has stayed down [`AVAILABLE_SETTLE_MS`].
    pub(crate) fn go_down(&mut self, mono: Option<u64>) {
        self.tx = None;
        if let Some(mono) = mono {
            self.down_since.get_or_insert(mono);
        }
    }
}

// Deliberately not Debug: it holds a session, a bearer.
pub(crate) struct SeatAccess {
    pub(crate) room: String,
    pub(crate) conn: String,
    pub(crate) token: String,
    pub(crate) expires_at: u64,
}

/// The meetings and what is kept beside them, all under the `audio` lock.
pub(crate) struct Meetings {
    pub(crate) book: book::Book,
    /// Where the book's monotonic milliseconds count from.
    origin: Instant,
    /// Added to the monotonic clock by tests that let time pass.
    #[cfg(test)]
    pub(crate) skew: u64,
    /// Run by `audio_sweep` before it judges: a test holds a judge there.
    #[cfg(test)]
    pub(crate) judge_hook: Option<crate::hub::TestHook>,
    /// Run between a frame's reads and the lock: a test changes memory there.
    #[cfg(test)]
    pub(crate) ask_hook: Option<crate::hub::TestHook>,
    pub(crate) link: LinkState,
    /// The transcriber's link (`scribe.rs`).
    pub(crate) scribe: scribe::ScribeLink,
    /// The session each seat is judged by, by principal. Gone with the seat.
    pub(crate) access: HashMap<String, SeatAccess>,
    /// When (monotonic) each actor last acted on each target, per action.
    pub(crate) acts: HashMap<(String, String, &'static str), u64>,
    /// The sockets whose queue was full when the stage changed (`stage.rs`).
    pub(crate) stage_missed: std::collections::BTreeSet<(SocketId, String)>,
    /// The agents' voice: who listens, and what was missed (`voice.rs`).
    voice: voice::VoiceSide,
    /// Until when (monotonic) each socket keeps the seated frame allowance.
    pub(crate) seated_until: HashMap<SocketId, u64>,
    pub(crate) view: sweep::View,
    /// The calls into meetings that ring, or were just accepted.
    pub(crate) rings: ring::Rings,
    /// A sweep's judge runs without the lock: until it is applied no other
    /// starts, so a slow store holds one runtime thread, not one a second,
    /// and no older verdict lands after a newer one (review 2, S5).
    pub(crate) judging: bool,
    /// The first `hello`'s clean-up of the eviction rows of calls not
    /// taken back failed: the sweep tries it again until it succeeds.
    pub(crate) rows_to_clean: bool,
}

impl Default for Meetings {
    fn default() -> Self {
        Self {
            book: book::Book::default(),
            origin: Instant::now(),
            #[cfg(test)]
            skew: 0,
            #[cfg(test)]
            judge_hook: None,
            #[cfg(test)]
            ask_hook: None,
            judging: false,
            rows_to_clean: false,
            link: LinkState::default(),
            scribe: scribe::ScribeLink::default(),
            access: HashMap::new(),
            acts: HashMap::new(),
            stage_missed: Default::default(),
            voice: Default::default(),
            seated_until: HashMap::new(),
            view: sweep::View::default(),
            rings: ring::Rings::default(),
        }
    }
}

impl Meetings {
    /// The moment of a change: monotonic from `origin`, and `wall` as the
    /// hub's clock gives it.
    pub(crate) fn now(&self, wall: u64) -> Now {
        let mono = u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX);
        #[cfg(test)]
        let mono = mono + self.skew;
        Now { mono, wall }
    }

    /// The person holds a seat in some meeting.
    pub(crate) fn holds(&self, principal: &str) -> bool {
        self.book.room_of(principal).is_some()
    }

    /// How many frames this socket may send in ten seconds: the one
    /// decision, made once per frame.
    pub(crate) fn frame_limit(&mut self, socket: SocketId, mono: u64) -> usize {
        if self.book.socket_room(socket).is_some() {
            self.seated_until.insert(socket, mono + SEATED_TAIL_MS);
            return FRAMES_SEATED;
        }
        match self.seated_until.get(&socket) {
            Some(until) if *until > mono => FRAMES_SEATED,
            Some(_) => {
                self.seated_until.remove(&socket);
                FRAMES
            }
            None => FRAMES,
        }
    }
}

impl Hub {
    /// What `ready.features` offers: what the open pages were last told
    /// with `meeting_available`, also while a change is not yet announced,
    /// so a page opened then hears the next announcement like the others.
    pub(crate) fn audio_features(&self) -> Vec<&'static str> {
        self.audio_lock().meeting.link.announced.to_vec()
    }

    /// One text frame from a socket: counted against the socket's limit
    /// ([`FRAMES`], or [`FRAMES_SEATED`] while it holds a seat), then read.
    /// `false`: it was past the limit, and the socket is let go.
    pub(crate) fn audio_text(&self, socket: SocketId, text: &str) -> bool {
        {
            let mut audio = self.audio_lock();
            let mono = audio.meeting.now(0).mono;
            let limit = audio.meeting.frame_limit(socket, mono);
            let Some(endpoint) = audio.sockets.get_mut(&socket) else {
                return true;
            };
            let now = Instant::now();
            endpoint
                .frames
                .retain(|at| now.duration_since(*at) < Duration::from_secs(10));
            if endpoint.frames.len() >= limit {
                audio.disconnect(self, socket, "rate_limited");
                return false;
            }
            endpoint.frames.push_back(now);
        }
        match serde_json::from_str::<AudioClientFrame>(text) {
            Ok(frame) => self.audio_frame(socket, frame),
            Err(_) => self.audio_invalid(socket),
        }
        true
    }
}
