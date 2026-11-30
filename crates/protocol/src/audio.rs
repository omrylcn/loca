//! Ephemeral personal audio signaling. These frames never enter the loca or
//! agent message stream, and contain no authentication credentials. The one
//! trace a call can leave is the server's line for a call nobody answered.
use serde::{Deserialize, Serialize};

pub const MAX_FRAME_BYTES: usize = 40 * 1024;
/// How long a call rings before it ends unanswered: long enough to reach a
/// phone in another room or a tab in the background.
pub const RING_TIMEOUT_MS: u64 = 45_000;
pub const NEGOTIATION_TIMEOUT_MS: u64 = 30_000;

/// The words of the one line (`MessageKind::Call`) a call that was never
/// answered leaves in its Birebir. A client that does not know the kind
/// shows them as an ordinary message under the caller's name, and they
/// still read right: the sender says who called and the row says when.
pub const UNANSWERED_CALL_TEXT: &str = "Audio call · not answered";
pub const DECLINED_CALL_TEXT: &str = "Audio call · declined";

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
    Accepted {
        call_id: String,
        room: String,
        initiator: bool,
        ice_servers: Vec<AudioIceServer>,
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
            | Self::Ended { call_id, .. } => Some(call_id),
            Self::Ready { .. } | Self::Error { .. } => None,
        }
    }
}
