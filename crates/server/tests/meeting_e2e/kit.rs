//! The processes of a Meeting end-to-end test: room-server and loca-media as children of the test, and the Building's people over REST.
use std::fs::File;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The Building's root key in these tests.
pub const ROOT: &str = concat!("meeting-", "e2e-", "master");
/// The upper bound for a step that is stuck under a loaded runner, not a budget.
pub const STUCK: Duration = Duration::from_secs(30);

static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A test's turn: it holds the processes and the clients alone while it runs, and says how long it ran.
pub struct Turn {
    _held: tokio::sync::MutexGuard<'static, ()>,
    began: Instant,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let test = std::thread::current()
            .name()
            .unwrap_or("a test")
            .to_string();
        eprintln!("{test} ran {:.1} s", self.began.elapsed().as_secs_f64());
    }
}

/// Held for a test's whole run: these tests start processes and many clients, and one at a time keeps
/// them clear of each other's load.
pub async fn exclusive() -> Turn {
    let held = ONE_AT_A_TIME.lock().await;
    Turn {
        _held: held,
        began: Instant::now(),
    }
}

/// Ends the child with the test's thread, should the test process die without dropping it.
pub fn die_with_test(command: &mut Command) {
    // SAFETY: prctl is async-signal-safe and the closure touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

pub fn stop(child: &mut Child, what: &str) {
    if let Err(e) = child.kill() {
        eprintln!("{what} not killed: {e}");
    }
    if let Err(e) = child.wait() {
        eprintln!("{what} not reaped: {e}");
    }
}

/// The `loca-media` binary of this build, beside room-server. Build it first with
/// `cargo build -p loca-media -p loca-scribe` (`make rust-check` does): `cargo test` puts a binary there but not the
/// dep-info file it is judged by. A binary older than any source cargo built it from (its dep-info file
/// lists them) is refused rather than tested.
fn media_binary() -> PathBuf {
    helper_binary("loca-media")
}

/// A helper binary of this build beside room-server (`loca-media`, `loca-scribe`), refused when older
/// than a source it was built from.
pub fn helper_binary(name: &str) -> PathBuf {
    let binary = Path::new(env!("CARGO_BIN_EXE_room-server")).with_file_name(name);
    let rebuild = format!("build it with cargo build -p {name}");
    let built = std::fs::metadata(&binary)
        .and_then(|m| m.modified())
        .unwrap_or_else(|e| panic!("{}: {e}; {rebuild}", binary.display()));
    let deps = std::fs::read_to_string(binary.with_extension("d"))
        .unwrap_or_else(|e| panic!("{}.d: {e}; {rebuild}", binary.display()));
    let sources = deps.split_once(": ").map_or("", |(_, list)| list);
    for source in sources.replace("\\ ", "\u{0}").split_whitespace() {
        let source = Path::new(&source.replace('\u{0}', " ")).to_path_buf();
        let changed = std::fs::metadata(&source)
            .and_then(|m| m.modified())
            .unwrap_or_else(|e| panic!("{}: {e}; {rebuild}", source.display()));
        assert!(
            changed <= built,
            "{} is older than {}: {rebuild}",
            binary.display(),
            source.display()
        );
    }
    binary
}

/// `dir`, made if missing and closed to other users (0700), as the helpers require of their socket
/// directories; the test directory itself takes the runner's umask.
pub fn private_dir(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).expect("socket directory");
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).expect("mode 0700");
    dir.to_path_buf()
}

