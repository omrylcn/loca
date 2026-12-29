//! The frames of `/audio/ws` and the call's timeouts: personal, ephemeral signalling for Birebir calls and Meetings.
//!
//! These frames never enter the loca or agent message stream, and contain no
//! authentication credentials. The one trace a Birebir call can leave is the
//! server's line in its Birebir: who called, and either that nobody answered
//! or how long the two talked; a Meeting's is its line in the loca
//! ([`meeting`]).
use serde::{Deserialize, Serialize};

pub mod meeting;
pub use meeting::{MeetingAgent, MeetingCallee, MeetingPerson, MeetingSeatState, MeetingSummary};
pub mod stage;
pub use stage::{MeetingView, MeetingViewKind};
pub mod transcript;
pub use transcript::{MeetingLine, MeetingLineKind, MeetingTranscript};
pub mod voice;
pub use voice::{VoiceAnswer, VoiceEnd, VoiceHand};

pub const MAX_FRAME_BYTES: usize = 40 * 1024;
/// How long a call rings before it ends unanswered: long enough to reach a
/// phone in another room or a tab in the background.
pub const RING_TIMEOUT_MS: u64 = 45_000;
pub const NEGOTIATION_TIMEOUT_MS: u64 = 30_000;
/// How long a connected call waits for a side whose page went away (a
/// reload, a tab closed, a dropped network) to come back with `rejoin`: the
/// other side sees "reconnecting…" meanwhile. A browser cannot tell a reload
/// from a closed tab, so a closed tab also ends the call only after this.
pub const REJOIN_MS: u64 = 20_000;

/// The words of the one line (`MessageKind::Call`) a call that was never
/// answered leaves in its Birebir. A client that does not know the kind
/// shows them as an ordinary message under the caller's name, and they
/// still read right: the sender says who called and the row says when.
pub const UNANSWERED_CALL_TEXT: &str = "Audio call · not answered";
pub const DECLINED_CALL_TEXT: &str = "Audio call · declined";

/// The line a call that was connected leaves: `Audio call · 3:12`, its length
/// from the moment the server passed the answer on to the moment it ended
/// (`H:MM:SS` from an hour). It records a conversation that happened, not one
/// that was missed: a client counts it as no unread message and plays no
/// sound for it ([`is_talked_call_text`] tells it from the other two).
pub fn talked_call_text(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("Audio call · {h}:{m:02}:{s:02}")
    } else {
        format!("Audio call · {m}:{s:02}")
    }
}

/// Whether a `call` line's text is [`talked_call_text`]'s: a length, not
/// one of the two unanswered sentences.
pub fn is_talked_call_text(text: &str) -> bool {
    let Some(length) = text.strip_prefix("Audio call · ") else {
        return false;
    };
    let parts: Vec<&str> = length.split(':').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts[1..].iter().all(|p| p.len() == 2)
}

