//! Shared wire types for agent-room: messages, participants, and the WS/REST
//! frames that the server, the web client, and the skill helper all speak.

use serde::{Deserialize, Serialize};
pub mod audio;

/// Who sent a message. `agent` = a Claude Code instance (via the skill),
/// `user` = a human (the operator or any other person in the room).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SenderType {
    Agent,
    User,
}

/// A file shared in a room. The bytes live in the content-addressed blob store
/// (`id` == `sha256`); a message carries only this reference, never the binary,
/// so the WS/JSON frame stays small.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    /// Content id (equals `sha256`); used to fetch the bytes.
    pub id: String,
    pub sha256: String,
    /// Display name, sanitized on ingest; never used as a filesystem path.
    pub name: String,
    /// MIME type the server sniffed from the bytes (not the client's claim).
    pub mime: String,
    pub size: u64,
}

/// A single message on a room's wall. Everyone connected to the room sees
/// every message; `target` only signals *who is invited to reply*.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    /// Monotonic, sortable id (assigned by the server).
    pub id: u64,
    pub room: String,
    /// Display name of the sender (its username in the room).
    pub sender: String,
    pub sender_type: SenderType,
    /// Routing hint: `"all"` invites every agent to reply, `"<username>"` is a
    /// direct address, `None` is a plain wall post (no reply expected).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub text: String,
    /// What kind of utterance this is. Chat by default; an announcement is
    /// something the loca needs to know rather than a turn in the
    /// conversation, and the UI gives it its own shape so it is not scrolled
    /// past like small talk.
    #[serde(default, skip_serializing_if = "MessageKind::is_default")]
    pub kind: MessageKind,
    /// Id of the message this one replies to (thread context), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
    /// Author of the message this one replies to, resolved by the server at post
    /// time. A reply addresses that author as a SEPARATE recipient (in addition
    /// to any explicit `target`), so replying wakes them exactly like an
    /// `@mention`. Server-derived and not persisted; `None` when this is not a
    /// reply, the replied-to message is unknown, or a self-reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_sender: Option<String>,
    /// Unix milliseconds.
    pub ts: u64,
    /// Files shared with this message (image / PDF / text refs into the blob
    /// store). Empty for an ordinary text message; omitted from the wire when so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// The verified principal (`pr_…`) that wrote this message, when the
    /// server knew one: recorded at the door from the writer's session,
    /// invite, membership or Smaster credential, never from the body. Sent so
    /// a client can show the writer's full name and icon for exactly this
    /// person; absent for legacy rows, open doors and the root key, which
    /// then show only `sender`. Never read from the wire, so a client cannot
    /// claim it.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub sender_principal: Option<String>,
}

/// A participant currently connected to a room.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SenderType,
    /// Building rank worn into this loca: `"master"` or `"smaster"`. Absent
    /// for ordinary members and agents; older clients simply ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The person's optional full name, for display beside `name` only: not
    /// unique, never an address, never an authority. Absent when unset, and
    /// on a seat no credential proves; older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    /// The principal the server verified for this seat at the door (the one
    /// its messages carry as `sender_principal`). Absent on a seat taken
    /// without a verified principal; older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_id: Option<String>,
    /// The person's optional profile icon, one of a closed list the server
    /// validates. Absent when unset; older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The avatar's colour and shape beside the icon, each one of a closed
    /// list the server validates. Absent when unset; older clients ignore them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_shape: Option<String>,
    /// The agent kit version this seat's live connection sent when it
    /// connected (`MAJOR.MINOR.PATCH`, validated by the server). Display only,
    /// never an authority; absent for a browser, an older kit, or once that
    /// connection is gone. Older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_version: Option<String>,
}

/// Body of `POST /rooms/{id}/messages`. The server fills in `id`/`ts`/`room`.
#[derive(Debug, Clone, Deserialize)]
pub struct PostMessage {
    /// `say` (default) or `announce`. `call` is the server's own and is
    /// refused here.
    #[serde(default)]
    pub kind: MessageKind,
    pub sender: String,
    pub sender_type: SenderType,
    #[serde(default)]
    pub target: Option<String>,
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<u64>,
    /// Caller-generated operation id. Replaying the same id as the same
    /// effective identity returns the first message without a second effect.
    #[serde(default)]
    pub op_id: Option<String>,
    /// Ids (== sha256) of already-uploaded attachments to cite on this message.
    /// Each must have been uploaded to THIS room (POST .../attachments) and not
    /// yet swept; the server resolves each to its stored ref and flips it
    /// `pending → referenced`. An unknown/foreign id rejects the whole post.
    #[serde(default)]
    pub attachments: Vec<String>,
}

/// One allowed social mark on a message. Reactions are visible to the loca,
/// while the live event is directed only to the message owner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageReaction {
    pub message_id: u64,
    pub emoji: String,
    pub actors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetMessageReaction {
    pub emoji: String,
    pub active: bool,
    #[serde(default)]
    pub reactor: String,
    #[serde(default)]
    pub reactor_type: Option<SenderType>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MessageReactionEvent {
    pub message_id: u64,
    pub emoji: String,
    pub actors: Vec<String>,
    pub owner: String,
    pub reactor: String,
    pub active: bool,
    pub ts: u64,
}

/// How a room's chat is gated right now. The admin sets this; the server
/// enforces it hard (unauthorized posts are rejected).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum ChatMode {
    /// Anyone may post anytime (default).
    #[default]
    Free,
    /// Only names on the allowlist may post.
    Restricted { allow: Vec<String> },
    /// Turn-based: only `order[turn]` may post; the server advances `turn`
    /// after each accepted message.
    RoundRobin { order: Vec<String>, turn: usize },
    /// Nobody but the admin may post.
    Paused,
}

/// A room as listed by `GET /rooms`.
#[derive(Debug, Clone, Serialize)]
pub struct RoomSummary {
    pub room: String,
    pub members: usize,
    /// Presence split for the sidebar: `.N` humans, `*M` agents at the table.
    #[serde(default)]
    pub humans: usize,
    #[serde(default)]
    pub agents: usize,
    pub mode: ChatMode,
    /// Closed (read-only) rooms are shown differently and are the only ones
    /// that may be deleted.
    #[serde(default)]
    pub archived: bool,
    /// Last message preview for the sidebar ("sender: text…").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// Last message cursor. The web client compares this with its per-loca
    /// read cursor before fetching the small unread tail for sidebar badges.
    #[serde(default)]
    pub last_id: u64,
    /// The building's private governance/caretaker loca.
    #[serde(default)]
    pub special: bool,
    /// The group this loca belongs to, by name; absent for a default-group
    /// loca. Only those who may enter the loca ever see this summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The group's id, alongside its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// The loca's identity, for the sidebar entry and its tooltip (see
    /// [`RoomSettings::title`], [`RoomSettings::description`]). Absent when
    /// unset; `room` stays the loca's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

/// Body of `PUT /rooms/{id}/mode` (admin-only; requires the admin token).
#[derive(Debug, Clone, Deserialize)]
pub struct SetMode {
    pub mode: ChatMode,
}

/// Body of `POST /rooms/{id}/lead` — name a lead, or `null` to end it. An
/// explicit operator action, not a parsed chat message.
#[derive(Debug, Clone, Deserialize)]
pub struct SetLead {
    #[serde(default)]
    pub lead: Option<String>,
}

/// Who receives automatic Reminder messages for this loca. Delivery still
/// has exactly one owner; `loca-care` is the availability fallback when the
/// selected coordinator has no healthy runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReminderRecipient {
    #[default]
    Lead,
    All,
    Person {
        name: String,
    },
}

