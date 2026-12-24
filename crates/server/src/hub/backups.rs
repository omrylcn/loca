//! The Building's backups: the Master's settings for them, when one is due, taking it, and the list of those kept.
//!
//! A backup is one zip in `<database file>-backups` (`backups/take.rs` says
//! what is in it and how it is made). It is taken by the server itself, on a
//! thread of its own, every night at the time the Master set, or when the
//! Master asks. One at a time: its `running` row is written first, and the
//! database allows one.
//!
//! **When a night is due.** The last set time that is not after now, if it
//! is after `since`, has no finished row, and has not failed three times; a
//! failed one waits an hour. So a server that was off takes it once when it
//! starts, and a clock that moves back asks for nothing twice. What a clock
//! once set too far ahead left (`since`, a failure) is brought back to now.
//!
//! **What a crash leaves.** Before the rename, unfinished files and a
//! `running` row: the start removes the files and makes the row a failure,
//! which counts as a try, so a backup that kills the server is not taken for
//! ever. After the rename, a whole and checked zip: the start finishes its
//! row. A start tries each of these once and then serves: a database that
//! takes no write (a full disk) must not keep the Building shut. The sweep
//! settles what is left (`here.rs` tells such a row from one that runs).
//! A finished zip that no row names is listed, never removed: an older
//! database restored beside newer backups must not delete them.
//! Pruning and Delete remove the file, then the row; a crash between them
//! leaves a row whose file is missing, which the list says.
//!
//! **What is kept.** `kept.rs`: the newest `keep` nightly zips; older ones go
//! just before a night's backup and after a good one. One the Master asked
//! for stays until the Master deletes it.

use std::path::{Path, PathBuf};

use super::loca_removal::copies::shorten;
use super::notifications::NOTIFICATION_BODY_MAX;
use super::Hub;
use crate::kept_zips;
use crate::store::backups::{BackupKind, BackupRow, BackupSettings, BackupState};
use crate::store::notifications::MasterNotice;

mod here;
mod kept;
mod lost_file;
pub(in crate::hub) mod take;
use here::Here;
use kept::{beyond, in_order};
use take::{take, Source, TakeError, Watch};

const MINUTE_MS: u64 = 60 * 1000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;
/// A failed night is tried this often in all, an hour apart.
const TRIES: usize = 3;
/// The most nights the setting takes.
pub const KEEP_MAX: u32 = 90;
const DAY_MINUTES: u32 = 24 * 60;
/// A backup's label in its file name, which says its kind when its row is
/// gone.
const NIGHTLY_LABEL: &str = "loca-nightly";
const HAND_LABEL: &str = "loca-by-hand";
const STOPPED: &str = "The server stopped while the backup was taken.";
/// How long the end of a backup waits to write its row again.
const WRITE_AGAIN: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupError {
    /// No `DB_PATH`: nothing is on disk.
    NothingToBackUp,
    AlreadyRunning,
    NoSuchBackup,
    /// Its file could not be removed; the entry stays.
    FileStuck,
    Minute,
    Keep,
    Storage,
}

impl BackupError {
    pub fn message(self) -> String {
        match self {
            Self::NothingToBackUp => "this server keeps everything in memory only (no DB_PATH), so there is nothing to back up".into(),
            Self::AlreadyRunning => "a backup is being taken now; wait until it ends".into(),
            Self::NoSuchBackup => "no such backup".into(),
            Self::FileStuck => "the backup's file could not be removed from the server; it is still listed. Try again, or look at the server's log".into(),
            Self::Minute => format!("minute is a minute of the day in UTC, 0 to {}", DAY_MINUTES - 1),
            Self::Keep => format!("keep from 1 to {KEEP_MAX} nights"),
            Self::Storage => "could not reach the backups — try again".into(),
        }
    }
}

/// One kept backup, as the Master's list shows it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BackupView {
    pub id: String,
    pub kind: BackupKind,
    /// Who asked for it, if a person did and it is known.
    pub asked_by: Option<String>,
    /// When it was begun: the moment its database is of is a little later.
    pub at: u64,
    pub bytes: u64,
    /// The file's full path on the server.
    pub path: String,
    /// The entry is there and its file is not.
    pub missing: bool,
    /// Found in the folder, not taken and not checked by this server.
    pub found: bool,
}