/// A loopback port free for both UDP and TCP, as media binds both.
fn free_media_port() -> u16 {
    for _ in 0..50 {
        let udp = UdpSocket::bind("127.0.0.1:0").expect("bind UDP");
        let port = udp.local_addr().expect("UDP address").port();
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no loopback port free for both UDP and TCP");
}

/// The real `loca-media` binary serving on 127.0.0.1, its sockets in the test's directory. Killed when
/// dropped, on panic too.
pub struct MediaProcess {
    child: Child,
    pub port: u16,
    dir: PathBuf,
}

impl MediaProcess {
    /// Media on a new port.
    pub fn start(dir: &Path) -> MediaProcess {
        for _ in 0..5 {
            if let Some(media) = MediaProcess::try_start(dir, free_media_port()) {
                return media;
            }
        }
        panic!(
            "loca-media did not start: see {}",
            dir.join("media.log").display()
        );
    }

    /// Media again on `port`, as a restarted process binds the port it had.
    pub fn start_on(dir: &Path, port: u16) -> MediaProcess {
        let by = Instant::now() + STUCK;
        loop {
            if let Some(media) = MediaProcess::try_start(dir, port) {
                return media;
            }
            assert!(
                Instant::now() < by,
                "loca-media did not start again on {port}"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn try_start(dir: &Path, port: u16) -> Option<MediaProcess> {
        let log = File::options()
            .create(true)
            .append(true)
            .open(dir.join("media.log"))
            .expect("media log");
        let mut command = Command::new(media_binary());
        command
            .env_clear()
            .env("LOCA_MEDIA_PUBLIC_IP", "127.0.0.1")
            .env("LOCA_MEDIA_BIND", "127.0.0.1")
            .env("LOCA_MEDIA_PORT", port.to_string())
            .env("LOCA_MEDIA_SOCKET_DIR", dir)
            // The transcriber's copies, taken only for a call room-server taps.
            .env("LOCA_MEDIA_TAP_DIR", private_dir(&dir.join("tap")))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        die_with_test(&mut command);
        let mut child = command.spawn().expect("start loca-media");
        let by = Instant::now() + STUCK;
        loop {
            if loca_media::status::query(&dir.join("status.sock")).is_ok() {
                return Some(MediaProcess {
                    child,
                    port,
                    dir: dir.to_path_buf(),
                });
            }
            if child.try_wait().expect("loca-media state").is_some() {
                return None;
            }
            if Instant::now() >= by {
                stop(&mut child, "loca-media");
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.port))
    }

    pub fn status(&self) -> loca_media::Status {
        loca_media::status::query(&self.dir.join("status.sock")).expect("media status")
    }

    /// Killed at once, as a crash or an OOM kill ends it.
    pub fn kill(mut self) {
        stop(&mut self.child, "loca-media");
    }
}

impl Drop for MediaProcess {
    fn drop(&mut self) {
        stop(&mut self.child, "loca-media");
    }
}

/// The real room-server on a database and a media socket in the test's directory. Killed when dropped.
pub struct ServerProcess {
    child: Child,
    pub port: u16,
}

impl ServerProcess {
    pub async fn start(dir: &Path, extra: &[(&str, &str)]) -> ServerProcess {
        let port_file = dir.join("port");
        if let Err(e) = std::fs::remove_file(&port_file) {
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
        }
        let log = File::options()
            .create(true)
            .append(true)
            .open(dir.join("server.log"))
            .expect("server log");
        let mut command = Command::new(env!("CARGO_BIN_EXE_room-server"));
        command
            .env_clear()
            .env("PORT", "0")
            .env("BOUND_PORT_FILE", &port_file)
            .env("ADMIN_TOKEN", ROOT)
            .env("DB_PATH", dir.join("loca.db"))
            .env("REQUIRE_SESSIONS", "1")
            .env("REQUIRE_INVITE", "1")
            .env("LOCA_CAPACITY", "40")
            .env("LOCA_MEDIA_SOCKET", dir.join("ctl.sock"))
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("server log"))
            .stderr(log);
        for (name, value) in extra {
            command.env(name, value);
        }
        die_with_test(&mut command);
        let child = command.spawn().expect("start room-server");
        let mut server = ServerProcess { child, port: 0 };
        let client = reqwest::Client::new();
        let by = Instant::now() + STUCK;
        loop {
            if server.port == 0 {
                server.port = std::fs::read_to_string(&port_file)
                    .ok()
                    .and_then(|p| p.trim().parse().ok())
                    .unwrap_or(0);
            }
            if server.port != 0 {
                let health = client
                    .get(format!("http://127.0.0.1:{}/health", server.port))
                    .send()
                    .await;
                if health.is_ok_and(|r| r.status().is_success()) {
                    return server;
                }
            }
            assert!(
                server
                    .child
                    .try_wait()
                    .expect("room-server state")
                    .is_none(),
                "room-server exited: see {}",
                dir.join("server.log").display()
            );
            assert!(Instant::now() < by, "room-server did not come up");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        stop(&mut self.child, "room-server");
    }
}

pub async fn post(base: &str, path: &str, auth: (&str, &str), body: Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}{path}"))
        .header(auth.0, auth.1)
        .json(&body)
        .send()
        .await
        .expect("request")
}

async fn json(response: reqwest::Response) -> Value {
    response
        .error_for_status()
        .expect("success")
        .json()
        .await
        .expect("json")
}

pub async fn session(base: &str, auth: (&str, &str), name: &str) -> String {
    let session = json(
        post(
            base,
            "/sessions",
            auth,
            serde_json::json!({"name": name, "kind": "user"}),
        )
        .await,
    )
    .await;
    session["session_token"].as_str().expect("session").into()
}

/// A loca opened by the Master with Meeting on.
pub async fn meeting_loca(base: &str, room: &str) {
    let created = post(
        base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": room, "extensions": ["notes", "meeting"]}),
    )
    .await;
    assert_eq!(created.status(), 201, "create {room}");
}

/// A new member of the Building; their own key.
pub async fn member(base: &str, name: &str) -> String {
    let admitted = json(
        post(
            base,
            "/members",
            ("x-admin-token", ROOT),
            serde_json::json!({"name": name, "kind": "user"}),
        )
        .await,
    )
    .await;
    admitted["token"].as_str().expect("member key").into()
}

pub async fn invite(base: &str, room: &str, name: &str) {
    json(
        post(
            base,
            &format!("/rooms/{room}/invites"),
            ("x-admin-token", ROOT),
            serde_json::json!({"name": name}),
        )
        .await,
    )
    .await;
}

pub async fn principal(base: &str, session: &str) -> String {
    let profile = json(
        reqwest::Client::new()
            .get(format!("{base}/profile"))
            .header("x-session-token", session)
            .send()
            .await
            .expect("profile"),
    )
    .await;
    profile["principal"]["id"]
        .as_str()
        .expect("principal")
        .into()
}

/// What a loca holds, as the Master reads it.
pub async fn history(base: &str, room: &str) -> Vec<Value> {
    history_as(base, room, ("x-admin-token", ROOT)).await
}

/// What a loca or a Birebir holds, as `auth` reads it.
pub async fn history_as(base: &str, room: &str, auth: (&str, &str)) -> Vec<Value> {
    let messages = json(
        reqwest::Client::new()
            .get(format!("{base}/rooms/{room}/messages"))
            .header(auth.0, auth.1)
            .send()
            .await
            .expect("messages"),
    )
    .await;
    messages
        .as_array()
        .or_else(|| messages["messages"].as_array())
        .expect("a list of messages")
        .clone()
}

/// The meeting lines a loca holds.
pub async fn meeting_lines(base: &str, room: &str) -> Vec<String> {
    history(base, room)
        .await
        .into_iter()
        .filter(|m| m["kind"] == "call")
        .filter_map(|m| m["text"].as_str().map(str::to_string))
        .filter(|t| t.starts_with("Meeting · "))
        .collect()
}

pub async fn moderate(base: &str, room: &str, action: &str, name: &str) {
    let done = post(
        base,
        &format!("/rooms/{room}/moderate"),
        ("x-admin-token", ROOT),
        serde_json::json!({"action": action, "name": name}),
    )
    .await;
    assert!(
        done.status().is_success(),
        "{action} {name}: {}",
        done.status()
    );
}

/// A Birebir between the holder of `session` and `other`; its room.
pub async fn birebir(base: &str, session: &str, other: &str) -> String {
    let dm = json(
        reqwest::Client::new()
            .post(format!("{base}/birebirs"))
            .header("x-session-token", session)
            .json(&serde_json::json!({"name": other}))
            .send()
            .await
            .expect("birebir"),
    )
    .await;
    dm["birebir"]["room"].as_str().expect("birebir room").into()
}