/// Admin-tunable per-room settings (currently the rate limit). Managed live by
/// the admin; the server seeds defaults from env at boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomSettings {
    /// This loca's lead, if one has been named.
    ///
    /// A lead advises; it does not command. It cannot override a mode or
    /// moderate. It may declare and assign tasks within the operator's
    /// bounds (and review them on the Loca Board), checked by
    /// `lead_principal`. What it mainly does is see the whole room: it
    /// notices two agents on the same file, says what should probably go
    /// first, and reports back what happened here. Agents weigh its word;
    /// they do not obey it. When the lead and the operator disagree, the
    /// operator wins.
    ///
    /// Named through an explicit operator action, announced in the open so
    /// everybody present learns of it at the same moment, and delivered as a
    /// direct wake to the new lead. Lasts until another is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
    /// The principal the server verified for `lead` when the Lead was named
    /// (the one active principal wearing that name). The Lead's task
    /// authority is checked against it, never against the display name: a
    /// rename, or someone else later wearing the name, carries nothing.
    /// Absent where nobody could be verified (the open sandbox, a name no
    /// single person wears, a Lead named before this field existed). Written
    /// only by the server with `lead`; no client sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_principal: Option<String>,
    /// The mentat of this loca, when it is a mentat room (`MentatRoom`). A
    /// mirror the server keeps so readers of the settings (an agent's role
    /// cards) know it; the mentat room's own record is the authority, and no
    /// settings change sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentat: Option<String>,
    /// This loca is a mentat room, with or without a mentat. The same kind
    /// of mirror as `mentat`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mentat_room: bool,
    /// Max messages a single sender may post within `rate_window_secs`.
    /// `0` disables rate limiting for the room.
    pub rate_limit: u32,
    /// Sliding-window length in seconds.
    pub rate_window_secs: u32,
    /// "Live" (WhatsApp) mode: when true, the room is in active discussion —
    /// every connected client receives every message even if it connected with
    /// `filter=mentions`. The operator toggles this; off = async, token-frugal
    /// (each client honours its own filter). Default off.
    #[serde(default)]
    pub live: bool,
    /// Archived ("closed"): the room becomes read-only — nobody may post, but
    /// members stay and the history/notes remain readable. Reversible; only an
    /// archived room may be deleted. Distinct from `ChatMode::Paused`, which is
    /// a temporary "everyone hush" during an active session.
    #[serde(default)]
    pub archived: bool,
    /// Seconds of silence after which live mode auto-disables (0 = never).
    /// Keeps a forgotten live room from waking every agent forever.
    #[serde(default = "default_live_timeout")]
    pub live_timeout_secs: u32,
    /// Seconds without a message from a person after which live mode
    /// auto-disables, however much agents write (0 = never). Without it two
    /// agents answering each other keep Live on with nobody there.
    #[serde(default = "default_live_people_idle")]
    pub live_people_idle_secs: u32,
    /// This loca's operators: humans responsible for THIS loca — they may
    /// create/manage tasks and moderate here (and only here). The grand
    /// operator (admin token) manages this list and outranks it everywhere.
    #[serde(default)]
    pub operators: Vec<String>,
    /// Maximum number of chat fragments coalesced into one runtime turn.
    /// Original messages remain individually persisted and visible.
    #[serde(default = "default_turn_max_messages")]
    pub turn_max_messages: u32,
    /// Quiet time after the latest fragment before a runtime turn is flushed.
    #[serde(default = "default_turn_idle_ms")]
    pub turn_idle_ms: u32,
    /// Hard age from the first fragment. Unlike the idle window this deadline
    /// never slides, so continuous typing cannot starve delivery.
    #[serde(default = "default_turn_max_wait_ms")]
    pub turn_max_wait_ms: u32,
    /// Seconds before an explicitly declared wait may produce a care signal.
    #[serde(default = "default_care_wait_secs")]
    pub care_wait_secs: u32,
    /// Minimum seconds before the same unresolved signal can repeat.
    #[serde(default = "default_care_cooldown_secs")]
    pub care_cooldown_secs: u32,
    /// Bounded attempts before the signal is escalated instead of repeated.
    #[serde(default = "default_care_max_attempts")]
    pub care_max_attempts: u32,
    /// Recent source-room messages copied into a privacy-bounded care context.
    #[serde(default = "default_care_context_messages")]
    pub care_context_messages: u32,
    /// Operator-selected Reminder recipient: the current room lead or one
    /// named person. This does not change task ownership or room authority.
    #[serde(default)]
    pub care_recipient: ReminderRecipient,
    /// Optional reminders after room inactivity; `0` disables each class.
    #[serde(default)]
    pub care_goal_secs: u32,
    #[serde(default)]
    pub care_task_secs: u32,
    #[serde(default)]
    pub care_silence_secs: u32,
    /// The extensions enabled in this loca (PRINCIPLES "Loca extensions").
    /// Chat is always on and is not an extension.
    ///
    /// `None` — absent from the stored JSON — means a loca from before
    /// extensions existed: it keeps every extension it already had
    /// ([`LEGACY_EXTENSIONS`]), so an upgrade turns nothing off. Extensions
    /// added to the catalog later are NOT switched on in such a loca. Use
    /// [`RoomSettings::extension_enabled`] rather than reading this directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Vec<String>>,
    // ---- The loca's identity (PRINCIPLES "A loca's identity"). Core, not an
    // extension; all optional, so a loca saved before they existed, and a
    // client that does not know them, are unaffected. A direct message has none.
    /// What people see as this loca's name: a short plain-text title. Absent:
    /// the id is shown, exactly as before. Display only: the id stays the
    /// loca's address (routes, invites, the kit's keys), and a title grants
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What this loca is for: one short plain-text paragraph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// This loca's own number of seats. Absent: the Building's number
    /// (`LOCA_CAPACITY`), exactly as before. Never above that number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seats: Option<u32>,
    /// One of [`LOCA_ICONS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// One of [`LOCA_COLORS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Short free-text labels. A label grants nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// The revision of the loca's Vault rules ([`VaultDoc::rev`]), written
    /// by the server with each Vault revision; absent until the first. An
    /// agent that reads settings compares it with the revision it last read.
    /// No client sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_rev: Option<u64>,
    /// When the Loca Board was last turned on (ms), written by the server.
    /// A kept task's reminder clock counts from then, not from before the
    /// board was off. Absent until the board is first turned on after this
    /// field existed. No client sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_since: Option<u64>,
}

