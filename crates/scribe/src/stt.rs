//! The speech-to-text client: one utterance as an in-memory WAV, POSTed to an OpenAI-style transcription endpoint.
//!
//! `POST {url}/v1/audio/transcriptions` with `file`, `model`, `language` and `response_format=json`, plus
//! voxserve's own extensions: `hotwords[]` (names to favour) and `deadline_ms`, and its `speech` answer
//! (`no`: its gate heard no speech). Another OpenAI-style endpoint ignores the first two and never sends
//! the third, so names are not favoured, no deadline is kept, and silence comes back as empty text, which
//! is dropped. A 429 is tried once more if its `Retry-After` fits the deadline; a refused hotword list is
//! tried once without it. Nothing is written to disk: the WAV lives in memory for one request.
use std::time::{Duration, Instant};

use protocol::scribe::{bounded_said, GapWhy, MAX_HOTWORDS, MAX_HOTWORD_BYTES};

use crate::stream::RATE;

/// What scribe asks voxserve to promise for one utterance.
pub(crate) const DEADLINE_MS: u64 = 3000;
/// How long one request may take in all, upload and answer included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest answer body read.
const MAX_ANSWER_BYTES: u64 = 64 * 1024;

/// Where and how to reach the endpoint.
#[derive(Clone)]
pub struct Endpoint {
    /// Base URL, without a trailing slash: `http://voxserve:8080`.
    pub url: String,
    /// The bearer key, read from a file at start; never logged.
    pub key: Option<String>,
    pub model: String,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("url", &self.url)
            .field("key", &self.key.as_ref().map(|_| "(set)"))
            .field("model", &self.model)
            .finish()
    }
}

/// One utterance to transcribe.
pub(crate) struct Job {
    pub id: u64,
    pub pcm: Vec<i16>,
    pub hotwords: Vec<String>,
    pub lang: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Text(String),
    /// Empty text, or the engine's gate heard no speech.
    Nothing,
    Gap(GapWhy),
}

/// What one job came to, with what it says about the engine.
#[derive(Debug)]
pub(crate) struct Done {
    pub id: u64,
    pub answer: Answer,
    /// The engine turned speech away (429).
    pub busy: bool,
    /// The engine could not be reached, or failed.
    pub down: bool,
    /// The engine refused the job's hotword list: the call's list is dropped.
    pub hotwords_refused: bool,
}

/// The names voxserve takes: letters, digits, spaces and `- ' ’ . _`, at least one letter or digit, at
/// most 64 bytes, at most 50 of them. A name it would refuse would cost the whole request, so it is left
/// out here instead.
pub(crate) fn clean_hotwords(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let name = name.trim();
        let allowed = name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'' | '’' | '.' | '_'));
        let has_word = name.chars().any(char::is_alphanumeric);
        if allowed && has_word && name.len() <= MAX_HOTWORD_BYTES && !out.iter().any(|o| o == name)
        {
            out.push(name.to_string());
        }
        if out.len() == MAX_HOTWORDS {
            break;
        }
    }
    out
}

/// A 16 kHz mono 16-bit WAV of `pcm`, in memory.
pub(crate) fn wav(pcm: &[i16]) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let rate = RATE as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// The multipart form of one request, and its boundary.
pub(crate) fn form(job: &Job, model: &str, hotwords: bool) -> (String, Vec<u8>) {
    let boundary = format!("loca-scribe-{:016x}", fastrand::u64(..));
    let mut body = Vec::with_capacity(job.pcm.len() * 2 + 1024);
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    field("model", model);
    field("language", &job.lang);
    field("response_format", "json");
    field("deadline_ms", &DEADLINE_MS.to_string());
    if hotwords {
        for name in &job.hotwords {
            field("hotwords[]", name);
        }
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"utterance.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&wav(&job.pcm));
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into()
}

enum Reply {
    Status {
        code: u16,
        retry_after: Option<u64>,
        body: String,
    },
    Unreachable,
}

fn post(agent: &ureq::Agent, endpoint: &Endpoint, job: &Job, hotwords: bool) -> Reply {
    let (boundary, body) = form(job, &endpoint.model, hotwords);
    let mut request = agent
        .post(format!("{}/v1/audio/transcriptions", endpoint.url))
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        );
    if let Some(key) = &endpoint.key {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    match request.send(&body[..]) {
        Ok(mut response) => {
            let code = response.status().as_u16();
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok());
            let body = response
                .body_mut()
                .with_config()
                .limit(MAX_ANSWER_BYTES)
                .read_to_string()
                .unwrap_or_default();
            Reply::Status {
                code,
                retry_after,
                body,
            }
        }
        Err(_) => Reply::Unreachable,
    }
}

/// The text of a 200 answer: `text`, unless voxserve's `speech` says its gate heard none.
fn text_of(body: &str) -> Answer {
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(body) else {
        return Answer::Gap(GapWhy::Refused);
    };
    if answer.get("speech").and_then(|s| s.as_str()) == Some("no") {
        return Answer::Nothing;
    }
    match answer.get("text").and_then(|t| t.as_str()).map(str::trim) {
        Some("") | None => Answer::Nothing,
        Some(text) => Answer::Text(bounded_said(text.to_string())),
    }
}

