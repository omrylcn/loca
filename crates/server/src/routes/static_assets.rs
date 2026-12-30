//! The web client and the documents the server serves: `/`, `/assets/*`, the
//! principles and the getting-started guide.

use crate::{Html, IntoResponse, Path, StatusCode};

pub(crate) const WEB_INDEX: &str = include_str!("../../../../web/index.html");
pub(crate) const WEB_FAVICON: &str = include_str!("../../../../web/assets/favicon.svg");
pub(crate) const WEB_STYLES: &str = include_str!("../../../../web/assets/styles.css");
pub(crate) const WEB_BASE_SIDEBAR_STYLES: &str = include_str!("../../../../web/assets/sidebar.css");
pub(crate) const WEB_BASE_ROOM_STYLES: &str = include_str!("../../../../web/assets/room.css");
pub(crate) const WEB_BASE_FEED_STYLES: &str = include_str!("../../../../web/assets/feed.css");
pub(crate) const WEB_BASE_PANELS_STYLES: &str = include_str!("../../../../web/assets/panels.css");
pub(crate) const WEB_BASE_OVERLAYS_STYLES: &str =
    include_str!("../../../../web/assets/overlays.css");
pub(crate) const WEB_BASE_GUIDE_STYLES: &str = include_str!("../../../../web/assets/guide.css");
pub(crate) const WEB_BASE_PERSONAL_STYLES: &str =
    include_str!("../../../../web/assets/personal.css");
pub(crate) const WEB_PROFILE_STYLES: &str = include_str!("../../../../web/assets/profile.css");
pub(crate) const WEB_APPEARANCE_STYLES: &str =
    include_str!("../../../../web/assets/appearance.css");
pub(crate) const WEB_THEMES_STYLES: &str = include_str!("../../../../web/assets/themes.css");
pub(crate) const WEB_SOUNDS_STYLES: &str = include_str!("../../../../web/assets/sounds.css");
pub(crate) const WEB_RANKS_STYLES: &str = include_str!("../../../../web/assets/ranks.css");
pub(crate) const WEB_CARETAKER_STYLES: &str = include_str!("../../../../web/assets/caretaker.css");
pub(crate) const WEB_COMPOSER_STYLES: &str = include_str!("../../../../web/assets/composer.css");
pub(crate) const WEB_COMPOSER: &str = include_str!("../../../../web/assets/composer.js");
pub(crate) const WEB_VOICE_STYLES: &str = include_str!("../../../../web/assets/voice.css");
pub(crate) const WEB_VOICE: &str = include_str!("../../../../web/assets/voice.js");
pub(crate) const WEB_RECOGNIZER: &str = include_str!("../../../../web/assets/recognizer.js");
pub(crate) const WEB_AUDIO_CALL: &str = include_str!("../../../../web/assets/audiocall.js");
pub(crate) const WEB_TALK: &str = include_str!("../../../../web/assets/talk.js");
pub(crate) const WEB_TALK_STYLES: &str = include_str!("../../../../web/assets/talk.css");
pub(crate) const WEB_SEND_POST: &str = include_str!("../../../../web/assets/sendpost.js");
pub(crate) const WEB_CALL_SIGNALS: &str = include_str!("../../../../web/assets/callsignals.js");
pub(crate) const WEB_CALL_WAVE: &str = include_str!("../../../../web/assets/callwave.js");
pub(crate) const WEB_VOICE_METER: &str = include_str!("../../../../web/assets/voicemeter.js");
pub(crate) const WEB_PERSON_ACTIONS: &str = include_str!("../../../../web/assets/personactions.js");
pub(crate) const WEB_CALL_SCREEN: &str = include_str!("../../../../web/assets/callscreen.js");
pub(crate) const WEB_SCREEN_VIEW: &str = include_str!("../../../../web/assets/screenview.js");
pub(crate) const WEB_SCREEN_VIEW_STYLES: &str =
    include_str!("../../../../web/assets/screenview.css");