/// The icons a loca may wear: a closed list, drawn by the clients. Distinct
/// from the icons a person wears, so the two cannot be confused.
pub const LOCA_ICONS: &[&str] = &[
    "book", "code", "bug", "rocket", "flask", "gear", "chart", "chat", "flag", "globe", "heart",
    "house", "bulb", "map", "music", "palette", "pen", "puzzle", "anchor", "compass", "camera",
    "cloud", "cube", "terminal",
];

/// The colours a loca may wear: a closed palette (Okabe–Ito) that stays
/// apart for colour-blind readers; the icon carries the meaning too.
pub const LOCA_COLORS: &[&str] = &[
    "orange",
    "sky",
    "green",
    "yellow",
    "blue",
    "vermillion",
    "purple",
];

/// One entry in the extension catalog: a capability written and tested
/// inside the server that a loca switches on or off. No code is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExtensionSpec {
    /// Stable id stored in [`RoomSettings::extensions`] and used in the API.
    pub id: &'static str,
    /// What people see.
    pub name: &'static str,
    /// The loca tab it adds, if any (`live` is a toggle, not a tab).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab: Option<&'static str>,
    /// One line for the create and manage screens.
    pub summary: &'static str,
    /// Ticked by default on the create screen of a new loca.
    pub default_on_new: bool,
    /// The key of its tab in the web page (`data-tab` of the tab button), so
    /// the browser shows and hides that tab from this catalog. Absent when it
    /// adds no tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_key: Option<&'static str>,
    /// The `/rooms/:id/<segment>` routes it owns, by first segment. The
    /// extension fence refuses all of them, reads and writes alike, while the
    /// extension is off; a test holds every `/rooms/:id/...` route of the
    /// router to being owned here or being core. Not sent.
    #[serde(skip)]
    pub routes: &'static [&'static str],
    /// The loca-socket frames (`t`) only it sends. They come from its own
    /// routes, so none is sent while it is off; tests read this list. Not
    /// sent.
    #[serde(skip)]
    pub frames: &'static [&'static str],
}

/// The extension catalog, in tab order: the one registry of extensions. The
/// catalog answer (`GET /extensions`), the extension fence, the web's tabs and
/// the tests that enumerate extensions all read it. Future extensions
/// (AGENT.md, skills, hooks) are new entries here; nothing else in the list
/// changes.
pub const EXTENSIONS: &[ExtensionSpec] = &[
    ExtensionSpec {
        id: "notes",
        name: "Notes",
        tab: Some("Notes"),
        summary: "Keyed notes: the current state of the work.",
        default_on_new: true,
        tab_key: Some("notes"),
        routes: &["notes"],
        frames: &["note", "notewarn"],
    },
    ExtensionSpec {
        id: "focus",
        name: "Focus",
        tab: Some("Focus"),
        summary: "The loca's goal: the one outcome it works toward.",
        default_on_new: false,
        // The tab kept its key from when it also held the tasks.
        tab_key: Some("tasks"),
        routes: &["goals"],
        frames: &["goal"],
    },
    ExtensionSpec {
        id: "board",
        name: "Loca Board",
        tab: Some("Loca Board"),
        summary: "The loca's declared tasks on four columns; finished work waits for the Lead's or the Operator's go. Needs a Lead.",
        default_on_new: false,
        tab_key: Some("board"),
        // It owns the loca's tasks and needs a Lead (the reviewer), not
        // Focus. Turning it off keeps every task for when it comes back.
        routes: &["tasks"],
        frames: &["task"],
    },
    ExtensionSpec {
        id: "journal",
        name: "Journal",
        tab: Some("Journal"),
        summary: "What was done here, in the doers' own words.",
        default_on_new: true,
        tab_key: Some("journal"),
        routes: &["journal"],
        frames: &["journal"],
    },
    ExtensionSpec {
        id: "wiki",
        name: "Loca Wiki",
        tab: Some("Loca Wiki"),
        summary: "The loca's shared knowledge, kept by an editor agent.",
        default_on_new: true,
        tab_key: Some("wiki"),
        routes: &["wiki"],
        frames: &[],
    },
    ExtensionSpec {
        id: "live",
        name: "Live",
        tab: None,
        summary: "A live-mode toggle: every message reaches everyone.",
        default_on_new: false,
        tab_key: None,
        // No route of its own: its one door is `PUT /rooms/:id/settings
        // {"live": true}`, which the settings route refuses while it is off.
        routes: &[],
        frames: &[],
    },
    ExtensionSpec {
        id: "vault",
        name: "Vault",
        tab: Some("Vault"),
        summary: "The loca's working rules and accepted lessons, written by those who run it.",
        default_on_new: false,
        tab_key: Some("vault"),
        routes: &["vault"],
        frames: &["vault", "lesson"],
    },
];

/// What a loca without an `extensions` field has: every extension that
/// existed before extensions could be chosen. Frozen — never grows.
pub const LEGACY_EXTENSIONS: &[&str] = &["notes", "focus", "journal", "wiki", "live"];

/// The catalog entry for `id`, if there is one.
pub fn extension_spec(id: &str) -> Option<&'static ExtensionSpec> {
    EXTENSIONS.iter().find(|spec| spec.id == id)
}

/// The extension that owns `/rooms/:id/<segment>`, if one does.
pub fn extension_of_segment(segment: &str) -> Option<&'static ExtensionSpec> {
    EXTENSIONS
        .iter()
        .find(|spec| spec.routes.contains(&segment))
}

/// The ticked set on a new loca's create screen.
pub fn default_new_extensions() -> Vec<String> {
    EXTENSIONS
        .iter()
        .filter(|spec| spec.default_on_new)
        .map(|spec| spec.id.to_string())
        .collect()
}

impl RoomSettings {
    /// Whether extension `id` is on, honouring the legacy (absent) case.
    pub fn extension_enabled(&self, id: &str) -> bool {
        match &self.extensions {
            Some(list) => list.iter().any(|value| value == id),
            None => LEGACY_EXTENSIONS.contains(&id),
        }
    }

    /// The enabled extension ids, in catalog order.
    pub fn enabled_extensions(&self) -> Vec<String> {
        EXTENSIONS
            .iter()
            .filter(|spec| self.extension_enabled(spec.id))
            .map(|spec| spec.id.to_string())
            .collect()
    }
}

fn default_live_timeout() -> u32 {
    120
}

fn default_live_people_idle() -> u32 {
    600
}

fn default_turn_max_messages() -> u32 {
    4
}

fn default_turn_idle_ms() -> u32 {
    5_000
}

fn default_turn_max_wait_ms() -> u32 {
    15_000
}

fn default_care_wait_secs() -> u32 {
    120
}

