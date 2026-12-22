//! The control channel between room-server and loca-scribe: versioned, length-prefixed JSON frames over a Unix socket.
//!
//! Scribe listens on `ctl.sock` and takes one room-server at a time. Room-server sends `hello` first and
//! scribe answers with its own, then with its engine's state (`stt`). Each side names the newest version
//! it speaks and both use the lower of the two. Framing is the media channel's: a 4-byte big-endian body
//! length, then one JSON object whose `t` names the message ([`crate::media::encode_frame`]).
//!
//! Room-server numbers each `listen` and `stop` (`ask`) and scribe answers each, once it is applied,
//! with what it now holds for the call: `listening {call, ask, out}` or `stopped {call, ask}`.
//! Room-server shows a person left out, or a transcript paused, only once scribe has confirmed it
//! (ARCHITECTURE MEET-9). Version 1 had neither the number nor the answers; it was never released, and
//! neither side speaks it.
//!
//! Like media, scribe knows a call id and seat numbers, never a loca or a person: room-server maps a
//! `said` line's `(call, seat, n)` to the person seated there. Times are Unix milliseconds. Hotwords are
//! held in memory for the call and never logged.
use serde::{Deserialize, Serialize};

pub use crate::media::{decode_body, encode_frame, frame_body_len, CallId, FrameError, MAX_CAP};

/// The newest scribe control version this build speaks.
pub const SCRIBE_PROTO: u32 = 2;
/// The oldest scribe control version this build still speaks: the first that confirms.
pub const SCRIBE_PROTO_MIN: u32 = 2;
/// The most hotwords one `listen` carries: voxserve's own limit.
pub const MAX_HOTWORDS: usize = 50;
/// The longest hotword, in bytes of UTF-8: voxserve's own limit.
pub const MAX_HOTWORD_BYTES: usize = 64;
/// The longest language code `listen` may name.
pub const MAX_LANG_BYTES: usize = 8;
/// The longest text of one `said`, in bytes; scribe cuts a longer answer at a character boundary.
pub const MAX_SAID_BYTES: usize = 4096;
/// The most calls scribe listens to at once: as many as media holds.
pub const MAX_LISTENED_CALLS: usize = crate::media::MAX_CALLS;

/// What room-server tells scribe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToScribe {
    /// The first frame of a connection. `server_boot` changes on every room-server start.
    Hello { proto: u32, server_boot: u64 },
    /// Transcribe `call`, whose packets media copies to the tap. Sent again to change `out` or the names;
    /// the newest one holds. Seats in `out` are decoded only to judge echo, and never reach the
    /// speech-to-text engine. `hotwords` are the names to favour (at most [`MAX_HOTWORDS`], each 1 to
    /// [`MAX_HOTWORD_BYTES`] bytes). `lang` is a two-letter language code; without it scribe uses its own
    /// (`LOCA_SCRIBE_LANG`). `ask` numbers it: scribe answers `listening` or `stopped` with the same
    /// number once it is applied.
    Listen {
        call: CallId,
        ask: u64,
        #[serde(default)]
        out: Vec<u8>,
        #[serde(default)]
        hotwords: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
    },
    /// Stop transcribing `call` now: speech not yet sent to the engine is dropped, and an answer still
    /// coming for it is dropped too. `ask` as for `listen`.
    Stop { call: CallId, ask: u64 },
}

