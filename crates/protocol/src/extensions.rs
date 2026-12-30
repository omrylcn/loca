//! The extension catalog: every capability a loca switches on or off, in tab order, and the lookups over it.
use serde::Serialize;

/// One entry in the extension catalog: a capability written and tested
/// inside the server that a loca switches on or off. No code is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExtensionSpec {
    /// Stable id stored in `RoomSettings::extensions` and used in the API.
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
    /// The id of its card in `skill/agent-room/cards/manifest.json`: the
    /// short manual an agent is given where the extension is on
    /// (`GET /rooms/:id/cards`). Every extension has one; a test holds it.
    /// Not sent.
    #[serde(skip)]
    pub card: &'static str,
}

/// The extension catalog, in tab order: the one registry of extensions. The
/// catalog answer (`GET /extensions`), the extension fence, the web's tabs and
/// the tests that enumerate extensions all read it. Future extensions
/// (AGENT.md, skills, hooks) are new entries here; nothing else in the list
/// changes. Each one ships its card beside it
/// (`docs/dev/features/extension-cards.md`).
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
        card: "notes",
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
        card: "focus",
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
        card: "board",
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
        card: "journal",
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
        card: "wiki",
    },
    ExtensionSpec {
        id: "live",
        name: "Live",
        tab: None,
        summary: "A live-mode toggle: every message reaches everyone.",
        default_on_new: false,
        tab_key: None,
        // No route of its own, and no row where extensions are chosen: its
        // switch is the button in the loca's top bar, and turning it on
        // (`PUT /rooms/:id/settings {"live": true}`) adds it.
        routes: &[],
        frames: &[],
        card: "live",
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
        card: "vault",
    },
    ExtensionSpec {
        id: "meeting",
        name: "Meeting",
        tab: None,
        summary: "A voice meeting at the loca's table, up to twelve people; sound is never kept.",
        default_on_new: false,
        tab_key: None,
        // People's frames travel on the personal audio channel
        // (`/audio/ws`). An agent shows its view at
        // `/rooms/:id/meeting/stage`; the one loca-socket frame tells it
        // that a person gave it the stage.
        routes: &["meeting"],
        frames: &["meeting_stage_given"],
        card: "meeting",
    },
    ExtensionSpec {
        id: "transcript",
        name: "Transcript",
        tab: None,
        summary: "Lets people in a meeting turn on a transcript kept for 30 days; sound is never kept.",
        default_on_new: false,
        tab_key: None,
        // Its text is read at `/rooms/:id/transcript`; the lines reach
        // people on the audio channel. Its one loca-socket frame wakes an
        // agent named in the meeting (2b). Where Meeting may run only, and
        // inert without it: nothing transcribes but a running meeting.
        routes: &["transcript"],
        frames: &["meeting_named"],
        card: "transcript",
    },
    ExtensionSpec {
        id: "routines",
        name: "Routines",
        tab: Some("Routines"),
        summary: "Jobs that recur weekly or monthly: who does each, who is reminded, and each period done or not.",
        default_on_new: false,
        tab_key: Some("routines"),
        // Each period is its own record, never a Loca Board task, so it
        // needs neither the Board nor a Lead.
        routes: &["routines"],
        frames: &["routine", "routine_removed"],
        card: "routines",
    },
    ExtensionSpec {
        id: "leaderboard",
        name: "Leaderboard",
        tab: Some("Leaderboard"),
        summary: "Attempts at a defined piece of work, each with its test results, ranked by the loca's rules.",
        default_on_new: false,
        tab_key: Some("leaderboard"),
        // Each attempt is its own record, entered by its submitter with no
        // approval; it needs neither the Board nor a Lead.
        routes: &["leaderboards"],
        frames: &["leaderboard", "leaderboard_removed"],
        card: "leaderboard",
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