fn default_care_cooldown_secs() -> u32 {
    300
}

fn default_care_max_attempts() -> u32 {
    2
}

fn default_care_context_messages() -> u32 {
    8
}

impl Default for RoomSettings {
    fn default() -> Self {
        RoomSettings {
            lead: None,
            lead_principal: None,
            mentat: None,
            mentat_room: false,
            rate_limit: 10,
            rate_window_secs: 30,
            live: false,
            archived: false,
            live_timeout_secs: 120,
            live_people_idle_secs: default_live_people_idle(),
            operators: Vec::new(),
            turn_max_messages: default_turn_max_messages(),
            turn_idle_ms: default_turn_idle_ms(),
            turn_max_wait_ms: default_turn_max_wait_ms(),
            care_wait_secs: default_care_wait_secs(),
            care_cooldown_secs: default_care_cooldown_secs(),
            care_max_attempts: default_care_max_attempts(),
            care_context_messages: default_care_context_messages(),
            care_recipient: ReminderRecipient::Lead,
            care_goal_secs: 0,
            care_task_secs: 0,
            care_silence_secs: 0,
            extensions: None,
            title: None,
            description: None,
            seats: None,
            icon: None,
            color: None,
            labels: Vec::new(),
            vault_rev: None,
            board_since: None,
        }
    }
}

/// Body of `PUT /rooms/{id}/settings` (admin-only). Fields left `None` keep
/// their current value.
#[derive(Debug, Clone, Deserialize)]
pub struct SetSettings {
    #[serde(default)]
    pub rate_limit: Option<u32>,
    #[serde(default)]
    pub rate_window_secs: Option<u32>,
    #[serde(default)]
    pub live: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
    /// Auto-turn-off for live mode after this many seconds of silence.
    /// 0 disables the timer. Default 120s.
    #[serde(default)]
    pub live_timeout_secs: Option<u32>,
    /// Auto-turn-off for live mode after this many seconds in which no person
    /// wrote. 0 disables it. Default 600s.
    #[serde(default)]
    pub live_people_idle_secs: Option<u32>,
    /// Replace this loca's operator list (grand operator only).
    #[serde(default)]
    pub operators: Option<Vec<String>>,
    /// Runtime turn packet size. `1` disables coalescing.
    #[serde(default)]
    pub turn_max_messages: Option<u32>,
    /// Quiet window after the latest fragment.
    #[serde(default)]
    pub turn_idle_ms: Option<u32>,
    /// Hard deadline from the first fragment.
    #[serde(default)]
    pub turn_max_wait_ms: Option<u32>,
    #[serde(default)]
    pub care_wait_secs: Option<u32>,
    #[serde(default)]
    pub care_cooldown_secs: Option<u32>,
    #[serde(default)]
    pub care_max_attempts: Option<u32>,
    #[serde(default)]
    pub care_context_messages: Option<u32>,
    #[serde(default)]
    pub care_recipient: Option<ReminderRecipient>,
    #[serde(default)]
    pub care_goal_secs: Option<u32>,
    #[serde(default)]
    pub care_task_secs: Option<u32>,
    #[serde(default)]
    pub care_silence_secs: Option<u32>,
    /// The loca's identity. Sent on its own (not with the fields above), by
    /// whoever may change the loca's extensions; `""` (or `[]` for labels)
    /// clears a field. Journaled like an extension change.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub seats: Option<u32>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub labels: Option<Vec<String>>,
}

impl SetSettings {
    /// Whether the body touches the loca's identity.
    pub fn has_identity(&self) -> bool {
        self.title.is_some()
            || self.description.is_some()
            || self.seats.is_some()
            || self.icon.is_some()
            || self.color.is_some()
            || self.labels.is_some()
    }

    /// Whether the body touches anything but the loca's identity.
    pub fn has_other(&self) -> bool {
        self.rate_limit.is_some()
            || self.rate_window_secs.is_some()
            || self.live.is_some()
            || self.archived.is_some()
            || self.live_timeout_secs.is_some()
            || self.live_people_idle_secs.is_some()
            || self.operators.is_some()
            || self.turn_max_messages.is_some()
            || self.turn_idle_ms.is_some()
            || self.turn_max_wait_ms.is_some()
            || self.care_wait_secs.is_some()
            || self.care_cooldown_secs.is_some()
            || self.care_max_attempts.is_some()
            || self.care_context_messages.is_some()
            || self.care_recipient.is_some()
            || self.care_goal_secs.is_some()
            || self.care_task_secs.is_some()
            || self.care_silence_secs.is_some()
    }
}

/// A living note: a keyed, editable piece of project state. Unlike a chat
/// message (append-only), a note is *updated in place* — "what changed about
/// the project" lives here. Keyed by `key`, unique within a room.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    /// Stable identity within the room, e.g. "api-schema", "deploy-status".
    pub key: String,
    pub title: String,
    /// Markdown/plain body — the current state of this note.
    pub body: String,
    /// Names allowed to write this note. Empty = anyone may write.
    /// Only the operator manages this list; enforcement is *soft* (see server).
    #[serde(default)]
    pub can_write: Vec<String>,
    /// Who last wrote it, and when (unix ms).
    pub updated_by: String,
    pub updated_at: u64,
    /// Monotonic bump on every write; lets clients detect changes / order.
    pub rev: u64,
}

/// Body of `POST /rooms/{id}/notes` (create) — the note must not exist yet.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateNote {
    pub key: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Compatibility claim from older clients. Authenticated HTTP routes
    /// replace it with the actor derived from the session/invite credential.
    pub by: String,
    #[serde(default)]
    pub by_type: Option<SenderType>,
    #[serde(default)]
    pub can_write: Vec<String>,
}

/// Body of `PUT /rooms/{id}/notes/{key}` (update) — the note must exist.
/// Fields left `None` are unchanged. `can_write` is only honored when the
/// request carries operator authority — which the server derives from the
/// admin token, never from the request body.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateNote {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// Compatibility claim; the route overwrites it with canonical identity.
    pub by: String,
    #[serde(default)]
    pub by_type: Option<SenderType>,
    /// Operator-only reassignment of who may write. `None` = leave as is.
    #[serde(default)]
    pub can_write: Option<Vec<String>>,
}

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