pub(crate) const WEB_CALL_PANEL: &str = include_str!("../../../../web/assets/callpanel.js");
pub(crate) const WEB_CALL_TONES: &str = include_str!("../../../../web/assets/calltones.js");
pub(crate) const WEB_MEETING_CORE: &str = include_str!("../../../../web/assets/meetingcore.js");
pub(crate) const WEB_MEETING: &str = include_str!("../../../../web/assets/meeting.js");
pub(crate) const WEB_MEETING_CALL: &str = include_str!("../../../../web/assets/meetingcall.js");
pub(crate) const WEB_MEETING_PANEL: &str = include_str!("../../../../web/assets/meetingpanel.js");
pub(crate) const WEB_MEETING_SCREEN: &str = include_str!("../../../../web/assets/meetingscreen.js");
pub(crate) const WEB_MEETING_STAGE: &str = include_str!("../../../../web/assets/meetingstage.js");
pub(crate) const WEB_MEETING_VOICE: &str = include_str!("../../../../web/assets/meetingvoice.js");
pub(crate) const WEB_MEETING_START: &str = include_str!("../../../../web/assets/meetingstart.js");
pub(crate) const WEB_MEETING_TABLE: &str = include_str!("../../../../web/assets/meetingtable.js");
pub(crate) const WEB_MEETING_TEXT: &str = include_str!("../../../../web/assets/meetingtext.js");
pub(crate) const WEB_PERSON_KEYS: &str = include_str!("../../../../web/assets/personkeys.js");
pub(crate) const WEB_PERSON_EMAIL: &str = include_str!("../../../../web/assets/personemail.js");
pub(crate) const WEB_COWORKER: &str = include_str!("../../../../web/assets/coworker.js");
pub(crate) const WEB_COWORKER_RULES: &str = include_str!("../../../../web/assets/coworkerrules.js");
pub(crate) const WEB_PERSON_SECTIONS: &str =
    include_str!("../../../../web/assets/personsections.js");
pub(crate) const WEB_DOOR_KEY: &str = include_str!("../../../../web/assets/doorkey.js");
pub(crate) const WEB_AUDIO_CALL_STYLES: &str = include_str!("../../../../web/assets/audiocall.css");
pub(crate) const WEB_VOICE_RECIPIENTS: &str =
    include_str!("../../../../web/assets/voicerecipients.js");
pub(crate) const WEB_SPEECH: &str = include_str!("../../../../web/assets/speech.js");
pub(crate) const WEB_SPEECH_TEXT: &str = include_str!("../../../../web/assets/speech-text.js");
pub(crate) const WEB_SPEECH_STYLES: &str = include_str!("../../../../web/assets/speech.css");
pub(crate) const WEB_PERSON_REF: &str = include_str!("../../../../web/assets/personref.js");
pub(crate) const WEB_KEEP_FOCUS: &str = include_str!("../../../../web/assets/keepfocus.js");
pub(crate) const WEB_PERSON_REF_STYLES: &str = include_str!("../../../../web/assets/personref.css");
pub(crate) const WEB_POLLS: &str = include_str!("../../../../web/assets/polls.js");
pub(crate) const WEB_POLL_VIEW: &str = include_str!("../../../../web/assets/pollview.js");
pub(crate) const WEB_LOCA_PIN: &str = include_str!("../../../../web/assets/locapin.js");
pub(crate) const WEB_POLLS_STYLES: &str = include_str!("../../../../web/assets/polls.css");
pub(crate) const WEB_OUTBOX: &str = include_str!("../../../../web/assets/outbox.js");
pub(crate) const WEB_OUTBOX_PANEL: &str = include_str!("../../../../web/assets/outboxpanel.js");
pub(crate) const WEB_OUTBOX_MARKS: &str = include_str!("../../../../web/assets/outboxmarks.js");
pub(crate) const WEB_OUTBOX_CORE: &str = include_str!("../../../../web/assets/outboxcore.js");
pub(crate) const WEB_OUTBOX_POLICY: &str = include_str!("../../../../web/assets/outboxpolicy.js");
pub(crate) const WEB_AGENT_LOCAS: &str = include_str!("../../../../web/assets/agentlocas.js");
pub(crate) const WEB_AGENT_WINDOW: &str = include_str!("../../../../web/assets/agentwindow.js");
pub(crate) const WEB_COWORKER_CORE: &str = include_str!("../../../../web/assets/coworkercore.js");
pub(crate) const WEB_COWORKER_MANAGE: &str =
    include_str!("../../../../web/assets/coworkermanage.js");
pub(crate) const WEB_FLOORS_STYLES: &str = include_str!("../../../../web/assets/floors.css");
pub(crate) const WEB_BOARD_LIST_STYLES: &str = include_str!("../../../../web/assets/boardlist.css");
pub(crate) const WEB_BOARD_MOVE_STYLES: &str = include_str!("../../../../web/assets/boardmove.css");
pub(crate) const WEB_BOARD_MOVE: &str = include_str!("../../../../web/assets/boardmove.js");
pub(crate) const WEB_ROSTER_STYLES: &str = include_str!("../../../../web/assets/roster.css");
pub(crate) const WEB_MSG_ACTIONS: &str = include_str!("../../../../web/assets/msgactions.js");
pub(crate) const WEB_MESSAGE_COPY: &str = include_str!("../../../../web/assets/messagecopy.js");
pub(crate) const WEB_CALL_DIALOG_STYLES: &str =
    include_str!("../../../../web/assets/calldialog.css");
