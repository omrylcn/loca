//! A Meeting's transcript end to end: room-server, loca-media and loca-scribe as processes, a fake speech-to-text endpoint, and people who speak real Opus in turn.
//!
//! What the stack must do (MEET-9): a line per utterance under the right person's name and in the order
//! spoken; nothing for a person who left their words out (scribe never sends them to the endpoint) nor
//! while paused, from the moment the roster says so (scribe confirmed it); and after scribe restarts, a
//! `gap restart` line and lines again.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use opus_pure::{Application, OpusEncoder, MAX_PACKET_BYTES};
use serde_json::Value;

use super::kit::{self, ROOT, STUCK};
use super::table::Table;

/// A speech-to-text endpoint that serves the model `balbal` and answers the n-th transcription
/// `söz n`; it counts the transcriptions it was asked for.
struct FakeStt {
    url: String,
    asked: Arc<AtomicUsize>,
}

impl FakeStt {
    fn start() -> FakeStt {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let Ok(clone) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(clone);
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    continue;
                }
                let mut len = 0usize;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                if reader.read_exact(&mut body).is_err() {
                    continue;
                }
                let answer = if first.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"balbal"}]}"#.to_string()
                } else {
                    let n = count.fetch_add(1, Ordering::SeqCst) + 1;
                    serde_json::json!({"text": format!("söz {n}"), "speech": "yes"}).to_string()
                };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _sent = stream.write_all(reply.as_bytes());
            }
        });
        FakeStt { url, asked }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

/// The real `loca-scribe` binary, its sockets in a directory of its own. Killed when dropped.
struct ScribeProcess {
    child: Child,
    dir: PathBuf,
    tap: PathBuf,
    stt: String,
}