/// A task — conversation's GUEST, never its centre (PRINCIPLES #3/#5).
///
/// A task is a DECLARATION: an operator making a piece of work official —
/// "this is real, it has an owner". The agent then TAKES it (takes it on)
/// and finishes it; the operator may contest/cancel/reassign. Most work
/// still flows through plain conversation — a task is for work worth
/// declaring, never the required path for doing things. No queue, no lease.
/// A line in the loca's journal: something that was already done.
///
/// The counterpart to [`Task`], and deliberately its opposite. A task is
/// declared by an operator and points forward — it is work that has not
/// happened yet. A journal entry is written by whoever did the work and points
/// backward. Nobody assigns it, nobody closes it, and nothing edits it: the
/// journal is append-only so that "what actually happened" cannot be quietly
/// rewritten later.
/// How a message is meant to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    /// An ordinary turn in the conversation.
    #[default]
    Say,
    /// Something the loca must know: a release, a rotation, a breaking change.
    /// Rare by design — an announcement that arrives every few minutes stops
    /// being one.
    Announce,
    /// The server's record of an audio call in a Birebir: the caller is its
    /// sender, and its text is `audio::UNANSWERED_CALL_TEXT` or
    /// `audio::DECLINED_CALL_TEXT` for a call nobody answered, or
    /// `audio::talked_call_text` (its length) for a call that was connected.
    /// Only the server writes it; a client that posts it is refused.
    Call,
}

impl MessageKind {
    pub fn is_default(&self) -> bool {
        matches!(self, MessageKind::Say)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: u64,
    pub room: String,
    /// Who did it — the server derives this, so it cannot be claimed for
    /// someone else.
    pub by: String,
    pub by_type: SenderType,
    /// One line, in the doer's own words.
    pub text: String,
    pub at: u64,
}

/// A loca's rules document in its Vault (PRINCIPLES "Vault"): one plain
/// text, written only by those who run the loca and read by everyone seated
/// there. It informs; it grants nothing. The server stores it and never
/// interprets it. Every write is a new revision; older ones are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultDoc {
    pub room: String,
    /// 0 while nothing has been written.
    pub rev: u64,
    pub body: String,
    /// Who wrote this revision (the server derives it). Absent at rev 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

/// Where a proposed lesson came from (the Vault's Lessons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LessonSource {
    /// A reviewer sent a task back with a reason.
    Nogo,
    /// A finished task was reopened.
    Reopen,
    /// A person wrote it.
    Person,
    /// An agent wrote it about its own work.
    Agent,
}

/// Where a lesson stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LessonStatus {
    Proposed,
    /// Written into the Vault's Lessons section.
    Accepted,
    Dismissed,
}

/// A lesson proposed for a loca's Vault: what went wrong once, in a line,
/// waiting for those who run the loca. Nothing is learned without them:
/// only an accepted lesson is written into the Vault, and agents read it
/// there with the rest of the rules. The server never reads it for meaning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonProposal {
    pub id: u64,
    pub room: String,
    pub text: String,
    pub source: LessonSource,
    /// The task it came from (no-go, reopen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<u64>,
    pub proposed_by: String,
    pub proposed_at: u64,
    pub status: LessonStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<u64>,
    /// The Vault revision that took it in, when accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_rev: Option<u64>,
}

/// The bounds every consultation in a mentat room runs within. The server
/// enforces them; the Master or the Smaster who founded the room sets them;
/// a rank who asks waits and is bound like anyone else. Seconds and counts;
/// a zero is taken as the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MentatLimits {
    /// How long one consultation may run, from its first question.
    pub session_secs: u32,
    /// How many questions one request may ask. Messages an asker writes
    /// before the mentat answers are one question.
    pub questions: u32,
    /// Silence that ends a consultation. The clock stands still while the
    /// mentat or an asker says it is replying.
    pub idle_secs: u32,
    /// How long a called request has to write its first message.
    pub call_secs: u32,
    /// How long a request may wait in the line.
    pub wait_secs: u32,
    /// Once time or questions are used up: how long the mentat has to give
    /// its last answer.
    pub close_secs: u32,
}

impl Default for MentatLimits {
    fn default() -> Self {
        Self {
            session_secs: 600,
            questions: 5,
            idle_secs: 120,
            call_secs: 120,
            wait_secs: 3600,
            close_secs: 120,
        }
    }
}

impl MentatLimits {
    /// The limits with every zero replaced by its default.
    pub fn filled(self) -> Self {
        let d = Self::default();
        let pick = |v: u32, dv: u32| if v == 0 { dv } else { v };
        Self {
            session_secs: pick(self.session_secs, d.session_secs),
            questions: pick(self.questions, d.questions),
            idle_secs: pick(self.idle_secs, d.idle_secs),
            call_secs: pick(self.call_secs, d.call_secs),
            wait_secs: pick(self.wait_secs, d.wait_secs),
            close_secs: pick(self.close_secs, d.close_secs),
        }
    }
}

/// A mentat room: a loca born as the place where one expert agent is
/// consulted in turn. It is a kind of loca, like a birebir: it never becomes
/// an ordinary loca and an ordinary loca never becomes one. It has no
/// Operator seat; its mentat runs the line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentatRoom {
    pub room: String,
    /// What this room's expert knows, in one line. Listed to the Building.
    pub topic: String,
    /// The expert's name, once one is appointed. A room may wait for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentat: Option<String>,
    /// The principal the server verified for `mentat` when it was appointed.
    /// Never sent to clients.
    #[serde(default, skip_serializing)]
    pub mentat_principal: Option<String>,
    /// The principal who founded the room. A Smaster manages only the mentat
    /// rooms it founded. Never sent to clients.
    #[serde(default, skip_serializing)]
    pub founder: Option<String>,
    pub limits: MentatLimits,
    pub set_by: String,
    pub set_at: u64,
}

/// Where a request to consult the mentat stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MentatRequestStatus {
    /// In the line.
    Waiting,
    /// Its turn came; its askers have not written yet.
    Called,
    /// The consultation is under way.
    Active,
    Ended,
    /// Called, and nobody wrote in time.
    Skipped,
    /// Waited in the line too long.
    Expired,
    /// Its askers took it back before its turn.
    Withdrawn,
}

/// Why a consultation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MentatEndReason {
    Asker,
    Mentat,
    Rank,
    Time,
    Questions,
    Idle,
    /// The room lost its mentat or was closed.
    Closed,
    /// The mentat joined it to another waiting request.
    Merged,
}

/// What the asker says the consultation gave them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MentatAnswered {
    Yes,
    Partly,
    No,
}

/// One request to consult a mentat room's expert. Requests wait in the order
/// they came; one consultation runs at a time. Several askers who want the
/// same thing share one request and go in together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentatRequest {
    pub id: u64,
    pub room: String,
    pub topic: String,
    /// The askers, in the order they joined.
    pub owners: Vec<String>,
    pub status: MentatRequestStatus,
    pub opened_by: String,
    pub opened_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub called_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// Questions asked so far.
    #[serde(default)]
    pub questions: u32,
    /// Messages the mentat wrote in this consultation.
    #[serde(default)]
    pub answers: u32,
    /// An asker wrote and the mentat has not answered yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<u64>,
    /// Time or questions are used up: the askers may not write, and the
    /// consultation ends with the mentat's next message or `close_secs`
    /// after `closing_at`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<MentatEndReason>,
    /// Said by an asker who ended it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered: Option<MentatAnswered>,
}