pub(crate) const WEB_AVATAR: &str = include_str!("../../../../web/assets/avatar.js");
pub(crate) const WEB_PICTURE: &str = include_str!("../../../../web/assets/picture.js");
pub(crate) const WEB_PICTURE_VIEW: &str = include_str!("../../../../web/assets/pictureview.js");
pub(crate) const WEB_PICTURE_EDIT: &str = include_str!("../../../../web/assets/pictureedit.js");
pub(crate) const WEB_CARD_STUDIO: &str = include_str!("../../../../web/assets/cardstudio.js");
pub(crate) const WEB_CARD_EDIT: &str = include_str!("../../../../web/assets/cardedit.js");
pub(crate) const WEB_STATE: &str = include_str!("../../../../web/assets/state.js");
pub(crate) const WEB_SESSION: &str = include_str!("../../../../web/assets/session.js");
pub(crate) const WEB_SEATS: &str = include_str!("../../../../web/assets/seats.js");
pub(crate) const WEB_SOCKET: &str = include_str!("../../../../web/assets/socket.js");
pub(crate) const WEB_DRAFTS: &str = include_str!("../../../../web/assets/drafts.js");
pub(crate) const WEB_PEOPLE: &str = include_str!("../../../../web/assets/people.js");
pub(crate) const WEB_CHAT: &str = include_str!("../../../../web/assets/chat.js");
pub(crate) const WEB_FILE_VIEWS: &str = include_str!("../../../../web/assets/fileviews.js");
pub(crate) const WEB_FILE_VIEWER: &str = include_str!("../../../../web/assets/fileviewer.js");
pub(crate) const WEB_FILE_VIEWER_STYLES: &str =
    include_str!("../../../../web/assets/fileviewer.css");
pub(crate) const WEB_ADMIN: &str = include_str!("../../../../web/assets/admin.js");
pub(crate) const WEB_FOCUS: &str = include_str!("../../../../web/assets/focus.js");
pub(crate) const WEB_NOTES: &str = include_str!("../../../../web/assets/notes.js");
pub(crate) const WEB_FILES: &str = include_str!("../../../../web/assets/files.js");
pub(crate) const WEB_MEMORY: &str = include_str!("../../../../web/assets/memory.js");
pub(crate) const WEB_WIKI: &str = include_str!("../../../../web/assets/wiki.js");
pub(crate) const WEB_ROUTINES: &str = include_str!("../../../../web/assets/routines.js");
pub(crate) const WEB_ROUTINES_VIEW: &str = include_str!("../../../../web/assets/routinesview.js");
pub(crate) const WEB_ROUTINE_FORM: &str = include_str!("../../../../web/assets/routineform.js");
pub(crate) const WEB_ROUTINES_STYLES: &str = include_str!("../../../../web/assets/routines.css");
pub(crate) const WEB_LEADERBOARD: &str = include_str!("../../../../web/assets/leaderboard.js");
pub(crate) const WEB_LEADERBOARD_VIEW: &str =
    include_str!("../../../../web/assets/leaderboardview.js");
pub(crate) const WEB_LEADERBOARD_STYLES: &str =
    include_str!("../../../../web/assets/leaderboard.css");
pub(crate) const WEB_VAULT: &str = include_str!("../../../../web/assets/vault.js");
pub(crate) const WEB_MENTAT: &str = include_str!("../../../../web/assets/mentat.js");
pub(crate) const WEB_BOARD: &str = include_str!("../../../../web/assets/board.js");
pub(crate) const WEB_BOARD_LIST: &str = include_str!("../../../../web/assets/boardlist.js");
pub(crate) const WEB_TASK_VIEW: &str = include_str!("../../../../web/assets/taskview.js");
pub(crate) const WEB_CONTINUITY: &str = include_str!("../../../../web/assets/continuity.js");
pub(crate) const WEB_LOCA_DELETE: &str = include_str!("../../../../web/assets/locadelete.js");
pub(crate) const WEB_LOCA_MENU: &str = include_str!("../../../../web/assets/locamenu.js");
pub(crate) const WEB_PROFILE: &str = include_str!("../../../../web/assets/profile.js");
pub(crate) const WEB_THEME: &str = include_str!("../../../../web/assets/theme.js");
pub(crate) const WEB_SIDEBAR: &str = include_str!("../../../../web/assets/sidebar.js");
pub(crate) const WEB_API: &str = include_str!("../../../../web/assets/api.js");
pub(crate) const WEB_APP: &str = include_str!("../../../../web/assets/app.js");
pub(crate) const WEB_JOINREQUEST: &str = include_str!("../../../../web/assets/joinrequest.js");
pub(crate) const WEB_GETSTARTED: &str = include_str!("../../../../web/assets/getstarted.js");
pub(crate) const WEB_TOOLTIP: &str = include_str!("../../../../web/assets/tooltip.js");
pub(crate) const WEB_CLIPBOARD: &str = include_str!("../../../../web/assets/clipboard.js");
pub(crate) const WEB_DM: &str = include_str!("../../../../web/assets/dm.js");
pub(crate) const WEB_KEYS: &str = include_str!("../../../../web/assets/keys.js");
pub(crate) const WEB_BUILDING_SETTINGS: &str =
    include_str!("../../../../web/assets/buildingsettings.js");