/// How the last backup this server took ended; one found in the folder is
/// never it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LastBackup {
    pub kind: BackupKind,
    pub at: u64,
    pub state: BackupState,
    pub reason: Option<String>,
    /// When a failed night is tried again, if it is.
    pub again_at: Option<u64>,
}

/// All the Master sees of the backups.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Backups {
    /// False on a memory-only server: there is nothing to back up.
    pub kept_on_disk: bool,
    pub on: bool,
    /// Minute of the day in UTC; `null` while the Master never set one.
    pub minute: Option<u32>,
    pub keep: u32,
    pub keep_max: u32,
    /// When the next nightly one is taken; `null` while it is off.
    pub next_at: Option<u64>,
    /// When the one that runs now was begun.
    pub running_since: Option<u64>,
    pub last: Option<LastBackup>,
    /// How many nights are beyond the number and go just before the next
    /// night's backup; 0 while the nightly ones are off.
    pub beyond: usize,
    /// The newest first.
    pub backups: Vec<BackupView>,
}

/// What the Master changes; what is left out stays.
#[derive(Debug, Clone, Copy, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupChange {
    pub on: Option<bool>,
    pub minute: Option<u32>,
    pub keep: Option<u32>,
}

/// A backup whose `running` row is written: it must be run, and ends in
/// `run_backup` alone.
pub(in crate::hub) struct BackupJob {
    row: BackupRow,
    dir: PathBuf,
    _here: Here,
}

/// The last set time that is not after `now`.
fn last_set_time(minute: u32, now: u64) -> u64 {
    let today = now - now % DAY_MS + u64::from(minute) * MINUTE_MS;
    if today <= now {
        today
    } else {
        today.saturating_sub(DAY_MS)
    }
}

/// The failed tries of one night, the newest first, as `rows` are.
fn failed_tries(rows: &[BackupRow], night: u64) -> impl Iterator<Item = &BackupRow> {
    rows.iter()
        .filter(move |r| r.night == Some(night) && r.state == BackupState::Failed)
}

/// When a failed try may be made again: an hour after it ended, or now when
/// that is in the future (the clock was set back).
fn try_again_at(failed: &BackupRow, now: u64) -> u64 {
    let ended = failed.finished_at.unwrap_or(failed.started_at);
    if ended > now {
        now
    } else {
        ended + HOUR_MS
    }
}

/// The night that waits to be taken, and from when.
fn waiting_night(settings: &BackupSettings, rows: &[BackupRow], now: u64) -> Option<(u64, u64)> {
    let night = last_set_time(settings.minute, now);
    let taken = rows
        .iter()
        .any(|r| r.night == Some(night) && r.state == BackupState::Done);
    if !settings.on || night <= settings.since || taken {
        return None;
    }
    match failed_tries(rows, night).count() {
        0 => Some((night, night)),
        tries if tries < TRIES => {
            let last = failed_tries(rows, night).next()?;
            Some((night, try_again_at(last, now)))
        }
        _ => None,
    }
}

