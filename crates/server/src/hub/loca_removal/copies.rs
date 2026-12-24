//! The copy the server keeps of a deleted loca: its zip written to disk before the delete, kept for a while, and the Master's list of them.
//!
//! The copies live in `<database file>-deleted-locas` beside the database,
//! so two databases in one folder never touch each other's. The order of a
//! delete that keeps a copy, and what a crash at each point leaves:
//!
//! 1. Waiting entry requests for the loca end (so the copy holds them
//!    ended), the records are read and hashed, and the zip is written as
//!    `<file>.part` (0600, never through a link), synced and renamed to
//!    `<file>`. A crash here leaves a `.part` file or a zip no row names;
//!    the records are untouched. Start-up removes both
//!    (`repair_deleted_loca_copies`): a zip with no row is always a delete
//!    that never committed.
//! 2. One transaction, holding the write lock, reads the records again and
//!    goes on only if they hash as the copy did (nothing reopened, written
//!    or deleted meanwhile) and the loca is not deleted already; then it
//!    deletes the records and writes the copy's row and the Master's
//!    notification (`Store::delete_loca_records`). All or nothing; if it
//!    does not commit, the zip just written is removed. Nothing about the
//!    loca changes before that transaction, so a failed or refused delete
//!    leaves it exactly as it was, and nothing can stay locked.
//!
//! A copy ends after `DELETED_LOCA_KEEP_DAYS` (30 by default; 0 keeps none):
//! its row goes only if its time is still up (a keep committed meanwhile
//! wins), then its file. A crash or a failed removal between them leaves a
//! file no row names, which the next start removes and the log names. A row
//! whose file is gone stays, shown to the Master as missing. A folder or
//! file that is a link is never followed. Only the Master reaches any of it.

use std::fs;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};

use super::super::Hub;
use super::{archive_zip, LocaRemovalError};
use crate::hub::notifications::{NOTIFICATION_BODY_MAX, NOTIFICATION_TITLE_MAX};
use crate::kept_zips::{self, utc};
use crate::store::loca_removal::copies::DeletedLocaCopy;
use crate::store::loca_removal::{DeleteOutcome, LocaRecords};
use crate::store::notifications::MasterNotice;

/// How long a copy is kept when `DELETED_LOCA_KEEP_DAYS` is not set.
pub const KEEP_DAYS_DEFAULT: u64 = 30;
/// The longest keep the setting takes (ten years); a larger number is this.
const KEEP_DAYS_MAX: u64 = 3650;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// Where the Master finds the list in the app.
pub const WHERE_IN_THE_APP: &str = "Building → Settings → Data → Deleted locas";

/// Days a copy is kept: `DELETED_LOCA_KEEP_DAYS`, read on use. 0 keeps no
/// copy at all (every delete is final at once); a value that is not a whole
/// number is the default.
pub fn keep_days() -> u64 {
    parse_keep_days(std::env::var("DELETED_LOCA_KEEP_DAYS").ok().as_deref())
}

pub(in crate::hub) fn parse_keep_days(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|days| days.min(KEEP_DAYS_MAX))
        .unwrap_or(KEEP_DAYS_DEFAULT)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyError {
    NoSuchCopy,
    /// `DELETED_LOCA_KEEP_DAYS=0`: nothing is kept, nothing kept longer.
    CopiesOff,
    /// The row is there and its file is not.
    FileGone,
    /// The entry is gone; the file could not be removed (the next start
    /// tries again).
    FileStuck,
    Storage,
}

impl CopyError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NoSuchCopy => "no such copy",
            Self::CopiesOff => "this server keeps no copies (DELETED_LOCA_KEEP_DAYS=0)",
            Self::FileGone => "the copy's file is gone from the server",
            Self::FileStuck => "the entry is gone, but its file could not be removed; the server tries again when it next starts",
            Self::Storage => "could not reach the copies — try again",
        }
    }
}

/// One kept copy, as the Master's list shows it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CopyView {
    pub id: String,
    pub loca: String,
    pub title: String,
    pub deleted_by: String,
    pub deleted_at: u64,
    pub expires_at: u64,
    pub days_left: u64,
    pub bytes: u64,
    /// The file's full path on the server.
    pub path: String,
    /// The row is there and its file is not (removed by hand, or a restore
    /// without it): shown, never dropped in silence.
    pub missing: bool,
}