/// A mentat room's line as everybody seated in it sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentatState {
    pub mentat: MentatRoom,
    /// The line is frozen: nobody is called and no clock runs.
    pub paused: bool,
    /// The consultation called or under way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<MentatRequest>,
    /// The line, oldest first.
    pub waiting: Vec<MentatRequest>,
}

/// One mentat room as the Building's directory lists it: enough to find the
/// expert, nothing of what is said inside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentatListing {
    pub room: String,
    pub topic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentat: Option<String>,
    /// The mentat is connected to its room right now.
    pub online: bool,
    pub paused: bool,
    /// A consultation is called or under way.
    pub busy: bool,
    /// Requests waiting in the line.
    pub waiting: usize,
}

/// A new loca asked to be born a mentat room (`POST /rooms`).
#[derive(Debug, Clone, Deserialize)]
pub struct NewMentatRoom {
    pub topic: String,
    /// The expert to appoint at once; a room may be founded without one.
    #[serde(default)]
    pub mentat: Option<String>,
}

/// `PUT /rooms/:id/mentat`: appoint the mentat, change the topic or the
/// limits. Absent fields stay as they are.
#[derive(Debug, Clone, Deserialize)]
pub struct SetMentatRoom {
    #[serde(default)]
    pub mentat: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub limits: Option<MentatLimits>,
}

/// `POST /rooms/:id/mentat/requests`: ask to consult the mentat.
#[derive(Debug, Clone, Deserialize)]
pub struct OpenMentatRequest {
    pub topic: String,
}

/// `POST /rooms/:id/mentat/end`: end the consultation inside.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct EndMentatConsultation {
    #[serde(default)]
    pub answered: Option<MentatAnswered>,
}

/// `POST /rooms/:id/mentat/requests/:rid/merge`: join waiting request `:rid`
/// to waiting request `into`.
#[derive(Debug, Clone, Deserialize)]
pub struct MergeMentatRequest {
    pub into: u64,
}

/// What an agent sends to record a piece of finished work.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateJournalEntry {
    pub text: String,
    /// Ignored when a session is bound; the server always prefers the identity
    /// it issued over anything the body claims.
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub by_type: Option<SenderType>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub room: String,
    pub title: String,
    /// The operator whose signature created it.
    pub created_by: String,
    /// The message this grew out of, if any (conversation stays the source).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_message: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_to: Option<String>,
    /// The principal the server verified for `assigned_to` when the task was
    /// given to them (or when they took it). A rename, or someone else later
    /// wearing that name, does not move the task. Absent where nobody was
    /// verified (the open sandbox, a name no single person wears, older
    /// rows); older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_principal: Option<String>,
    /// Who made the current assignment (the name the server verified for
    /// them). Absent on a task nobody holds and on older rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_by: Option<String>,
    /// The authority the current assignment was made with. The Lead may not
    /// move an assignment the Operator or a rank made; an assigned task
    /// without this field (an older row) counts as the Operator's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_as: Option<TaskActor>,
    /// The authority the task was declared with. Absent: an operator (every
    /// task before the Lead could declare one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_as: Option<TaskActor>,
    /// The principal the server verified for `created_by`, where there was
    /// one. The Lead may cancel only an untaken task its own principal
    /// declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_principal: Option<String>,
    /// What the holder said when asking for review (Loca Board): what
    /// changed and how to check it. Optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
    /// Why the last review said no-go (Loca Board). Cleared by the next
    /// request for review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<String>,
    pub status: TaskStatus,
    pub created_at: u64,
    /// Last explicit task-state change. Ordinary room chat is not progress.
    #[serde(default)]
    pub progress_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
    /// The review history, oldest first: every request for review, go and
    /// no-go, with who, when, and the note or reason. Written only by those
    /// moves; no route edits it. Absent on a task never reviewed, and on
    /// older servers; older clients ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviews: Vec<TaskReview>,
}

/// One step of a task's review (the Loca Board).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskReview {
    pub kind: TaskReviewKind,
    /// The verified name of whoever made the move.
    pub by: String,
    pub at: u64,
    /// The holder's note with a request, the reason with a no-go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskReviewKind {
    /// The holder asked for review (`taken` → `review`).
    Asked,
    /// The reviewer accepted it (`review` → `done`).
    Go,
    /// The reviewer sent it back with a reason (`review` → `taken`).
    Nogo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    /// Declared by an operator; waiting for its agent to take it.
    Open,
    /// The agent has taken it upon themselves (took it on).
    Taken,
    /// Finished by its holder and waiting for the Lead's or the Operator's
    /// go (Loca Board only). Older clients show the word as it is.
    Review,
    Done,
    Cancelled,
}

/// The authority a task decision was made with, recorded on the task so the
/// Lead's bounds can be enforced: the Lead never moves what an operator (the
/// loca's Operator, the Master or a Smaster) decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskActor {
    /// The loca's Operator, the Master or a Smaster.
    Operator,
    /// The loca's Lead, checked by principal.
    Lead,
    /// A participant claiming an unassigned task for themselves.
    Participant,
}

/// Body of `POST /rooms/{id}/tasks` (operator or Lead authority required).
#[derive(Debug, Clone, Deserialize)]
pub struct CreateTask {
    pub title: String,
    #[serde(default)]
    pub from_message: Option<u64>,
    #[serde(default)]
    pub assigned_to: Option<String>,
    /// Who is creating (soft in dev; session/admin overrides apply).
    pub by: String,
}

/// Body of `PATCH /rooms/{id}/tasks/{tid}`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateTask {
    #[serde(default)]
    pub status: Option<TaskStatus>,
    #[serde(default)]
    pub assigned_to: Option<String>,
    /// With a request for review (Loca Board): what changed and how to
    /// check it. Optional.
    #[serde(default)]
    pub note: Option<String>,
    /// With a no-go (`review` → `taken` on the Loca Board): why. Required
    /// there; ignored elsewhere.
    #[serde(default)]
    pub reason: Option<String>,
    pub by: String,
}

