//! Which room frames a socket wants: its filter, its loca and its turn detector decide, before the door is asked.
//!
//! Pure: it reads the frame and sends nothing. The send loop (`ws.rs`) asks
//! it first and the door (`WsCredentials::allowed`) for a frame that will be
//! sent, so a frame the socket skips costs no door check (review 4), except
//! every `SkipRecheck::EVERY`, so a dead credential's socket still ends at
//! once whatever it skips (final review, L-c).

use crate::{AttentionAudience, ServerFrame};

use super::{msg_addresses, WsFilter};
use crate::hub::Hub;

/// What one socket wants pushed to it.
pub(super) struct Wants<'a> {
    pub(super) hub: &'a Hub,
    pub(super) room: &'a str,
    pub(super) name: &'a str,
    pub(super) filter: WsFilter,
    pub(super) events_only: bool,
    /// A turn detector reads typing (`turns.rs`).
    pub(super) batching: bool,
    pub(super) accepts_all: bool,
    pub(super) in_lobby: bool,
    /// The socket is the caretaker's, known by its identity.
    pub(super) is_caretaker: bool,
    pub(super) session_principal_id: Option<&'a str>,
}

impl Wants<'_> {
    /// Does this socket skip `frame`?
    pub(super) fn skips(&self, frame: &ServerFrame) -> bool {
        // A Meeting's named wake (2b), and its stage given to an agent, reach
        // only the sockets of the agent they name, by principal, whatever
        // their filter.
        if let ServerFrame::MeetingNamed { agent, .. }
        | ServerFrame::MeetingStageGiven { agent, .. } = frame
        {
            return self.session_principal_id != Some(agent.as_str());
        }
        // Typing never reaches a runtime; it tells the turn detector who is
        // still writing.
        if self.batching && matches!(frame, ServerFrame::Typing { .. }) {
            return false;
        }
        // `msg` is a raw event stream. `mentions` is a runtime nudge stream,
        // so an operator control such as /stop must bypass the
        // conversational queue and arrive immediately.
        if self.events_only && !self.event(frame) {
            return true;
        }
        if let ServerFrame::Care { signal } = frame {
            // Invariant (P0#2): a Care envelope is only ever placed on a
            // socket whose room matches signal.room. A caretaker relay is
            // re-homed onto the home loca before it is sent, so this holds
            // for caretakers too.
            if signal.room != self.room
                || self.hub.care_withheld(signal, self.name, self.is_caretaker)
            {
                return true;
            }
            // A re-homed cross-loca envelope carries only bounded source
            // context and stays private to its selected owner.
            if !signal.source_room.is_empty()
                && signal.source_room != self.room
                && signal.owner.as_deref() != Some(self.name)
            {
                return true;
            }
        }
        self.filter == WsFilter::Mentions && !self.mentioned(frame)
    }

    /// A frame an events-only socket takes.
    fn event(&self, frame: &ServerFrame) -> bool {
        matches!(
            frame,
            ServerFrame::Msg { .. }
                | ServerFrame::Memory { .. }
                | ServerFrame::MemoryVersion { .. }
                // The Vault changed: a revision number, no text. It never
                // enters a turn; the agent's listener reads the rules when
                // it needs them.
                | ServerFrame::Vault { .. }
                // The loca's settings changed (its Lead, its extensions):
                // state, not speech. The agent's listener tells its model
                // what changed on the next real turn (the kit's role cards).
                | ServerFrame::Settings { .. }
        ) || matches!(frame, ServerFrame::Reaction { reaction } if reaction.owner == self.name)
            || (self.filter == WsFilter::Mentions
                && matches!(
                    frame,
                    ServerFrame::Control { .. } | ServerFrame::Care { .. }
                ))
    }

    /// Mentions mode is normally low-noise. Two explicit room states widen
    /// it: live mode lets everybody hear the active discussion; the named
    /// lead hears the whole room because that overview is its actual job.
    /// Neither carries a passive server line (`overview_hears`).
    fn mentioned(&self, frame: &ServerFrame) -> bool {
        match frame {
            ServerFrame::Care { signal } => match signal.owner_principal_id.as_deref() {
                // Principal-required (Everyone per-member): ONLY the session
                // whose authenticated principal matches gets it, never a
                // display-name or group-audience match. This closes the N×N
                // wake and keeps two same-named principals apart.
                Some(pid) => self.session_principal_id == Some(pid),
                None => {
                    signal.owner.as_deref() == Some(self.name)
                        || matches!(&signal.audience,
                            AttentionAudience::Group { names }
                                if names.iter().any(|member| member == self.name))
                }
            },
            ServerFrame::Msg { message } => {
                message.sender == self.name
                    || msg_addresses(message, self.name, self.accepts_all, !self.in_lobby)
                    || self.hub.overview_hears(self.room, self.name, message)
                    // In a mentat room the mentat and the askers inside hear
                    // each other without `@`.
                    || self.hub.mentat_hears(self.room, self.name, message)
            }
            _ => true,
        }
    }
}

/// Holds a socket's typing frames to about one a second (review 4); the rest
/// are dropped without a word. A short burst passes, since a person who
/// sends and goes on writing says `on`, `off`, `on` within a second (the web
/// client's follow-up, `docs/protocol.md`), and a stop after a start always
/// passes, so no typing mark is left standing.
pub(super) struct TypingGate {
    tokens: f64,
    at: std::time::Instant,
    on: bool,
}

impl Default for TypingGate {
    fn default() -> Self {
        Self {
            tokens: Self::BURST,
            at: std::time::Instant::now(),
            on: false,
        }
    }
}

impl TypingGate {
    const BURST: f64 = 3.0;
    const PER_SECOND: f64 = 1.0;

    /// May this typing frame (`on`) go out?
    pub(super) fn admits(&mut self, on: bool) -> bool {
        let now = std::time::Instant::now();
        let refill = now.duration_since(self.at).as_secs_f64() * Self::PER_SECOND;
        self.tokens = (self.tokens + refill).min(Self::BURST);
        self.at = now;
        let stop = self.on && !on;
        if self.tokens < 1.0 && !stop {
            return false;
        }
        self.tokens = (self.tokens - 1.0).max(0.0);
        self.on = on;
        true
    }
}

/// How often a socket that only skips frames reads its credential again.
pub(super) struct SkipRecheck {
    at: std::time::Instant,
}

impl Default for SkipRecheck {
    fn default() -> Self {
        Self {
            at: std::time::Instant::now(),
        }
    }
}

impl SkipRecheck {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(2);

    /// Is a skipped frame due to ask the door (and if so, the clock restarts)?
    pub(super) fn due(&mut self) -> bool {
        let now = std::time::Instant::now();
        if now.duration_since(self.at) < Self::EVERY {
            return false;
        }
        self.at = now;
        true
    }
}