fn view(copy: &DeletedLocaCopy, dir: &Path, now: u64) -> CopyView {
    let path = dir.join(&copy.file);
    CopyView {
        id: copy.id.clone(),
        loca: copy.room.clone(),
        title: copy.title.clone(),
        deleted_by: copy.deleted_by.clone(),
        deleted_at: copy.deleted_at,
        expires_at: copy.expires_at,
        days_left: copy.expires_at.saturating_sub(now).div_ceil(DAY_MS),
        bytes: copy.bytes,
        path: path.display().to_string(),
        missing: !kept_zips::is_there(dir, &copy.file),
    }
}

/// The name people saw: the title the loca's settings carried, else its
/// address.
pub(super) fn title_of(room: &str, records: &LocaRecords) -> String {
    records
        .tables
        .iter()
        .find(|(table, _)| *table == "rooms")
        .and_then(|(_, rows)| rows.first())
        .and_then(|row| row["settings"].as_str())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|settings| settings["title"].as_str().map(str::trim).map(String::from))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| room.to_string())
}

pub(in crate::hub) fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The Master's notice: which loca, by whom, until when, and where.
pub(in crate::hub) fn notice_text(copy: &DeletedLocaCopy, path: &Path) -> (String, String) {
    let name = shorten(&copy.title, 60);
    let until = utc(copy.expires_at);
    let title = shorten(
        &format!(
            "Loca \"{name}\" deleted — a copy is kept until {}",
            &until[..10]
        ),
        NOTIFICATION_TITLE_MAX,
    );
    let body = format!(
        "{by} deleted the loca \"{name}\" (#{room}) on {at} UTC.\n\n\
         A zip of its records is kept on this server until {until} UTC, then removed. \
         The file on the server:\n{path}\n\n\
         Download it, keep it longer or delete it now: {WHERE_IN_THE_APP}. \
         The zip is for reading and taking the files; it cannot be restored into a loca.",
        by = copy.deleted_by,
        room = copy.room,
        at = utc(copy.deleted_at),
        path = path.display(),
    );
    (title, shorten(&body, NOTIFICATION_BODY_MAX))
}

/// What a delete that keeps a copy has written before the records go.
pub(in crate::hub) struct WrittenCopy {
    pub copy: DeletedLocaCopy,
    pub path: PathBuf,
    /// What the copy was made of (`LocaRecords::digest`).
    pub digest: [u8; 32],
}

/// The Master's list: how long a copy is kept, whether this server keeps
/// any on disk at all, and every copy kept.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CopyList {
    pub keep_days: u64,
    /// False on a memory-only server (no `DB_PATH`): nothing is kept.
    pub kept_on_disk: bool,
    pub copies: Vec<CopyView>,
}

impl WrittenCopy {
    pub(super) fn view(&self, now: u64) -> CopyView {
        view(
            &self.copy,
            self.path.parent().unwrap_or(Path::new(".")),
            now,
        )
    }
}

impl Hub {
    /// Write the copy of `room`'s records to disk, before anything is
    /// deleted. `None` when this server keeps no copies (the setting is 0,
    /// or the store is memory-only).
    pub(in crate::hub) fn write_loca_copy(
        &self,
        room: &str,
        by: &str,
    ) -> Result<Option<WrittenCopy>, LocaRemovalError> {
        let days = self.copy_keep_days();
        let Some(dir) = self.store.deleted_copies_dir().filter(|_| days > 0) else {
            return Ok(None);
        };
        let records = self
            .store
            .loca_records(room)
            .map_err(|_| LocaRemovalError::Storage)?;
        let digest = records.digest;
        let now = (self.now_ms)();
        let id = crate::store::random_token("", 8);
        let file = kept_zips::file_name(room, now, &id);
        // Streamed into the file; one attachment at a time is in memory.
        let bytes = kept_zips::write_file(
            &dir,
            &file,
            |out| {
                archive_zip(BufWriter::new(out), room, now, &records, |sha| {
                    self.store.attachment_bytes(sha)
                })
                .map_err(io::Error::other)?
                .into_inner()
                .map_err(|e| e.into_error())
            },
            |_| Ok(()),
        )
        .map_err(|error| {
            tracing::error!(%room, %error, dir = %dir.display(),
                "the copy of a deleted loca could not be written; nothing was deleted");
            LocaRemovalError::CopyNotWritten(error.kind())
        })?;
        let path = dir.join(&file);
        Ok(Some(WrittenCopy {
            copy: DeletedLocaCopy {
                id,
                room: room.to_string(),
                title: title_of(room, &records),
                file,
                bytes,
                deleted_by: by.to_string(),
                deleted_at: now,
                expires_at: now.saturating_add(days.saturating_mul(DAY_MS)),
            },
            path,
            digest,
        }))
    }