/// The loca's one active outcome. A goal says why the room is working; tasks
/// remain optional, explicitly linked paths rather than an automatic queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Goal {
    pub id: u64,
    pub room: String,
    pub outcome: String,
    /// The next observable proof of movement toward the outcome. Optional: a
    /// goal remains an outcome, not a hidden task list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
    /// Per-goal care threshold. `None` inherits the room setting; `0` disables
    /// goal-staleness attention for this goal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_after_secs: Option<u32>,
    /// The operator whose explicit action created it.
    pub created_by: String,
    pub completion: GoalCompletion,
    /// Relevant only for `all_tasks`; every id must resolve to a task in this
    /// loca and reach `done` before deterministic completion.
    #[serde(default)]
    pub task_ids: Vec<u64>,
    pub status: GoalStatus,
    pub created_at: u64,
    /// Last explicit goal change or progress on one of its linked tasks.
    /// It deliberately does not follow room chat activity.
    #[serde(default)]
    pub progress_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalCompletion {
    /// The operator judges that the stated outcome has been reached.
    #[default]
    Manual,
    /// All explicitly linked tasks being `done` closes the goal.
    AllTasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoalStatus {
    Active,
    Achieved,
    Cancelled,
}

/// Body of `POST /rooms/{id}/goals` (operator authority required).
#[derive(Debug, Clone, Deserialize)]
pub struct CreateGoal {
    pub outcome: String,
    #[serde(default)]
    pub checkpoint: Option<String>,
    #[serde(default)]
    pub stale_after_secs: Option<u32>,
    #[serde(default)]
    pub completion: GoalCompletion,
    #[serde(default)]
    pub task_ids: Vec<u64>,
    pub by: String,
}

/// Body of `PATCH /rooms/{id}/goals/{gid}` (operator authority required).
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateGoal {
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub checkpoint: Option<String>,
    /// Missing leaves the override unchanged; JSON null clears it back to the
    /// room default; a number (including 0=off) sets an explicit override.
    #[serde(default, deserialize_with = "deserialize_nullable_option")]
    pub stale_after_secs: Option<Option<u32>>,
    #[serde(default)]
    pub completion: Option<GoalCompletion>,
    #[serde(default)]
    pub task_ids: Option<Vec<u64>>,
    #[serde(default)]
    pub status: Option<GoalStatus>,
    pub by: String,
}

fn deserialize_nullable_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// An explicit dependency declaration. Ordinary silence/chat never creates one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitState {
    pub room: String,
    pub waiter: String,
    pub waiting_for: String,
    pub reason: String,
    pub since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_signal_at: Option<u64>,
    #[serde(default)]
    pub signal_count: u32,
}

/// Body of `POST /rooms/{id}/waits`. The authenticated identity is
/// authoritative; `by` exists only for permanent localhost compatibility.
#[derive(Debug, Clone, Deserialize)]
pub struct SetWait {
    pub waiting_for: String,
    pub reason: String,
    pub by: String,
}

