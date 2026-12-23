//! The `loca-scribe` binary as an operator runs it: configuration refusals, `--status` and `--health`, a clean
//! stop on SIGTERM, a log that never shows the endpoint's key, and no file written while it transcribes.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use opus_pure::{Application, OpusEncoder, MAX_PACKET_BYTES};
use protocol::media::tap::{TapFrame, TapPacket, TAP_PROTO};
use protocol::media::CallId;
use protocol::scribe::{
    decode_body, encode_frame, frame_body_len, FromScribe, ToScribe, SCRIBE_PROTO,
};

const BINARY: &str = env!("CARGO_BIN_EXE_loca-scribe");
/// A made-up key, built from parts so no scanner takes it for a real one.
const KEY_PARTS: [&str; 3] = ["vx", "test", "4f1c9e"];
static NEXT: AtomicU32 = AtomicU32::new(0);

fn key() -> String {
    KEY_PARTS.join("-")
}

fn dir(name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("loca-scribe-cli-{}-{n}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("test dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
    dir
}

fn command(sockets: &Path, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(BINARY);
    command.env_clear().env("LOCA_SCRIBE_SOCKET_DIR", sockets);
    for (k, v) in env {
        command.env(k, v);
    }
    command
}

fn run(sockets: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    command(sockets, env)
        .args(args)
        .output()
        .expect("run loca-scribe")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_configuration_that_cannot_work_is_refused_with_its_reason() {
    let sockets = dir("refused");
    let key_file = sockets.join("two-lines.key");
    std::fs::write(&key_file, format!("{}\nsecond\n", key())).expect("key file");
    let key_path = key_file.to_str().expect("path");
    let open = dir("open");
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let url = ("LOCA_SCRIBE_STT_URL", "http://127.0.0.1:9");
    let model = ("LOCA_SCRIBE_STT_MODEL", "balbal");
    for (env, says) in [
        (vec![model], "LOCA_SCRIBE_STT_URL is required"),
        (
            vec![("LOCA_SCRIBE_STT_URL", "ftp://stt.example.test"), model],
            "not an http",
        ),
        (
            vec![
                ("LOCA_SCRIBE_STT_URL", "http://user:pw@stt.example.test"),
                model,
            ],
            "credentials",
        ),
        (vec![url], "LOCA_SCRIBE_STT_MODEL is required"),
        (
            vec![url, model, ("LOCA_SCRIBE_LANG", "turkish")],
            "two-letter",
        ),
        (
            vec![url, model, ("LOCA_SCRIBE_STT_KEY_FILE", "/nonexistent/key")],
            "LOCA_SCRIBE_STT_KEY_FILE",
        ),
        (
            vec![url, model, ("LOCA_SCRIBE_STT_KEY_FILE", key_path)],
            "one key on one line",
        ),
    ] {
        let out = run(&sockets, &[], &env);
        assert!(!out.status.success(), "{env:?} was accepted");
        assert!(stderr(&out).contains(says), "{env:?}: {}", stderr(&out));
        assert!(!stderr(&out).contains(&key()), "the key was shown back");
    }
    let out = run(&open, &[], &[url, model]);
    assert!(
        stderr(&out).contains("open to other users"),
        "{}",
        stderr(&out)
    );
    let out = run(&sockets, &["--sideways"], &[]);
    assert!(stderr(&out).contains("unknown argument"));
    let out = run(&sockets, &["--health"], &[]);
    assert!(!out.status.success(), "health with nothing running");
    for d in [sockets, open] {
        std::fs::remove_dir_all(d).expect("clean");
    }
}

/// A one-request-at-a-time endpoint that serves `balbal` and answers every transcription with `text`;
/// it keeps the authorization headers it saw.
fn endpoint(text: &'static str) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut first = String::new();
            reader.read_line(&mut first).expect("request line");
            let (mut len, mut auth) = (0usize, String::new());
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).expect("header");
                if h.trim().is_empty() {
                    break;
                }
                let lower = h.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                if lower.starts_with("authorization:") {
                    auth = h["authorization:".len()..].trim().to_string();
                }
            }
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).expect("body");
            let answer = if first.starts_with("GET /v1/models") {
                r#"{"object":"list","data":[{"id":"balbal"}]}"#.to_string()
            } else {
                keep.lock().unwrap().push(auth);
                serde_json::json!({"text": text, "speech": "yes"}).to_string()
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _sent = stream.write_all(reply.as_bytes());
        }
    });
    (url, seen)
}