    /// Days a copy is kept here: 0 when the setting says so or the store
    /// keeps nothing on disk.
    fn copy_keep_days(&self) -> u64 {
        if self.store.deleted_copies_dir().is_none() {
            return 0;
        }
        keep_days()
    }

    /// The Master's notice for a written copy.
    pub(super) fn copy_notice(&self, written: &WrittenCopy) -> Option<MasterNotice> {
        let (title, body) = notice_text(&written.copy, &written.path);
        self.master_notice("deleted_loca", &written.copy.id, title, body)
    }

    /// Delete the records and record the copy in one transaction (see the
    /// module's order). A failed transaction removes the zip it was for.
    pub(in crate::hub) fn delete_with_copy(
        &self,
        room: &str,
        written: Option<&WrittenCopy>,
    ) -> Result<usize, LocaRemovalError> {
        let at = written.map_or_else(|| (self.now_ms)(), |w| w.copy.deleted_at);
        let notice = written.and_then(|w| self.copy_notice(w));
        let result = self.store.delete_loca_records(
            room,
            at,
            written.map(|w| (&w.copy, &w.digest, notice.as_ref())),
        );
        let refused = match result {
            Ok(DeleteOutcome::Deleted { rows, notice: told }) => {
                self.announce_to_master(told, notice.as_ref());
                return Ok(rows);
            }
            Ok(DeleteOutcome::Changed) => LocaRemovalError::Changed,
            Ok(DeleteOutcome::AlreadyDeleted) => LocaRemovalError::AlreadyDeleted,
            Err(error) => {
                tracing::error!(%room, %error, "the loca's records could not be deleted");
                LocaRemovalError::Storage
            }
        };
        if let Some(w) = written {
            discard_written(room, w);
        }
        Err(refused)
    }

    /// The Master's list: how long a copy is kept, and every copy kept.
    pub fn deleted_loca_copies(&self) -> Result<CopyList, CopyError> {
        let Some(dir) = self.store.deleted_copies_dir() else {
            return Ok(CopyList {
                keep_days: 0,
                kept_on_disk: false,
                copies: Vec::new(),
            });
        };
        let now = (self.now_ms)();
        let copies = self
            .store
            .deleted_loca_copies()
            .map_err(|_| CopyError::Storage)?;
        Ok(CopyList {
            keep_days: keep_days(),
            kept_on_disk: true,
            copies: copies.iter().map(|c| view(c, &dir, now)).collect(),
        })
    }

    /// One copy's file, to be read by the Master's download.
    pub fn deleted_loca_copy_file(&self, id: &str) -> Result<(String, PathBuf), CopyError> {
        let (copy, dir) = self.copy_and_dir(id)?;
        Ok((copy.file.clone(), dir.join(&copy.file)))
    }