impl Hub {
    /// The settings, what runs now, how the last one ended, when the next is
    /// and every backup kept.
    pub fn backups(&self) -> Result<Backups, BackupError> {
        let storage = |_| BackupError::Storage;
        let saved = self.store.backup_settings().map_err(storage)?;
        let settings = saved.clone().unwrap_or_default();
        let rows = self.store.backups().map_err(storage)?;
        let now = (self.now_ms)();
        let waiting = waiting_night(&settings, &rows, now);
        let dir = self.store.backups_dir();
        let last = rows
            .iter()
            .find(|r| r.state != BackupState::Running && !r.found)
            .cloned();
        let rows = in_order(rows, now);
        Ok(Backups {
            kept_on_disk: dir.is_some(),
            on: settings.on,
            minute: saved.map(|s| s.minute),
            keep: settings.keep,
            keep_max: KEEP_MAX,
            next_at: settings.on.then(|| match waiting {
                Some((_, from)) => from.max(now),
                None => last_set_time(settings.minute, now) + DAY_MS,
            }),
            running_since: rows
                .iter()
                .find(|r| r.state == BackupState::Running)
                .map(|r| r.started_at),
            last: last.map(|r| LastBackup {
                kind: r.kind,
                at: r.started_at,
                state: r.state,
                reason: r.reason.clone(),
                again_at: waiting
                    .filter(|(night, _)| r.state == BackupState::Failed && r.night == Some(*night))
                    .map(|(_, from)| from.max(now)),
            }),
            beyond: match &dir {
                Some(dir) if settings.on => beyond(&rows, settings.keep, dir).len(),
                _ => 0,
            },
            backups: rows
                .iter()
                .filter(|r| r.state == BackupState::Done)
                .filter_map(|r| {
                    let dir = dir.as_ref()?;
                    Some(BackupView {
                        id: r.id.clone(),
                        kind: r.kind,
                        asked_by: r.asked_by.clone(),
                        at: r.started_at,
                        bytes: r.bytes,
                        path: dir.join(&r.file).display().to_string(),
                        missing: !kept_zips::is_there(dir, &r.file),
                        found: r.found,
                    })
                })
                .collect(),
        })
    }

    /// Change the settings; the route has checked that it is the Master.
    /// Turning it on or moving its time starts from now: a time already past
    /// today is tomorrow's.
    pub fn change_backups(
        &self,
        change: BackupChange,
        by_principal: Option<&str>,
    ) -> Result<(), BackupError> {
        if change.minute.is_some_and(|m| m >= DAY_MINUTES) {
            return Err(BackupError::Minute);
        }
        if change.keep.is_some_and(|k| !(1..=KEEP_MAX).contains(&k)) {
            return Err(BackupError::Keep);
        }
        if !self.store.is_persistent() {
            return Err(BackupError::NothingToBackUp);
        }
        let now = (self.now_ms)();
        self.store
            .change_backup_settings(by_principal, now, |saved| {
                let old = saved.unwrap_or_default();
                let on = change.on.unwrap_or(old.on);
                let minute = change.minute.unwrap_or(old.minute);
                let from_now = (on && !old.on) || minute != old.minute;
                BackupSettings {
                    on,
                    minute,
                    keep: change.keep.unwrap_or(old.keep),
                    since: if from_now { now } else { old.since },
                }
            })
            .map_err(|_| BackupError::Storage)
    }

    /// Begin a backup the Master asked for; it goes on by itself.
    pub fn back_up_now(&self, by: &str) -> Result<(), BackupError> {
        let job = self.begin_backup(BackupKind::Hand, None, Some(by))?;
        self.run_beside(job);
        Ok(())
    }

    /// The sweep's part: settle what a start could not, and take the night's
    /// backup if one waits.
    pub(super) fn sweep_backups(&self) {
        let Some(dir) = self.store.backups_dir() else {
            return;
        };
        match self.store.backups() {
            Ok(rows) => self.settle_stopped(&dir, &rows, |row| !Here::goes_on(&row.id)),
            Err(error) => tracing::error!(%error, "backup: the sweep could not read the list"),
        }
        match self.begin_due_backup() {
            Ok(Some(job)) => self.run_beside(job),
            Ok(None) | Err(BackupError::AlreadyRunning) => {}
            Err(error) => tracing::error!(?error, "backup: the night's could not be begun"),
        }
    }

    /// The night's backup, begun, if one waits now.
    pub(in crate::hub) fn begin_due_backup(&self) -> Result<Option<BackupJob>, BackupError> {
        let storage = |_| BackupError::Storage;
        let Some(settings) = self.store.backup_settings().map_err(storage)? else {
            return Ok(None);
        };
        if !settings.on {
            return Ok(None);
        }
        let now = (self.now_ms)();
        if settings.since > now {
            // Saved while the clock was ahead: from now on, then.
            let behind = |saved: Option<BackupSettings>| {
                let saved = saved.unwrap_or_default();
                let since = saved.since.min(now);
                BackupSettings { since, ..saved }
            };
            self.store
                .change_backup_settings(None, now, behind)
                .map_err(storage)?;
            return Ok(None);
        }
        let rows = self.store.backups().map_err(storage)?;
        match waiting_night(&settings, &rows, now) {
            Some((night, from)) if from <= now => self
                .begin_backup(BackupKind::Nightly, Some(night), None)
                .map(Some),
            _ => Ok(None),
        }
    }

