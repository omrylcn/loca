//! The control channel between room-server and loca-media: versioned, length-prefixed JSON frames over a
//! Unix socket. Media knows a call id and seat numbers, never a loca or a person.
//!
//! room-server opens the connection and sends `hello` first; media answers with its own `hello`. Each side
//! names the newest version it speaks and both use the lower of the two; a side that does not speak that
//! version closes the connection. Every frame is a 4-byte big-endian body length followed by one JSON object
//! whose `t` names the message.
//!
//! Version 2 adds `tap`: room-server asks media to copy a call's packets to the transcriber's socket
//! ([`tap`]). A room-server that negotiated version 1 never sends it.
//!
//! Version 3 adds the shared screen: `admit` may ask for the two video lines (`screen`), and `screen` names
//! the one seat whose screen media forwards. Below it room-server sends neither, and nobody shares.
use serde::{Deserialize, Serialize};

pub mod tap;

/// The newest control version this build speaks.
pub const MEDIA_PROTO: u32 = 3;
/// The oldest control version this build still speaks.
pub const MEDIA_PROTO_MIN: u32 = 1;
/// The first control version with `tap`. On a connection negotiated below it, room-server sends no `tap`
/// and treats the transcriber as unavailable.
pub const MEDIA_PROTO_TAP: u32 = 2;
/// The first control version with `screen`. On a connection negotiated below it, room-server asks for no
/// video lines and refuses every share.
pub const MEDIA_PROTO_SCREEN: u32 = 3;
/// What a sharer's browser is asked to send at most, in bits per second: one 1080p screen at 15 frames a
/// second in VP8, which text needs to stay sharp. Media forwards up to twice this from a seat, for the
/// bursts of a key frame, and drops what is over it.
pub const SCREEN_BITRATE: u32 = 2_500_000;
/// The most seats a call holds. A seat's offer has one send line (its microphone) and `cap - 1` fixed
/// receive slots, one for every other seat.
pub const MAX_CAP: u8 = 12;
/// The largest control frame body either side accepts; an offer with eleven slots is about 10 KiB.
pub const MAX_CONTROL_FRAME_BYTES: usize = 256 * 1024;
/// The largest SDP answer media takes. A browser's answer to an offer of twelve lines is under 10 KiB;
/// a larger one costs the one media thread its parse (about 0.3 s for 250 KB in a debug build) and is
/// refused, as room-server should refuse it before relaying.
pub const MAX_ANSWER_SDP_BYTES: usize = 32 * 1024;
/// The most calls media holds at once; an `open` past this is refused, and so is every `admit` to it.
/// Media forwards on one thread, one core. A call of twelve all talking costs it about 4.5 % of a core
/// (measured linear to ten calls); sixteen such calls would take about 72 %. A call with one or two
/// talking costs about a third of that.
///
/// Room-server counts its open calls against this and refuses one more itself, before any `open`, so a
/// person starting a meeting can be told that meetings are full. Media refuses one too, as a backstop:
/// it logs the refused `open` and answers every `admit` to that call with `seat_state lost`.
pub const MAX_CALLS: usize = 16;
/// How long media holds a call with no seat: after `open` with no `admit`, or after its last seat
/// left without a `close`. Then media closes it, as a leak of room-server's, and counts it.
pub const EMPTY_CALL_SECS: u64 = 120;
/// The longest call id, in bytes. A call id is printable ASCII without spaces, so it can go into a log line
/// as it is.
pub const MAX_CALL_ID_BYTES: usize = 64;

/// An opaque call id chosen by room-server. It names no loca: media cannot tell which loca a call is in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CallId(pub String);

impl CallId {
    /// Whether this id can name a call: 1 to [`MAX_CALL_ID_BYTES`] bytes of printable ASCII, no spaces.
    pub fn is_valid(&self) -> bool {
        (1..=MAX_CALL_ID_BYTES).contains(&self.0.len())
            && self.0.bytes().all(|b| b.is_ascii_graphic())
    }
}