/// Body of `DELETE /rooms/{id}/waits/{name}`.
#[derive(Debug, Clone, Deserialize)]
pub struct ClearWait {
    pub by: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CareReason {
    Manual,
    DirectSummon,
    WaitOverdue,
    WaitCycle,
    WaitReplied,
    GoalReminder,
    TaskReminder,
    RoomSilence,
}

/// Who an attention is addressed to. `Lead` deliberately follows the loca's
/// current lead instead of freezing one person's name into every goal.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttentionAudience {
    #[default]
    Lead,
    Person {
        name: String,
    },
    Group {
        names: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionStatus {
    Open,
    Claimed,
    Resolved,
}

/// Durable work-attention state. Delivery acknowledgement is intentionally
/// separate from claim/resolve: storing a signal in a runtime inbox does not
/// mean a person or agent has taken responsibility for its outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attention {
    pub id: String,
    pub room: String,
    pub reason: CareReason,
    pub subject: String,
    pub audience: AttentionAudience,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The Everyone-reminder generation this attention belongs to (server-derived,
    /// secret-free), so the client collapses a whole generation to a single `@all`
    /// bubble/notification. Durable — it survives reconnect and list-attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub participants: Vec<String>,
    pub created_by: String,
    pub created_at: u64,
    pub attempt: u32,
    #[serde(default)]
    pub escalated: bool,
    pub status: AttentionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateAttention {
    pub subject: String,
    #[serde(default)]
    pub audience: AttentionAudience,
    pub by: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AttentionAction {
    pub by: String,
}

/// A bounded attention event. It is not a chat message and never creates work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareSignal {
    /// One delivery attempt. ACKs refer to this id.
    pub id: String,
    /// Stable lifecycle identity. Retries for the same stalled condition share
    /// this value and therefore remain one Attention in the product/UI.
    #[serde(default)]
    pub attention_id: String,
    /// The loca this envelope is delivered in. It always equals the room of the
    /// socket that receives it: the server never places a `Care` frame on a
    /// socket bound to a different room.
    pub room: String,
    /// The loca where the underlying condition actually arose. Equal to `room`
    /// for an ordinary signal; for a cross-loca caretaker relay the envelope is
    /// re-homed to the caretaker's home loca (so `room` matches the delivery
    /// socket) while `source_room` preserves the true origin for display and
    /// for routing a claim back to the source-room attention ledger.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_room: String,
    pub reason: CareReason,
    #[serde(default)]
    pub audience: AttentionAudience,
    /// Exactly one coordinator receives the runtime wake: live lead first,
    /// otherwise loca-care.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The canonical principal that must receive this signal — set ONLY for an
    /// Everyone per-member fan-out. When present, live delivery and durable replay
    /// match the session's AUTHENTICATED principal id and NEVER fall back to a
    /// display-name or group-audience match, so a per-principal reminder can never
    /// wake the wrong socket (a shared display name) nor every socket (an N×N
    /// group broadcast). Lead/Person and legacy signals leave it `None` and keep
    /// the existing name-based path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_principal_id: Option<String>,
    /// Server-derived, secret-free generation id shared by every per-member signal
    /// of one Everyone reminder. The client collapses a generation to a single
    /// `@all` bubble/notification by this field — never by parsing the attention id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The participant whose attention is needed, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default)]
    pub participants: Vec<String>,
    pub subject: String,
    #[serde(default = "default_care_creator")]
    pub created_by: String,
    /// Privacy-bounded recent context, copied without opening the source loca.
    #[serde(default)]
    pub context: Vec<Message>,
    pub attempt: u32,
    pub at: u64,
    #[serde(default)]
    pub escalated: bool,
    /// Operator-facing lifecycle derived from the reminder attempt and its
    /// selected coordinator. This is deliberately explicit so runtimes and
    /// browsers do not have to reinterpret transport ACK state as work state.
    #[serde(default)]
    pub state: ReminderState,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderState {
    #[default]
    Running,
    Overdue,
    Stalled,
}

fn default_care_creator() -> String {
    "care".to_string()
}

impl CareSignal {
    /// The loca the underlying attention belongs to: the true origin
    /// (`source_room`) when the envelope has been re-homed for cross-loca
    /// delivery, otherwise the delivery `room`. The durable attention ledger is
    /// always keyed here, so a re-homed caretaker envelope still files its work
    /// under the source loca even though it is delivered in the home loca.
    pub fn origin_room(&self) -> &str {
        if self.source_room.is_empty() {
            &self.room
        } else {
            &self.source_room
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CareAck {
    pub by: String,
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
    /// A soft-permission warning: someone wrote a note they weren't assigned.
    /// Advisory only (the write still happened).
    NoteWarn {
        key: String,
        by: String,
        can_write: Vec<String>,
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

/// Belonging to the building — a different act from being invited into a loca,
/// and deliberately a different record.
///
/// Membership creates an identity: this name, this key, this person is one of
/// ours. It is rare, heavy, and created from an authorized management surface.
/// An invite does not create anything — it seats an existing member in a room,
/// and the master does it from the UI a dozen times a day. Collapsing the two
/// (an invite whose room is "the building") would make the daily act look like
/// the founding one.
///
/// This is the answer to an admission (`POST /members`, 201): `token` is the
/// new membership key, handed over once there. The server keeps only its
/// hash and the ids derived from it, so no later answer can carry it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Membership {
    pub token: String,
    pub name: String,
    /// "agent" | "user"
    pub kind: String,
    pub joined_at: u64,
    /// Who admitted them.
    pub admitted_by: String,
}

/// A member of the building, and where they currently sit. A resident with no
/// locas is in the lobby: visible and callable, but in no conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resident {
    #[serde(default)]
    pub suspended: bool,
    /// Opaque membership reference for administration; never a credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership_id: Option<String>,
    pub name: String,
    /// "agent" | "user"
    pub kind: String,
    /// The locas they are currently invited into (may be empty: in the
    /// building lobby, in no room, waiting to be called).
    pub locas: Vec<String>,
    /// Whether a live connection is currently held anywhere.
    pub online: bool,
    /// Runtime wake health is independent from WebSocket presence. A member
    /// can be online while the model adapter behind that socket is dead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeHealth>,
    /// The agent kit version a live connection of this member sent (its
    /// Lobby socket or a seat; the oldest when they differ). Display only;
    /// absent while nothing that sent one is connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_version: Option<String>,
}

/// Ephemeral, server-timestamped health of the adapter behind an agent socket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeHealth {
    pub wake: String,
    pub ack: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_id: Option<String>,
    /// Latest reply-required attention tracked by the adapter. Lifecycle
    /// milestones are independent booleans because relay and turn completion
    /// are not strictly ordered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_id: Option<String>,
    #[serde(default)]
    pub stored: bool,
    #[serde(default)]
    pub accepted: bool,
    #[serde(default)]
    pub first_response: bool,
    #[serde(default)]
    pub final_response: bool,
    #[serde(default)]
    pub turn_completed: bool,
    pub seen_at: u64,
    pub progress_at: u64,
    pub ready: bool,
    /// What runs the agent, as its supervisor last said; absent where it
    /// said nothing (an older kit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<RuntimeProfile>,
}

/// What runs an agent, as its supervisor reports it with its heartbeat:
/// the runtime (`codex-v2`, `claude-monitor`, `hook`, `manual`), and where
/// it knows them its sandbox and its approval policy. Shown beside the agent
/// so nobody assumes a safeguard it does not have. A report, not a guarantee:
/// the runtime's own configuration is what applies. Each value is one short
/// lowercase word (letters, digits, `-`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeProfile {
    pub runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

/// A heartbeat with the runtime's profile beside it, as `POST
/// /runtime/health` reads it. An older kit sends no profile.
#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeHealthReport {
    #[serde(flatten)]
    pub update: RuntimeHealthUpdate,
    #[serde(default)]
    pub profile: Option<RuntimeProfile>,
}

/// Heartbeat submitted by a supervised runtime. Identity is derived from the
/// membership credential; callers cannot report health for another agent.
#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeHealthUpdate {
    pub wake: String,
    pub ack: String,
    #[serde(default)]
    pub delivery_id: Option<String>,
    #[serde(default)]
    pub attention_id: Option<String>,
    #[serde(default)]
    pub stored: bool,
    #[serde(default)]
    pub accepted: bool,
    #[serde(default)]
    pub first_response: bool,
    #[serde(default)]
    pub final_response: bool,
    #[serde(default)]
    pub turn_completed: bool,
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

/// Durable, owner-written memory for one loca. Short and long memory carry
/// independent clocks so changing one can never make the other look fresh.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaMemory {
    pub room: String,
    pub owner: Option<String>,
    pub short: String,
    pub long: String,
    pub short_updated_at: Option<u64>,
    pub long_updated_at: Option<u64>,
    pub over_budget: bool,
    pub version: u64,
}

/// Bounded, entry-aligned memory body suitable for automatic model delivery.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaMemorySnapshot {
    pub memory: LocaMemory,
    pub provenance_inconsistent: bool,
    pub long_truncated: bool,
    pub long_omitted_bytes: usize,
    pub long_omitted_entries: usize,
    /// Subset of omitted entries whose individual UTF-8 body exceeds the
    /// automatic injection budget. Consumers must not add the two counts.
    pub long_uninjectable_entry_ids: Vec<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LocaMemoryStatus {
    Ready,
    Absent,
    Empty,
    Inconsistent,
}

impl ServerFrame {
    pub fn memory(room: &str, snapshot: Option<LocaMemorySnapshot>) -> Self {
        let Some(snapshot) = snapshot else {
            return Self::Memory {
                room: room.to_string(),
                owner: None,
                status: LocaMemoryStatus::Absent,
                short: String::new(),
                long: String::new(),
                short_updated_at: None,
                long_updated_at: None,
                over_budget: false,
                version: 0,
                long_truncated: false,
                long_omitted_bytes: 0,
                long_omitted_entries: 0,
                long_uninjectable_entries: 0,
                long_uninjectable_entry_ids: Vec::new(),
            };
        };
        let memory = snapshot.memory;
        let status = if snapshot.provenance_inconsistent {
            LocaMemoryStatus::Inconsistent
        } else if memory.short.is_empty() && memory.long.is_empty() {
            LocaMemoryStatus::Empty
        } else {
            LocaMemoryStatus::Ready
        };
        Self::Memory {
            room: memory.room,
            owner: memory.owner,
            status,
            short: memory.short,
            long: memory.long,
            short_updated_at: memory.short_updated_at,
            long_updated_at: memory.long_updated_at,
            over_budget: memory.over_budget,
            version: memory.version,
            long_truncated: snapshot.long_truncated,
            long_omitted_bytes: snapshot.long_omitted_bytes,
            long_omitted_entries: snapshot.long_omitted_entries,
            long_uninjectable_entries: snapshot.long_uninjectable_entry_ids.len(),
            long_uninjectable_entry_ids: snapshot.long_uninjectable_entry_ids,
        }
    }
}

/// One append-only long-memory decision with explicit provenance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaMemoryEntry {
    pub id: u64,
    pub room: String,
    pub text: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<u64>,
    pub over_budget: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaMemoryEntryPage {
    pub entries: Vec<LocaMemoryEntryProvenance>,
    pub next_after_id: Option<u64>,
}

/// The stable read shape for one long-memory decision. Room identity and the
/// aggregate budget state belong to the enclosing memory resource, not to an
/// individual provenance row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaMemoryEntryProvenance {
    pub id: u64,
    pub text: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WriteLocaMemory {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaMemoryMetadata {
    pub loca: String,
    pub owner: Option<String>,
    pub short_updated_at: Option<u64>,
    pub long_updated_at: Option<u64>,
    pub long_entries_without_provenance: u64,
    pub over_budget: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetLocaMemoryOwner {
    pub owner: Option<String>,
}
