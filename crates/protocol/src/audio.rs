//! The audio call frames of `/audio/ws` and the call's timeouts: personal,
//! ephemeral signalling. These frames never enter the loca or agent message
//! stream, and contain no authentication credentials. The one trace a call can
//! leave is the server's line in its Birebir: who called, and either that
//! nobody answered or how long the two talked.
use serde::{Deserialize, Serialize};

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
    /// The page that held this side of a connected call went away (a
    /// reload); this new page takes the call back with the key the old page
    /// was given in `accepted` and kept in its tab. Only that tab has it:
    /// another device or tab of the same person cannot take the call.
    Rejoin {
        call_id: String,
        resume: String,
    },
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
}

impl AudioServerFrame {
    pub fn error(code: &'static str, call_id: Option<String>) -> Self {
        let message = match code {
            "unavailable" => "An open conversation between two people is required.",
            "offline" => "Not reachable right now. They will see that you called.",
            "busy" => "One of you already has an audio call.",
            "rate_limited" => "Too many audio requests. Try again later.",
            "invalid_state" => "This audio action is not valid now.",
            "invalid_signal" => "The audio signal is invalid or too large.",
            "forbidden_call" => "This call is unavailable to this connection.",
            "capacity" => "Audio connections are at capacity. Try again later.",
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
            | Self::Away { call_id, .. }
            | Self::Ended { call_id, .. } => Some(call_id),
            Self::Ready { .. } | Self::Error { .. } => None,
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
}
