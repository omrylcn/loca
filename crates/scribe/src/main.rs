//! The `loca-scribe` binary: its configuration, the sockets it binds, its one current-thread runtime, and
//! the `--health` and `--status` checks.
//!
//!   loca-scribe                serve; configured by the environment below
//!   loca-scribe --status       print the counts of the running process
//!   loca-scribe --health       exit 0 when the running process answers
//!
//! LOCA_SCRIBE_STT_URL      (required) the speech-to-text endpoint's base URL, http:// or https://
//! LOCA_SCRIBE_STT_MODEL    (required) the model alias asked for
//! LOCA_SCRIBE_STT_KEY_FILE (unset)    a file holding the endpoint's key; never an argument, never logged
//! LOCA_SCRIBE_LANG         (tr)       the language sent with each utterance
//! LOCA_MEDIA_TAP           (/run/loca-media-tap/tap.sock) media's tap socket
//! LOCA_SCRIBE_SOCKET_DIR   (/run/loca-scribe) where ctl.sock and status.sock live; closed to other users
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use loca_scribe::{Endpoint, Settings, Sockets, HEALTH_EVERY};

fn var(name: &str) -> Result<Option<String>, String> {
    match std::env::var(name) {
        Ok(value) if value.trim().is_empty() => Ok(None),
        Ok(value) => Ok(Some(value.trim().to_string())),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

fn socket_dir() -> Result<PathBuf, String> {
    Ok(var("LOCA_SCRIBE_SOCKET_DIR")?
        .map_or_else(|| PathBuf::from("/run/loca-scribe"), PathBuf::from))
}

/// The endpoint's key, from its file: one line, never shown back. An empty file is no key (an
/// endpoint that asks none, such as a keyless voxserve): compose always names the file.
fn key(path: &str) -> Result<Option<String>, String> {
    let key = std::fs::read_to_string(path)
        .map_err(|e| format!("LOCA_SCRIBE_STT_KEY_FILE {path}: {}", e.kind()))?;
    let key = key.trim();
    if key.is_empty() {
        eprintln!(
            "loca-scribe: LOCA_SCRIBE_STT_KEY_FILE is empty: the endpoint is asked with no key"
        );
        return Ok(None);
    }
    if key.contains(char::is_whitespace) {
        return Err(format!(
            "LOCA_SCRIBE_STT_KEY_FILE {path} must hold one key on one line"
        ));
    }
    Ok(Some(key.to_string()))
}

fn settings() -> Result<Settings, String> {
    let url = var("LOCA_SCRIBE_STT_URL")?
        .ok_or("LOCA_SCRIBE_STT_URL is required: the speech-to-text endpoint's base URL")?;
    if !(url.starts_with("http://") || url.starts_with("https://"))
        || url.contains(char::is_whitespace)
    {
        return Err(format!(
            "LOCA_SCRIBE_STT_URL={url:?} is not an http:// or https:// URL"
        ));
    }
    if url.contains('@') {
        return Err(
            "LOCA_SCRIBE_STT_URL must not carry credentials; use LOCA_SCRIBE_STT_KEY_FILE".into(),
        );
    }
    let model = var("LOCA_SCRIBE_STT_MODEL")?
        .ok_or("LOCA_SCRIBE_STT_MODEL is required: the model alias the endpoint serves")?;
    let lang = var("LOCA_SCRIBE_LANG")?.unwrap_or_else(|| "tr".into());
    if lang.len() != 2 || !lang.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(format!(
            "LOCA_SCRIBE_LANG={lang:?} is not a two-letter language code"
        ));
    }
    let key = match var("LOCA_SCRIBE_STT_KEY_FILE")? {
        Some(path) => key(&path)?,
        None => None,
    };
    let tap = var("LOCA_MEDIA_TAP")?.map_or_else(
        || PathBuf::from("/run/loca-media-tap/tap.sock"),
        PathBuf::from,
    );
    Ok(Settings {
        endpoint: Endpoint {
            url: url.trim_end_matches('/').to_string(),
            key,
            model,
        },
        lang,
        tap,
        health_every: HEALTH_EVERY,
    })
}

/// The socket directory, which must be closed to other users: whoever reads the control socket reads
/// every word transcribed.
fn private_dir(dir: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(dir)
        .map_err(|e| format!("LOCA_SCRIBE_SOCKET_DIR {}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!(
            "LOCA_SCRIBE_SOCKET_DIR {} is not a directory",
            dir.display()
        ));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "LOCA_SCRIBE_SOCKET_DIR {} is open to other users (mode {mode:o}); make it 0700",
            dir.display()
        ));
    }
    Ok(())
}

fn serve() -> Result<(), String> {
    let settings = settings()?;
    let dir = socket_dir()?;
    private_dir(&dir)?;
    let sockets = Sockets {
        control: loca_sidecar::bind_private(&dir.join("ctl.sock"))?,
        status: loca_sidecar::bind_private(&dir.join("status.sock"))?,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    eprintln!(
        "loca-scribe: serving in {}, tap {}, endpoint {} model {} language {}{}",
        dir.display(),
        settings.tap.display(),
        settings.endpoint.url,
        settings.endpoint.model,
        settings.lang,
        if settings.endpoint.key.is_some() {
            ", with a key"
        } else {
            ""
        }
    );
    let served = runtime.block_on(loca_scribe::run(
        settings,
        sockets,
        loca_sidecar::terminated("loca-scribe"),
    ));
    for name in ["ctl.sock", "status.sock"] {
        if let Err(e) = std::fs::remove_file(dir.join(name)) {
            eprintln!("loca-scribe: {name} not removed: {e}");
        }
    }
    served.map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    loca_sidecar::main::<loca_scribe::Status>("loca-scribe", serve, || {
        socket_dir().map(|dir| dir.join("status.sock"))
    })
}