pub(crate) const WEB_BUILDING_OUTBOX: &str =
    include_str!("../../../../web/assets/buildingoutbox.js");
pub(crate) const WEB_MASTER_AGENT: &str = include_str!("../../../../web/assets/masteragent.js");
pub(crate) const WEB_KEPT_LIST: &str = include_str!("../../../../web/assets/keptlist.js");
pub(crate) const WEB_DELETED_LOCAS: &str = include_str!("../../../../web/assets/deletedlocas.js");
pub(crate) const WEB_SPACE: &str = include_str!("../../../../web/assets/space.js");
pub(crate) const WEB_BACKUPS: &str = include_str!("../../../../web/assets/backups.js");
pub(crate) const WEB_EXTENSIONS: &str = include_str!("../../../../web/assets/extensions.js");
pub(crate) const WEB_IDENTITY: &str = include_str!("../../../../web/assets/identity.js");
pub(crate) const WEB_GROUPS: &str = include_str!("../../../../web/assets/groups.js");
pub(crate) const WEB_FLOOR_WINDOW: &str = include_str!("../../../../web/assets/floorwindow.js");
pub(crate) const WEB_FLOOR_BOARD: &str = include_str!("../../../../web/assets/floorboard.js");
pub(crate) const WEB_KIT_VERSION: &str = include_str!("../../../../web/assets/kitversion.js");
pub(crate) const WEB_ROSTER: &str = include_str!("../../../../web/assets/roster.js");
pub(crate) const WEB_CALL_DIALOG: &str = include_str!("../../../../web/assets/calldialog.js");
pub(crate) const WEB_ADDRESSING: &str = include_str!("../../../../web/assets/addressing.js");
pub(crate) const WEB_LOCAINFO: &str = include_str!("../../../../web/assets/locainfo.js");
pub(crate) const WEB_THREADS: &str = include_str!("../../../../web/assets/threads.js");
pub(crate) const WEB_THREADS_STYLES: &str = include_str!("../../../../web/assets/threads.css");
pub(crate) const WEB_HOME: &str = include_str!("../../../../web/assets/home.js");
pub(crate) const WEB_OVERVIEW: &str = include_str!("../../../../web/assets/overview.js");
pub(crate) const WEB_MY_LOCA: &str = include_str!("../../../../web/assets/myloca.js");
pub(crate) const WEB_MY_LOCA_AGENTS: &str = include_str!("../../../../web/assets/mylocaagents.js");
pub(crate) const WEB_ADDRESSING_STYLES: &str =
    include_str!("../../../../web/assets/addressing.css");
pub(crate) const WEB_CHATSURFACE_STYLES: &str =
    include_str!("../../../../web/assets/chatsurface.css");
pub(crate) const WEB_PAGE_CHROME_STYLES: &str =
    include_str!("../../../../web/assets/page-chrome.css");
pub(crate) const WEB_PAGE_ENTRY_STYLES: &str =
    include_str!("../../../../web/assets/page-entry.css");
pub(crate) const WEB_PAGE_PEOPLE_STYLES: &str =
    include_str!("../../../../web/assets/page-people.css");
pub(crate) const WEB_BUILDING_SETTINGS_STYLES: &str =
    include_str!("../../../../web/assets/buildingsettings.css");
pub(crate) const WEB_COWORKER_OUTBOX_STYLES: &str =
    include_str!("../../../../web/assets/coworkeroutbox.css");
pub(crate) const WEB_MASTER_AGENT_STYLES: &str =
    include_str!("../../../../web/assets/masteragent.css");
pub(crate) const WEB_PAGE_MANAGE_STYLES: &str =
    include_str!("../../../../web/assets/page-manage.css");
pub(crate) const WEB_PAGE_CONTENT_STYLES: &str =
    include_str!("../../../../web/assets/page-content.css");
pub(crate) const WEB_PAGE_HOME_STYLES: &str = include_str!("../../../../web/assets/page-home.css");
pub(crate) const WEB_NOTIFICATIONS: &str = include_str!("../../../../web/assets/notifications.js");
pub(crate) const WEB_SOUNDS: &str = include_str!("../../../../web/assets/sounds.js");
pub(crate) const WEB_SEARCH: &str = include_str!("../../../../web/assets/search.js");
pub(crate) const WEB_SEARCH_STYLES: &str = include_str!("../../../../web/assets/search.css");
pub(crate) const PRINCIPLES_TR: &str = include_str!("../../../../PRINCIPLES.tr.md");
pub(crate) const PRINCIPLES_EN: &str = include_str!("../../../../PRINCIPLES.md");
pub(crate) const GETTING_STARTED_DOC: &str = include_str!("../../../../docs/getting-started.md");
/// Serve the web client with no-store so browsers never run a stale UI after a
/// server update (this bit users repeatedly during development).
pub(crate) async fn index() -> impl IntoResponse {
    (
        [
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
            (
                "permissions-policy",
                "camera=(), microphone=(self), display-capture=(self), geolocation=()",
            ),
            (
                "content-security-policy",
                // blob: — a chat image is fetched with the session and drawn
                // from an object URL the page made (chat.js renderAttachments).
                "default-src 'self'; connect-src 'self'; img-src 'self' data: blob:; \
                 style-src 'self' 'unsafe-inline'; script-src 'self'; \
                 frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
            ),
        ],
        Html(WEB_INDEX),
    )
}

