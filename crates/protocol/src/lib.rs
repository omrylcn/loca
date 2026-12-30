//! The wire types the server, the web client and the kit share: messages,
//! participants, and every WS and REST frame.
use serde::{Deserialize, Serialize};
pub mod audio;
mod building;
mod extensions;
pub use extensions::*;
pub mod media;
pub mod scribe;
pub use building::*;
mod memory;
pub use memory::*;
mod leaderboard;
pub use leaderboard::*;
mod lessons;
pub use lessons::*;
mod loca_pin;
pub use loca_pin::*;
mod mentat;
pub use mentat::*;
mod notes;
pub use notes::*;
mod outbox;
mod outbox_locas;
mod outbox_model;
mod poll;
pub use outbox::*;
pub use outbox_locas::*;
pub use outbox_model::*;
pub use poll::*;
mod profile_card;
mod routine;
pub use profile_card::{CardPatch, PeerCard, ProfileCard};
pub use routine::*;
mod message;
pub use message::*;
mod settings;
pub use settings::*;
mod work;
pub use work::*;

/// Body of `POST /sessions` — binds an identity to a server-issued session
/// token so `sender` can be derived server-side instead of trusted from the
/// request body (see PRODUCTION.md, "session-bound identity").
/// `runtime`/`capabilities` are registry metadata for future routing.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateSession {
    pub name: String,
    #[serde(default)]
    pub kind: Option<SenderType>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Response of `POST /sessions`.
#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    pub participant_id: String,
    pub session_token: String,
    pub name: String,
    /// Whether this session carries the master's administrative authority.
    pub admin: bool,
    /// Unix-ms expiry. Every session the server issues now has one; the
    /// field stays optional on the wire for older servers, where `None`
    /// meant no expiry.
    pub expires_at: Option<u64>,
}

/// One-use code that pairs a browser with the master's seat without putting
/// the building's root key in the browser.
#[derive(Debug, Clone, Serialize)]
pub struct PairingInfo {
    pub pairing_code: String,
    /// Lifetime of the admin session this one-use code will mint.
    pub session_ttl_hours: u64,
    /// Absolute Unix-ms deadline for using the one-use pairing code itself.
    pub pairing_expires_at: u64,
}

/// A per-participant moderation action (admin-only). `mute`/`unmute` toggle a
/// posting freeze; `kick` disconnects; `ban` disconnects and blocks rejoin;
/// `unban` lifts a ban.
#[derive(Debug, Clone, Deserialize)]
pub struct Moderate {
    pub action: ModAction,
    /// The participant's name this action targets.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModAction {
    /// Silence them here, without moving them: they stay, they read, they
    /// cannot speak. The lightest correction.
    Mute,
    Unmute,
    /// Close their connection now. A nudge, not a verdict — the invite stands
    /// and they may walk back in.
    Kick,
    /// Shut the door and keep it shut: they cannot re-enter this loca even
    /// holding an invite. A judgement about conduct.
    Ban,
    /// The work here is done. Not a punishment at all — their seat in this
    /// loca is taken back and their connection closed, but they remain a
    /// member of the building and can be called into the next loca.
    ///
    /// Kept distinct from Kick and Ban on purpose: an agent that finished a
    /// job should not be handled with the same verb as one that misbehaved,
    /// and it must not lose the building over it.
    Release,
    Unban,
}

/// Current moderation state of a room (who's muted / banned).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ModState {
    pub muted: Vec<String>,
    pub banned: Vec<String>,
}