impl std::fmt::Display for CallId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What room-server tells media.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToMedia {
    /// The first frame of a connection. `proto` is the newest version room-server speaks; `server_boot`
    /// changes on every room-server start.
    Hello { proto: u32, server_boot: u64 },
    /// Create a call of at most `cap` seats (2 to [`MAX_CAP`]). Opening a call that exists changes nothing.
    /// A call that holds no seat for [`EMPTY_CALL_SECS`] is closed by media.
    Open { call: CallId, cap: u8 },
    /// Give `seat` a fresh connection and answer with its `offer`. A seat that was held is replaced: its old
    /// connection ends without a `seat_state`. `muted` is the seat's self-mute at this moment.
    /// With `screen` its offer ends in two video lines, one to send a screen on and one to see the shared
    /// one on; without it the offer is audio only. Sent only at version 3 and later
    /// ([`MEDIA_PROTO_SCREEN`]), and only for a page that said it takes them: left out otherwise, so an
    /// older media reads the message as before.
    Admit {
        call: CallId,
        seat: u8,
        muted: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        screen: bool,
    },
    /// The browser's answer to offer `n` of `seat`. An answer to any other offer is ignored.
    Answer {
        call: CallId,
        seat: u8,
        n: u32,
        sdp: String,
    },
    /// The seat's self-mute: while it is on, media forwards nothing the seat sends.
    Muted { call: CallId, seat: u8, muted: bool },
    /// End the seat's connection now. Media sends no `seat_state` for it.
    Drop { call: CallId, seat: u8 },
    /// End the call and every seat in it now.
    Close { call: CallId },
    /// Copy every packet of `call` that media forwards to the tap socket (`on`), or stop copying. Media
    /// copies after its mute and ingress checks and never waits for the reader: a copy the reader cannot
    /// take is dropped and counted. Idempotent; held with the call, so it ends when the call closes, and
    /// a `tap` for a call media does not hold changes nothing. Room-server sends it after the call's
    /// `open`, and again after every `hello`. Version 2 and later ([`MEDIA_PROTO_TAP`]).
    Tap { call: CallId, on: bool },
    /// Forward the screen of `seat` to every other seat of `call` that has the video lines, or nobody's
    /// (`None`). Media decides nothing here: video from any other seat is dropped. The naming holds
    /// through a fresh `admit` of that seat and ends with its `drop`. Idempotent. Version 3 and later.
    Screen { call: CallId, seat: Option<u8> },
}

/// What media tells room-server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromMedia {
    /// The answer to room-server's `hello`: the newest version media speaks, `media_boot` (it changes on
    /// every media start) and every call it holds, so room-server can reconcile after either side restarts.
    Hello {
        proto: u32,
        media_boot: u64,
        calls: Vec<CallSeats>,
    },
    /// The offer for `seat`, numbered `n`; room-server relays it to the seat's browser. Media is always the
    /// offerer and offers only at `admit`: a join or leave of others changes no SDP.
    Offer {
        call: CallId,
        seat: u8,
        n: u32,
        sdp: String,
    },
    /// A change of a seat's media connection that media saw on its own.
    SeatState {
        call: CallId,
        seat: u8,
        state: SeatLink,
    },
    /// The shared screen `seat` is sent stands still because its path has no room for it beside the sound
    /// (`paused`), or moves again. A fresh connection starts unpaused. Sent only once `screen` named a
    /// sharer, so never to a room-server from before it.
    ScreenPaused {
        call: CallId,
        seat: u8,
        paused: bool,
    },
}

