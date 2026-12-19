//! A private folder of zips the server keeps beside its database: how a file there is named, written, found and removed.
//!
//! Two features keep one: the copies of deleted locas
//! (`hub/loca_removal/copies.rs`) and the Building's backups
//! (`hub/backups.rs`). The rules are the same for both. The folder is
//! `0700`, a file `0600`. A file is written as `<name>.zip.part`, synced,
//! then renamed, so a name ending in `.zip` is always whole. A folder or a
//! file that is a link is never followed. Only names the server writes
//! itself (`file_name`) are ever read or removed: an operator's own file in
//! the folder is left alone, and no path comes from a request.

use std::fs;
use std::io;
use std::path::Path;

pub(crate) mod space;

/// `YYYY-MM-DD HH:MM:SS` UTC for milliseconds since the epoch.
pub(crate) fn utc(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The moment a file's stamp says (`YYYYMMDD`, `HHMMSS`, both digits), in
/// milliseconds; `None` for a date that does not exist.
fn stamped(date: &str, time: &str) -> Option<u64> {
    let part = |s: &str, from: usize, to: usize| s.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (part(date, 0, 4)?, part(date, 4, 6)?, part(date, 6, 8)?);
    let (hour, minute, second) = (part(time, 0, 2)?, part(time, 2, 4)?, part(time, 4, 6)?);
    // Days since 1970-01-01, the inverse of `utc`.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let ms = (days * 86_400 + hour * 3600 + minute * 60 + second) * 1000;
    let ms = u64::try_from(ms).ok()?;
    (name_stamp(ms) == format!("{date}-{time}")).then_some(ms)
}

fn name_stamp(at: u64) -> String {
    utc(at)
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == ' ')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// `<label, safe>-<YYYYMMDD-HHMMSS>-<id>.zip`: readable to an operator, and
/// one plain name whatever the label holds. `id` is 16 hex digits.
pub(crate) fn file_name(label: &str, at: u64, id: &str) -> String {
    let safe: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    format!("{safe}-{}-{id}.zip", name_stamp(at))
}

/// What a name this server writes says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KeptName<'a> {
    pub label: &'a str,
    pub at: u64,
    pub id: &'a str,
}

/// Read a finished file's name back; `None` for any name `file_name` does
/// not give.
pub(crate) fn read_name(name: &str) -> Option<KeptName<'_>> {
    let mut parts = name.strip_suffix(".zip")?.rsplitn(4, '-');
    let (id, time, date, label) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let ours = id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && digits(time, 6)
        && digits(date, 8)
        && !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ours {
        return None;
    }
    let at = stamped(date, time)?;
    Some(KeptName { label, at, id })
}

/// Is `name` a finished file of this server's?
pub(crate) fn is_finished(name: &str) -> bool {
    read_name(name).is_some()
}

/// Is `name` what an unfinished write leaves: `<finished name>.part`, or the
/// database copy a backup makes beside it (`<finished name>.db.part`, and
/// what SQLite adds to that name)?
pub(crate) fn is_leftover(name: &str) -> bool {
    name.split_once(".zip.").is_some_and(|(stem, rest)| {
        is_finished(&format!("{stem}.zip"))
            && (rest == "part"
                || rest
                    .strip_prefix("db.part")
                    .is_some_and(|more| matches!(more, "" | "-journal" | "-wal" | "-shm")))
    })
}

/// A real directory the server owns (`0700`), made if missing; a link or a
/// file in its place is refused.
pub(crate) fn own_dir(dir: &Path) -> io::Result<()> {
    match real_dir(dir) {
        Ok(()) => set_private(dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(dir)?;
            set_private(dir)
        }
        Err(e) => Err(e),
    }
}

fn set_private(_dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(_dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The folder as it must be to be read or emptied: a real directory, not a
/// link to somewhere else. `NotFound` when nothing is there;
/// `NotADirectory` when something else is.
pub(crate) fn real_dir(dir: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(dir)?;
    if m.file_type().is_symlink() || !m.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "the folder is a link or a file, not a real directory",
        ));
    }
    Ok(())
}