/// Two seconds of a voiced tone in syllables, then silence, as a browser's Opus packets.
fn spoken(call: &CallId, start_ms: u64) -> Vec<TapPacket> {
    let mut pcm = vec![0f32; 48_000 / 5];
    for k in 0..(48_000 * 2) {
        let t = k as f32 / 48_000.0;
        let syllable = (0.5 - 0.5 * (2.0 * std::f32::consts::PI * 4.0 * t).cos()).powf(0.5);
        let voice: f32 = (1..=6)
            .map(|h| (2.0 * std::f32::consts::PI * 140.0 * h as f32 * t).sin() / h as f32)
            .sum();
        pcm.push(0.08 * syllable * voice);
    }
    pcm.extend(vec![0f32; 48_000 * 3 / 2]);
    let mut enc = OpusEncoder::new(48_000, 1, Application::Voip).expect("encoder");
    enc.bitrate_bps = 32_000;
    enc.use_inband_fec = true;
    let mut buf = vec![0u8; MAX_PACKET_BYTES];
    pcm.chunks(960)
        .enumerate()
        .map(|(k, frame)| {
            let mut frame = frame.to_vec();
            frame.resize(960, 0.0);
            let len = enc.encode(&frame, 960, &mut buf).expect("encode");
            TapPacket {
                call: call.clone(),
                seat: 1,
                n: 3,
                seq: 100 + k as u64,
                ts: (k * 960) as u32,
                at_ms: start_ms + 20 * k as u64,
                payload: buf[..len].to_vec(),
            }
        })
        .collect()
}

fn read_frame(stream: &mut UnixStream) -> Option<FromScribe> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).ok()?;
    let mut body = vec![0u8; frame_body_len(header).ok()?];
    stream.read_exact(&mut body).ok()?;
    decode_body(&body).ok()
}

fn files_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect()
}

struct Serving(Child);

impl Drop for Serving {
    fn drop(&mut self) {
        // The test may have stopped it already.
        let _killed = self.0.kill();
        let _reaped = self.0.wait();
    }
}