impl ScribeProcess {
    fn start(dir: &Path, tap: &Path, stt: &str) -> ScribeProcess {
        let key = dir.join("stt.key");
        std::fs::write(&key, ["vx", "e2e", "7c2a"].join("-")).expect("key file");
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(dir.join("scribe.log"))
            .expect("scribe log");
        let mut command = Command::new(kit::helper_binary("loca-scribe"));
        command
            .env_clear()
            .env("LOCA_SCRIBE_SOCKET_DIR", dir)
            .env("LOCA_MEDIA_TAP", tap)
            .env("LOCA_SCRIBE_STT_URL", stt)
            .env("LOCA_SCRIBE_STT_MODEL", "balbal")
            .env("LOCA_SCRIBE_STT_KEY_FILE", &key)
            .env("LOCA_SCRIBE_LANG", "tr")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        kit::die_with_test(&mut command);
        let child = command.spawn().expect("start loca-scribe");
        let scribe = ScribeProcess {
            child,
            dir: dir.to_path_buf(),
            tap: tap.to_path_buf(),
            stt: stt.to_string(),
        };
        let by = Instant::now() + STUCK;
        while scribe.status().is_none() {
            assert!(
                Instant::now() < by,
                "loca-scribe did not start: see {}/scribe.log",
                dir.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        scribe
    }

    fn status(&self) -> Option<loca_scribe::status::Status> {
        loca_scribe::status::query(&self.dir.join("status.sock")).ok()
    }

    /// Killed, and started again on the same sockets.
    fn restart(self) -> ScribeProcess {
        let (dir, tap, stt) = (self.dir.clone(), self.tap.clone(), self.stt.clone());
        drop(self);
        ScribeProcess::start(&dir, &tap, &stt)
    }
}

impl Drop for ScribeProcess {
    fn drop(&mut self) {
        kit::stop(&mut self.child, "loca-scribe");
    }
}

/// About two seconds of a voiced tone in syllables between silences, as a browser's Opus packets.
fn utterance() -> Vec<Vec<u8>> {
    let mut pcm = vec![0f32; 48_000 / 2];
    for k in 0..(48_000 * 2) {
        let t = k as f32 / 48_000.0;
        let syllable = (0.5 - 0.5 * (2.0 * std::f32::consts::PI * 4.0 * t).cos()).powf(0.5);
        let voice: f32 = (1..=6)
            .map(|h| (2.0 * std::f32::consts::PI * 140.0 * h as f32 * t).sin() / h as f32)
            .sum();
        pcm.push(0.08 * syllable * voice);
    }
    pcm.extend(vec![0f32; 48_000 * 3 / 2]);
    let mut encoder = OpusEncoder::new(48_000, 1, Application::Voip).expect("encoder");
    encoder.bitrate_bps = 32_000;
    let mut buf = vec![0u8; MAX_PACKET_BYTES];
    pcm.chunks(960)
        .map(|frame| {
            let mut frame = frame.to_vec();
            frame.resize(960, 0.0);
            let len = encoder.encode(&frame, 960, &mut buf).expect("encode");
            buf[..len].to_vec()
        })
        .collect()
}

/// The said lines the loca holds for its running meeting, as `name: text`, in id order.
async fn said(base: &str, room: &str, started_at: &Value) -> Vec<String> {
    let page: Value = reqwest::Client::new()
        .get(format!(
            "{base}/rooms/{room}/transcript?meeting={started_at}"
        ))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .expect("transcript")
        .json()
        .await
        .expect("json");
    page["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter(|l| l["kind"] == "said")
        .map(|l| {
            format!(
                "{}: {}",
                l["name"].as_str().unwrap_or("?"),
                l["text"].as_str().unwrap_or("")
            )
        })
        .collect()
}

/// Waits until the person's channel brings a line of `kind`; that line.
async fn line(t: &mut Table, me: usize, kind: &str, within: Duration) -> Value {
    let frame = t
        .next_within(me, kind, within, |v| {
            v["t"] == "meeting_text"
                && v["lines"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|l| l["kind"] == kind))
        })
        .await;
    frame["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|l| l["kind"] == kind)
        .cloned()
        .expect("the line")
}

#[tokio::test]
async fn people_speaking_in_turn_are_written_in_order_under_their_names_and_the_rules_hold() {
    let _turn = kit::exclusive().await;
    let stt = FakeStt::start();
    let scribe_dir = tempfile::tempdir().expect("scribe directory");
    kit::private_dir(scribe_dir.path());
    let socket = scribe_dir.path().join("ctl.sock");
    let socket = socket.to_str().expect("path");
    let mut t = Table::open_with("desk", &[("LOCA_SCRIBE_SOCKET", socket)]).await;
    let tap = t.dir.path().join("tap").join("tap.sock");
    let mut scribe = ScribeProcess::start(scribe_dir.path(), &tap, &stt.url);
    let base = t.base();
    let on = reqwest::Client::new()
        .put(format!("{base}/rooms/desk/extensions/transcript"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .expect("extension");
    assert!(on.status().is_success(), "{}", on.status());
    let boss = t.master().await;
    let ayse = t.member("meet-ayse").await;
    // Silent between their utterances, on every connection: a person's connection comes with the
    // offer, which may follow `meeting_joined`, and a page that speaks sends marked packets that decode
    // as noise and are cut as speech.
    for person in [boss, ayse] {
        t.people[person].silent = true;
        t.seated(person).await;
        t.voices.speaking(person, false);
    }
    // A script given before the person's connection exists is lost (the connection comes with the
    // offer, after `meeting_joined`): both are connected, at the page and at media, before anyone speaks.
    t.until("both connected", STUCK, |t, line| {
        [boss, ayse]
            .iter()
            .all(|p| line.peer(*p).is_some_and(|peer| peer.connected))
            && t.media().status().seats_connected == 2
    })
    .await;
    let roster = t
        .next(boss, "a transcriber", |v| {
            v["t"] == "meeting_roster" && v["transcript"]["transcriber"] == "up"
        })
        .await;
    let started_at = roster["started_at"].clone();
    t.send(
        boss,
        serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": true}),
    )
    .await;
    line(&mut t, boss, "on", STUCK).await;
    let by = Instant::now() + STUCK;
    while scribe.status().is_none_or(|s| !s.tap || s.calls != 1) {
        assert!(Instant::now() < by, "scribe never listened to the call");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // In turn: the Master, then Ayşe. Each line is shown to both, under the speaker's name.
    for speaker in [boss, ayse] {
        t.voices.say(speaker, utterance());
        let shown = line(&mut t, ayse, "said", STUCK).await;
        assert_eq!(
            shown["principal_id"],
            t.people[speaker].principal.as_str(),
            "{shown}"
        );
    }
    let master = t.people[boss].name.clone();
    let lines = said(&base, "desk", &started_at).await;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].ends_with(": söz 1") && lines[1] == "meet-ayse: söz 2",
        "the right speakers, in order: {lines:?} ({master})"
    );

    // Ayşe leaves her words out: once the roster says she is left out (scribe confirmed it), nothing
    // of hers reaches the endpoint.
    t.send(
        ayse,
        serde_json::json!({"t": "meeting_leave_out", "room": "desk", "out": true}),
    )
    .await;
    let her = t.people[ayse].principal.clone();
    t.next(ayse, "left out", |v| {
        v["t"] == "meeting_roster"
            && v["transcript"]["left_out"]
                .as_array()
                .is_some_and(|l| l.iter().any(|p| *p == her.as_str()))
    })
    .await;
    let asked = stt.asked();
    t.voices.say(ayse, utterance());
    t.run_for(Duration::from_secs(5)).await;
    assert_eq!(
        stt.asked(),
        asked,
        "a left-out seat never reaches the engine"
    );
    t.voices.say(boss, utterance());
    let shown = line(&mut t, ayse, "said", STUCK).await;
    assert_eq!(shown["principal_id"], t.people[boss].principal.as_str());

    // Scribe restarts: a gap says so, and lines come again.
    scribe = scribe.restart();
    let gap = line(&mut t, boss, "gap", STUCK).await;
    assert_eq!(gap["text"], "restart");
    let by = Instant::now() + STUCK;
    while scribe.status().is_none_or(|s| s.calls != 1) {
        assert!(Instant::now() < by, "scribe never listened again");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    t.voices.say(boss, utterance());
    let shown = line(&mut t, boss, "said", STUCK).await;
    assert_eq!(shown["principal_id"], t.people[boss].principal.as_str());

    // Paused: nothing reaches the endpoint.
    t.send(
        boss,
        serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": false}),
    )
    .await;
    line(&mut t, boss, "paused", STUCK).await;
    t.next(boss, "paused in force", |v| {
        v["t"] == "meeting_roster" && v["transcript"]["state"] == "paused"
    })
    .await;
    let asked = stt.asked();
    t.voices.say(boss, utterance());
    t.run_for(Duration::from_secs(5)).await;
    assert_eq!(stt.asked(), asked, "a paused transcript sends nothing");
    assert!(
        t.media().status().tapped_calls == 0,
        "the tap is off while paused"
    );
}