fn error_code(body: &str) -> Option<String> {
    let answer: serde_json::Value = serde_json::from_str(body).ok()?;
    answer
        .pointer("/error/code")
        .and_then(|c| c.as_str())
        .map(str::to_string)
}

/// Transcribes one job, retrying a 429 once if it fits the deadline and a refused hotword list once
/// without it.
pub(crate) fn transcribe(agent: &ureq::Agent, endpoint: &Endpoint, job: &Job) -> Done {
    let started = Instant::now();
    let mut done = Done {
        id: job.id,
        answer: Answer::Nothing,
        busy: false,
        down: false,
        hotwords_refused: false,
    };
    let mut hotwords = !job.hotwords.is_empty();
    let mut retried_busy = false;
    loop {
        match post(agent, endpoint, job, hotwords) {
            Reply::Unreachable => {
                done.down = true;
                done.answer = Answer::Gap(GapWhy::Down);
            }
            Reply::Status {
                code: 200, body, ..
            } => done.answer = text_of(&body),
            Reply::Status {
                code: 429,
                retry_after,
                ..
            } => {
                done.busy = true;
                let wait = Duration::from_secs(retry_after.unwrap_or(1));
                let left = Duration::from_millis(DEADLINE_MS).saturating_sub(started.elapsed());
                if !retried_busy && wait <= left {
                    retried_busy = true;
                    std::thread::sleep(wait);
                    continue;
                }
                done.answer = Answer::Gap(GapWhy::Busy);
            }
            Reply::Status {
                code: 400, body, ..
            } if hotwords && error_code(&body).as_deref() == Some("invalid_hotwords") => {
                done.hotwords_refused = true;
                hotwords = false;
                continue;
            }
            Reply::Status { code, .. } if code >= 500 => {
                done.down = true;
                done.answer = Answer::Gap(GapWhy::Down);
            }
            Reply::Status { .. } => done.answer = Answer::Gap(GapWhy::Refused),
        }
        return done;
    }
}

/// Whether the endpoint answers and serves the model: `GET {url}/v1/models` lists it.
pub(crate) fn healthy(agent: &ureq::Agent, endpoint: &Endpoint) -> bool {
    let mut request = agent.get(format!("{}/v1/models", endpoint.url));
    if let Some(key) = &endpoint.key {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let Ok(mut response) = request.call() else {
        return false;
    };
    if response.status().as_u16() != 200 {
        return false;
    }
    let Ok(body) = response
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER_BYTES)
        .read_to_string()
    else {
        return false;
    };
    let Ok(list) = serde_json::from_str::<serde_json::Value>(&body) else {
        return false;
    };
    list.get("data")
        .and_then(|d| d.as_array())
        .is_some_and(|models| {
            models
                .iter()
                .any(|m| m.get("id").and_then(|i| i.as_str()) == Some(endpoint.model.as_str()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotwords_voxserve_would_refuse_are_left_out() {
        let names: Vec<String> = [
            "Ali",
            " Deniz ",
            "o'brien",
            "backend-2",
            "Ali",
            "🙂",
            "",
            "--",
            "a/b",
            &"x".repeat(65),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            clean_hotwords(&names),
            ["Ali", "Deniz", "o'brien", "backend-2"]
        );
        let many: Vec<String> = (0..80).map(|i| format!("n{i}")).collect();
        assert_eq!(clean_hotwords(&many).len(), MAX_HOTWORDS);
    }

    #[test]
    fn the_wav_is_16_khz_mono_16_bit() {
        let bytes = wav(&[0, 1, -1, i16::MAX]);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            16_000
        );
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
        assert_eq!(bytes.len(), 44 + 8);
    }

    #[test]
    fn an_answer_with_speech_no_or_empty_text_is_nothing() {
        assert_eq!(
            text_of(r#"{"text":"Merhaba","speech":"yes"}"#),
            Answer::Text("Merhaba".into())
        );
        assert_eq!(
            text_of(r#"{"text":"Merhaba"}"#),
            Answer::Text("Merhaba".into())
        );
        assert_eq!(
            text_of(r#"{"text":"uydurma","speech":"no"}"#),
            Answer::Nothing
        );
        assert_eq!(text_of(r#"{"text":"  "}"#), Answer::Nothing);
        assert_eq!(text_of("not json"), Answer::Gap(GapWhy::Refused));
    }

    #[test]
    fn the_form_names_voxserve_s_fields_and_hotwords_only_when_asked() {
        let job = Job {
            id: 1,
            pcm: vec![0; 160],
            hotwords: vec!["Ali".into(), "Deniz".into()],
            lang: "tr".into(),
        };
        let (boundary, body) = form(&job, "balbal", true);
        let text = String::from_utf8_lossy(&body);
        for part in [
            "name=\"model\"\r\n\r\nbalbal\r\n",
            "name=\"language\"\r\n\r\ntr\r\n",
            "name=\"deadline_ms\"\r\n\r\n3000\r\n",
            "name=\"hotwords[]\"\r\n\r\nAli\r\n",
            "name=\"hotwords[]\"\r\n\r\nDeniz\r\n",
            "filename=\"utterance.wav\"",
        ] {
            assert!(text.contains(part), "{part:?} missing");
        }
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
        let (_, plain) = form(&job, "balbal", false);
        assert!(!String::from_utf8_lossy(&plain).contains("hotwords"));
    }
}
