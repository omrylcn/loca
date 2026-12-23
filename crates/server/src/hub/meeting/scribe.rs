//! The link to the transcriber (`loca-scribe`): its control socket, `hello`, `listen` and `stop` out, lines in, and reconnecting.
//!
//! `LOCA_SCRIBE_SOCKET` names the socket; unset, or set while no scribe
//! listens there, the transcriber is unavailable and Meeting works as
//! before. Like the media link (`link.rs`, `control.rs`): one task holds the
//! connection, messages to scribe wait in a bounded queue the book fills
//! under the `audio` lock ([`ScribeLink::send`]), and a queue that is full
//! lets the connection go, so the next `hello` tells scribe everything
//! again. Scribe drops every call when its connection ends; its `hello`
//! names the calls it still listens to (none after a restart), and the
//! book sends `listen` again and marks the gap (`book/transcript.rs`).
//! Scribe confirms each `listen` and `stop` (`listening`, `stopped`); the
//! roster calls a leave-out or a pause in force only then
//! (`book/transcript/held.rs`). One left unconfirmed past its time lets the
//! connection go ([`Hub::scribe_confirm_sweep`]); scribe drops every call
//! when it sees the end, and the next `hello` says what it holds.
//! Scribe knows call ids and seat numbers only: a line is mapped to its
//! person here (`transcript.rs`).
use std::path::PathBuf;

use protocol::scribe::{negotiate, FromScribe, ToScribe, SCRIBE_PROTO};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use super::super::super::Hub;
use super::control;

/// The environment variable naming scribe's control socket.
pub(crate) const SCRIBE_SOCKET_ENV: &str = "LOCA_SCRIBE_SOCKET";
/// Messages to scribe that may wait; more means the connection stalled.
const QUEUE: usize = 1024;

/// The scribe link as the book sees it.
#[derive(Default)]
pub(crate) struct ScribeLink {
    /// Where messages to scribe go, while a connection has said `hello`.
    tx: Option<mpsc::Sender<ToScribe>>,
    /// The model alias scribe asks its engine for (attribution).
    pub(crate) engine: Option<String>,
}

impl ScribeLink {
    /// Queue one message for scribe. A full queue means the connection
    /// stalled: it is let go (its queue closes), and the next `hello`
    /// starts over.
    pub(crate) fn send(&mut self, message: ToScribe) {
        let Some(tx) = &self.tx else {
            return;
        };
        if let Err(error) = tx.try_send(message) {
            tracing::warn!(%error, "the scribe control queue refused a message; reconnecting");
            self.tx = None;
        }
    }

    /// Let the connection go: its queue closes, the connection ends once
    /// what waits is written, and scribe drops every call.
    fn let_go(&mut self) -> bool {
        self.tx.take().is_some()
    }
}

impl Hub {
    /// Start the scribe link when `LOCA_SCRIBE_SOCKET` names a socket.
    /// Called once, from `meeting_start`.
    pub(crate) fn scribe_start(&self) {
        let Some(path) = std::env::var_os(SCRIBE_SOCKET_ENV).filter(|path| !path.is_empty()) else {
            tracing::info!("{SCRIBE_SOCKET_ENV} is not set: meeting transcripts are unavailable");
            return;
        };
        let hub = self.clone();
        tokio::spawn(control::keep_connected(
            PathBuf::from(path),
            "scribe",
            "meeting transcripts are unavailable",
            move |stream| {
                let hub = hub.clone();
                async move {
                    let why = serve(&hub, stream).await;
                    hub.scribe_link_down();
                    why
                }
            },
        ));
    }

    /// A connection said `hello`: it carries messages from now on, and every
    /// transcribed meeting is told to it again.
    pub(super) fn scribe_link_up(
        &self,
        calls: &[protocol::media::CallId],
        engine: String,
        tx: mpsc::Sender<ToScribe>,
    ) {
        let mut audio = self.audio_lock();
        let now = audio.meeting.now(self.now());
        audio.meeting.scribe.tx = Some(tx);
        audio.meeting.scribe.engine = Some(engine);
        let out = audio.meeting.book.scribe_up(now, calls);
        self.meeting_deliver(&mut audio, out);
    }

