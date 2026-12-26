//! The control-channel client: connects to media's Unix socket, says `hello`, carries messages both ways, reconnects with back-off.
//!
//! `LOCA_MEDIA_SOCKET` names the socket; unset, or set while no media
//! process listens there, Meeting is unavailable and nothing else changes.
//! One task holds the connection (`control.rs`). Messages to media wait in
//! a bounded queue the book fills under the `audio` lock
//! (`LinkState::send`). Every `hello` is reconciled against the book
//! (`book/media.rs`): after a restart of media, of this server, or of the
//! connection alone; it also says whether media copies a call for the
//! transcript (control version 2, `tap`) and carries a shared screen
//! (version 3).
use std::collections::HashMap;
use std::path::PathBuf;

use protocol::audio::meeting::{MEETING_FEATURE, MEETING_SCREEN_FEATURE};
use protocol::audio::stage::MEETING_STAGE_FEATURE;
use protocol::audio::voice::MEETING_VOICE_FEATURE;
use protocol::audio::AudioServerFrame;
use protocol::media::{
    negotiate, speaks_screen, speaks_tap, CallId, CallSeats, FromMedia, ToMedia, MEDIA_PROTO,
};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use super::super::super::{Hub, RecoverMutex};
use super::super::AudioBook;
use super::control;
use super::eligibility::Place;
use super::types::Adopted;

/// The environment variable naming the media control socket.
pub(crate) const MEDIA_SOCKET_ENV: &str = "LOCA_MEDIA_SOCKET";
/// Messages to media that may wait; more means the connection stalled.
const QUEUE: usize = 4096;