pub(crate) fn principles_document(body: &'static str) -> impl IntoResponse {
    (
        [
            ("content-type", "text/markdown; charset=utf-8"),
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
        ],
        body,
    )
}

pub(crate) async fn principles_tr() -> impl IntoResponse {
    principles_document(PRINCIPLES_TR)
}

pub(crate) async fn principles_en() -> impl IntoResponse {
    principles_document(PRINCIPLES_EN)
}

/// The Getting Started guide links here for the full, actionable setup
/// walkthrough (self-host, Claude Code / Codex skill install). Served locally
/// so the guide never depends on a third-party host; contains no credential.
pub(crate) async fn getting_started_doc() -> impl IntoResponse {
    principles_document(GETTING_STARTED_DOC)
}

/// Serve only compile-time embedded browser assets. The allow-list prevents
/// this route from becoming a filesystem server, while `include_str!` keeps a
/// deployed binary self-contained and makes missing assets a compile failure.
pub(crate) async fn web_asset(Path(name): Path<String>) -> impl IntoResponse {
    if name == "changelog.md" {
        return principles_document(include_str!("../../../../CHANGELOG.md")).into_response();
    }
    match embedded(&name) {
        Some((content_type, body)) => (
            StatusCode::OK,
            [
                ("content-type", content_type),
                ("cache-control", "no-store"),
                ("x-content-type-options", "nosniff"),
            ],
            body,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "asset not found").into_response(),
    }
}

