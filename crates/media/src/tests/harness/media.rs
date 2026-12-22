//! A media process for a test, in a thread of the test or as the real `loca-media` binary, and the
//! stand-in room-server connection to it.
use std::io::{Read, Write};
use std::net::{SocketAddr, UdpSocket};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use protocol::media::{
    decode_body, encode_frame, frame_body_len, CallId, FromMedia, ToMedia, MEDIA_PROTO,
};

use super::deadline;
use crate::{Settings, Sockets, Status};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A name no other test of this process uses.
pub(crate) fn unique(prefix: &str) -> String {
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

enum Runner {
    Thread {
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        thread: Option<JoinHandle<()>>,
    },
    Process(Child),
}

/// A media process serving on 127.0.0.1, stopped and cleaned up when dropped.
pub(crate) struct Media {
    dir: PathBuf,
    pub port: u16,
    runner: Runner,
}

fn bind_port() -> (UdpSocket, std::net::TcpListener) {
    for _ in 0..50 {
        let udp = UdpSocket::bind("127.0.0.1:0").expect("bind UDP");
        let port = udp.local_addr().expect("UDP address").port();
        if let Ok(tcp) = std::net::TcpListener::bind(("127.0.0.1", port)) {
            return (udp, tcp);
        }
    }
    panic!("no loopback port free for both UDP and TCP");
}

fn socket_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(unique("loca-media-test"));
    std::fs::create_dir_all(&dir).expect("test socket dir");
    dir
}

impl Media {
    /// Media in a thread of this test, as `loca_media::run` serves it.
    pub(crate) fn start(orphan_after: Duration) -> Media {
        Media::start_with(orphan_after, crate::CONNECT_WITHIN)
    }

    /// [`Media::start`] with its own time for a seat to connect.
    pub(crate) fn start_with(orphan_after: Duration, connect_within: Duration) -> Media {
        let empty = Duration::from_secs(protocol::media::EMPTY_CALL_SECS);
        Media::start_timed(orphan_after, connect_within, empty)
    }

    /// [`Media::start`] with its own times for a seat to connect and for a call to stay empty.
    pub(crate) fn start_timed(
        orphan_after: Duration,
        connect_within: Duration,
        empty_call_for: Duration,
    ) -> Media {
        let dir = socket_dir();
        let (udp, tcp) = bind_port();
        let port = udp.local_addr().expect("UDP address").port();
        let sockets = Sockets {
            udp,
            tcp,
            control: UnixListener::bind(dir.join("ctl.sock")).expect("control socket"),
            status: UnixListener::bind(dir.join("status.sock")).expect("status socket"),
            tap: Some(UnixListener::bind(dir.join("tap.sock")).expect("tap socket")),
        };
        let settings = Settings {
            public_ip: [127, 0, 0, 1].into(),
            orphan_after,
            connect_within,
            empty_call_for,
        };
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("loca-media".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                let until_stopped = async {
                    // A dropped sender stops media as a sent one does.
                    let _either = stopped.await;
                };
                runtime
                    .block_on(crate::run(settings, sockets, until_stopped))
                    .expect("media runs");
            })
            .expect("media thread");
        Media {
            dir,
            port,
            runner: Runner::Thread {
                stop: Some(stop),
                thread: Some(thread),
            },
        }
    }

    /// The real `loca-media` binary of this build as a child process, so its CPU and memory are its own.
    /// It must be built first (`cargo build -p loca-media`, with `--release` for a release test).
    pub(crate) fn spawn_binary(orphan_secs: u64) -> Media {
        let exe = std::env::current_exe().expect("test binary path");
        let binary = exe
            .parent()
            .and_then(|deps| deps.parent())
            .map(|profile| profile.join("loca-media"))
            .expect("target directory");
        assert!(
            binary.exists(),
            "{} is missing: build it first with cargo build -p loca-media",
            binary.display()
        );
        let dir = socket_dir();
        let port = {
            let (udp, _tcp) = bind_port();
            udp.local_addr().expect("UDP address").port()
        };
        let log = std::fs::File::create(dir.join("media.log")).expect("media log");
        // A measured run can pin media to its own CPU, apart from the clients: LOCA_MEDIA_TEST_CPU=2.
        let mut command = match std::env::var("LOCA_MEDIA_TEST_CPU") {
            Ok(cpu) => {
                let mut taskset = Command::new("taskset");
                taskset.args(["-c", &cpu]).arg(&binary);
                taskset
            }
            Err(_) => Command::new(&binary),
        };
        let child = command
            .env("LOCA_MEDIA_PUBLIC_IP", "127.0.0.1")
            .env("LOCA_MEDIA_BIND", "127.0.0.1")
            .env("LOCA_MEDIA_PORT", port.to_string())
            .env("LOCA_MEDIA_SOCKET_DIR", &dir)
            .env("LOCA_MEDIA_ORPHAN_SECS", orphan_secs.to_string())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("start loca-media");
        let media = Media {
            dir,
            port,
            runner: Runner::Process(child),
        };
        let by = deadline(Duration::from_secs(10));
        while crate::status::query(&media.dir.join("status.sock")).is_err() {
            assert!(
                Instant::now() < by,
                "loca-media did not start: see {}",
                media.log().display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        media
    }

    pub(crate) fn control_path(&self) -> PathBuf {
        self.dir.join("ctl.sock")
    }

    /// The tap socket of media in a thread of this test.
    pub(crate) fn tap_path(&self) -> PathBuf {
        self.dir.join("tap.sock")
    }

    pub(crate) fn log(&self) -> PathBuf {
        self.dir.join("media.log")
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.port))
    }

    pub(crate) fn status(&self) -> Status {
        crate::status::query(&self.dir.join("status.sock")).expect("status")
    }

    /// The child process's CPU time so far and its resident memory in KiB.
    pub(crate) fn usage(&self) -> (Duration, u64) {
        let Runner::Process(child) = &self.runner else {
            panic!("usage is measured on a media process only");
        };
        let pid = child.id();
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

    /// A control connection that has sent `hello` with `proto` and nothing else yet.
    pub(crate) fn connect(&self, proto: u32) -> Control {
        let mut control = Control::raw(self);
        control.send(&ToMedia::Hello {
            proto,
            server_boot: 7,
        });
        control
    }

    /// A control connection through its handshake, and media's `hello`.
    pub(crate) fn control(&self) -> (Control, FromMedia) {
        let mut control = self.connect(MEDIA_PROTO);
        let hello = control
            .next(deadline(Duration::from_secs(5)))
            .expect("media's hello");
        assert!(
            matches!(
                hello,
                FromMedia::Hello {
                    proto: MEDIA_PROTO,
                    ..
                }
            ),
            "{hello:?}"
        );
        (control, hello)
    }

    /// [`Media::control`] for a room-server that just replaced another: media refuses it until it has
    /// seen the old connection end, so it tries again.
    pub(crate) fn control_when_free(&self) -> (Control, FromMedia) {
        let by = deadline(Duration::from_secs(5));
        loop {
            let mut control = self.connect(MEDIA_PROTO);
            if let Some(hello) = control.next(by) {
                return (control, hello);
            }
            assert!(Instant::now() < by, "media never took a new room-server");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        match &mut self.runner {
            Runner::Thread { stop, thread } => {
                if let Some(stop) = stop.take() {
                    // The media thread may have ended already, which is what stopping asks for.
                    let _stopped = stop.send(());
                }
                if let Some(thread) = thread.take() {
                    let joined = thread.join();
                    if !std::thread::panicking() {
                        joined.expect("the media thread ends cleanly");
                    }
                }
            }
            Runner::Process(child) => {
                if let Err(e) = child.kill() {
                    eprintln!("loca-media child not killed: {e}");
                }
                if let Err(e) = child.wait() {
                    eprintln!("loca-media child not reaped: {e}");
                }
                if std::thread::panicking() {
                    eprintln!("loca-media log kept at {}", self.log().display());
                    return;
                }
            }
        }
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            eprintln!("test socket dir {} left: {e}", self.dir.display());
        }
    }
}

