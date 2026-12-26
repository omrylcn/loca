//! The `loca-media` binary as an operator runs it: its configuration refusals, `--status` and `--health`,
//! a clean stop on SIGTERM, an IPv6 address refused, and a log that never quotes a browser's SDP.
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use protocol::media::{
    decode_body, encode_frame, frame_body_len, CallId, FromMedia, ToMedia, MEDIA_PROTO,
};

const BINARY: &str = env!("CARGO_BIN_EXE_loca-media");
static NEXT: AtomicU32 = AtomicU32::new(0);

fn dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("loca-media-cli-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("test dir");
    dir
}

fn free_port() -> u16 {
    for _ in 0..50 {
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("UDP");
        let port = udp.local_addr().expect("address").port();
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free port");
}

fn command(dir: &Path, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(BINARY);
    command.env_clear().env("LOCA_MEDIA_SOCKET_DIR", dir);
    for (key, value) in env {
        command.env(key, value);
    }
    command
}

fn run(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    command(dir, env)
        .args(args)
        .output()
        .expect("run loca-media")
}

/// A serving process, killed when dropped.
struct Serving {
    child: Child,
    dir: PathBuf,
}

impl Serving {
    fn start(public_ip: &str, bind: Option<&str>) -> Serving {
        let dir = dir();
        let port = free_port();
        let port_text = port.to_string();
        let mut env = vec![
            ("LOCA_MEDIA_PUBLIC_IP", public_ip),
            ("LOCA_MEDIA_PORT", port_text.as_str()),
        ];
        if let Some(bind) = bind {
            env.push(("LOCA_MEDIA_BIND", bind));
        }
        let log = std::fs::File::create(dir.join("media.log")).expect("log");
        let child = command(&dir, &env)
            .stderr(log)
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn");
        let serving = Serving { child, dir };
        let by = Instant::now() + Duration::from_secs(10);
        while !run(&serving.dir, &["--health"], &[]).status.success() {
            assert!(Instant::now() < by, "never healthy: {}", serving.log());
            std::thread::sleep(Duration::from_millis(20));
        }
        serving
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("media.log")).unwrap_or_default()
    }

    fn status(&self) -> serde_json::Value {
        let out = run(&self.dir, &["--status"], &[]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("status JSON")
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        // A process that already exited cannot be killed; that is the state wanted.
        let _gone = self.child.kill();
        let _reaped = self.child.wait();
    }
}

/// Runs loca-media with `env` and returns its exit and stderr, or `None` if it was still serving after
/// five seconds (it is then killed).
fn exits(dir: &Path, env: &[(&str, &str)]) -> Option<(bool, String)> {
    let mut child = command(dir, env)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let by = Instant::now() + Duration::from_secs(5);
    while Instant::now() < by {
        if let Some(status) = child.try_wait().expect("wait") {
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .expect("stderr")
                .read_to_string(&mut stderr)
                .expect("stderr");
            return Some((status.success(), stderr));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().expect("kill");
    child.wait().expect("reap");
    None
}

#[test]
fn bad_configuration_is_refused_before_anything_is_bound() {
    let dir = dir();
    let port = free_port().to_string();
    let cases: [(&[(&str, &str)], &str); 7] = [
        (&[], "LOCA_MEDIA_PUBLIC_IP is required"),
        (
            &[("LOCA_MEDIA_PUBLIC_IP", "not-an-ip")],
            "is not an address",
        ),
        (
            &[("LOCA_MEDIA_PUBLIC_IP", "2001:db8::10")],
            "IPv4 only for now",
        ),
        (
            &[
                ("LOCA_MEDIA_PUBLIC_IP", "127.0.0.1"),
                ("LOCA_MEDIA_PORT", "0"),
            ],
            "LOCA_MEDIA_PORT=0",
        ),
        (
            &[
                ("LOCA_MEDIA_PUBLIC_IP", "127.0.0.1"),
                ("LOCA_MEDIA_PORT", &port),
                ("LOCA_MEDIA_ORPHAN_SECS", "0"),
            ],
            "LOCA_MEDIA_ORPHAN_SECS=0",
        ),
        (
            &[
                ("LOCA_MEDIA_PUBLIC_IP", "127.0.0.1"),
                ("LOCA_MEDIA_PORT", &port),
                ("LOCA_MEDIA_BIND", "::"),
            ],
            "LOCA_MEDIA_BIND=:: is IPv6",
        ),
        (
            &[
                ("LOCA_MEDIA_PUBLIC_IP", "127.0.0.1"),
                ("LOCA_MEDIA_PORT", &port),
                ("LOCA_MEDIA_ORPHAN_SECS", "18446744073709551615"),
            ],
            "is over a day",
        ),
    ];
    for (env, says) in cases {
        let (ok, stderr) =
            exits(&dir, env).unwrap_or_else(|| panic!("{env:?} was accepted and served"));
        assert!(!ok, "{env:?} was accepted");
        assert!(stderr.contains(says), "{env:?}: {stderr}");
    }
    assert!(!dir.join("ctl.sock").exists());
}

#[test]
fn health_fails_with_no_process_and_an_unknown_argument_is_refused() {
    let dir = dir();
    assert!(!run(&dir, &["--health"], &[]).status.success());
    assert!(!run(&dir, &["--bogus"], &[]).status.success());
}

fn frame_out(stream: &mut UnixStream, msg: &ToMedia) {
    stream
        .write_all(&encode_frame(msg).expect("encode"))
        .expect("write");
}

fn frame_in(stream: &mut UnixStream) -> FromMedia {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).expect("header");
    let mut body = vec![0u8; frame_body_len(header).expect("length")];
    stream.read_exact(&mut body).expect("body");
    decode_body(&body).expect("message")
}

#[test]
fn a_served_process_reports_counts_never_logs_a_browsers_sdp_and_stops_cleanly() {
    let serving = Serving::start("127.0.0.1", None);
    let status = serving.status();
    assert_eq!(
        (status["calls"].as_u64(), status["controller"].as_bool()),
        (Some(0), Some(false))
    );
    let mut control = UnixStream::connect(serving.dir.join("ctl.sock")).expect("control");
    control
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    frame_out(
        &mut control,
        &ToMedia::Hello {
            proto: MEDIA_PROTO,
            server_boot: 1,
        },
    );
    assert!(matches!(frame_in(&mut control), FromMedia::Hello { .. }));
    let call = CallId("c1".into());
    frame_out(
        &mut control,
        &ToMedia::Open {
            call: call.clone(),
            cap: 3,
        },
    );
    frame_out(
        &mut control,
        &ToMedia::Admit {
            call: call.clone(),
            seat: 1,
            muted: false,
            screen: false,
        },
    );
    let FromMedia::Offer { n, .. } = frame_in(&mut control) else {
        panic!("no offer");
    };
    let address = "203.0.113.77";
    let sdp =
        format!("v=0\r\nbroken\r\na=candidate:1 1 udp 2122260223 {address} 54321 typ host\r\n");
    frame_out(
        &mut control,
        &ToMedia::Answer {
            call,
            seat: 1,
            n,
            sdp,
        },
    );
    assert!(matches!(
        frame_in(&mut control),
        FromMedia::SeatState { seat: 1, .. }
    ));
    assert_eq!(serving.status()["controller"].as_bool(), Some(true));
    let log = serving.log();
    assert!(
        log.lines().any(|l| l.ends_with("seat 1 lost: answer SDP")),
        "the log says more than which step failed: {log}"
    );
    assert!(
        !log.contains(address),
        "the log quotes the browser's SDP: {log}"
    );
    let mut serving = serving;
    let killed = Command::new("kill")
        .args(["-TERM", &serving.child.id().to_string()])
        .status();
    assert!(killed.expect("kill").success());
    let by = Instant::now() + Duration::from_secs(5);
    let exit = loop {
        if let Some(exit) = serving.child.try_wait().expect("wait") {
            break exit;
        }
        assert!(Instant::now() < by, "SIGTERM did not stop loca-media");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(exit.success(), "{exit:?}: {}", serving.log());
    assert!(!serving.dir.join("ctl.sock").exists() && !serving.dir.join("status.sock").exists());
}

#[test]
fn a_bad_control_frame_is_logged_without_its_content() {
    let serving = Serving::start("127.0.0.1", None);
    let mut control = UnixStream::connect(serving.dir.join("ctl.sock")).expect("control");
    control
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    frame_out(
        &mut control,
        &ToMedia::Hello {
            proto: MEDIA_PROTO,
            server_boot: 1,
        },
    );
    assert!(matches!(frame_in(&mut control), FromMedia::Hello { .. }));
    let secret = "a=candidate:1 1 udp 1 198.51.100.23 40000 typ host";
    let body = format!(r#"{{"t":"answer","call":"c1","seat":"{secret}","n":1,"sdp":""}}"#);
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(body.as_bytes());
    control.write_all(&frame).expect("write");
    let mut rest = Vec::new();
    // Media closes the connection; whatever the read returns, the log is what is checked.
    let _closed = control.read_to_end(&mut rest);
    let by = Instant::now() + Duration::from_secs(5);
    while !serving.log().contains("disconnected") {
        assert!(Instant::now() < by, "{}", serving.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !serving.log().contains("198.51.100.23"),
        "the log quotes the frame: {}",
        serving.log()
    );
}