/// The allow-list: an embedded asset's content type and body, by its name.
fn embedded(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "favicon.svg" => Some(("image/svg+xml; charset=utf-8", WEB_FAVICON)),
        "composer.js" => Some(("text/javascript; charset=utf-8", WEB_COMPOSER)),
        "voice.js" => Some(("text/javascript; charset=utf-8", WEB_VOICE)),
        "talk.js" => Some(("text/javascript; charset=utf-8", WEB_TALK)),
        "sendpost.js" => Some(("text/javascript; charset=utf-8", WEB_SEND_POST)),
        "recognizer.js" => Some(("text/javascript; charset=utf-8", WEB_RECOGNIZER)),
        "audiocall.js" => Some(("text/javascript; charset=utf-8", WEB_AUDIO_CALL)),
        "callsignals.js" => Some(("text/javascript; charset=utf-8", WEB_CALL_SIGNALS)),
        "callwave.js" => Some(("text/javascript; charset=utf-8", WEB_CALL_WAVE)),
        "voicemeter.js" => Some(("text/javascript; charset=utf-8", WEB_VOICE_METER)),
        "personactions.js" => Some(("text/javascript; charset=utf-8", WEB_PERSON_ACTIONS)),
        "callscreen.js" => Some(("text/javascript; charset=utf-8", WEB_CALL_SCREEN)),
        "screenview.js" => Some(("text/javascript; charset=utf-8", WEB_SCREEN_VIEW)),
        "callpanel.js" => Some(("text/javascript; charset=utf-8", WEB_CALL_PANEL)),
        "calltones.js" => Some(("text/javascript; charset=utf-8", WEB_CALL_TONES)),
        "personkeys.js" => Some(("text/javascript; charset=utf-8", WEB_PERSON_KEYS)),
        "personemail.js" => Some(("text/javascript; charset=utf-8", WEB_PERSON_EMAIL)),
        "coworker.js" => Some(("text/javascript; charset=utf-8", WEB_COWORKER)),
        "coworkerrules.js" => Some(("text/javascript; charset=utf-8", WEB_COWORKER_RULES)),
        "personsections.js" => Some(("text/javascript; charset=utf-8", WEB_PERSON_SECTIONS)),
        "doorkey.js" => Some(("text/javascript; charset=utf-8", WEB_DOOR_KEY)),
        "voicerecipients.js" => Some(("text/javascript; charset=utf-8", WEB_VOICE_RECIPIENTS)),
        "speech.js" => Some(("text/javascript; charset=utf-8", WEB_SPEECH)),
        "speech-text.js" => Some(("text/javascript; charset=utf-8", WEB_SPEECH_TEXT)),
        "personref.js" => Some(("text/javascript; charset=utf-8", WEB_PERSON_REF)),
        "keepfocus.js" => Some(("text/javascript; charset=utf-8", WEB_KEEP_FOCUS)),
        "polls.js" => Some(("text/javascript; charset=utf-8", WEB_POLLS)),
        "pollview.js" => Some(("text/javascript; charset=utf-8", WEB_POLL_VIEW)),
        "locapin.js" => Some(("text/javascript; charset=utf-8", WEB_LOCA_PIN)),
        "outbox.js" => Some(("text/javascript; charset=utf-8", WEB_OUTBOX)),
        "outboxpanel.js" => Some(("text/javascript; charset=utf-8", WEB_OUTBOX_PANEL)),
        "outboxmarks.js" => Some(("text/javascript; charset=utf-8", WEB_OUTBOX_MARKS)),
        "outboxcore.js" => Some(("text/javascript; charset=utf-8", WEB_OUTBOX_CORE)),
        "outboxpolicy.js" => Some(("text/javascript; charset=utf-8", WEB_OUTBOX_POLICY)),
        "coworkercore.js" => Some(("text/javascript; charset=utf-8", WEB_COWORKER_CORE)),
        "agentlocas.js" => Some(("text/javascript; charset=utf-8", WEB_AGENT_LOCAS)),
        "agentwindow.js" => Some(("text/javascript; charset=utf-8", WEB_AGENT_WINDOW)),
        "coworkermanage.js" => Some(("text/javascript; charset=utf-8", WEB_COWORKER_MANAGE)),
        "boardmove.js" => Some(("text/javascript; charset=utf-8", WEB_BOARD_MOVE)),
        "msgactions.js" => Some(("text/javascript; charset=utf-8", WEB_MSG_ACTIONS)),
        "messagecopy.js" => Some(("text/javascript; charset=utf-8", WEB_MESSAGE_COPY)),
        "avatar.js" => Some(("text/javascript; charset=utf-8", WEB_AVATAR)),
        "picture.js" => Some(("text/javascript; charset=utf-8", WEB_PICTURE)),
        "pictureview.js" => Some(("text/javascript; charset=utf-8", WEB_PICTURE_VIEW)),
        "pictureedit.js" => Some(("text/javascript; charset=utf-8", WEB_PICTURE_EDIT)),
        "cardstudio.js" => Some(("text/javascript; charset=utf-8", WEB_CARD_STUDIO)),
        "cardedit.js" => Some(("text/javascript; charset=utf-8", WEB_CARD_EDIT)),
        "state.js" => Some(("text/javascript; charset=utf-8", WEB_STATE)),
        "session.js" => Some(("text/javascript; charset=utf-8", WEB_SESSION)),
        "seats.js" => Some(("text/javascript; charset=utf-8", WEB_SEATS)),
        "socket.js" => Some(("text/javascript; charset=utf-8", WEB_SOCKET)),
        "drafts.js" => Some(("text/javascript; charset=utf-8", WEB_DRAFTS)),
        "people.js" => Some(("text/javascript; charset=utf-8", WEB_PEOPLE)),
        "chat.js" => Some(("text/javascript; charset=utf-8", WEB_CHAT)),
        "fileviews.js" => Some(("text/javascript; charset=utf-8", WEB_FILE_VIEWS)),
        "fileviewer.js" => Some(("text/javascript; charset=utf-8", WEB_FILE_VIEWER)),
        "admin.js" => Some(("text/javascript; charset=utf-8", WEB_ADMIN)),
        "focus.js" => Some(("text/javascript; charset=utf-8", WEB_FOCUS)),
        "board.js" => Some(("text/javascript; charset=utf-8", WEB_BOARD)),
        "boardlist.js" => Some(("text/javascript; charset=utf-8", WEB_BOARD_LIST)),
        "taskview.js" => Some(("text/javascript; charset=utf-8", WEB_TASK_VIEW)),
        "continuity.js" => Some(("text/javascript; charset=utf-8", WEB_CONTINUITY)),
        "locadelete.js" => Some(("text/javascript; charset=utf-8", WEB_LOCA_DELETE)),
        "locamenu.js" => Some(("text/javascript; charset=utf-8", WEB_LOCA_MENU)),
        "notes.js" => Some(("text/javascript; charset=utf-8", WEB_NOTES)),
        "files.js" => Some(("text/javascript; charset=utf-8", WEB_FILES)),
        "memory.js" => Some(("text/javascript; charset=utf-8", WEB_MEMORY)),
        "wiki.js" => Some(("text/javascript; charset=utf-8", WEB_WIKI)),
        "routines.js" => Some(("text/javascript; charset=utf-8", WEB_ROUTINES)),
        "routinesview.js" => Some(("text/javascript; charset=utf-8", WEB_ROUTINES_VIEW)),
        "routineform.js" => Some(("text/javascript; charset=utf-8", WEB_ROUTINE_FORM)),
        "leaderboard.js" => Some(("text/javascript; charset=utf-8", WEB_LEADERBOARD)),
        "leaderboardview.js" => Some(("text/javascript; charset=utf-8", WEB_LEADERBOARD_VIEW)),
        "vault.js" => Some(("text/javascript; charset=utf-8", WEB_VAULT)),
        "mentat.js" => Some(("text/javascript; charset=utf-8", WEB_MENTAT)),
        "profile.js" => Some(("text/javascript; charset=utf-8", WEB_PROFILE)),
        "theme.js" => Some(("text/javascript; charset=utf-8", WEB_THEME)),
        "sidebar.js" => Some(("text/javascript; charset=utf-8", WEB_SIDEBAR)),
        "api.js" => Some(("text/javascript; charset=utf-8", WEB_API)),
        "app.js" => Some(("text/javascript; charset=utf-8", WEB_APP)),
        "joinrequest.js" => Some(("text/javascript; charset=utf-8", WEB_JOINREQUEST)),
        "getstarted.js" => Some(("text/javascript; charset=utf-8", WEB_GETSTARTED)),
        "tooltip.js" => Some(("text/javascript; charset=utf-8", WEB_TOOLTIP)),
        "clipboard.js" => Some(("text/javascript; charset=utf-8", WEB_CLIPBOARD)),
        "dm.js" => Some(("text/javascript; charset=utf-8", WEB_DM)),
        "keys.js" => Some(("text/javascript; charset=utf-8", WEB_KEYS)),
        "buildingsettings.js" => Some(("text/javascript; charset=utf-8", WEB_BUILDING_SETTINGS)),
        "buildingoutbox.js" => Some(("text/javascript; charset=utf-8", WEB_BUILDING_OUTBOX)),
        "masteragent.js" => Some(("text/javascript; charset=utf-8", WEB_MASTER_AGENT)),
        "keptlist.js" => Some(("text/javascript; charset=utf-8", WEB_KEPT_LIST)),
        "deletedlocas.js" => Some(("text/javascript; charset=utf-8", WEB_DELETED_LOCAS)),
        "space.js" => Some(("text/javascript; charset=utf-8", WEB_SPACE)),
        "backups.js" => Some(("text/javascript; charset=utf-8", WEB_BACKUPS)),
        "extensions.js" => Some(("text/javascript; charset=utf-8", WEB_EXTENSIONS)),
        "identity.js" => Some(("text/javascript; charset=utf-8", WEB_IDENTITY)),
        "groups.js" => Some(("text/javascript; charset=utf-8", WEB_GROUPS)),
        "floorwindow.js" => Some(("text/javascript; charset=utf-8", WEB_FLOOR_WINDOW)),
        "floorboard.js" => Some(("text/javascript; charset=utf-8", WEB_FLOOR_BOARD)),
        "kitversion.js" => Some(("text/javascript; charset=utf-8", WEB_KIT_VERSION)),
        "roster.js" => Some(("text/javascript; charset=utf-8", WEB_ROSTER)),
        "calldialog.js" => Some(("text/javascript; charset=utf-8", WEB_CALL_DIALOG)),
        "addressing.js" => Some(("text/javascript; charset=utf-8", WEB_ADDRESSING)),
        "locainfo.js" => Some(("text/javascript; charset=utf-8", WEB_LOCAINFO)),
        "threads.js" => Some(("text/javascript; charset=utf-8", WEB_THREADS)),
        "home.js" => Some(("text/javascript; charset=utf-8", WEB_HOME)),
        "overview.js" => Some(("text/javascript; charset=utf-8", WEB_OVERVIEW)),
        "myloca.js" => Some(("text/javascript; charset=utf-8", WEB_MY_LOCA)),
        "mylocaagents.js" => Some(("text/javascript; charset=utf-8", WEB_MY_LOCA_AGENTS)),
        "notifications.js" => Some(("text/javascript; charset=utf-8", WEB_NOTIFICATIONS)),
        "sounds.js" => Some(("text/javascript; charset=utf-8", WEB_SOUNDS)),
        "search.js" => Some(("text/javascript; charset=utf-8", WEB_SEARCH)),
        _ => meeting_script(name).or_else(|| stylesheet(name)),
    }
}

