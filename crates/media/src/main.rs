//! The `loca-media` binary: its configuration, the sockets it binds, its one current-thread runtime, and
//! the `--health` and `--status` checks.
//!
//!   loca-media                serve; configured by the environment below
//!   loca-media --status       print the counts of the running process
//!   loca-media --health       exit 0 when the running process answers
//!
//! LOCA_MEDIA_PUBLIC_IP (required) the IPv4 address browsers reach the media port on
//! LOCA_MEDIA_PORT       (7882)     the UDP and ICE-TCP port
//! LOCA_MEDIA_BIND       (0.0.0.0)  the address the media port binds
//! LOCA_MEDIA_SOCKET_DIR (/run/loca-media) where ctl.sock and status.sock live
//! LOCA_MEDIA_ORPHAN_SECS (300)     how long calls outlive a lost room-server
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use loca_media::{Settings, Sockets, CONNECT_WITHIN, ORPHAN_AFTER};

/// The longest media may keep calls without room-server: a day.
const MAX_ORPHAN_SECS: u64 = 24 * 3600;

struct Config {
    public_ip: IpAddr,
    bind: SocketAddr,
    socket_dir: PathBuf,
    orphan_after: Duration,
}

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
    match std::env::var(name) {
        Ok(value) => value
            .trim()
            .parse()
            .map_err(|_| format!("{name}={value:?} is not valid")),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

fn socket_dir() -> Result<PathBuf, String> {
    env_or("LOCA_MEDIA_SOCKET_DIR", PathBuf::from("/run/loca-media"))
}

fn config() -> Result<Config, String> {
    let public_ip = std::env::var("LOCA_MEDIA_PUBLIC_IP").map_err(|_| {
        "LOCA_MEDIA_PUBLIC_IP is required: the address browsers reach the media port on".to_string()
    })?;
    let public_ip: IpAddr = public_ip
        .trim()
        .parse()
        .map_err(|_| format!("LOCA_MEDIA_PUBLIC_IP={public_ip:?} is not an address"))?;
    if public_ip.is_ipv6() {
        return Err(format!(
            "LOCA_MEDIA_PUBLIC_IP={public_ip} is IPv6: meetings run over IPv4 only for now (under \
             Docker's default network an IPv6 path is not proven); give the host's public IPv4 address"
        ));
    }
    let port: u16 = env_or("LOCA_MEDIA_PORT", 7882)?;
    if port == 0 {
        return Err(
            "LOCA_MEDIA_PORT=0: UDP and ICE-TCP would bind different ports, and one is advertised"
                .into(),
        );
    }
    let bind: IpAddr = env_or("LOCA_MEDIA_BIND", IpAddr::from([0, 0, 0, 0]))?;
    if bind.is_ipv6() {
        return Err(format!(
            "LOCA_MEDIA_BIND={bind} is IPv6: meetings run over IPv4 only for now (IPv4 clients would \
             arrive as one IPv6 source); bind an IPv4 address"
        ));
    }
    let orphan_secs: u64 = env_or("LOCA_MEDIA_ORPHAN_SECS", ORPHAN_AFTER.as_secs())?;
    if orphan_secs == 0 {
        return Err(
            "LOCA_MEDIA_ORPHAN_SECS=0 would close every call on any blip of room-server".into(),
        );
    }
    if orphan_secs > MAX_ORPHAN_SECS {
        return Err(format!(
            "LOCA_MEDIA_ORPHAN_SECS={orphan_secs} is over a day: calls must not outlive room-server that long"
        ));
    }
    Ok(Config {
        public_ip,
        bind: SocketAddr::new(bind, port),
        socket_dir: socket_dir()?,
        orphan_after: Duration::from_secs(orphan_secs),
    })
}

/// Binds a Unix socket only the process's own user may use. A socket file left by an earlier run is
/// replaced; any other file at that path is an error.
fn bind_unix(path: &Path) -> Result<UnixListener, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        Ok(_) => return Err(format!("{} exists and is not a socket", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    let listener = UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(listener)
}

fn sockets(config: &Config) -> Result<Sockets, String> {
    let udp =
        std::net::UdpSocket::bind(config.bind).map_err(|e| format!("UDP {}: {e}", config.bind))?;
    let tcp = std::net::TcpListener::bind(config.bind)
        .map_err(|e| format!("TCP {}: {e}", config.bind))?;
    Ok(Sockets {
        udp,
        tcp,
        control: bind_unix(&config.socket_dir.join("ctl.sock"))?,
        status: bind_unix(&config.socket_dir.join("status.sock"))?,
    })
}

async fn terminated() {
    use tokio::signal::unix::{signal, SignalKind};
    match (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) {
        (Ok(mut term), Ok(mut int)) => {
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
        }
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("loca-media: signals cannot be watched ({e}); stop it with SIGKILL");
            std::future::pending::<()>().await
        }
    }
}

fn serve() -> Result<(), String> {
    let config = config()?;
    let sockets = sockets(&config)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let settings = Settings {
        public_ip: config.public_ip,
        orphan_after: config.orphan_after,
        connect_within: CONNECT_WITHIN,
        empty_call_for: Duration::from_secs(protocol::media::EMPTY_CALL_SECS),
    };
    eprintln!(
        "loca-media: serving {} (advertised {}), control in {}",
        config.bind,
        config.public_ip,
        config.socket_dir.display()
    );
    let served = runtime.block_on(loca_media::run(settings, sockets, terminated()));
    for name in ["ctl.sock", "status.sock"] {
        if let Err(e) = std::fs::remove_file(config.socket_dir.join(name)) {
            eprintln!("loca-media: {name} not removed: {e}");
        }
    }
    served.map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    let result = match arg.as_deref() {
        None => serve(),
        Some(check @ ("--status" | "--health")) => socket_dir().and_then(|dir| {
            let status = loca_media::status::query(&dir.join("status.sock"))?;
            if check == "--status" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&status).map_err(|e| e.to_string())?
                );
            }
            Ok(())
        }),
        Some(other) => Err(format!(
            "unknown argument {other:?}; use --status, --health or none"
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loca-media: {e}");
            ExitCode::FAILURE
        }
    }
}