/// Review 2a: compose always names the key file; an empty one is a keyless endpoint, never a
/// refusal that would restart scribe forever.
#[test]
fn an_empty_key_file_is_no_key_and_scribe_serves() {
    let (sockets, media_dir, secrets) = (
        dir("sockets-nokey"),
        dir("media-nokey"),
        dir("secrets-nokey"),
    );
    let key_file = secrets.join("stt.key");
    std::fs::write(&key_file, "\n").expect("key file");
    let _tap = UnixListener::bind(media_dir.join("tap.sock")).expect("tap");
    let (url, _auths) = endpoint("metin");
    let child = command(
        &sockets,
        &[
            ("LOCA_SCRIBE_STT_URL", &url),
            ("LOCA_SCRIBE_STT_MODEL", "balbal"),
            ("LOCA_SCRIBE_STT_KEY_FILE", key_file.to_str().expect("path")),
            (
                "LOCA_MEDIA_TAP",
                media_dir.join("tap.sock").to_str().expect("path"),
            ),
        ],
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .expect("start loca-scribe");
    let mut serving = Serving(child);
    let by = Instant::now() + Duration::from_secs(10);
    while !run(&sockets, &["--health"], &[]).status.success() {
        assert!(
            serving.0.try_wait().expect("state").is_none(),
            "loca-scribe exited on an empty key file"
        );
        assert!(Instant::now() < by, "loca-scribe never answered --health");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_transcribes_writes_no_file_never_logs_its_key_and_stops_cleanly() {
    let (sockets, cwd, tmp, home, media_dir) = (
        dir("sockets"),
        dir("cwd"),
        dir("tmp"),
        dir("home"),
        dir("media"),
    );
    let secrets = dir("secrets");
    let key_file = secrets.join("stt.key");
    std::fs::write(&key_file, format!("{}\n", key())).expect("key file");
    let tap = UnixListener::bind(media_dir.join("tap.sock")).expect("tap");
    let (url, auths) = endpoint("Bence cuma çıkalım");
    let mut child = command(
        &sockets,
        &[
            ("LOCA_SCRIBE_STT_URL", &url),
            ("LOCA_SCRIBE_STT_MODEL", "balbal"),
            ("LOCA_SCRIBE_STT_KEY_FILE", key_file.to_str().expect("path")),
            (
                "LOCA_MEDIA_TAP",
                media_dir.join("tap.sock").to_str().expect("path"),
            ),
            ("TMPDIR", tmp.to_str().expect("path")),
            ("HOME", home.to_str().expect("path")),
        ],
    );
    let child = child
        .current_dir(&cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start loca-scribe");
    let mut serving = Serving(child);
    let by = Instant::now() + Duration::from_secs(10);
    while !run(&sockets, &["--health"], &[]).status.success() {
        assert!(Instant::now() < by, "loca-scribe never answered --health");
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = run(&sockets, &["--status"], &[]);
    let counts: serde_json::Value = serde_json::from_slice(&status.stdout).expect("status JSON");
    assert_eq!(counts["calls"], 0);

    let mut control = UnixStream::connect(sockets.join("ctl.sock")).expect("control");
    control
        .write_all(
            &encode_frame(&ToScribe::Hello {
                proto: SCRIBE_PROTO,
                server_boot: 1,
            })
            .expect("hello"),
        )
        .expect("write hello");
    let call = CallId("c-cli".into());
    control
        .write_all(
            &encode_frame(&ToScribe::Listen {
                call: call.clone(),
                ask: 1,
                out: vec![],
                hotwords: vec!["Ali".into()],
                lang: None,
            })
            .expect("listen"),
        )
        .expect("write listen");
    let (mut media, _) = tap.accept().expect("scribe connects to the tap");
    let hello = TapFrame::Hello {
        proto: TAP_PROTO,
        media_boot: 1,
    };
    media
        .write_all(&hello.encode().expect("hello"))
        .expect("tap hello");
    std::thread::sleep(Duration::from_millis(300));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as u64;
    for p in spoken(&call, now - 10_000) {
        media
            .write_all(&TapFrame::Packet(p).encode().expect("packet"))
            .expect("write packet");
    }
    control
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    let said = loop {
        match read_frame(&mut control).expect("a frame from scribe before the deadline") {
            FromScribe::Said { seat, n, text, .. } => break (seat, n, text),
            _ => continue,
        }
    };
    assert_eq!(said, (1, 3, "Bence cuma çıkalım".to_string()));
    assert_eq!(
        auths.lock().unwrap().as_slice(),
        [format!("Bearer {}", key())]
    );

    for d in [&cwd, &tmp, &home, &media_dir] {
        let files: Vec<String> = files_in(d)
            .into_iter()
            .filter(|f| f != "tap.sock")
            .collect();
        assert!(
            files.is_empty(),
            "scribe wrote {files:?} in {}",
            d.display()
        );
    }
    let mut sockets_now = files_in(&sockets);
    sockets_now.sort();
    assert_eq!(sockets_now, ["ctl.sock", "status.sock"], "only its sockets");

    // Stopped as compose stops it.
    let pid = serving.0.id().to_string();
    assert!(Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .expect("kill")
        .success());
    let by = Instant::now() + Duration::from_secs(5);
    let exit = loop {
        if let Some(exit) = serving.0.try_wait().expect("wait") {
            break exit;
        }
        assert!(Instant::now() < by, "loca-scribe did not stop on SIGTERM");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(exit.success(), "{exit:?}");
    let mut log = String::new();
    serving
        .0
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut log)
        .expect("log");
    assert!(!log.contains(&key()), "the key is in the log");
    assert!(!log.contains("Bence"), "a word said is in the log");
    assert!(log.contains("with a key"), "{log}");
    assert!(
        files_in(&sockets).is_empty(),
        "its sockets are removed at the stop"
    );
    for d in [sockets, cwd, tmp, home, media_dir, secrets] {
        std::fs::remove_dir_all(d).expect("clean");
    }
}

/// The child's CPU time so far and its resident memory in KiB.
fn usage(pid: u32) -> (Duration, u64) {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("stat");
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .expect("stat")
        .1
        .split_whitespace()
        .collect();
    let ticks: u64 =
        fields[11].parse::<u64>().expect("utime") + fields[12].parse::<u64>().expect("stime");
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("status");
    let rss = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
        .expect("VmRSS");
    (Duration::from_millis(ticks * 10), rss)
}

/// What scribe costs with `seats` seats all talking for 30 s in real time (2 s of voice, 1.5 s of
/// silence, again and again), against an endpoint that answers at once. Outside the gate; run in
/// release: `cargo test --release -p loca-scribe --test cli -- --ignored --nocapture what_scribe_costs`.
#[test]
#[ignore = "a measured run of 30 s per step; run in release"]
fn what_scribe_costs_with_seats_all_talking() {
    for seats in [1u8, 5, 12] {
        let (sockets, media_dir) = (dir("load-sockets"), dir("load-media"));
        let tap = UnixListener::bind(media_dir.join("tap.sock")).expect("tap");
        let (url, auths) = endpoint("metin");
        let child = command(
            &sockets,
            &[
                ("LOCA_SCRIBE_STT_URL", &url),
                ("LOCA_SCRIBE_STT_MODEL", "balbal"),
                (
                    "LOCA_MEDIA_TAP",
                    media_dir.join("tap.sock").to_str().expect("path"),
                ),
            ],
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start loca-scribe");
        let serving = Serving(child);
        let by = Instant::now() + Duration::from_secs(10);
        while !run(&sockets, &["--health"], &[]).status.success() {
            assert!(Instant::now() < by, "loca-scribe never answered --health");
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut control = UnixStream::connect(sockets.join("ctl.sock")).expect("control");
        let call = CallId("c-load".into());
        for msg in [
            ToScribe::Hello {
                proto: SCRIBE_PROTO,
                server_boot: 1,
            },
            ToScribe::Listen {
                call: call.clone(),
                ask: 1,
                out: vec![],
                hotwords: vec![],
                lang: None,
            },
        ] {
            control
                .write_all(&encode_frame(&msg).expect("frame"))
                .expect("write");
        }
        let (mut media, _) = tap.accept().expect("tap");
        media
            .write_all(
                &TapFrame::Hello {
                    proto: TAP_PROTO,
                    media_boot: 1,
                }
                .encode()
                .expect("hello"),
            )
            .expect("hello");
        let cycle = spoken(&call, 0);
        let (idle_cpu, idle_rss) = usage(serving.0.id());
        let started = Instant::now();
        let mut peak = idle_rss;
        let frames = 30 * 50;
        for k in 0..frames {
            let due = started + Duration::from_millis(20 * k as u64);
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            let at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_millis() as u64;
            for seat in 1..=seats {
                let base = &cycle[k % cycle.len()];
                let mut p = base.clone();
                p.seat = seat;
                p.seq = 1_000 + k as u64;
                p.ts = (k * 960) as u32;
                p.at_ms = at_ms;
                media
                    .write_all(&TapFrame::Packet(p).encode().expect("packet"))
                    .expect("write");
            }
            if k % 250 == 0 {
                peak = peak.max(usage(serving.0.id()).1);
            }
        }
        let wall = started.elapsed();
        let (cpu, rss) = usage(serving.0.id());
        peak = peak.max(rss);
        let status = run(&sockets, &["--status"], &[]);
        let counts: serde_json::Value = serde_json::from_slice(&status.stdout).expect("status");
        println!(
            "seats {seats}: cpu {:.3} cores, rss idle {idle_rss} KiB peak {peak} KiB, utterances {}, said {}, requests {}",
            (cpu - idle_cpu).as_secs_f64() / wall.as_secs_f64(),
            counts["utterances"],
            counts["said"],
            auths.lock().unwrap().len(),
        );
        drop(serving);
        for d in [sockets, media_dir] {
            std::fs::remove_dir_all(d).expect("clean");
        }
    }
}