    /// The connection ended: scribe dropped every call.
    pub(super) fn scribe_link_down(&self) {
        let mut audio = self.audio_lock();
        audio.meeting.scribe.tx = None;
        let now = audio.meeting.now(self.now());
        let out = audio.meeting.book.scribe_down(now);
        self.meeting_deliver(&mut audio, out);
    }

    /// One message from scribe after its `hello`.
    pub(super) fn scribe_message(&self, message: FromScribe) -> Result<(), String> {
        match message {
            FromScribe::Hello { .. } => Err("scribe said hello twice".into()),
            FromScribe::Stt { state } => {
                let mut audio = self.audio_lock();
                let out = audio.meeting.book.scribe_stt(state);
                self.meeting_deliver(&mut audio, out);
                Ok(())
            }
            FromScribe::Listening { call, ask, out } => {
                self.scribe_confirmed(&call, ask, Some(out.into_iter().collect()));
                Ok(())
            }
            FromScribe::Stopped { call, ask } => {
                self.scribe_confirmed(&call, ask, None);
                Ok(())
            }
            spoken => {
                self.transcript_heard(spoken);
                Ok(())
            }
        }
    }

    fn scribe_confirmed(
        &self,
        call: &protocol::media::CallId,
        ask: u64,
        holding: Option<std::collections::BTreeSet<u8>>,
    ) {
        let mut audio = self.audio_lock();
        let out = audio.meeting.book.scribe_confirmed(call, ask, holding);
        self.meeting_deliver(&mut audio, out);
    }

    /// From the sweep, under the lock: a scribe that has not confirmed an
    /// ask in time is let go. What it waits for stays pending on the roster
    /// until scribe's next `hello` says what it holds (`Book::scribe_down`).
    pub(in crate::hub) fn scribe_confirm_sweep(
        &self,
        audio: &mut super::super::AudioBook,
        now: super::types::Now,
    ) {
        if audio.meeting.book.scribe_overdue(now) && audio.meeting.scribe.let_go() {
            tracing::warn!(
                "scribe did not confirm a listen or stop in time; letting its connection go"
            );
        }
    }
}

/// One connection, from `hello` to its end. Returns why it ended.
async fn serve(hub: &Hub, stream: UnixStream) -> String {
    let (read, mut write) = stream.into_split();
    let hello = ToScribe::Hello {
        proto: SCRIBE_PROTO,
        server_boot: hub.epoch(),
    };
    if let Err(why) = control::write_frame(&mut write, &hello, "scribe").await {
        return why;
    }
    let (reader, mut frames) = control::spawn_reader::<FromScribe>(read, "scribe");
    let answer = tokio::time::timeout(control::CONTROL_TIMEOUT, frames.recv()).await;
    let (calls, engine) = match answer {
        Ok(Some(Ok(FromScribe::Hello {
            proto,
            calls,
            engine,
            ..
        }))) => match negotiate(proto) {
            Some(_) => (calls, engine),
            None => {
                reader.abort();
                return format!(
                    "scribe speaks control version {proto}, which this server does not"
                );
            }
        },
        Ok(Some(Ok(_))) => {
            reader.abort();
            return "scribe's first message was not hello".into();
        }
        Ok(Some(Err(why))) => return why,
        Ok(None) => return "the reader stopped".into(),
        Err(_) => {
            reader.abort();
            return "scribe did not answer hello in time".into();
        }
    };
    let (tx, outgoing) = mpsc::channel(QUEUE);
    hub.scribe_link_up(&calls, engine, tx);
    control::carry(reader, frames, outgoing, write, "scribe", |message| {
        hub.scribe_message(message)
    })
    .await
}