    /// Write the `running` row of a new backup: from here it is taken, or
    /// fails and says so.
    pub(in crate::hub) fn begin_backup(
        &self,
        kind: BackupKind,
        night: Option<u64>,
        by: Option<&str>,
    ) -> Result<BackupJob, BackupError> {
        let dir = self
            .store
            .backups_dir()
            .ok_or(BackupError::NothingToBackUp)?;
        let now = (self.now_ms)();
        let id = crate::store::random_token("", 8);
        let label = match kind {
            BackupKind::Nightly => NIGHTLY_LABEL,
            BackupKind::Hand => HAND_LABEL,
        };
        let row = BackupRow {
            file: kept_zips::file_name(label, now, &id),
            id,
            kind,
            night,
            asked_by: by.map(String::from),
            started_at: now,
            finished_at: None,
            bytes: 0,
            state: BackupState::Running,
            reason: None,
            found: false,
        };
        // Before its row is there: the sweep must not take it for a stopped one.
        let here = Here::enter(row.id.clone()).ok_or(BackupError::AlreadyRunning)?;
        match self.store.begin_backup(&row) {
            Ok(true) => Ok(BackupJob {
                row,
                dir,
                _here: here,
            }),
            Ok(false) => Err(BackupError::AlreadyRunning),
            Err(error) => {
                tracing::error!(%error, "backup: its row could not be written");
                Err(BackupError::Storage)
            }
        }
    }

    /// Run a begun backup on a thread of its own: it reads and writes files
    /// for as long as it takes, and nobody waits for it.
    fn run_beside(&self, job: BackupJob) {
        let hub = self.clone();
        let row = job.row.clone();
        let begun = std::thread::Builder::new()
            .name("loca-backup".into())
            .spawn(move || hub.run_backup(&job, &Watch::real()));
        if let Err(error) = begun {
            tracing::error!(%error, "backup: no thread for it");
            if let Err(error) = self.backup_failed(&row, &TakeError::Io(error).sentence()) {
                tracing::error!(%error, "backup: its failure could not be written; the sweep does it");
            }
        }
    }