/// One call in media's `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallSeats {
    pub call: CallId,
    pub seats: Vec<SeatSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeatSummary {
    pub seat: u8,
    pub connected: bool,
    /// The seat's self-mute as media holds it, so room-server can check it against its roster.
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatLink {
    /// ICE and DTLS are up: the seat sends and hears.
    Connected,
    /// The seat's connection ended on media's side (ICE lost, a failure, a refused admit or answer). Media
    /// holds nothing for the seat any more; room-server may `admit` it again. When media does not hold
    /// the call itself (never opened, refused at [`MAX_CALLS`], closed as empty), `lost` answers the
    /// `admit` and is final: admitting again would be answered the same way, so room-server does not
    /// retry; it opens the call again if it still means it.
    Lost,
}

/// The version both sides use when the other side's newest is `theirs`, or `None` when this build does
/// not speak it and must close the connection.
pub fn negotiate(theirs: u32) -> Option<u32> {
    let common = theirs.min(MEDIA_PROTO);
    (common >= MEDIA_PROTO_MIN).then_some(common)
}

/// Whether a connection negotiated at `version` may carry `tap`.
pub fn speaks_tap(version: u32) -> bool {
    version >= MEDIA_PROTO_TAP
}

/// Whether a connection negotiated at `version` may carry `screen` and an `admit` that asks for video lines.
pub fn speaks_screen(version: u32) -> bool {
    version >= MEDIA_PROTO_SCREEN
}

/// The receive slot (0-based) on which seat `receiver` hears seat `sender`. Slots skip the receiver's own
/// seat, so the slots of a call of `cap` seats are `0..cap - 1`.
pub fn slot_of(sender: u8, receiver: u8) -> Option<usize> {
    if sender == 0 || receiver == 0 || sender == receiver {
        return None;
    }
    Some(usize::from(sender) - if sender < receiver { 1 } else { 2 })
}

/// One frame: the body's length as 4 big-endian bytes, then the JSON body.
pub fn encode_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, FrameError> {
    let body = serde_json::to_vec(msg).map_err(|e| FrameError::Json(e.to_string()))?;
    if body.len() > MAX_CONTROL_FRAME_BYTES {
        return Err(FrameError::TooLong(body.len()));
    }
    let mut frame = Vec::with_capacity(body.len() + 4);
    frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// The body length a frame header announces, refused above [`MAX_CONTROL_FRAME_BYTES`].
pub fn frame_body_len(header: [u8; 4]) -> Result<usize, FrameError> {
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_CONTROL_FRAME_BYTES {
        return Err(FrameError::TooLong(len));
    }
    Ok(len)
}

/// One frame body read back into a message.
pub fn decode_body<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, FrameError> {
    serde_json::from_slice(body).map_err(|e| FrameError::Json(e.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    TooLong(usize),
    Json(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::TooLong(n) => write!(
                f,
                "control frame of {n} bytes is over {MAX_CONTROL_FRAME_BYTES}"
            ),
            FrameError::Json(e) => write!(f, "control frame is not a known message: {e}"),
        }
    }
}

impl std::error::Error for FrameError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> CallId {
        CallId("c-7f3a".into())
    }

    fn round_trip<T>(msg: &T) -> T
    where
        T: Serialize + for<'de> Deserialize<'de>,
    {
        let frame = encode_frame(msg).expect("encode");
        let len = frame_body_len(frame[..4].try_into().expect("header")).expect("length");
        assert_eq!(len, frame.len() - 4);
        decode_body(&frame[4..]).expect("decode")
    }

    #[test]
    fn every_control_message_survives_a_frame_round_trip() {
        let to_media = [
            ToMedia::Hello {
                proto: MEDIA_PROTO,
                server_boot: u64::MAX,
            },
            ToMedia::Open {
                call: call(),
                cap: MAX_CAP,
            },
            ToMedia::Admit {
                call: call(),
                seat: 3,
                muted: true,
                screen: true,
            },
            ToMedia::Answer {
                call: call(),
                seat: 3,
                n: 2,
                sdp: "v=0\r\n".into(),
            },
            ToMedia::Muted {
                call: call(),
                seat: 3,
                muted: false,
            },
            ToMedia::Drop {
                call: call(),
                seat: 3,
            },
            ToMedia::Close { call: call() },
            ToMedia::Tap {
                call: call(),
                on: true,
            },
            ToMedia::Screen {
                call: call(),
                seat: Some(3),
            },
            ToMedia::Screen {
                call: call(),
                seat: None,
            },
        ];
        for msg in &to_media {
            assert_eq!(&round_trip(msg), msg);
        }
        let from_media = [
            FromMedia::Hello {
                proto: MEDIA_PROTO,
                media_boot: 9,
                calls: vec![CallSeats {
                    call: call(),
                    seats: vec![
                        SeatSummary {
                            seat: 1,
                            connected: true,
                            muted: false,
                        },
                        SeatSummary {
                            seat: 4,
                            connected: false,
                            muted: true,
                        },
                    ],
                }],
            },
            FromMedia::Offer {
                call: call(),
                seat: 1,
                n: 1,
                sdp: "v=0\r\n".into(),
            },
            FromMedia::SeatState {
                call: call(),
                seat: 1,
                state: SeatLink::Connected,
            },
            FromMedia::SeatState {
                call: call(),
                seat: 1,
                state: SeatLink::Lost,
            },
            FromMedia::ScreenPaused {
                call: call(),
                seat: 1,
                paused: true,
            },
        ];
        for msg in &from_media {
            assert_eq!(&round_trip(msg), msg);
        }
    }

    #[test]
    fn the_wire_names_are_the_documented_ones() {
        let json = |msg: &ToMedia| serde_json::to_value(msg).expect("json")["t"].clone();
        assert_eq!(json(&ToMedia::Close { call: call() }), "close");
        let state = serde_json::to_value(FromMedia::SeatState {
            call: call(),
            seat: 2,
            state: SeatLink::Lost,
        })
        .expect("json");
        assert_eq!(
            state,
            serde_json::json!({"t": "seat_state", "call": "c-7f3a", "seat": 2, "state": "lost"})
        );
    }

    #[test]
    fn a_message_naming_a_loca_or_a_person_is_refused() {
        let admit = r#"{"t":"admit","call":"c","seat":1,"muted":false}"#;
        let open = r#"{"t":"open","call":"c","cap":3}"#;
        let tap = r#"{"t":"tap","call":"c","on":true}"#;
        assert!(decode_body::<ToMedia>(admit.as_bytes()).is_ok());
        assert!(decode_body::<ToMedia>(open.as_bytes()).is_ok());
        assert!(decode_body::<ToMedia>(tap.as_bytes()).is_ok());
        for body in [
            admit.replace('}', r#","loca":"room-a"}"#),
            open.replace('}', r#","person":"p-1"}"#),
            r#"{"t":"raise_hand","call":"c","seat":1}"#.to_string(),
            // The tap is per call: it names no loca, no person and no seat to single out.
            tap.replace('}', r#","loca":"room-a"}"#),
            tap.replace('}', r#","person":"p-1"}"#),
            tap.replace('}', r#","seat":2}"#),
            r#"{"t":"tap","call":"c"}"#.to_string(),
        ] {
            assert!(decode_body::<ToMedia>(body.as_bytes()).is_err(), "{body}");
        }
    }

    #[test]
    fn the_common_version_is_the_lower_one_and_an_unknown_one_is_refused() {
        assert_eq!(negotiate(MEDIA_PROTO), Some(MEDIA_PROTO));
        assert_eq!(negotiate(MEDIA_PROTO + 5), Some(MEDIA_PROTO));
        assert_eq!(negotiate(MEDIA_PROTO_MIN - 1), None);
    }

    #[test]
    fn a_version_1_peer_still_connects_and_never_carries_a_tap() {
        assert_eq!(negotiate(1), Some(1));
        assert!(!speaks_tap(negotiate(1).expect("v1 is spoken")));
        assert!(speaks_tap(negotiate(MEDIA_PROTO).expect("ours")));
    }

    #[test]
    fn an_older_media_reads_an_admit_without_video_lines_as_before() {
        assert!(!speaks_screen(negotiate(2).expect("v2 is spoken")));
        assert!(speaks_screen(negotiate(MEDIA_PROTO).expect("ours")));
        let admit = |screen| ToMedia::Admit {
            call: call(),
            seat: 1,
            muted: false,
            screen,
        };
        assert_eq!(
            serde_json::to_value(admit(false)).expect("json"),
            serde_json::json!({"t": "admit", "call": "c-7f3a", "seat": 1, "muted": false})
        );
        assert_eq!(
            serde_json::to_value(admit(true)).expect("json")["screen"],
            true
        );
    }

    #[test]
    fn a_call_id_is_short_printable_ascii() {
        assert!(CallId("c-7f3a".into()).is_valid());
        assert!(CallId("x".repeat(MAX_CALL_ID_BYTES)).is_valid());
        for bad in [
            "",
            "two words",
            "line\nbreak",
            "ünicode",
            &"x".repeat(MAX_CALL_ID_BYTES + 1),
        ] {
            assert!(!CallId(bad.to_string()).is_valid(), "{bad:?}");
        }
    }

    #[test]
    fn a_frame_over_the_limit_is_refused_both_ways() {
        let header = ((MAX_CONTROL_FRAME_BYTES + 1) as u32).to_be_bytes();
        assert_eq!(
            frame_body_len(header),
            Err(FrameError::TooLong(MAX_CONTROL_FRAME_BYTES + 1))
        );
        let huge = ToMedia::Answer {
            call: call(),
            seat: 1,
            n: 1,
            sdp: "a".repeat(MAX_CONTROL_FRAME_BYTES),
        };
        assert!(matches!(encode_frame(&huge), Err(FrameError::TooLong(_))));
    }

    #[test]
    fn a_seat_hears_every_other_seat_on_its_own_slot() {
        for receiver in 1..=MAX_CAP {
            let mut slots: Vec<usize> = (1..=MAX_CAP)
                .filter(|s| *s != receiver)
                .map(|s| slot_of(s, receiver).expect("slot"))
                .collect();
            slots.sort_unstable();
            assert_eq!(
                slots,
                (0..usize::from(MAX_CAP) - 1).collect::<Vec<_>>(),
                "receiver {receiver}"
            );
            assert_eq!(slot_of(receiver, receiver), None);
        }
        assert_eq!(slot_of(2, 5), Some(1));
        assert_eq!(slot_of(7, 5), Some(5));
        assert_eq!(slot_of(0, 5), None);
    }
}