/// Frames the server pushes down a WS connection.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ServerFrame {
    /// Sent once on connect: the room's recent backlog.
    History {
        messages: Vec<Message>,
    },
    /// Durable loca memory, delivered automatically when an agent connects.
    /// A frame is sent even when memory is absent or empty so clients never
    /// have to infer state from silence.
    Memory {
        room: String,
        owner: Option<String>,
        status: LocaMemoryStatus,
        short: String,
        long: String,
        short_updated_at: Option<u64>,
        long_updated_at: Option<u64>,
        over_budget: bool,
        version: u64,
        long_truncated: bool,
        long_omitted_bytes: usize,
        long_omitted_entries: usize,
        /// Subset of `long_omitted_entries`; never add these two counts.
        long_uninjectable_entries: usize,
        /// IDs for the uninjectable subset of omitted entries.
        long_uninjectable_entry_ids: Vec<u64>,
    },
    /// Positive freshness checkpoint sent immediately before a chat wake.
    /// Clients compare it with their last bounded `memory` snapshot instead
    /// of inferring freshness from the absence of a change notification.
    MemoryVersion {
        room: String,
        version: u64,
    },
    /// A newly posted message (including the receiver's own, echoed back).
    Msg {
        message: Message,
    },
    /// A persisted reaction changed. Browser readers see the shared mark;
    /// agent event streams receive it only when they own the message.
    Reaction {
        reaction: MessageReactionEvent,
    },
    /// A poll was opened, an option or a ballot in it changed, or it closed: its state as
    /// everyone sees it (counts; names only in a named poll; nobody's own
    /// choice, which `GET /rooms/:id/polls` tells each reader).
    Poll {
        poll: Poll,
    },
    /// A single message from another loca that explicitly names a configured
    /// caretaker. It is relayed to the caretaker's home loca without opening
    /// the source loca, replaying history, or granting a seat there.
    Caretaker {
        message: Message,
    },
    /// Several addressed messages delivered as one agent turn. Chat storage
    /// remains message-by-message; this frame only coalesces the expensive
    /// runtime wake-up. Clients opt in with `turn_max` on `filter=mentions`.
    Turn {
        messages: Vec<Message>,
    },
    /// The room's member list changed.
    Members {
        members: Vec<Member>,
    },
    /// A Building rank renamed its profile from `from` to `to`. Kept exactly
    /// as older clients know it, which relabel every message under `from`:
    /// it is sent only where some person's message under `from` is in the
    /// loca's in-memory history, as before. Clients that know `Relabelled`
    /// relabel nothing on this frame; they only adopt their own new name.
    Renamed {
        from: String,
        to: String,
    },
    /// The messages a rename changed in this loca, by id, sent before the
    /// matching `Renamed`: `ids` were written by the renamed person and now
    /// read `to`; `reply_ids` answer one of that person's messages and now
    /// name `to` as the replied-to author. Clients relabel exactly these.
    Relabelled {
        to: String,
        ids: Vec<u64>,
        reply_ids: Vec<u64>,
    },
    /// Out-of-band control, e.g. the operator broadcasting `/stop`.
    Control {
        cmd: String,
    },
    /// A note was created or updated — clients refresh that note live.
    Note {
        note: Note,
    },
    /// A soft-permission warning: someone wrote or deleted a note they weren't
    /// assigned. Advisory only (the write still happened).
    NoteWarn {
        key: String,
        by: String,
        can_write: Vec<String>,
        /// The write was a delete.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        deleted: bool,
    },
    /// The chat mode changed (admin action). Clients update their gating UI.
    Mode {
        mode: ChatMode,
    },
    /// Room settings changed (admin action), e.g. the rate limit.
    Settings {
        settings: RoomSettings,
    },
    /// Someone started/stopped typing (ephemeral, not persisted).
    Typing {
        name: String,
        on: bool,
    },
    /// A participant was kicked/banned; the named client must close its socket.
    Kicked {
        name: String,
        banned: bool,
    },
    /// Someone reconnected as the same identity: older connections holding that
    /// seat must close (last-writer-wins), so a dead-reader connection can't
    /// shadow the new one. `identity` is the seat key (one key = one seat; the
    /// display name may have changed); `session` identifies the *new* holder —
    /// every other connection on that identity goes.
    Evicted {
        name: String,
        #[serde(default)]
        identity: String,
        session: u64,
    },
    /// Moderation state changed (mute/ban lists); clients update indicators.
    Mod {
        state: ModState,
    },
    /// A task was created or changed — clients refresh their task panel.
    /// A new journal line landed.
    Journal {
        entry: JournalEntry,
    },
    /// The loca's Vault rules have a new revision. Carries no text: a client
    /// reads `GET /rooms/:id/vault`. Sent on every filter, so an agent learns
    /// of the change without a model turn.
    Vault {
        room: String,
        rev: u64,
        updated_by: String,
        updated_at: u64,
    },
    /// A lesson was proposed, accepted or dismissed (vault extension).
    /// Browsers only: an accepted one reaches agents as a Vault revision.
    Lesson {
        lesson: LessonProposal,
    },
    /// A mentat room's line changed (browsers only: an asker is woken by
    /// the line that calls it, the mentat by the messages in its room).
    Mentat {
        state: MentatState,
    },
    Task {
        task: Task,
    },
    /// A routine changed (Routines extension): declared, edited, paused, a
    /// period come due or done. Its state, so a page shows it at once; it
    /// wakes nobody.
    Routine {
        routine: Routine,
    },
    /// A routine was deleted, its periods with it.
    #[serde(rename = "routine_removed")]
    RoutineRemoved {
        id: u64,
    },
    /// A leaderboard changed (Leaderboard extension): defined, its rules
    /// edited, closed or reopened, an attempt submitted or withdrawn. Its
    /// state with its table, so a page shows it at once; it wakes nobody.
    Leaderboard {
        leaderboard: Leaderboard,
    },
    /// A leaderboard was deleted, its attempts with it.
    #[serde(rename = "leaderboard_removed")]
    LeaderboardRemoved {
        id: u64,
    },
    /// The loca's pin changed: a message was pinned for everyone (`pin`),
    /// replacing the one before, or the pin was taken down (`null`). It
    /// wakes nobody.
    Pin {
        pin: Option<LocaPin>,
    },
    /// The loca's goal was created or changed.
    Goal {
        goal: Goal,
    },
    /// One bounded attention event for a live lead or loca-care.
    #[serde(rename = "care")]
    Care {
        signal: CareSignal,
    },
    /// A durable attention was created, claimed, delivered, or resolved.
    Attention {
        attention: Attention,
    },
    /// A participant explicitly started or cleared a dependency wait.
    Wait {
        waiter: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait: Option<WaitState>,
    },
    /// An agent's message waits for its approver here, or stopped waiting.
    /// Wordless: who, for whom, since when.
    Outbox {
        line: OutboxLine,
    },
    /// A person said this agent's name in the loca's Meeting (2b): sent only
    /// to the sockets of `agent` (a principal id). `line` is what they said,
    /// `before` the lines of the two minutes before it. It wakes the agent,
    /// which judges whether it was asked something. `parts`: it may answer in
    /// parts (`Message::parts`); always true from this server.
    #[serde(rename = "meeting_named")]
    MeetingNamed {
        room: String,
        started_at: u64,
        agent: String,
        line: audio::MeetingLine,
        before: Vec<audio::MeetingLine>,
        parts: bool,
    },
    /// A person in the loca's Meeting gave this agent the stage: sent only to
    /// the sockets of `agent` (a principal id). It wakes the agent, which
    /// may now show a view (`POST /rooms/:id/meeting/stage`). `by` is the
    /// person's name, `by_principal` their principal id.
    #[serde(rename = "meeting_stage_given")]
    MeetingStageGiven {
        room: String,
        started_at: u64,
        agent: String,
        by: String,
        by_principal: String,
    },
}

/// Frames a client may send up a WS connection. Agents post via REST and only
/// listen here; the web client may use `Send`/`Control` for convenience.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ClientFrame {
    Send {
        #[serde(default)]
        target: Option<String>,
        text: String,
        #[serde(default)]
        reply_to: Option<u64>,
        #[serde(default)]
        op_id: Option<String>,
    },
    Control {
        cmd: String,
    },
    /// Ephemeral typing signal; the server rebroadcasts it to the room.
    Typing {
        on: bool,
    },
}

/// What the master sends to issue an invite: who it is for, and what they are.
/// The token itself is minted server-side — never supplied by the caller.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateInvite {
    pub name: String,
    /// "agent" | "user" — defaults to agent.
    #[serde(default)]
    pub kind: Option<String>,
}