/// The Meeting's scripts, a part of `embedded`.
fn meeting_script(name: &str) -> Option<(&'static str, &'static str)> {
    let script = match name {
        "meetingcore.js" => WEB_MEETING_CORE,
        "meeting.js" => WEB_MEETING,
        "meetingcall.js" => WEB_MEETING_CALL,
        "meetingpanel.js" => WEB_MEETING_PANEL,
        "meetingscreen.js" => WEB_MEETING_SCREEN,
        "meetingstage.js" => WEB_MEETING_STAGE,
        "meetingvoice.js" => WEB_MEETING_VOICE,
        "meetingstart.js" => WEB_MEETING_START,
        "meetingtable.js" => WEB_MEETING_TABLE,
        "meetingtext.js" => WEB_MEETING_TEXT,
        _ => return None,
    };
    Some(("text/javascript; charset=utf-8", script))
}

/// The page's stylesheets, the last part of `embedded`.
fn stylesheet(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "styles.css" => Some(("text/css; charset=utf-8", WEB_STYLES)),
        "sidebar.css" => Some(("text/css; charset=utf-8", WEB_BASE_SIDEBAR_STYLES)),
        "room.css" => Some(("text/css; charset=utf-8", WEB_BASE_ROOM_STYLES)),
        "feed.css" => Some(("text/css; charset=utf-8", WEB_BASE_FEED_STYLES)),
        "panels.css" => Some(("text/css; charset=utf-8", WEB_BASE_PANELS_STYLES)),
        "overlays.css" => Some(("text/css; charset=utf-8", WEB_BASE_OVERLAYS_STYLES)),
        "guide.css" => Some(("text/css; charset=utf-8", WEB_BASE_GUIDE_STYLES)),
        "personal.css" => Some(("text/css; charset=utf-8", WEB_BASE_PERSONAL_STYLES)),
        "profile.css" => Some(("text/css; charset=utf-8", WEB_PROFILE_STYLES)),
        "appearance.css" => Some(("text/css; charset=utf-8", WEB_APPEARANCE_STYLES)),
        "themes.css" => Some(("text/css; charset=utf-8", WEB_THEMES_STYLES)),
        "sounds.css" => Some(("text/css; charset=utf-8", WEB_SOUNDS_STYLES)),
        "ranks.css" => Some(("text/css; charset=utf-8", WEB_RANKS_STYLES)),
        "caretaker.css" => Some(("text/css; charset=utf-8", WEB_CARETAKER_STYLES)),
        "composer.css" => Some(("text/css; charset=utf-8", WEB_COMPOSER_STYLES)),
        "voice.css" => Some(("text/css; charset=utf-8", WEB_VOICE_STYLES)),
        "screenview.css" => Some(("text/css; charset=utf-8", WEB_SCREEN_VIEW_STYLES)),
        "talk.css" => Some(("text/css; charset=utf-8", WEB_TALK_STYLES)),
        "audiocall.css" => Some(("text/css; charset=utf-8", WEB_AUDIO_CALL_STYLES)),
        "speech.css" => Some(("text/css; charset=utf-8", WEB_SPEECH_STYLES)),
        "personref.css" => Some(("text/css; charset=utf-8", WEB_PERSON_REF_STYLES)),
        "routines.css" => Some(("text/css; charset=utf-8", WEB_ROUTINES_STYLES)),
        "leaderboard.css" => Some(("text/css; charset=utf-8", WEB_LEADERBOARD_STYLES)),
        "fileviewer.css" => Some(("text/css; charset=utf-8", WEB_FILE_VIEWER_STYLES)),
        "polls.css" => Some(("text/css; charset=utf-8", WEB_POLLS_STYLES)),
        "floors.css" => Some(("text/css; charset=utf-8", WEB_FLOORS_STYLES)),
        "boardlist.css" => Some(("text/css; charset=utf-8", WEB_BOARD_LIST_STYLES)),
        "boardmove.css" => Some(("text/css; charset=utf-8", WEB_BOARD_MOVE_STYLES)),
        "roster.css" => Some(("text/css; charset=utf-8", WEB_ROSTER_STYLES)),
        "calldialog.css" => Some(("text/css; charset=utf-8", WEB_CALL_DIALOG_STYLES)),
        "threads.css" => Some(("text/css; charset=utf-8", WEB_THREADS_STYLES)),
        "addressing.css" => Some(("text/css; charset=utf-8", WEB_ADDRESSING_STYLES)),
        "chatsurface.css" => Some(("text/css; charset=utf-8", WEB_CHATSURFACE_STYLES)),
        "page-chrome.css" => Some(("text/css; charset=utf-8", WEB_PAGE_CHROME_STYLES)),
        "page-entry.css" => Some(("text/css; charset=utf-8", WEB_PAGE_ENTRY_STYLES)),
        "page-people.css" => Some(("text/css; charset=utf-8", WEB_PAGE_PEOPLE_STYLES)),
        "buildingsettings.css" => Some(("text/css; charset=utf-8", WEB_BUILDING_SETTINGS_STYLES)),
        "coworkeroutbox.css" => Some(("text/css; charset=utf-8", WEB_COWORKER_OUTBOX_STYLES)),
        "masteragent.css" => Some(("text/css; charset=utf-8", WEB_MASTER_AGENT_STYLES)),
        "page-manage.css" => Some(("text/css; charset=utf-8", WEB_PAGE_MANAGE_STYLES)),
        "page-content.css" => Some(("text/css; charset=utf-8", WEB_PAGE_CONTENT_STYLES)),
        "page-home.css" => Some(("text/css; charset=utf-8", WEB_PAGE_HOME_STYLES)),
        "search.css" => Some(("text/css; charset=utf-8", WEB_SEARCH_STYLES)),
        _ => None,
    }
}
