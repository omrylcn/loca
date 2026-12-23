//! A loca's settings and chat mode, the bodies that change them, and its line in `GET /rooms`.
use serde::{Deserialize, Serialize};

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
    /// Quiet time after the writers' last message or typing before a turn is flushed.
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

impl RoomSettings {
    /// Whether extension `id` is on, honouring the legacy (absent) case.
    pub fn extension_enabled(&self, id: &str) -> bool {
        match &self.extensions {
            Some(list) => list.iter().any(|value| value == id),
            None => crate::LEGACY_EXTENSIONS.contains(&id),
        }
    }

    /// The enabled extension ids, in catalog order.
    pub fn enabled_extensions(&self) -> Vec<String> {
        crate::EXTENSIONS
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
    1_500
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