/// What scribe tells room-server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromScribe {
    /// The answer to room-server's `hello`: the newest version scribe speaks, `scribe_boot` (it changes
    /// on every scribe start), the calls it listens to (empty after a start: room-server sends `listen`
    /// again and marks the gap) and `engine`, the model alias it asks for (for attribution).
    Hello {
        proto: u32,
        scribe_boot: u64,
        calls: Vec<CallId>,
        engine: String,
    },
    /// What the occupant `n` of `seat` said between `from_ms` and `to_ms`. Never empty.
    Said {
        call: CallId,
        seat: u8,
        n: u32,
        from_ms: u64,
        to_ms: u64,
        text: String,
    },
    /// Speech between `from_ms` and `to_ms` that was not turned into text, and why. With `seat` (and its
    /// occupant `n`) it is one utterance of that seat; without, the whole call.
    Gap {
        call: CallId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        n: Option<u32>,
        from_ms: u64,
        to_ms: u64,
        why: GapWhy,
    },
    /// The speech-to-text engine's state, sent after `hello` and on every change.
    Stt { state: SttState },
    /// The answer to the `listen` or `stop` numbered `ask`, once applied: scribe listens to `call`, and
    /// the seats in `out` are left out. Nothing of theirs is held or waits for the engine, and nothing
    /// they say after this is sent to it. Speech of theirs already handed to the engine before the ask
    /// was applied may still finish its upload; its text is dropped, never sent here.
    Listening {
        call: CallId,
        ask: u64,
        out: Vec<u8>,
    },
    /// The answer to the `listen` or `stop` numbered `ask`, once applied: scribe does not listen to
    /// `call` (stopped, or a `listen` it could not apply). Nothing of it is held or waits for the engine,
    /// and nothing said in it after this is sent to it; speech already handed to the engine may still
    /// finish its upload, and its text is dropped.
    Stopped { call: CallId, ask: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttState {
    /// The engine answers and serves the model.
    Up,
    /// The engine answers but turned speech away (429), or scribe's own queue overflowed.
    Busy,
    /// The engine does not answer, fails, or does not serve the model.
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapWhy {
    /// Scribe's queue was full, or the engine was busy past the utterance's deadline.
    Busy,
    /// The engine did not answer, failed, or is down.
    Down,
    /// The engine refused the utterance itself (a 4xx other than 429).
    Refused,
    /// Media's tap was gone: no packets of the call reached scribe.
    Media,
}

impl ToScribe {
    /// Why this message cannot be applied, if it cannot: a call id that cannot be one, a seat outside
    /// the call, a hotword list over voxserve's limits, or a language that is not a short code.
    pub fn check(&self) -> Result<(), &'static str> {
        let call = match self {
            ToScribe::Hello { .. } => return Ok(()),
            ToScribe::Stop { call, .. } => call,
            ToScribe::Listen {
                call,
                out,
                hotwords,
                lang,
                ..
            } => {
                if out.iter().any(|s| !(1..=MAX_CAP).contains(s)) {
                    return Err("a seat in out is outside 1..=12");
                }
                if hotwords.len() > MAX_HOTWORDS {
                    return Err("more than 50 hotwords");
                }
                if hotwords
                    .iter()
                    .any(|h| h.trim().is_empty() || h.len() > MAX_HOTWORD_BYTES)
                {
                    return Err("a hotword is empty or over 64 bytes");
                }
                if lang.as_ref().is_some_and(|l| {
                    l.is_empty()
                        || l.len() > MAX_LANG_BYTES
                        || !l.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
                }) {
                    return Err("lang is not a language code");
                }
                call
            }
        };
        if !call.is_valid() {
            return Err("not a call id");
        }
        Ok(())
    }
}

impl ToScribe {
    /// The call and number of a `listen` or `stop`: what scribe confirms once it is applied.
    pub fn asked(&self) -> Option<(&CallId, u64)> {
        match self {
            ToScribe::Listen { call, ask, .. } | ToScribe::Stop { call, ask } => Some((call, *ask)),
            ToScribe::Hello { .. } => None,
        }
    }
}

/// The version both sides use when the other side's newest is `theirs`, or `None` when this build does
/// not speak it and must close the connection.
pub fn negotiate(theirs: u32) -> Option<u32> {
    let common = theirs.min(SCRIBE_PROTO);
    (common >= SCRIBE_PROTO_MIN).then_some(common)
}

/// `text` cut to at most [`MAX_SAID_BYTES`] at a character boundary.
pub fn bounded_said(mut text: String) -> String {
    if text.len() > MAX_SAID_BYTES {
        let mut end = MAX_SAID_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALL: &str = "c-7f3a";

    fn call() -> CallId {
        CallId(CALL.into())
    }

    fn round_trip<T: Serialize + for<'de> Deserialize<'de>>(msg: &T) -> T {
        decode_body(&encode_frame(msg).expect("encode")[4..]).expect("decode")
    }

    #[test]
    fn every_scribe_message_survives_a_frame_round_trip() {
        for msg in [
            ToScribe::Hello {
                proto: SCRIBE_PROTO,
                server_boot: 3,
            },
            ToScribe::Listen {
                call: call(),
                ask: 7,
                out: vec![2],
                hotwords: vec!["Ali".into(), "backend".into()],
                lang: Some("tr".into()),
            },
            ToScribe::Listen {
                call: call(),
                ask: 9,
                out: vec![],
                hotwords: vec![],
                lang: None,
            },
            ToScribe::Stop {
                call: call(),
                ask: 8,
            },
        ] {
            assert_eq!(round_trip(&msg), msg);
        }
        for msg in [
            FromScribe::Hello {
                proto: SCRIBE_PROTO,
                scribe_boot: 9,
                calls: vec![call()],
                engine: "balbal".into(),
            },
            FromScribe::Said {
                call: call(),
                seat: 1,
                n: 4,
                from_ms: 1_766_000_000_000,
                to_ms: 1_766_000_002_500,
                text: "merhaba".into(),
            },
            FromScribe::Gap {
                call: call(),
                seat: Some(1),
                n: Some(4),
                from_ms: 1,
                to_ms: 2,
                why: GapWhy::Busy,
            },
            FromScribe::Gap {
                call: call(),
                seat: None,
                n: None,
                from_ms: 1,
                to_ms: 2,
                why: GapWhy::Media,
            },
            FromScribe::Stt {
                state: SttState::Down,
            },
            FromScribe::Listening {
                call: call(),
                ask: 7,
                out: vec![2],
            },
            FromScribe::Stopped {
                call: call(),
                ask: 8,
            },
        ] {
            assert_eq!(round_trip(&msg), msg);
        }
    }

    /// Every `listen` and `stop` is numbered, and scribe answers with the number; one without a
    /// number is version 1's, which neither side speaks.
    #[test]
    fn a_listen_or_stop_carries_its_number_and_the_answer_names_it() {
        let numbered: ToScribe = serde_json::from_value(serde_json::json!({
            "t": "stop", "call": "c-7f3a", "ask": 4
        }))
        .expect("stop");
        assert_eq!(numbered.asked(), Some((&call(), 4)));
        for unnumbered in [
            serde_json::json!({"t": "stop", "call": "c-7f3a"}),
            serde_json::json!({"t": "listen", "call": "c-7f3a", "out": [3]}),
        ] {
            assert!(serde_json::from_value::<ToScribe>(unnumbered).is_err());
        }
        let listening = serde_json::to_value(FromScribe::Listening {
            call: call(),
            ask: 4,
            out: vec![3],
        })
        .expect("json");
        assert_eq!(
            listening,
            serde_json::json!({"t": "listening", "call": "c-7f3a", "ask": 4, "out": [3]})
        );
        assert_eq!(negotiate(1), None, "version 1 is not spoken");
        assert_eq!(negotiate(SCRIBE_PROTO), Some(2));
    }

    #[test]
    fn the_wire_names_are_the_documented_ones() {
        let listen: ToScribe = serde_json::from_value(serde_json::json!({
            "t": "listen", "call": "c-7f3a", "ask": 1, "out": [3], "hotwords": ["Deniz"], "lang": "tr"
        }))
        .expect("listen");
        assert!(matches!(listen, ToScribe::Listen { .. }));
        let gap = serde_json::to_value(FromScribe::Gap {
            call: call(),
            seat: None,
            n: None,
            from_ms: 10,
            to_ms: 20,
            why: GapWhy::Media,
        })
        .expect("json");
        assert_eq!(
            gap,
            serde_json::json!({"t": "gap", "call": "c-7f3a", "from_ms": 10, "to_ms": 20, "why": "media"})
        );
        let stt = serde_json::to_value(FromScribe::Stt {
            state: SttState::Busy,
        })
        .expect("json");
        assert_eq!(stt, serde_json::json!({"t": "stt", "state": "busy"}));
    }

    #[test]
    fn a_message_naming_a_loca_or_a_person_is_refused() {
        let listen = r#"{"t":"listen","call":"c","ask":1,"out":[],"hotwords":[]}"#;
        assert!(decode_body::<ToScribe>(listen.as_bytes()).is_ok());
        for body in [
            listen.replace('}', r#","loca":"room-a"}"#),
            listen.replace('}', r#","person":"p-1"}"#),
            r#"{"t":"stop","call":"c","ask":1,"seat":1}"#.to_string(),
            r#"{"t":"stop","call":"c","ask":-1}"#.to_string(),
            r#"{"t":"stop","call":"c"}"#.to_string(),
            r#"{"t":"record","call":"c"}"#.to_string(),
        ] {
            assert!(decode_body::<ToScribe>(body.as_bytes()).is_err(), "{body}");
        }
    }

    #[test]
    fn a_listen_over_the_limits_is_refused() {
        let listen = |out: Vec<u8>, hotwords: Vec<String>, lang: Option<&str>| ToScribe::Listen {
            call: call(),
            ask: 1,
            out,
            hotwords,
            lang: lang.map(str::to_string),
        };
        assert_eq!(
            listen(vec![1, 12], vec!["Ali".into()], Some("tr")).check(),
            Ok(())
        );
        let many = (0..=MAX_HOTWORDS).map(|i| format!("n{i}")).collect();
        for bad in [
            listen(vec![0], vec![], None),
            listen(vec![13], vec![], None),
            listen(vec![], many, None),
            listen(vec![], vec!["  ".into()], None),
            listen(vec![], vec!["x".repeat(MAX_HOTWORD_BYTES + 1)], None),
            listen(vec![], vec![], Some("")),
            listen(vec![], vec![], Some("tr; rm")),
            ToScribe::Stop {
                call: CallId("two words".into()),
                ask: 1,
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_common_version_is_the_lower_one() {
        assert_eq!(negotiate(SCRIBE_PROTO), Some(SCRIBE_PROTO));
        assert_eq!(negotiate(SCRIBE_PROTO + 3), Some(SCRIBE_PROTO));
        assert_eq!(negotiate(SCRIBE_PROTO_MIN - 1), None);
    }

    #[test]
    fn a_long_said_is_cut_at_a_character() {
        let text = "ş".repeat(MAX_SAID_BYTES);
        let cut = bounded_said(text);
        assert!(cut.len() <= MAX_SAID_BYTES);
        assert!(cut.chars().all(|c| c == 'ş'));
        assert_eq!(bounded_said("kısa".into()), "kısa");
    }
}
