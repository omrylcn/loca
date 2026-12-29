//! An agent's answer read aloud in a Meeting, the hub's side: listening to the loca for it, the clock, and the pages' frames.
//!
//! MEET-13. A post never takes the `audio` lock (DATA-10), so nothing here
//! hangs on it: while a meeting has an agent, one task (its ear) listens to
//! the loca's broadcast like any reader and hands the book the messages, the
//! spoken names and the lines of what the Outbox holds. The book decides everything else (`book/voice.rs`);
//! [`Hub::voice_tick`] gives it the time every 250 ms. Nothing is stored,
//! and no word of an answer is logged.
use std::collections::{BTreeSet, HashMap};

use protocol::audio::AudioClientFrame;
use protocol::{OutboxLineState, ServerFrame};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio::task::JoinHandle;

use super::super::super::{Hub, RecoverMutex};
use super::super::AudioBook;
use super::book::Book;
use super::types::{Now, Outcome, Refusal, SocketId};

/// The task that listens to one loca; it ends with this value.
struct Ear(JoinHandle<()>);

impl Drop for Ear {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What the voice keeps beside the book.
#[derive(Default)]
pub(crate) struct VoiceSide {
    ears: HashMap<String, Ear>,
    /// The sockets whose queue was full when the voice changed.
    missed: BTreeSet<(SocketId, String)>,
}

impl VoiceSide {
    pub(super) fn missed(&mut self, socket: SocketId, room: String) {
        self.missed.insert((socket, room));
    }

    pub(super) fn forget(&mut self, socket: SocketId) {
        self.missed.retain(|(id, _)| *id != socket);
    }
}

/// The frame is a page's word on the agents' voice.
pub(super) fn of(frame: &AudioClientFrame) -> bool {
    use AudioClientFrame as F;
    matches!(
        frame,
        F::MeetingVoiceHeard { .. }
            | F::MeetingVoiceTalk { .. }
            | F::MeetingVoiceStop { .. }
            | F::MeetingVoiceWord { .. }
    )
}

/// One `meeting_voice_*` frame of a page.
pub(super) fn act(
    book: &mut Book,
    now: Now,
    socket: SocketId,
    frame: &AudioClientFrame,
) -> Result<Outcome, Refusal> {
    match frame {
        AudioClientFrame::MeetingVoiceHeard { room, message, on } => {
            book.voice_heard(now, socket, (room, *message), *on)
        }
        AudioClientFrame::MeetingVoiceTalk { room, on } => book.voice_talk(now, socket, room, *on),
        AudioClientFrame::MeetingVoiceStop { room, message } => {
            book.voice_stop(now, socket, (room, *message))
        }
        AudioClientFrame::MeetingVoiceWord { room, message } => {
            book.voice_word(now, socket, (room, *message))
        }
        _ => Ok(Outcome::default()),
    }
}

impl Hub {
    /// Every meeting with an agent has its ear, and no other has one.
    pub(super) fn follow_ears(&self, audio: &mut AudioBook) {
        // Outside a runtime (the book's own tests) nothing can listen.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let rooms = audio.meeting.book.rooms_with_agents();
        let ears = &mut audio.meeting.voice.ears;
        ears.retain(|room, ear| rooms.contains(room) && !ear.0.is_finished());
        for room in rooms {
            if ears.contains_key(&room) {
                continue;
            }
            let loca = self.rooms.lock_or_recover();
            let Some(loca) = loca.get(&room).map(|r| r.tx.subscribe()) else {
                continue;
            };
            let listening = listen(self.clone(), room.clone(), loca);
            ears.insert(room, Ear(runtime.spawn(listening)));
        }
    }

    /// What the loca's broadcast says that a voice may follow.
    pub(super) fn voice_hears(&self, room: &str, frame: &ServerFrame) {
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        let now = audio.meeting.now(self.now());
        let book = &mut audio.meeting.book;
        match frame {
            ServerFrame::Msg { message } => {
                let out = book.voice_message(now, room, message);
                self.meeting_deliver(audio, out);
            }
            ServerFrame::Outbox { line } if line.state == OutboxLineState::Waiting => {
                let out = book.voice_held(now, room, line);
                self.meeting_deliver(audio, out);
            }
            ServerFrame::MeetingNamed {
                started_at,
                agent,
                line,
                ..
            } => {
                if let (Some(who), Some(name)) = (&line.principal_id, &line.name) {
                    book.voice_named(now, (room, *started_at), agent, (who, name));
                }
            }
            _ => {}
        }
    }

    /// Every 250 ms, under the lock: the ears follow the agents, answers
    /// start and end by the clock, and a page whose queue was full hears
    /// how it stands.
    pub(super) fn voice_tick(&self, audio: &mut AudioBook) {
        self.follow_ears(audio);
        let now = audio.meeting.now(self.now());
        let out = audio
            .meeting
            .book
            .voice_tick(now, |room| self.stage_allowed(room));
        self.meeting_deliver(audio, out);
        for (socket, room) in std::mem::take(&mut audio.meeting.voice.missed) {
            if let Some(frame) = audio.meeting.book.voice_now(&room, socket) {
                super::channel::push(audio, socket, frame);
            }
        }
    }
}

async fn listen(hub: Hub, room: String, mut loca: Receiver<ServerFrame>) {
    loop {
        match loca.recv().await {
            Ok(
                frame @ (ServerFrame::Msg { .. }
                | ServerFrame::MeetingNamed { .. }
                | ServerFrame::Outbox { .. }),
            ) => hub.voice_hears(&room, &frame),
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(
                    room,
                    missed,
                    "an agent's answer may stay unread: the loca's messages came too fast"
                );
            }
            Err(RecvError::Closed) => return,
        }
    }
}
