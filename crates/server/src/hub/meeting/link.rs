//! The control-channel client: connects to media's Unix socket, says `hello`, carries messages both ways, reconnects with back-off.
//!
//! `LOCA_MEDIA_SOCKET` names the socket; unset, Meeting is unavailable and
//! nothing else changes. One task holds the connection. Frames from media
//! are read by a task of their own (a half-read frame must never be dropped
//! by a `select!`), and messages to media wait in a bounded queue the book
//! fills under the `audio` lock (`LinkState::send`). Every `hello` is
//! reconciled against the book (`book/media.rs`): after a restart of media,
//! of this server, or of the connection alone.
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use protocol::audio::AudioServerFrame;
use protocol::media::{
    decode_body, encode_frame, frame_body_len, negotiate, CallId, CallSeats, FromMedia, ToMedia,
    MEDIA_PROTO,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use super::super::super::{Hub, RecoverMutex};
use super::super::AudioBook;
use super::eligibility::Place;
use super::types::Adopted;

/// The environment variable naming the media control socket.
pub(crate) const MEDIA_SOCKET_ENV: &str = "LOCA_MEDIA_SOCKET";
/// Media must answer `hello`, and take a message, within this.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF_MIN: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(2);
/// A connection that lived this long resets the back-off.
const STABLE: Duration = Duration::from_secs(10);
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
        tokio::spawn(run_link(self.clone(), PathBuf::from(path)));
        let hub = self.clone();
        tokio::spawn(async move {
            // Rosters that waited go out every 250 ms; the sweep keeps its
            // own once-a-second pace.
            let mut tick =
                tokio::time::interval(Duration::from_millis(super::sweep::ROSTER_EVERY_MS));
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
        media_boot: u64,
        calls: Vec<CallSeats>,
        tx: mpsc::Sender<ToMedia>,
        adopt: HashMap<CallId, Adopted>,
    ) {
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
        let out = audio.meeting.book.reconcile(now, calls, &adopt);
        self.meeting_deliver(&mut audio, out);
        audio.meeting.view.due = true;
        self.send_meeting_summaries(&mut audio, None);
        self.announce_media(&mut audio);
    }

    /// Every audio socket hears `meeting_available` when the media link
    /// comes, or once it has stayed down [`super::AVAILABLE_SETTLE_MS`], so
    /// an open page shows or hides Meeting and a quick reconnect does not
    /// flap. The one place the pages are told, whichever way the link went.
    pub(crate) fn announce_media(&self, audio: &mut AudioBook) {
        let now = audio.meeting.now(self.now()).mono;
        let link = &audio.meeting.link;
        let available = link.up();
        let settled = available
            || link
                .down_since
                .is_some_and(|since| now.saturating_sub(since) >= super::AVAILABLE_SETTLE_MS);
        if link.announced == available || !settled {
            return;
        }
        audio.meeting.link.announced = available;
        let mut out = super::types::Outcome::default();
        for socket in audio.sockets.keys() {
            out.send(*socket, AudioServerFrame::MeetingAvailable { available });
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
            FromMedia::Hello { .. } => return Err("media said hello twice".into()),
        };
        self.meeting_deliver(&mut audio, out);
        Ok(())
    }
}

/// Connect, serve, and connect again after a back-off, for as long as the
/// server runs.
async fn run_link(hub: Hub, path: PathBuf) {
    let mut backoff = BACKOFF_MIN;
    let mut failing = false;
    loop {
        match UnixStream::connect(&path).await {
            Ok(stream) => {
                failing = false;
                let began = std::time::Instant::now();
                let ended = serve(&hub, stream).await;
                hub.media_link_down();
                tracing::warn!(why = %ended, "the media control connection ended; reconnecting");
                backoff = next_backoff(backoff, Some(began.elapsed()));
            }
            Err(error) => {
                if !failing {
                    tracing::warn!(%error, path = %path.display(), "cannot reach the media control socket; retrying");
                }
                failing = true;
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = next_backoff(backoff, None);
    }
}

/// The wait before the next connection: doubled up to [`BACKOFF_MAX`],
/// and back to [`BACKOFF_MIN`] only after a connection that lived
/// [`STABLE`] (one that says `hello` and drops at once must not reconnect
/// ten times a second; review S7).
fn next_backoff(current: Duration, lived: Option<Duration>) -> Duration {
    match lived {
        Some(lived) if lived >= STABLE => BACKOFF_MIN,
        _ => (current * 2).min(BACKOFF_MAX),
    }
}

/// One connection, from `hello` to its end. Returns why it ended.
async fn serve(hub: &Hub, stream: UnixStream) -> String {
    let (mut read, mut write) = stream.into_split();
    let hello = ToMedia::Hello {
        proto: MEDIA_PROTO,
        server_boot: hub.epoch(),
    };
    if let Err(why) = write_frame(&mut write, &hello).await {
        return why;
    }
    let answer = match tokio::time::timeout(CONTROL_TIMEOUT, read_frame(&mut read)).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(why)) => return why,
        Err(_) => return "media did not answer hello in time".into(),
    };
    let FromMedia::Hello {
        proto,
        media_boot,
        calls,
    } = answer
    else {
        return "media's first message was not hello".into();
    };
    if negotiate(proto).is_none() {
        return format!("media speaks control version {proto}, which this server does not");
    }
    let (frames_tx, mut frames) = mpsc::channel::<Result<FromMedia, String>>(64);
    let reader = tokio::spawn(async move {
        loop {
            let frame = read_frame(&mut read).await;
            let failed = frame.is_err();
            if frames_tx.send(frame).await.is_err() || failed {
                return;
            }
        }
    });
    let (tx, mut outgoing) = mpsc::channel(QUEUE);
    let adopt = hub.adoptable(&calls);
    hub.media_link_up(media_boot, calls, tx, adopt);
    let why = loop {
        tokio::select! {
            frame = frames.recv() => match frame {
                Some(Ok(message)) => {
                    if let Err(why) = hub.media_message(message) {
                        break why;
                    }
                }
                Some(Err(why)) => break why,
                None => break "the reader stopped".into(),
            },
            message = outgoing.recv() => match message {
                Some(message) => {
                    if let Err(why) = write_frame(&mut write, &message).await {
                        break why;
                    }
                }
                None => break "the server let the connection go".into(),
            },
        }
    };
    reader.abort();
    why
}

async fn write_frame(write: &mut OwnedWriteHalf, message: &ToMedia) -> Result<(), String> {
    let frame = encode_frame(message).map_err(|error| error.to_string())?;
    match tokio::time::timeout(CONTROL_TIMEOUT, write.write_all(&frame)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(format!("writing to media failed: {error}")),
        Err(_) => Err("media did not take a message in time".into()),
    }
}

async fn read_frame(read: &mut OwnedReadHalf) -> Result<FromMedia, String> {
    let mut header = [0u8; 4];
    read.read_exact(&mut header)
        .await
        .map_err(|error| format!("reading from media failed: {error}"))?;
    let len = frame_body_len(header).map_err(|error| error.to_string())?;
    let mut body = vec![0u8; len];
    read.read_exact(&mut body)
        .await
        .map_err(|error| format!("reading from media failed: {error}"))?;
    decode_body(&body).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_back_off_resets_only_after_a_connection_that_lived() {
        let after =
            |lived: u64| next_backoff(Duration::from_millis(800), Some(Duration::from_secs(lived)));
        assert_eq!(
            after(0),
            Duration::from_millis(1_600),
            "one that dropped at once doubles"
        );
        assert_eq!(after(9), Duration::from_millis(1_600));
        assert_eq!(after(10), BACKOFF_MIN);
        assert_eq!(next_backoff(BACKOFF_MAX, None), BACKOFF_MAX);
    }
}