impl Hub {
    /// Start the media link when `LOCA_MEDIA_SOCKET` names a socket: the
    /// connection task and the once-a-second meeting sweep, which must run
    /// even while no audio socket is open. Called once, inside the runtime.
    pub(crate) fn meeting_start(&self) {
        let Some(path) = std::env::var_os(MEDIA_SOCKET_ENV).filter(|path| !path.is_empty()) else {
            tracing::info!("{MEDIA_SOCKET_ENV} is not set: Meeting is unavailable");
            return;
        };
        if self.admin_token.is_empty() {
            // The keys of call ids and seats come from the root key: without
            // one they would be public, and any page could take any seat.
            tracing::warn!("Meeting is unavailable: the Building has no root key (ADMIN_TOKEN)");
            return;
        }
        {
            let mut audio = self.audio_lock();
            let now = audio.meeting.now(self.now());
            audio.meeting.link.configured = true;
            audio.meeting.link.down_since = Some(now.mono);
            audio.meeting.book.key = super::callid::CallKey::from_root(&self.admin_token);
        }
        let hub = self.clone();
        tokio::spawn(control::keep_connected(
            PathBuf::from(path),
            "media",
            "Meeting is unavailable",
            move |stream| {
                let hub = hub.clone();
                async move {
                    let why = serve(&hub, stream).await;
                    hub.media_link_down();
                    why
                }
            },
        ));
        self.scribe_start();
        let hub = self.clone();
        tokio::spawn(async move {
            // Rosters that waited go out every 250 ms; the sweep keeps its
            // own once-a-second pace.
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(
                super::sweep::ROSTER_EVERY_MS,
            ));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                hub.meeting_flush_rosters();
                hub.announce_media(&mut hub.audio_lock());
                hub.audio_sweep();
            }
        });
    }

    /// A connection said `hello`: it carries messages from now on, and the
    /// book is reconciled with what media holds.
    pub(crate) fn media_link_up(
        &self,
        hello: (u64, u32),
        calls: Vec<CallSeats>,
        tx: mpsc::Sender<ToMedia>,
        adopt: HashMap<CallId, Adopted>,
    ) {
        let (media_boot, version) = hello;
        let mut audio = self.audio_lock();
        let now = audio.meeting.now(self.now());
        let link = &mut audio.meeting.link;
        let first = !link.reconciled;
        link.heard_at = Some(now.mono);
        if link.media_boot.is_some_and(|boot| boot != media_boot) {
            tracing::warn!("the media process restarted; every meeting rebuilds its connections");
        }
        link.reconciled = true;
        link.media_boot = Some(media_boot);
        link.tx = Some(tx);
        link.down_since = None;
        // Only the first `hello` since this server started takes calls back.
        let adopt = if first { adopt } else { HashMap::new() };
        audio.meeting.book.screens = speaks_screen(version);
        let mut out = audio.meeting.book.reconcile(now, calls, &adopt);
        out.merge(
            audio
                .meeting
                .book
                .transcript_media_hello(speaks_tap(version)),
        );
        self.meeting_deliver(&mut audio, out);
        audio.meeting.view.due = true;
        self.send_meeting_summaries(&mut audio, None);
        self.announce_media(&mut audio);
    }

    /// Every audio socket hears `meeting_available` when the media link
    /// comes, or once it has stayed down [`super::AVAILABLE_SETTLE_MS`], so
    /// an open page shows or hides Meeting and a quick reconnect does not
    /// flap; also when a media process came that carries a screen where the
    /// last one did not, or the other way round. The one place the pages are
    /// told, whichever way the link went.
    pub(crate) fn announce_media(&self, audio: &mut AudioBook) {
        let now = audio.meeting.now(self.now()).mono;
        let link = &audio.meeting.link;
        let available = link.up();
        let settled = available
            || link
                .down_since
                .is_some_and(|since| now.saturating_sub(since) >= super::AVAILABLE_SETTLE_MS);
        let offered = match (available, audio.meeting.book.screens) {
            (false, _) => &[][..],
            (true, false) => &[
                MEETING_FEATURE,
                MEETING_STAGE_FEATURE,
                MEETING_VOICE_FEATURE,
            ][..],
            (true, true) => &[
                MEETING_FEATURE,
                MEETING_SCREEN_FEATURE,
                MEETING_STAGE_FEATURE,
                MEETING_VOICE_FEATURE,
            ][..],
        };
        if link.announced == offered || !settled {
            return;
        }
        audio.meeting.link.announced = offered;
        let mut out = super::types::Outcome::default();
        for socket in audio.sockets.keys() {
            let frame = AudioServerFrame::MeetingAvailable {
                available,
                features: offered.to_vec(),
            };
            out.send(*socket, frame);
        }
        self.meeting_deliver(audio, out);
    }

    /// The calls of a first `hello` this server takes back: sealed by this
    /// Building for a loca that may still hold a meeting, and not ended
    /// already (its line written before a stop that came too soon to close
    /// it). Asked without the `audio` lock, and of at most as many calls as
    /// media can hold (review S7); empty after the first `hello`. At the
    /// first `hello`, empty or not, the evictions of every other call are
    /// deleted (MEET-2).
    pub(crate) fn adoptable(&self, calls: &[CallSeats]) -> HashMap<CallId, Adopted> {
        let key = {
            let audio = self.audio_lock();
            if audio.meeting.link.reconciled {
                return HashMap::new();
            }
            audio.meeting.book.key.clone()
        };
        let rooms: Vec<String> = self.rooms.lock_or_recover().keys().cloned().collect();
        let adopted: HashMap<CallId, Adopted> = calls
            .iter()
            .filter(|call| call.call.is_valid())
            .take(protocol::media::MAX_CALLS)
            .filter_map(|call| {
                let Some(adopted) = key.open(&call.call, rooms.iter().map(String::as_str)) else {
                    tracing::warn!(
                        call = super::callid::log_name(&call.call),
                        "closing a meeting media still holds: this server cannot read its call id \
                         (the Building's root key changed since it started, or no loca of this \
                         Building matches it)"
                    );
                    return None;
                };
                // The extension switched off does not end a running meeting.
                let holds = self.meeting_place(&adopted.room) != Place::Never;
                if !holds || self.meeting_line_written(&adopted.room, adopted.started_at) {
                    return None;
                }
                let mut adopted = adopted;
                adopted.transcribed = self.transcribed_before(&adopted.room, adopted.started_at);
                match self.store.meeting_evictions(&call.call.0) {
                    Ok(evicted) => adopted.evicted = evicted.into_iter().collect(),
                    Err(error) => {
                        tracing::warn!(%error, "a meeting taken back lets nobody new in until its evictions are read");
                        adopted.evictions_unread = true;
                    }
                }
                Some((call.call.clone(), adopted))
            })
            .collect();
        let kept: Vec<&str> = adopted.keys().map(|call| call.0.as_str()).collect();
        if let Err(error) = self.store.keep_meeting_evictions_of(&kept) {
            tracing::warn!(%error, "the evictions of meetings not taken back are deleted at the next sweep");
            self.audio_lock().meeting.rows_to_clean = true;
        }
        adopted
    }

    /// The connection ended: nothing reaches media until the next `hello`.
    pub(crate) fn media_link_down(&self) {
        let mut audio = self.audio_lock();
        let now = audio.meeting.now(self.now());
        audio.meeting.link.go_down(Some(now.mono));
    }

    /// One message from media after its `hello`. A second `hello` is not
    /// one: the connection is ended and the next one starts over.
    pub(crate) fn media_message(&self, message: FromMedia) -> Result<(), String> {
        let mut audio = self.audio_lock();
        let now = audio.meeting.now(self.now());
        audio.meeting.link.heard_at = Some(now.mono);
        let out = match message {
            FromMedia::Offer { call, seat, n, sdp } => {
                audio.meeting.book.offer(now, &call, seat, n, sdp)
            }
            FromMedia::SeatState { call, seat, state } => {
                audio.meeting.book.seat_state(now, &call, seat, state)
            }
            FromMedia::ScreenPaused { call, seat, paused } => {
                audio.meeting.book.screen_paused(&call, seat, paused)
            }
            FromMedia::Hello { .. } => return Err("media said hello twice".into()),
        };
        self.meeting_deliver(&mut audio, out);
        Ok(())
    }
}

/// One connection, from `hello` to its end. Returns why it ended.
async fn serve(hub: &Hub, stream: UnixStream) -> String {
    let (read, mut write) = stream.into_split();
    let hello = ToMedia::Hello {
        proto: MEDIA_PROTO,
        server_boot: hub.epoch(),
    };
    if let Err(why) = control::write_frame(&mut write, &hello, "media").await {
        return why;
    }
    let (reader, mut frames) = control::spawn_reader::<FromMedia>(read, "media");
    let answer = match tokio::time::timeout(control::CONTROL_TIMEOUT, frames.recv()).await {
        Ok(Some(Ok(answer))) => answer,
        Ok(Some(Err(why))) => return why,
        Ok(None) => return "the reader stopped".into(),
        Err(_) => {
            reader.abort();
            return "media did not answer hello in time".into();
        }
    };
    let FromMedia::Hello {
        proto,
        media_boot,
        calls,
    } = answer
    else {
        reader.abort();
        return "media's first message was not hello".into();
    };
    let Some(version) = negotiate(proto) else {
        reader.abort();
        return format!("media speaks control version {proto}, which this server does not");
    };
    let (tx, outgoing) = mpsc::channel(QUEUE);
    let adopt = hub.adoptable(&calls);
    hub.media_link_up((media_boot, version), calls, tx, adopt);
    control::carry(reader, frames, outgoing, write, "media", |message| {
        hub.media_message(message)
    })
    .await
}