    fn copy_and_dir(&self, id: &str) -> Result<(DeletedLocaCopy, PathBuf), CopyError> {
        let dir = self
            .store
            .deleted_copies_dir()
            .ok_or(CopyError::NoSuchCopy)?;
        let copy = self
            .store
            .deleted_loca_copy(id)
            .map_err(|_| CopyError::Storage)?
            .ok_or(CopyError::NoSuchCopy)?;
        // The name is the server's own; a stored name that could leave the
        // folder is never followed, nor a folder that is a link.
        if !kept_zips::is_finished(&copy.file) {
            return Err(CopyError::NoSuchCopy);
        }
        // A folder that is gone holds no file: a download finds none, a
        // delete removes the row. Only a link or a file in its place is
        // refused.
        match kept_zips::real_dir(&dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::error!(%error, dir = %dir.display(), "deleted loca copies: the folder is refused");
                Err(CopyError::Storage)
            }
            _ => Ok((copy, dir)),
        }
    }

    /// Keep a copy `keep_days()` longer than it would have been kept (from
    /// now, if its time had already run out).
    pub fn keep_deleted_loca_copy(&self, id: &str) -> Result<CopyView, CopyError> {
        let days = self.copy_keep_days();
        if days == 0 {
            return Err(CopyError::CopiesOff);
        }
        let (mut copy, dir) = self.copy_and_dir(id)?;
        let now = (self.now_ms)();
        copy.expires_at = copy
            .expires_at
            .max(now)
            .saturating_add(days.saturating_mul(DAY_MS));
        if !self
            .store
            .keep_deleted_loca_copy(id, copy.expires_at)
            .map_err(|_| CopyError::Storage)?
        {
            return Err(CopyError::NoSuchCopy);
        }
        tracing::info!(id, loca = %copy.room, until = %utc(copy.expires_at), "a deleted loca's copy is kept longer");
        Ok(view(&copy, &dir, now))
    }

    /// Delete a copy now, for good: its row, then its file.
    pub fn delete_deleted_loca_copy(&self, id: &str) -> Result<(), CopyError> {
        let (copy, dir) = self.copy_and_dir(id)?;
        if !self
            .store
            .forget_deleted_loca_copy(id)
            .map_err(|_| CopyError::Storage)?
        {
            return Err(CopyError::NoSuchCopy);
        }
        kept_zips::remove_kept(&dir.join(&copy.file), &copy.room, "deleted by the Master")
            .map_err(|_| CopyError::FileStuck)
    }

    /// The sweep's part (every tick): a copy whose time ran out goes, row
    /// first. A row whose file is missing stays, for the Master to see.
    /// Every failure is logged.
    pub fn sweep_deleted_loca_copies(&self) {
        if self.store.deleted_copies_dir().is_none() {
            return;
        }
        match self.store.deleted_loca_copies() {
            Ok(copies) => self.expire_listed_copies(&copies),
            Err(error) => {
                tracing::error!(%error, "deleted loca copies: the sweep could not read the list")
            }
        }
    }

    /// Remove every copy in `copies` whose time is up, if it still is when
    /// its row goes: a keep committed after the list was read wins.
    pub(in crate::hub) fn expire_listed_copies(&self, copies: &[DeletedLocaCopy]) {
        let Some(dir) = self.store.deleted_copies_dir() else {
            return;
        };
        let now = (self.now_ms)();
        let due: Vec<&DeletedLocaCopy> = copies.iter().filter(|c| c.expires_at <= now).collect();
        if due.is_empty() {
            return;
        }
        // Gone entirely: the rows still go. A link or a file: left alone.
        match kept_zips::real_dir(&dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::error!(%error, dir = %dir.display(), "deleted loca copies: the sweep left the folder alone");
                return;
            }
            _ => {}
        }
        for copy in due {
            let path = dir.join(&copy.file);
            match self.store.forget_expired_copy(&copy.id, now) {
                Ok(true) if kept_zips::is_finished(&copy.file) => {
                    let _ = kept_zips::remove_kept(&path, &copy.room, "its keep time ended");
                }
                Ok(_) => {}
                Err(error) => tracing::error!(%error, loca = %copy.room, path = %path.display(),
                    "deleted loca copies: the sweep could not drop an entry"),
            }
        }
    }

    /// At start-up, before anyone is served: remove what a crash left in
    /// this database's own folder (a `.part` file, a zip no row names: its
    /// delete never committed, so its records are still here; only names
    /// this server writes), log every row whose file is missing, then run
    /// the sweep once. A folder that is a link is left alone.
    pub(crate) fn repair_deleted_loca_copies(&self) {
        let Some(dir) = self.store.deleted_copies_dir() else {
            return;
        };
        let names = match kept_zips::names_in(&dir) {
            Ok(names) => names,
            Err(error) => {
                tracing::error!(%error, dir = %dir.display(), "deleted loca copies: the folder could not be read at start");
                return;
            }
        };
        let copies = match self.store.deleted_loca_copies() {
            Ok(copies) => copies,
            Err(error) => {
                tracing::error!(%error, "deleted loca copies: the list could not be read at start");
                return;
            }
        };
        let known: std::collections::HashSet<&str> =
            copies.iter().map(|c| c.file.as_str()).collect();
        for name in names {
            if kept_zips::is_leftover(&name)
                || (kept_zips::is_finished(&name) && !known.contains(name.as_str()))
            {
                let _ = kept_zips::remove_kept(
                    &dir.join(&name),
                    "a deleted loca's copy",
                    "a delete that did not finish left it; the loca's records were not deleted",
                );
            }
        }
        for copy in &copies {
            if !dir.join(&copy.file).is_file() {
                tracing::warn!(loca = %copy.room, path = %dir.join(&copy.file).display(),
                    "deleted loca copies: an entry's file is missing; the Master's list says so");
            }
        }
        self.sweep_deleted_loca_copies();
    }
}

/// Remove a zip written for a delete that did not happen.
fn discard_written(room: &str, written: &WrittenCopy) {
    if let Err(e) = fs::remove_file(&written.path) {
        tracing::error!(%room, error = %e, path = %written.path.display(),
            "a copy written for a delete that did not happen could not be removed; the next start removes it");
    }
}
