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
//! LOCA_MEDIA_TAP_DIR    (unset)    where tap.sock lives, for the transcriber; unset, no call is copied
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use loca_media::{Settings, Sockets, CONNECT_WITHIN, ORPHAN_AFTER};

/// The longest media may keep calls without room-server: a day.
const MAX_ORPHAN_SECS: u64 = 24 * 3600;

struct Config {
    public_ip: IpAddr,
    bind: SocketAddr,
    socket_dir: PathBuf,
    tap_dir: Option<PathBuf>,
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

/// The tap socket's directory, if transcripts are set up. It must be a directory of its own, closed to
/// other users: whoever reads the tap hears every tapped call.
fn tap_dir() -> Result<Option<PathBuf>, String> {
    let Some(dir) = std::env::var_os("LOCA_MEDIA_TAP_DIR").filter(|d| !d.is_empty()) else {
        return Ok(None);
    };
    let dir = PathBuf::from(dir);
    let meta = std::fs::metadata(&dir)
        .map_err(|e| format!("LOCA_MEDIA_TAP_DIR {}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!(
            "LOCA_MEDIA_TAP_DIR {} is not a directory",
            dir.display()
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "LOCA_MEDIA_TAP_DIR {} is open to other users (mode {:o}); make it 0700",
            dir.display(),
            meta.permissions().mode() & 0o777
        ));
    }
    Ok(Some(dir))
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
        tap_dir: tap_dir()?,
        orphan_after: Duration::from_secs(orphan_secs),
    })
}

fn sockets(config: &Config) -> Result<Sockets, String> {
    let udp =
        std::net::UdpSocket::bind(config.bind).map_err(|e| format!("UDP {}: {e}", config.bind))?;
    let tcp = std::net::TcpListener::bind(config.bind)
        .map_err(|e| format!("TCP {}: {e}", config.bind))?;
    Ok(Sockets {
        udp,
        tcp,
        control: loca_sidecar::bind_private(&config.socket_dir.join("ctl.sock"))?,
        status: loca_sidecar::bind_private(&config.socket_dir.join("status.sock"))?,
        tap: match &config.tap_dir {
            Some(dir) => Some(loca_sidecar::bind_private(&dir.join("tap.sock"))?),
            None => None,
        },
    })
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
        "loca-media: serving {} (advertised {}), control in {}{}",
        config.bind,
        config.public_ip,
        config.socket_dir.display(),
        config
            .tap_dir
            .as_ref()
            .map_or(String::new(), |d| format!(", tap in {}", d.display()))
    );
    let served = runtime.block_on(loca_media::run(
        settings,
        sockets,
        loca_sidecar::terminated("loca-media"),
    ));
    let tap = config.tap_dir.as_ref().map(|d| d.join("tap.sock"));
    for path in [
        config.socket_dir.join("ctl.sock"),
        config.socket_dir.join("status.sock"),
    ]
    .into_iter()
    .chain(tap)
    {
        if let Err(e) = std::fs::remove_file(&path) {
            eprintln!("loca-media: {} not removed: {e}", path.display());
        }
    }
    served.map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    loca_sidecar::main::<loca_media::Status>("loca-media", serve, || {
        socket_dir().map(|dir| dir.join("status.sock"))
    })
}