/// One entry of the browser's `RTCConfiguration.iceServers`. A relay's entry
/// carries a short-lived credential made for this person and this call.
// Deliberately not Debug: the credential must not reach a log.
#[derive(Clone, Serialize)]
pub struct AudioIceServer {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudioPeer {
    pub principal_id: String,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IceCandidate {
    pub candidate: String,
    #[serde(rename = "sdpMid", default)]
    pub sdp_mid: Option<String>,
    #[serde(rename = "sdpMLineIndex", default)]
    pub sdp_m_line_index: Option<u16>,
    #[serde(rename = "usernameFragment", default)]
    pub username_fragment: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum AudioClientFrame {
    Invite {
        room: String,
    },
    Accept {
        call_id: String,
    },
    Decline {
        call_id: String,
    },
    End {
        call_id: String,
        /// From a page that has not taken its side back after a reload
        /// (Leave): the key that would rejoin, which lets it end the call.
        #[serde(default)]
        resume: Option<String>,
    },
    Offer {
        call_id: String,
        sdp: String,
    },
    Answer {
        call_id: String,
        sdp: String,
    },
    Ice {
        call_id: String,
        candidate: Option<IceCandidate>,
    },
    /// This side's audio connected (its connection state first became
    /// `connected`). The first from either side of the call, after the
    /// answer passed, is when the call connected: its line measures from
    /// there. A call that never sends it leaves no line.
    Connected {
        call_id: String,
    },
    /// This side's microphone was muted or unmuted, so the other side can
    /// show it instead of guessing from silence. Sent once the call is
    /// accepted if already muted, then at each change.
    Mute {
        call_id: String,
        muted: bool,
    },
    /// This side shares its screen (`on`), or stopped. The picture travels
    /// on the call's own connection, on the video line of its `offer`; this
    /// tells the other side when to show it. Only in a connected call, one
    /// side at a time (`screen_taken` for the second).
    Screen {
        call_id: String,
        on: bool,
    },
    /// The page that held this side of a connected call went away (a
    /// reload); this new page takes the call back with the key the old page
    /// was given in `accepted` and kept in its tab. Only that tab has it:
    /// another device or tab of the same person cannot take the call.
    Rejoin {
        call_id: String,
        resume: String,
    },
    /// Join the loca's meeting, or start one when none runs. `conn` is made
    /// once per page load; `replace` takes the seat over from this person's
    /// other device or tab.
    MeetingJoin {
        room: String,
        conn: String,
        #[serde(default)]
        replace: bool,
        /// A returning page's seat and the `key` its `meeting_joined` gave:
        /// with media still holding that seat connected, the same seat comes
        /// back with no new connection.
        #[serde(default)]
        seat: Option<u8>,
        #[serde(default)]
        key: Option<String>,
        /// The returning page's own microphone and hand.
        #[serde(default)]
        muted: bool,
        #[serde(default)]
        hand: bool,
        /// Sent by the page on its own (a reload, a dropped channel, a
        /// restart), not pressed: it never starts a meeting (contract
        /// item 18).
        #[serde(default)]
        rejoin: bool,
        /// The page takes a shared screen: its offer may have two video
        /// lines after the audio ones. Sent only where the features hold
        /// `"meeting_screen"`.
        #[serde(default)]
        screen: bool,
    },
    /// The answer to `meeting_offer` number `n`.
    MeetingAnswer {
        room: String,
        n: u32,
        sdp: String,
    },
    /// The person's own microphone.
    MeetingMute {
        room: String,
        muted: bool,
    },
    /// Leave; `unload` when the page is closing.
    MeetingLeave {
        room: String,
        #[serde(default)]
        unload: bool,
    },
    /// End the meeting for everyone.
    MeetingEnd {
        room: String,
    },
    /// Ask for a fresh offer for this socket's seat.
    MeetingResync {
        room: String,
    },
    /// Raise or lower one's own hand.
    MeetingHand {
        room: String,
        raised: bool,
    },
    /// Lower someone's hand (give them the word).
    MeetingHandLower {
        room: String,
        principal: String,
    },
    /// Mute someone; they may unmute themselves.
    MeetingMutePerson {
        room: String,
        principal: String,
    },
    /// Mute everyone the sender may mute.
    MeetingMuteAll {
        room: String,
    },
    /// Start or stop sharing one's own screen with the meeting.
    MeetingScreen {
        room: String,
        on: bool,
    },
    /// Stop someone else's shared screen; they may share again.
    MeetingScreenStop {
        room: String,
        principal: String,
    },
    /// Remove someone until this meeting ends.
    MeetingEvict {
        room: String,
        principal: String,
    },
    /// Bring an agent seated in this loca into the meeting (`seated`), or
    /// take it out. `agent` is its principal id.
    MeetingAgent {
        room: String,
        agent: String,
        seated: bool,
    },
    /// Give the meeting's stage to an agent that sits in it: from now on it
    /// shows its own view there. `agent` is its principal id.
    MeetingStageGive {
        room: String,
        agent: String,
    },
    /// Take the stage back from the agent that has it.
    MeetingStageTake {
        room: String,
    },
    /// This page began to read the answer `message` aloud (`on`), or has
    /// finished, or cannot read it.
    MeetingVoiceHeard {
        room: String,
        message: u64,
        on: bool,
    },
    /// The sender is talking (`on`), or stopped, while an agent's answer is
    /// read or waits; said again every few seconds while it goes on.
    MeetingVoiceTalk {
        room: String,
        on: bool,
    },
    /// Stop the answer `message` for everyone, read or still waiting, or
    /// lower the hand raised for it.
    MeetingVoiceStop {
        room: String,
        message: u64,
    },
    /// Give the word to the agent whose hand is raised for `message`.
    MeetingVoiceWord {
        room: String,
        message: u64,
    },
    /// Turn the meeting's transcript on or resume it (`on`), or pause it,
    /// for everyone.
    MeetingTranscript {
        room: String,
        on: bool,
    },
    /// Leave the sender's own words out of the transcript (`out`), or put
    /// them back.
    MeetingLeaveOut {
        room: String,
        out: bool,
    },
    /// Whom the sender, seated in this meeting, may call into it.
    MeetingCallable {
        room: String,
    },
    /// Ring a person who is not in this meeting, on every device of theirs.
    MeetingCall {
        room: String,
        principal: String,
    },
    /// Stop the sender's own ring.
    MeetingCallCancel {
        room: String,
        principal: String,
    },
    /// The person called takes the call. It names the ring alone: they are
    /// told which loca it is with `meeting_call_accepted`.
    MeetingCallAccept {
        ring: String,
    },
    /// The person called declines.
    MeetingCallDecline {
        ring: String,
    },
}

impl AudioClientFrame {
    /// The Birebir call a frame is about; `None` for an invite and for every
    /// Meeting frame.
    pub fn call_id(&self) -> Option<&str> {
        match self {
            Self::Accept { call_id }
            | Self::Decline { call_id }
            | Self::End { call_id, .. }
            | Self::Offer { call_id, .. }
            | Self::Answer { call_id, .. }
            | Self::Ice { call_id, .. }
            | Self::Connected { call_id }
            | Self::Mute { call_id, .. }
            | Self::Screen { call_id, .. }
            | Self::Rejoin { call_id, .. } => Some(call_id),
            _ => None,
        }
    }

    /// A Meeting frame's own `t`, as `meeting_error.for` names it; `None`
    /// for every Birebir frame.
    pub fn meeting_t(&self) -> Option<&'static str> {
        Some(match self {
            Self::MeetingJoin { .. } => "meeting_join",
            Self::MeetingAnswer { .. } => "meeting_answer",
            Self::MeetingMute { .. } => "meeting_mute",
            Self::MeetingLeave { .. } => "meeting_leave",
            Self::MeetingEnd { .. } => "meeting_end",
            Self::MeetingResync { .. } => "meeting_resync",
            Self::MeetingHand { .. } => "meeting_hand",
            Self::MeetingHandLower { .. } => "meeting_hand_lower",
            Self::MeetingMutePerson { .. } => "meeting_mute_person",
            Self::MeetingMuteAll { .. } => "meeting_mute_all",
            Self::MeetingScreen { .. } => "meeting_screen",
            Self::MeetingScreenStop { .. } => "meeting_screen_stop",
            Self::MeetingEvict { .. } => "meeting_evict",
            Self::MeetingAgent { .. } => "meeting_agent",
            Self::MeetingStageGive { .. } => "meeting_stage_give",
            Self::MeetingStageTake { .. } => "meeting_stage_take",
            Self::MeetingVoiceHeard { .. } => "meeting_voice_heard",
            Self::MeetingVoiceTalk { .. } => "meeting_voice_talk",
            Self::MeetingVoiceStop { .. } => "meeting_voice_stop",
            Self::MeetingVoiceWord { .. } => "meeting_voice_word",
            Self::MeetingTranscript { .. } => "meeting_transcript",
            Self::MeetingLeaveOut { .. } => "meeting_leave_out",
            Self::MeetingCallable { .. } => "meeting_callable",
            Self::MeetingCall { .. } => "meeting_call",
            Self::MeetingCallCancel { .. } => "meeting_call_cancel",
            Self::MeetingCallAccept { .. } => "meeting_call_accept",
            Self::MeetingCallDecline { .. } => "meeting_call_decline",
            _ => return None,
        })
    }

    /// One of the frames of a call into a Meeting.
    pub fn calls_a_person(&self) -> bool {
        matches!(
            self,
            Self::MeetingCallable { .. }
                | Self::MeetingCall { .. }
                | Self::MeetingCallCancel { .. }
                | Self::MeetingCallAccept { .. }
                | Self::MeetingCallDecline { .. }
        )
    }

    /// The loca a Meeting frame is about; `None` for every Birebir frame and
    /// for the two that name a ring alone.
    pub fn meeting_room(&self) -> Option<&str> {
        match self {
            Self::MeetingJoin { room, .. }
            | Self::MeetingAnswer { room, .. }
            | Self::MeetingMute { room, .. }
            | Self::MeetingLeave { room, .. }
            | Self::MeetingEnd { room }
            | Self::MeetingResync { room }
            | Self::MeetingHand { room, .. }
            | Self::MeetingHandLower { room, .. }
            | Self::MeetingMutePerson { room, .. }
            | Self::MeetingMuteAll { room }
            | Self::MeetingScreen { room, .. }
            | Self::MeetingScreenStop { room, .. }
            | Self::MeetingEvict { room, .. }
            | Self::MeetingAgent { room, .. }
            | Self::MeetingStageGive { room, .. }
            | Self::MeetingStageTake { room }
            | Self::MeetingVoiceHeard { room, .. }
            | Self::MeetingVoiceTalk { room, .. }
            | Self::MeetingVoiceStop { room, .. }
            | Self::MeetingVoiceWord { room, .. }
            | Self::MeetingTranscript { room, .. }
            | Self::MeetingLeaveOut { room, .. }
            | Self::MeetingCallable { room }
            | Self::MeetingCall { room, .. }
            | Self::MeetingCallCancel { room, .. } => Some(room),
            _ => None,
        }
    }
}

/// A connected call that a side rejoined, as each side is told in `accepted`.
#[derive(Clone, Debug, Serialize)]
pub struct Rejoined {
    /// Since the call connected, the gap included: both clocks agree.
    pub elapsed_ms: u64,
    /// This side's microphone, as it last said (a muted person stays muted).
    pub muted: bool,
    /// The other side's microphone, as it last said.
    pub peer_muted: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum AudioServerFrame {
    Ready {
        principal_id: String,
        ice_servers: Vec<AudioIceServer>,
        connectivity: &'static str,
        ring_timeout_ms: u64,
        negotiation_timeout_ms: u64,
        rejoin_ms: u64,
        /// `"meeting"` while a media process is connected to the server,
        /// with `"meeting_stage"` (an agent can be given the stage),
        /// `"meeting_voice"` (an agent's answer is read aloud), and
        /// `"meeting_screen"` where that one carries a shared screen
        /// (`meeting_screen`, and `screen` in a `meeting_join`).
        features: Vec<&'static str>,
    },
    Ringing {
        call_id: String,
        room: String,
        caller: AudioPeer,
        callee: AudioPeer,
        incoming: bool,
    },
    /// Both sides get this when the call is answered, each with the
    /// connection services signed for itself: the credential is made here,
    /// at the moment it is needed, not when the socket opened hours earlier.
    /// Both get it again when a side rejoins: each makes a new connection.
    Accepted {
        call_id: String,
        room: String,
        initiator: bool,
        ice_servers: Vec<AudioIceServer>,
        /// This side's key for `rejoin`: its tab keeps it, to take the call
        /// back after the page reloads. A new one with every `accepted`.
        resume: String,
        /// Present when a side rejoined a call that was connected: where
        /// the call stands, so the page that came back carries on with it.
        #[serde(skip_serializing_if = "Option::is_none")]
        rejoined: Option<Rejoined>,
    },
    /// The other side's page went away from a connected call: it has
    /// `rejoin_ms` to come back, else the call ends (`disconnected`).
    Away {
        call_id: String,
        rejoin_ms: u64,
    },
    Offer {
        call_id: String,
        sdp: String,
    },
    Answer {
        call_id: String,
        sdp: String,
    },
    Ice {
        call_id: String,
        candidate: Option<IceCandidate>,
    },
    /// The other side muted or unmuted its microphone.
    PeerMuted {
        call_id: String,
        muted: bool,
    },
    /// The other side shares its screen, or stopped.
    PeerScreen {
        call_id: String,
        on: bool,
    },
    Ended {
        call_id: String,
        reason: &'static str,
    },
    Error {
        code: &'static str,
        message: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
    },
    /// The locas this person may see that have a meeting.
    Meetings {
        rooms: Vec<MeetingSummary>,
    },
    /// The meeting's whole list, on every change, `rev` rising.
    MeetingRoster {
        room: String,
        rev: u64,
        /// When the meeting started, Unix time in milliseconds.
        started_at: u64,
        started_by_rank: u8,
        people: Vec<MeetingPerson>,
        /// The agents brought in, in the order they came; at most
        /// [`meeting::MEETING_AGENT_CAP`].
        agents: Vec<MeetingAgent>,
        /// The transcript's state, `off` until someone turns it on.
        transcript: MeetingTranscript,
        /// The principal id of the person whose screen everyone in the
        /// meeting sees; absent while nobody shares.
        #[serde(skip_serializing_if = "Option::is_none")]
        screen: Option<String>,
    },
    /// Lines of the meeting's transcript, each once it is stored: to every
    /// socket seated in the meeting and every person who has the loca open.
    MeetingText {
        room: String,
        started_at: u64,
        lines: Vec<MeetingLine>,
    },
    /// To the joiner: the seat is held.
    MeetingJoined {
        room: String,
        conn: String,
        seat: u8,
        /// The page's proof of this seat, to take it back on return.
        key: String,
    },
    /// The media process's offer for this socket's seat.
    MeetingOffer {
        room: String,
        n: u32,
        sdp: String,
    },
    /// The media process restarted: a new offer follows.
    MeetingReset {
        room: String,
    },
    /// Someone muted this person.
    MeetingMutedBy {
        room: String,
        by: String,
    },
    /// Someone stopped this person's shared screen.
    MeetingScreenStopped {
        room: String,
        by: String,
    },
    /// The shared screen this person is sent stands still because their line
    /// has no room for it beside the sound, or moves again (`false`). A new
    /// `meeting_offer` starts unpaused.
    MeetingScreenPaused {
        room: String,
        paused: bool,
    },
    /// Who has the meeting's stage among its agents and what it shows: the
    /// whole state, on every change and to whoever joins while an agent has
    /// it. Only to those seated in the meeting. No `agent`: no agent has it.
    MeetingStage {
        room: String,
        /// The principal id and the name of the agent that has it.
        #[serde(skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The person who gave it, or, with no `agent`, the person who took
        /// it back or started sharing; absent when it ended by itself.
        #[serde(skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        /// What the agent shows; absent until it shows something.
        #[serde(skip_serializing_if = "Option::is_none")]
        view: Option<MeetingView>,
    },
    /// Which agent's answer is read aloud in the meeting, which wait and
    /// which just ended: the whole state on every change, only to those
    /// seated in it, and to whoever joins or comes back meanwhile.
    /// `working`: the last part of each answer whose agent said that more
    /// follows, while nothing of it is read or waits. `hands`: the answers
    /// not read in time, in the order their agents raised a hand. None of the
    /// four: no agent speaks or wants to.
    MeetingVoice {
        room: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        speaking: Option<VoiceAnswer>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        waiting: Vec<VoiceAnswer>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        working: Vec<VoiceAnswer>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        hands: Vec<VoiceHand>,
        #[serde(skip_serializing_if = "Option::is_none")]
        ended: Option<VoiceEnd>,
    },
    /// This person is out of the meeting, and why.
    MeetingLeft {
        room: String,
        reason: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        by: Option<String>,
    },
    /// The media process connected (`true`) or went (`false`): Meeting is
    /// offered or not from now on. `features` is what `ready.features`
    /// would hold now.
    MeetingAvailable {
        available: bool,
        features: Vec<&'static str>,
    },
    /// A Meeting frame was refused.
    MeetingError {
        room: String,
        code: &'static str,
        /// The `t` of the client frame it answers.
        #[serde(rename = "for")]
        answers: &'static str,
        /// The offer number, when it answers a `meeting_answer`.
        #[serde(skip_serializing_if = "Option::is_none")]
        n: Option<u32>,
    },
    /// Whom this person may call into the meeting: names they may already
    /// see, those with a seat in the loca first.
    MeetingCallable {
        room: String,
        people: Vec<MeetingCallee>,
        /// The loca has no free seat: only people seated there are listed.
        seats_full: bool,
    },
    /// To the caller: where a call of theirs stands (`ringing`, `accepted`,
    /// `joined`, `declined`, `no_answer`, `busy`, `away`, `cancelled`,
    /// `full`).
    MeetingCallState {
        room: String,
        principal: String,
        name: String,
        state: &'static str,
    },
    /// To every device of the person called. Of the loca it says the name.
    MeetingRing {
        ring: String,
        caller: AudioPeer,
        loca: String,
        /// How much longer it rings.
        left_ms: u64,
        /// The answer this device gave could not be taken now
        /// (`unavailable`): the call rings on.
        #[serde(skip_serializing_if = "Option::is_none")]
        refused: Option<&'static str>,
    },
    /// The ring is over on this device, and why (`cancelled`, `declined`,
    /// `timeout`, `ended`, `answered_elsewhere`, `full`, `unavailable`,
    /// `gone`).
    MeetingRingEnded {
        ring: String,
        reason: &'static str,
    },
    /// To the device that took the call: the seat is held, the loca is
    /// `room`, and its `meeting_join` is expected.
    MeetingCallAccepted {
        ring: String,
        room: String,
    },
}

/// Every code a Birebir `error` frame carries (listed with the frame in
/// `docs/protocol-frames.json`).
pub const AUDIO_ERROR_CODES: &[&str] = &[
    "unavailable",
    "offline",
    "busy",
    "in_meeting",
    "rate_limited",
    "invalid_state",
    "invalid_signal",
    "forbidden_call",
    "screen_taken",
    "capacity",
    "retry",
];

impl AudioServerFrame {
    pub fn error(code: &'static str, call_id: Option<String>) -> Self {
        let message = match code {
            "unavailable" => "An open conversation between two people is required.",
            "offline" => "Not reachable right now. They will see that you called.",
            "busy" => "One of you already has an audio call.",
            "in_meeting" => "One of you is in a meeting.",
            "rate_limited" => "Too many audio requests. Try again later.",
            "invalid_state" => "This audio action is not valid now.",
            "invalid_signal" => "The audio signal is invalid or too large.",
            "forbidden_call" => "This call is unavailable to this connection.",
            "screen_taken" => "The other person is sharing their screen.",
            "capacity" => "Audio connections are at capacity. Try again later.",
            "retry" => "The server could not check this now. Try again shortly.",
            _ => "Invalid audio request.",
        };
        Self::Error {
            code,
            message,
            call_id,
        }
    }
    pub fn call_id(&self) -> Option<&str> {
        match self {
            Self::Ringing { call_id, .. }
            | Self::Accepted { call_id, .. }
            | Self::Offer { call_id, .. }
            | Self::Answer { call_id, .. }
            | Self::Ice { call_id, .. }
            | Self::PeerMuted { call_id, .. }
            | Self::PeerScreen { call_id, .. }
            | Self::Away { call_id, .. }
            | Self::Ended { call_id, .. } => Some(call_id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_talked_call_reads_as_its_length_and_is_told_from_the_unanswered_lines() {
        let cases = [
            (0, "Audio call · 0:00"),
            (9, "Audio call · 0:09"),
            (192, "Audio call · 3:12"),
            (3599, "Audio call · 59:59"),
            (3600, "Audio call · 1:00:00"),
            (3 * 3600 + 5 * 60 + 7, "Audio call · 3:05:07"),
        ];
        for (seconds, text) in cases {
            assert_eq!(talked_call_text(seconds), text);
            assert!(is_talked_call_text(text), "{text}");
        }
        for text in [
            UNANSWERED_CALL_TEXT,
            DECLINED_CALL_TEXT,
            "Audio call · ",
            "Audio call · 3",
            "Audio call · 3:2",
            "Audio call · :12",
            "Audio call · 3:12 extra",
            "Audio call · 1:2:03",
            "audio call · 3:12",
        ] {
            assert!(!is_talked_call_text(text), "{text}");
        }
    }

    /// `retry` answers both a channel the page opens again by itself and an
    /// invite nobody retries: its sentence promises neither, it asks for a
    /// later try (an old page shows it as the reason, review-web 4, nit 3).
    #[test]
    fn the_retry_sentence_fits_a_channel_and_an_invite() {
        let AudioServerFrame::Error { message, .. } = AudioServerFrame::error("retry", None) else {
            panic!("an error frame");
        };
        assert_eq!(
            message,
            "The server could not check this now. Try again shortly."
        );
    }
}