/// A stand-in room-server: frames out on the socket, frames in through a reader thread.
pub(crate) struct Control {
    stream: UnixStream,
    frames: mpsc::Receiver<Option<FromMedia>>,
}

impl Control {
    pub(crate) fn raw(media: &Media) -> Control {
        let stream = UnixStream::connect(media.dir.join("ctl.sock")).expect("connect control");
        let mut reader = stream.try_clone().expect("control reader");
        let (tx, frames) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let mut header = [0u8; 4];
                if reader.read_exact(&mut header).is_err() {
                    break;
                }
                let len = frame_body_len(header).expect("frame length");
                let mut body = vec![0u8; len];
                if reader.read_exact(&mut body).is_err() {
                    break;
                }
                if tx
                    .send(Some(decode_body(&body).expect("a known message")))
                    .is_err()
                {
                    return;
                }
            }
            // The test may have stopped listening; then nobody needs the end either.
            let _end = tx.send(None);
        });
        Control { stream, frames }
    }

    /// Hangs up, as a room-server that stops does.
    pub(crate) fn close(&mut self) {
        self.stream
            .shutdown(std::net::Shutdown::Both)
            .expect("close control");
    }

    pub(crate) fn send(&mut self, msg: &ToMedia) {
        self.write_raw(&encode_frame(msg).expect("encode"));
    }

    pub(crate) fn write_raw(&mut self, frame: &[u8]) {
        self.stream.write_all(frame).expect("write control");
    }

    /// The next frame from media, or `None` when media closed the connection.
    pub(crate) fn next(&mut self, by: Instant) -> Option<FromMedia> {
        let left = by.saturating_duration_since(Instant::now());
        self.frames
            .recv_timeout(left)
            .expect("a control frame from media before the deadline")
    }

    pub(crate) fn try_next(&mut self) -> Option<FromMedia> {
        self.frames.try_recv().ok().flatten()
    }

    /// Waits for the offer of `call`'s `seat`, keeping anything else in `others`.
    pub(crate) fn offer_in(
        &mut self,
        call: &CallId,
        seat: u8,
        by: Instant,
        others: &mut Vec<FromMedia>,
    ) -> (u32, String) {
        loop {
            match self.next(by) {
                Some(FromMedia::Offer {
                    call: c,
                    seat: s,
                    n,
                    sdp,
                }) if &c == call && s == seat => return (n, sdp),
                Some(other) => others.push(other),
                None => panic!(
                    "media closed the control connection while seat {seat} waited for its offer"
                ),
            }
        }
    }
}