pub(crate) fn sync_dir(_dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(_dir)?.sync_all()?;
    Ok(())
}

/// A new file only the server's user reads (`0600`); one already there, or a
/// link, is refused.
pub(crate) fn create_private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

/// Open a file for reading, never through a link.
pub(crate) fn open_no_follow(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "a link"));
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Is `file` there as a regular file, in a folder that is a real one?
pub(crate) fn is_there(dir: &Path, file: &str) -> bool {
    real_dir(dir).is_ok()
        && fs::symlink_metadata(dir.join(file)).is_ok_and(|m| m.file_type().is_file())
}

/// Write `<dir>/<file>` through `<file>.part`: created new and private,
/// filled by `build`, synced, shown to `check` while it still has the
/// `.part` name, then renamed and the folder synced. On any failure nothing
/// is left behind. Returns the file's size.
pub(crate) fn write_file<E: From<io::Error>>(
    dir: &Path,
    file: &str,
    build: impl FnOnce(fs::File) -> Result<fs::File, E>,
    check: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<u64, E> {
    own_dir(dir)?;
    let part = dir.join(format!("{file}.part"));
    let written = (|| {
        let out = build(create_private(&part)?)?;
        out.sync_all()?;
        let bytes = out.metadata()?.len();
        drop(out);
        check(&part)?;
        fs::rename(&part, dir.join(file))?;
        sync_dir(dir)?;
        Ok(bytes)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written
}

/// Remove one file of a kept folder; one already gone is fine. Logged either
/// way, with what it held and why it goes.
pub(crate) fn remove_kept(path: &Path, what: &str, why: &str) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => {
            tracing::info!(what, path = %path.display(), why, "a kept zip was removed");
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            tracing::error!(%error, what, path = %path.display(), why, "a kept zip could not be removed");
            Err(error)
        }
    }
}

/// The file names in a kept folder. An empty list when there is no folder
/// yet; an error (a link in its place, unreadable) is the caller's to log.
pub(crate) fn names_in(dir: &Path) -> io::Result<Vec<String>> {
    match real_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef";

    #[test]
    fn utc_reads_the_epoch_and_a_leap_day() {
        assert_eq!(utc(0), "1970-01-01 00:00:00");
        assert_eq!(utc(951_782_400_000 + 3_723_000), "2000-02-29 01:02:03");
    }

    #[test]
    fn a_file_name_is_its_label_its_time_and_its_id_and_reads_back() {
        let at = 951_782_400_000 + 3_723_000;
        let name = file_name("product-team", at, ID);
        assert_eq!(name, format!("product-team-20000229-010203-{ID}.zip"));
        assert_eq!(
            read_name(&name),
            Some(KeptName {
                label: "product-team",
                at,
                id: ID
            })
        );
        assert_eq!(
            file_name("../a b", 0, ID),
            format!("---a-b-19700101-000000-{ID}.zip")
        );
        for at in [0, 1_800_000_000_000, 4_102_444_799_000] {
            assert_eq!(read_name(&file_name("x", at, ID)).map(|n| n.at), Some(at));
        }
    }

    #[test]
    fn only_names_this_server_writes_are_its_own() {
        let name = file_name("a", 0, ID);
        assert!(is_finished(&name) && !is_leftover(&name));
        for end in ["part", "db.part", "db.part-journal"] {
            let left = format!("{name}.{end}");
            assert!(is_leftover(&left) && !is_finished(&left), "{left}");
        }
        for other in [
            "notes.zip",
            "loca.db",
            "README.part",
            "x-19700101-000000-short.zip",
            "x-19701301-000000-0123456789abcdef.zip",
            "../x-19700101-000000-0123456789abcdef.zip",
            "x-19700101-000000-0123456789abcdef.zip.bak",
            "x-19700101-000000-0123456789abcdef.zip.partly",
        ] {
            assert!(!is_finished(other) && !is_leftover(other), "{other}");
        }
    }
}