    /// Take the backup and write how it ended. Whatever happens, its row
    /// ends as done or failed: while one says `running`, no other begins.
    pub(in crate::hub) fn run_backup(&self, job: &BackupJob, watch: &Watch<'_>) {
        let row = &job.row;
        tracing::info!(file = %row.file, kind = ?row.kind, "backup: begun");
        if row.kind == BackupKind::Nightly {
            // Fewer nights make room for this one.
            self.prune_backups(&job.dir);
        }
        let taken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let database = self.store.database_file();
            let deleted_locas = self.store.deleted_copies_dir();
            let (Some(database), Some(deleted_locas)) = (database, deleted_locas) else {
                return Err(TakeError::Io(std::io::Error::other("no database file")));
            };
            let source = Source {
                database,
                files: self.store.attachment_files(),
                deleted_locas,
            };
            take(&source, &job.dir, &row.file, watch)
        }))
        .unwrap_or_else(|_| Err(TakeError::Io(std::io::Error::other("it broke off"))));
        match taken {
            Ok(bytes) => {
                let at = (self.now_ms)();
                until_written(|| self.store.finish_backup(&row.id, bytes, at));
                tracing::info!(file = %row.file, bytes, "backup: complete and checked");
                if row.kind == BackupKind::Nightly {
                    self.prune_backups(&job.dir);
                }
            }
            Err(error) => {
                tracing::error!(error = %error.detail(), file = %row.file, "backup: failed");
                let reason = match &error {
                    TakeError::File(sha, fault) => self.lost_file(sha, *fault),
                    other => other.sentence(),
                };
                until_written(|| self.backup_failed(row, &reason));
            }
        }
    }

    /// Write a backup's failure, in one try; after the last try of a night
    /// the Master is told, once.
    fn backup_failed(&self, row: &BackupRow, reason: &str) -> rusqlite::Result<()> {
        let at = (self.now_ms)();
        let before = match row.night {
            Some(night) => failed_tries(&self.store.backups()?, night).count(),
            None => 0,
        };
        let notice = (row.night.is_some() && before + 1 >= TRIES)
            .then(|| self.backup_notice(row, reason))
            .flatten();
        let told = self
            .store
            .fail_backup(&row.id, reason, at, notice.as_ref())?;
        self.announce_to_master(told, notice.as_ref());
        Ok(())
    }

    fn backup_notice(&self, row: &BackupRow, reason: &str) -> Option<MasterNotice> {
        let body = format!(
            "The Building was not backed up this night. Loca tried {TRIES} times, an hour apart, the first at {first} UTC. The last one ended with:\n\n\
             {reason}\n\n\
             The newest backups taken before are still there. The next one is tomorrow at the usual time, or now with Back up now: Building → Settings → Data.",
            first = kept_zips::utc(row.night.unwrap_or(row.started_at)),
        );
        self.master_notice(
            "backup",
            &row.id,
            "The nightly backup failed".into(),
            shorten(&body, NOTIFICATION_BODY_MAX),
        )
    }

    /// Delete one backup for good, its file first.
    pub fn delete_backup(&self, id: &str) -> Result<(), BackupError> {
        let dir = self.store.backups_dir().ok_or(BackupError::NoSuchBackup)?;
        let rows = self.store.backups().map_err(|_| BackupError::Storage)?;
        let row = rows
            .iter()
            .find(|r| r.id == id && r.state == BackupState::Done)
            .ok_or(BackupError::NoSuchBackup)?;
        self.drop_backup(&dir, row, "deleted by the Master")
    }

    /// At start-up, before anyone is served: what a stop left (see the top).
    pub(in crate::hub) fn repair_backups(&self) {
        let Some(dir) = self.store.backups_dir() else {
            return;
        };
        let rows = match self.store.backups() {
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(%error, "backup: the list could not be read at start");
                return;
            }
        };
        let names = kept_zips::names_in(&dir).unwrap_or_else(|error| {
            tracing::error!(%error, dir = %dir.display(), "backup: the folder could not be read at start");
            Vec::new()
        });
        for left in names.iter().filter(|n| kept_zips::is_leftover(n)) {
            let why = "a backup that did not finish left it";
            let _ = kept_zips::remove_kept(&dir.join(left), "a part of a backup", why);
        }
        self.settle_stopped(&dir, &rows, |_| true);
        self.list_found_backups(&dir, &names, &rows);
    }

    /// Write how a backup ended whose server stopped: each row `running` that
    /// `stopped` says is nobody's. One try each; the sweep comes again.
    fn settle_stopped(&self, dir: &Path, rows: &[BackupRow], stopped: impl Fn(&BackupRow) -> bool) {
        for row in rows
            .iter()
            .filter(|row| row.state == BackupState::Running && stopped(row))
        {
            let settled = if kept_zips::is_there(dir, &row.file) {
                // Renamed, so whole and checked; only its row was not told.
                let bytes = kept_zips::space::file_size(&dir.join(&row.file));
                self.store.finish_backup(&row.id, bytes, (self.now_ms)())
            } else {
                self.backup_failed(row, STOPPED)
            };
            if let Err(error) = settled {
                tracing::error!(%error, file = %row.file, "backup: how one that was stopped ended could not be written; tried again by the sweep");
            }
        }
    }
}

/// Write the end of a backup until the database takes it. Only for a thread
/// of the backups' own, where nobody waits: never on the way to serving, nor
/// in the sweep.
fn until_written<T>(write: impl Fn() -> rusqlite::Result<T>) -> T {
    loop {
        match write() {
            Ok(done) => return done,
            Err(error) => {
                tracing::error!(%error, "backup: how it ended could not be written; tried again soon");
                std::thread::sleep(WRITE_AGAIN);
            }
        }
    }
}
