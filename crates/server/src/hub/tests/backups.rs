//! The Building's backups, on the hub's test clock: what is in one, proven by
//! the real snapshot tool; a write, a new file or a swept one while it is
//! made; a disk too full, at the start and halfway; the server stopped at
//! each step; two at once; nights missed, failed and tried again; a clock
//! that moves; what is kept and what goes; links, and an older database
//! beside newer zips.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use protocol::RoomSettings;

use super::super::backups::take::{Step, TakeError, Watch};
use super::super::backups::{BackupChange, BackupError, BackupJob};
use super::super::{Hub, HubConfig};
use super::{test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::backups::{BackupKind, BackupState};
use crate::store::Store;

/// Midnight UTC of a day, and the pieces of it.
const DAY0: u64 = 20_000 * DAY;
const DAY: u64 = 24 * HOUR;
const HOUR: u64 = 60 * 60 * 1000;
const FOUR: u32 = 4 * 60;
const ROOMY: u64 = u64::MAX;

fn clock() -> std::sync::MutexGuard<'static, ()> {
    TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn at(ms: u64) {
    TEST_NOW.store(ms, Ordering::Relaxed);
}

fn hub_on(db: &Path) -> Hub {
    hub_of(Store::open(db.to_str()).unwrap())
}

fn hub_of(store: Store) -> Hub {
    let mut hub = Hub::build(
        HubConfig {
            admin_token: "backups-fixture-root".into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        Arc::new(store),
        RoomSettings::default(),
        1,
    );
    hub.now_ms = test_now_ms;
    hub
}

struct Building {
    hub: Hub,
    db: PathBuf,
    dir: tempfile::TempDir,
}

/// A Building with two messages and one shared file.
fn building() -> Building {
    at(DAY0 + 10 * HOUR);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data").join("loca.db");
    std::fs::create_dir(db.parent().unwrap()).unwrap();
    let b = Building {
        hub: hub_on(&db),
        db,
        dir,
    };
    b.say("the launch plan");
    b.say("and its second half");
    b.share(b"a file of the launch");
    b
}

impl Building {
    fn sql(&self) -> rusqlite::Connection {
        let c = rusqlite::Connection::open(&self.db).unwrap();
        c.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        c
    }

    fn say(&self, text: &str) {
        self.sql()
            .execute(
                "INSERT INTO messages (room, sender, sender_type, text, ts)
                 VALUES ('product-team', 'ada', 'user', ?1, 1)",
                [text],
            )
            .unwrap();
    }

    /// A file shared in a loca: on disk and in the index.
    fn share(&self, bytes: &[u8]) -> String {
        let sha = self
            .hub
            .store
            .attachment_files()
            .unwrap()
            .turn()
            .put(bytes)
            .unwrap();
        self.sql()
            .execute(
                "INSERT OR IGNORE INTO attachment_blobs (sha, mime, size, created_at)
                 VALUES (?1, 'text/plain', ?2, 1)",
                rusqlite::params![sha, bytes.len() as i64],
            )
            .unwrap();
        sha
    }

    /// What the sweep does to a file no message names any more.
    fn sweep(&self, sha: &str) {
        self.hub
            .store
            .attachment_files()
            .unwrap()
            .turn()
            .delete(sha)
            .unwrap();
        self.sql()
            .execute("DELETE FROM attachment_blobs WHERE sha = ?1", [sha])
            .unwrap();
    }

    fn blob(&self, sha: &str) -> PathBuf {
        let files = self.hub.store.attachment_files().unwrap();
        files.path_for(sha).unwrap()
    }

    fn folder(&self) -> PathBuf {
        self.hub.store.backups_dir().unwrap()
    }

    fn files(&self) -> Vec<String> {
        files_in(&self.folder())
    }

    fn change(&self, on: Option<bool>, minute: Option<u32>, keep: Option<u32>) {
        self.hub
            .change_backups(BackupChange { on, minute, keep }, None)
            .unwrap();
    }

    /// The night's backup as the sweep begins it, if one is due.
    fn due(&self) -> Option<BackupJob> {
        self.hub.begin_due_backup().unwrap()
    }

    fn take(&self, job: &BackupJob) {
        self.take_with(job, |_| Ok(()));
    }

    fn take_with(&self, job: &BackupJob, step: impl Fn(Step) -> io::Result<()>) {
        self.hub.run_backup(
            job,
            &Watch {
                step: &step,
                free: &|_| Some(ROOMY),
            },
        );
    }

    fn fail(&self, job: &BackupJob) {
        self.take_with(job, |_| Err(io::ErrorKind::StorageFull.into()));
    }

    fn by_hand(&self) -> String {
        let job = self
            .hub
            .begin_backup(BackupKind::Hand, None, Some("Ada"))
            .unwrap();
        self.take(&job);
        self.newest()
    }

    /// The newest finished one's id, which must be there.
    fn newest(&self) -> String {
        let list = self.hub.backups().unwrap();
        assert_eq!(
            list.last.as_ref().map(|l| l.state),
            Some(BackupState::Done),
            "{list:?}"
        );
        list.backups[0].id.clone()
    }

    fn last_reason(&self) -> Option<String> {
        self.hub.backups().unwrap().last.and_then(|l| l.reason)
    }

    fn notices(&self) -> Vec<String> {
        let c = self.sql();
        let mut st = c
            .prepare("SELECT body FROM notifications WHERE title = 'The nightly backup failed'")
            .unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

/// Unzip `zip` into a new folder and let the real tool verify and restore
/// it: the restored folder.
fn proven(b: &Building, zip: &Path) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let unzipped = b.dir.path().join(format!("unzipped-{n}"));
    let restored = b.dir.path().join(format!("restored-{n}"));
    zip::ZipArchive::new(std::fs::File::open(zip).unwrap())
        .unwrap()
        .extract(&unzipped)
        .unwrap();
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/storage_snapshot.py");
    let python = std::env::var("PYTHON").unwrap_or_else(|_| "python3".into());
    for args in [
        vec!["verify".into(), unzipped.clone().into_os_string()],
        vec![
            "restore".into(),
            unzipped.clone().into_os_string(),
            restored.clone().into_os_string(),
            "--server-stopped".into(),
        ],
    ] {
        let said = std::process::Command::new(&python)
            .arg(&tool)
            .args(&args)
            .output()
            .expect("python3 runs the snapshot tool");
        assert!(
            said.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&said.stderr)
        );
    }
    restored
}

fn entries(zip: &Path) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
    let mut names: Vec<String> = zip
        .file_names()
        .map(|name| name.expect("an entry name").into_owned())
        .collect();
    names.sort();
    names
}

fn newest_zip(b: &Building) -> PathBuf {
    b.newest();
    PathBuf::from(&b.hub.backups().unwrap().backups[0].path)
}

fn messages_in(db: &Path) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_backup_is_what_the_snapshot_tool_verifies_and_restores() {
    let _clock = clock();
    let b = building();
    let sha = b.share(b"another file");
    // A loca deleted before: its copy goes along, what is half written not.
    let master = b.hub.resolve_authority(Some("backups-fixture-root"), None);
    b.hub.create_loca("old-project", &master, None).unwrap();
    b.sql()
        .execute(
            "UPDATE rooms SET sealed_at = 1 WHERE room = 'old-project'",
            [],
        )
        .unwrap();
    let kept = b.hub.store.deleted_copies_dir().unwrap();
    std::fs::create_dir(&kept).unwrap();
    let name = crate::kept_zips::file_name("old-project", DAY0, "00aa00aa00aa00aa");
    std::fs::write(kept.join(&name), b"its zip").unwrap();
    std::fs::write(kept.join(format!("{name}.part")), b"half").unwrap();
    b.sql()
        .execute(
            "INSERT INTO deleted_loca_copies VALUES ('c1', 'old-project', 'Old project', ?1, 7, 'Ada', 1, 2)",
            [&name],
        )
        .unwrap();

    b.by_hand();
    let list = b.hub.backups().unwrap();
    let [backup] = list.backups.as_slice() else {
        panic!("one backup: {list:?}");
    };
    assert_eq!(backup.kind, BackupKind::Hand);
    assert_eq!(backup.asked_by.as_deref(), Some("Ada"));
    assert_eq!(backup.at, DAY0 + 10 * HOUR);
    assert!(!backup.missing);
    let path = PathBuf::from(&backup.path);
    assert_eq!(path.parent().unwrap(), b.folder());
    assert!(b.folder().ends_with("loca.db-backups"));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), backup.bytes);
    assert_eq!(
        b.files().len(),
        1,
        "nothing is left beside it: {:?}",
        b.files()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "only the server's user reads it");
        assert_eq!(mode(&b.folder()), 0o700, "nor lists the folder");
    }
    let inside = entries(&path);
    assert!(inside.contains(&"loca.sqlite3".to_string()), "{inside:?}");
    assert!(inside.contains(&"manifest.json".to_string()));
    assert!(inside.contains(&format!("attachments/{}/{sha}", &sha[..2])));
    assert!(inside.contains(&format!("deleted-locas/{name}")));
    assert_eq!(inside.len(), 5, "and nothing else: {inside:?}");

    // The real tool, then a server on what it restored.
    let restored = proven(&b, &path);
    let again = hub_on(&restored.join("loca.sqlite3"));
    assert_eq!(messages_in(&restored.join("loca.sqlite3")), 2);
    assert_eq!(again.store.attachment_bytes(&sha).unwrap(), b"another file");
    let there = again.backups().unwrap();
    assert!(
        there.backups.is_empty() && there.last.is_none() && there.running_since.is_none(),
        "a restored Building believes no old list: {there:?}"
    );
}

#[test]
fn a_file_added_or_swept_between_the_database_and_the_files_does_not_break_it() {
    let _clock = clock();
    let b = building();
    let swept_late = b.share(b"read first, then swept");
    let added = RefCell::new(Vec::new());
    let copies = Cell::new(0);
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    b.take_with(&job, |step| {
        match step {
            // After the files were read, before the database is copied.
            Step::FilesRead => {
                let mut added = added.borrow_mut();
                added.push(b.share(b"added before the copy, stays"));
                added.push(b.share(b"added before the copy, swept after it"));
            }
            Step::DatabaseCopied => {
                copies.set(copies.get() + 1);
                if copies.get() == 1 {
                    // The copy names both; neither is in the zip yet.
                    b.sweep(&swept_late);
                    b.sweep(&added.borrow()[1]);
                }
            }
            _ => {}
        }
        Ok(())
    });
    assert_eq!(
        copies.get(),
        2,
        "copied again once: the copy named a swept file"
    );
    let zip = newest_zip(&b);
    let inside = entries(&zip);
    let has = |sha: &str| inside.iter().any(|name| name.ends_with(sha));
    assert!(has(&added.borrow()[0]));
    assert!(!has(&added.borrow()[1]));
    assert!(has(&swept_late), "read before it was swept");
    proven(&b, &zip);
}

#[test]
fn a_file_the_database_names_and_nobody_has_or_that_is_not_itself_fails_and_is_named() {
    let _clock = clock();
    let b = building();
    let good = b.by_hand();
    let sha = b.share(b"to be lost");
    let path = b.blob(&sha);
    let failed = |what: &str| {
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.take(&job);
        let reason = b.last_reason().expect(what);
        assert!(reason.contains(&sha), "{what}: {reason}");
        assert_eq!(b.files().len(), 1, "{what}: the good one, and no part");
        assert_eq!(b.hub.backups().unwrap().backups[0].id, good);
        reason
    };
    std::fs::write(&path, b"other bytes").unwrap();
    assert!(failed("damaged").contains("damaged"));
    std::fs::remove_file(&path).unwrap();
    assert!(failed("missing").contains("missing"));
    #[cfg(unix)]
    {
        // A link is not followed, even to the right bytes.
        let elsewhere = b.dir.path().join("elsewhere");
        std::fs::write(&elsewhere, b"to be lost").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert!(failed("a link").contains("a link or a folder is in its place"));
    }
}

#[test]
fn people_go_on_writing_while_the_database_is_copied() {
    let _clock = clock();
    let b = building();
    // Large enough that copying it takes a while.
    b.sql()
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
             INSERT INTO messages (room, sender, sender_type, text, ts)
             SELECT 'product-team', 'ada', 'user', hex(zeroblob(500000)), 1 FROM n;",
        )
        .unwrap();
    let stop = AtomicBool::new(false);
    let (from, until) = (Cell::new(None), Cell::new(None));
    let written = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut written = Vec::new();
            // Through the store's own lock, as every write of the server's.
            while !stop.load(Ordering::Relaxed) {
                b.hub
                    .store
                    .change_backup_settings(None, 1, Option::unwrap_or_default)
                    .unwrap();
                written.push(std::time::Instant::now());
            }
            written
        });
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.take_with(&job, |step| {
            match step {
                Step::FilesRead => from.set(Some(std::time::Instant::now())),
                Step::DatabaseCopied => until.set(Some(std::time::Instant::now())),
                _ => {}
            }
            Ok(())
        });
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap()
    });
    // In the middle of the copy, not only around it.
    let (from, until) = (from.get().unwrap(), until.get().unwrap());
    let quarter = (until - from) / 4;
    let during = written
        .iter()
        .filter(|at| **at > from + quarter && **at < until - quarter)
        .count();
    assert!(
        during > 0,
        "no write in the middle of a copy of {:?} ({} in all)",
        until - from,
        written.len()
    );
    let restored = proven(&b, &newest_zip(&b));
    assert_eq!(messages_in(&restored.join("loca.sqlite3")), 42);
}

#[test]
fn a_disk_too_full_is_said_before_or_halfway_and_leaves_nothing_behind() {
    let _clock = clock();
    let b = building();
    let good = b.by_hand();
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    let stepped = Cell::new(false);
    b.hub.run_backup(
        &job,
        &Watch {
            step: &|_| {
                stepped.set(true);
                Ok(())
            },
            free: &|_| Some(1024 * 1024),
        },
    );
    let reason = b.last_reason().unwrap();
    assert!(
        reason.contains("too full: a backup needs") && reason.contains("there is 1 MB"),
        "{reason}"
    );
    assert!(!stepped.get(), "nothing was begun");
    assert_eq!(b.files().len(), 1);

    let filled = |when: &dyn Fn(Step) -> bool| {
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.take_with(&job, |step| {
            if when(step) {
                let halfway = files_in(&b.folder());
                assert!(
                    halfway.iter().any(|n| n.ends_with(".zip.part")),
                    "{halfway:?}"
                );
                return Err(io::ErrorKind::StorageFull.into());
            }
            Ok(())
        });
        let reason = b.last_reason().unwrap();
        assert!(reason.contains("filled up"), "{reason}");
        assert_eq!(b.files().len(), 1, "no part is left: {:?}", b.files());
    };
    filled(&|step| matches!(step, Step::Writing(bytes) if bytes > 0));
    filled(&|step| step == Step::DatabaseCopied);
    filled(&|step| step == Step::Written);
    let full = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(13), None);
    assert!(matches!(TakeError::from(full), TakeError::DiskFilled));
    assert_eq!(
        b.hub.backups().unwrap().backups[0].id,
        good,
        "and the good one stays"
    );
    assert!(
        b.notices().is_empty(),
        "one asked for by hand is said on the page only"
    );
}

/// A copy of the whole data folder: what the disk holds if the server stops
/// now.
fn stopped_here(b: &Building, to: &Path) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).unwrap();
            }
        }
    }
    copy(b.db.parent().unwrap(), to);
}

#[test]
fn a_server_stopped_at_any_step_starts_clean_and_tries_again_an_hour_later() {
    let _clock = clock();
    let b = building();
    let good = b.by_hand();
    b.change(Some(true), Some(FOUR), Some(5));
    at(DAY0 + DAY + 4 * HOUR);
    let job = b.due().expect("the night is due");
    let stops = RefCell::new(Vec::new());
    b.take_with(&job, |step| {
        let once = match step {
            Step::Writing(bytes) => {
                bytes > 0 && !stops.borrow().iter().any(|(s, _)| s == "Writing")
            }
            _ => true,
        };
        if once {
            let name = format!("{step:?}").split('(').next().unwrap().to_string();
            let to = b
                .dir
                .path()
                .join(format!("stopped-{}", stops.borrow().len()));
            stopped_here(&b, &to);
            stops.borrow_mut().push((name, to));
        }
        Ok(())
    });
    let stops = stops.into_inner();
    let names: Vec<&str> = stops.iter().map(|(name, _)| name.as_str()).collect();
    for step in [
        "Begun",
        "Writing",
        "FilesRead",
        "DatabaseCopied",
        "FilesComplete",
        "Written",
        "Checked",
        "Renamed",
    ] {
        assert!(names.contains(&step), "{step} was passed: {names:?}");
    }
    for (step, dir) in &stops {
        let there = Building {
            hub: hub_on(&dir.join("loca.db")),
            db: dir.join("loca.db"),
            dir: tempfile::tempdir().unwrap(),
        };
        let list = there.hub.backups().unwrap();
        assert!(list.running_since.is_none(), "{step}: nothing runs");
        assert!(
            there.files().iter().all(|name| name.ends_with(".zip")),
            "{step}: no part is left: {:?}",
            there.files()
        );
        assert!(list.backups.iter().any(|k| k.id == good && !k.missing));
        assert_eq!(
            messages_in(&there.db),
            2,
            "{step}: the Building is as it was"
        );
        let last = list.last.clone().unwrap();
        if step == "Renamed" {
            // It was whole and checked: it counts, and the night is done.
            assert_eq!(last.state, BackupState::Done, "{step}");
            assert_eq!(list.backups.len(), 2);
            assert!(there.due().is_none());
            continue;
        }
        assert_eq!(last.state, BackupState::Failed, "{step}");
        assert!(last.reason.unwrap().contains("server stopped"), "{step}");
        assert_eq!(list.backups.len(), 1, "{step}");
        // The start's own clock is the real one; the try ended "later" than
        // the test's now, which reads as a clock set back: tried at once.
        let again = there.due().expect("tried again");
        there.take(&again);
        assert_eq!(there.hub.backups().unwrap().backups.len(), 2, "{step}");
        assert!(there.notices().is_empty(), "{step}: nobody is told");
    }
}

#[test]
fn a_backup_that_stops_the_server_each_time_is_tried_three_times_and_told_once() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), None);
    for tries in 1..=3 {
        at(DAY0 + DAY + 4 * HOUR + tries * 2 * HOUR);
        let _job = b.due().expect("due");
        assert!(b.notices().is_empty());
        // The server dies here; the next start finds the row running.
        b.hub.repair_backups();
    }
    let told = b.notices();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("server stopped"), "{}", told[0]);
    at(DAY0 + DAY + 20 * HOUR);
    assert!(b.due().is_none(), "not again this night");
    at(DAY0 + 2 * DAY + 4 * HOUR);
    assert!(b.due().is_some(), "the next night is its own");
}

#[test]
fn two_backups_asked_for_at_once_are_one() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), None);
    let begun: Vec<_> = std::thread::scope(|scope| {
        let asked: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| b.hub.begin_backup(BackupKind::Hand, None, Some("Ada"))))
            .collect();
        asked.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let jobs: Vec<&BackupJob> = begun.iter().filter_map(|r| r.as_ref().ok()).collect();
    assert_eq!(jobs.len(), 1, "one begins");
    assert!(begun
        .iter()
        .filter_map(|r| r.as_ref().err())
        .all(|e| *e == BackupError::AlreadyRunning));
    // The night comes while it runs: it waits, and is not a failed try.
    at(DAY0 + DAY + 4 * HOUR);
    assert!(matches!(
        b.hub.begin_due_backup(),
        Err(BackupError::AlreadyRunning)
    ));
    assert!(b.hub.backups().unwrap().running_since.is_some());
    b.take(jobs[0]);
    assert_eq!(b.hub.backups().unwrap().backups.len(), 1);
    b.take(&b.due().expect("the night follows"));
    assert_eq!(b.hub.backups().unwrap().backups.len(), 2);
}

#[test]
fn it_is_off_until_turned_on_and_a_time_already_past_is_tomorrows() {
    let _clock = clock();
    let b = building();
    let list = b.hub.backups().unwrap();
    assert!(!list.on && list.minute.is_none() && list.next_at.is_none());
    assert_eq!((list.keep, list.keep_max), (14, 90));
    at(DAY0 + 5 * DAY);
    assert!(b.due().is_none(), "off");
    // Turned on at 10:00 for 04:00.
    at(DAY0 + 10 * HOUR);
    b.change(Some(true), Some(FOUR), None);
    assert!(
        b.due().is_none(),
        "four o'clock is past: not a missed night"
    );
    assert_eq!(
        b.hub.backups().unwrap().next_at,
        Some(DAY0 + DAY + 4 * HOUR)
    );
    at(DAY0 + DAY + 4 * HOUR - 1);
    assert!(b.due().is_none());
    at(DAY0 + DAY + 4 * HOUR);
    assert!(b.due().is_some());
    for (minute, keep) in [(Some(1440), None), (None, Some(0)), (None, Some(91))] {
        let change = BackupChange {
            on: None,
            minute,
            keep,
        };
        assert!(b.hub.change_backups(change, None).is_err());
    }
}

#[test]
fn a_server_off_at_the_set_time_takes_it_once_after_it_starts() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), None);
    // Off for three nights; on again on the fourth day's evening.
    at(DAY0 + 4 * DAY + 18 * HOUR);
    let again = Building {
        hub: hub_on(&b.db),
        db: b.db.clone(),
        dir: tempfile::tempdir().unwrap(),
    };
    again.take(&again.due().expect("the missed night"));
    assert!(again.due().is_none(), "once, not one for each night missed");
    assert_eq!(again.hub.backups().unwrap().backups.len(), 1);
    assert_eq!(
        again.hub.backups().unwrap().next_at,
        Some(DAY0 + 5 * DAY + 4 * HOUR)
    );
}

#[test]
fn a_clock_that_moves_takes_no_night_twice_and_stops_none() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(1));
    at(DAY0 + DAY + 4 * HOUR);
    b.take(&b.due().unwrap());
    // Back an hour: four o'clock comes a second time.
    at(DAY0 + DAY + 3 * HOUR);
    assert!(b.due().is_none());
    at(DAY0 + DAY + 4 * HOUR);
    assert!(b.due().is_none(), "this night has its backup");
    // Far ahead by mistake, and one is taken there; then set right.
    at(DAY0 + 4000 * DAY);
    b.take(&b.due().unwrap());
    let ahead = b.newest();
    at(DAY0 + 2 * DAY);
    assert!(b.due().is_none());
    at(DAY0 + 2 * DAY + 4 * HOUR);
    b.take(&b.due().expect("the real nights go on"));
    let list = b.hub.backups().unwrap();
    assert_eq!(list.backups.len(), 1);
    assert_ne!(
        list.backups[0].id, ahead,
        "the one just taken stays; what the wrong clock dated later goes"
    );
    // Turned on while the clock was ahead.
    at(DAY0 + 4000 * DAY);
    b.change(Some(false), None, None);
    b.change(Some(true), None, None);
    at(DAY0 + 3 * DAY);
    assert!(b.due().is_none());
    at(DAY0 + 3 * DAY + 4 * HOUR);
    let job = b.due().expect("from now on, not in eleven years");
    // It fails, and the clock goes back behind that.
    b.fail(&job);
    at(DAY0 + 3 * DAY + 4 * HOUR - 1);
    assert!(b.due().is_none());
    at(DAY0 + 3 * DAY + 5 * HOUR);
    assert!(b.due().is_some());
}

#[test]
fn a_failed_night_is_tried_twice_more_an_hour_apart_and_the_master_is_told_once() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), None);
    let night = DAY0 + DAY + 4 * HOUR;
    for tries in 0..3 {
        at(night + tries * HOUR);
        b.fail(&b.due().expect("a try"));
        let list = b.hub.backups().unwrap();
        let last = list.last.unwrap();
        assert!(last.reason.unwrap().contains("filled up"));
        if tries < 2 {
            assert_eq!(last.again_at, Some(night + (tries + 1) * HOUR));
            assert_eq!(list.next_at, last.again_at);
            assert!(b.notices().is_empty(), "not before the last try");
            at(night + (tries + 1) * HOUR - 1);
            assert!(b.due().is_none(), "an hour apart");
        } else {
            assert_eq!(last.again_at, None);
            assert_eq!(list.next_at, Some(night + DAY));
        }
    }
    at(night + 10 * HOUR);
    assert!(b.due().is_none(), "three in all");
    let told = b.notices();
    assert_eq!(told.len(), 1);
    assert!(
        told[0].contains("filled up") && told[0].contains("Building → Settings → Data"),
        "{}",
        told[0]
    );
    let receivers: Vec<String> = {
        let c = b.sql();
        let mut st = c
            .prepare(
                "SELECT p.building_role FROM notification_receipts r
                   JOIN principals p ON p.id = r.principal_id
                   JOIN notifications n ON n.id = r.notification_id
                  WHERE n.title = 'The nightly backup failed'",
            )
            .unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(receivers, ["master"], "the Master alone");
    // A second night that fails once and is then taken tells nobody.
    at(night + DAY);
    b.fail(&b.due().unwrap());
    at(night + DAY + HOUR);
    b.take(&b.due().unwrap());
    assert_eq!(b.notices().len(), 1);
    assert_eq!(b.last_reason(), None);
}

#[test]
fn only_a_good_new_night_removes_older_nights_and_never_one_asked_for() {
    let _clock = clock();
    let b = building();
    let asked = b.by_hand();
    b.change(Some(true), Some(FOUR), Some(3));
    let mut nights = Vec::new();
    let mut day = 0;
    let mut night = |good: bool| {
        day += 1;
        at(DAY0 + day * DAY + 4 * HOUR);
        let job = b.due().unwrap();
        if good {
            b.take(&job);
            nights.push(b.newest());
        } else {
            b.fail(&job);
        }
        let ids: Vec<String> = b
            .hub
            .backups()
            .unwrap()
            .backups
            .into_iter()
            .map(|k| k.id)
            .collect();
        (nights.clone(), ids)
    };
    for _ in 0..3 {
        night(true);
    }
    let (nights, ids) = night(true);
    assert_eq!(
        ids,
        [&nights[3], &nights[2], &nights[1], &asked].map(String::clone),
        "three nights and the one asked for"
    );
    assert_eq!(b.files().len(), 4, "file and entry go together");
    // A night that fails: nothing of the number goes.
    let (_, ids) = night(false);
    assert_eq!(ids.len(), 4);
    // A night whose file was lost does not count as kept.
    let newest = PathBuf::from(&b.hub.backups().unwrap().backups[0].path);
    std::fs::remove_file(&newest).unwrap();
    assert!(b.hub.backups().unwrap().backups[0].missing, "and is said");
    b.change(None, None, Some(2));
    let (nights, ids) = night(true);
    assert_eq!(
        ids,
        [&nights[4], &nights[3], &nights[2], &asked].map(String::clone),
        "two real ones beside the lost one"
    );
}

#[test]
fn a_deleted_backup_is_gone_and_its_night_is_not_taken_again() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), None);
    at(DAY0 + DAY + 4 * HOUR);
    b.take(&b.due().unwrap());
    let id = b.newest();
    b.hub.delete_backup(&id).unwrap();
    assert_eq!(b.files(), Vec::<String>::new());
    assert!(b.hub.backups().unwrap().backups.is_empty());
    assert_eq!(b.hub.delete_backup(&id), Err(BackupError::NoSuchBackup));
    at(DAY0 + DAY + 5 * HOUR);
    assert!(b.due().is_none(), "the Master deleted it: not due again");
    // The one that runs is nobody's to delete.
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    let c = b.sql();
    let running: String = c
        .query_row(
            "SELECT id FROM building_backups WHERE state = 'running'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        b.hub.delete_backup(&running),
        Err(BackupError::NoSuchBackup)
    );
    b.take(&job);
}

#[test]
fn an_older_database_beside_newer_backups_lists_them_again_and_removes_none() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(2));
    let older = b.dir.path().join("older.db");
    b.by_hand();
    b.sql()
        .execute("VACUUM INTO ?1", [older.to_str().unwrap()])
        .unwrap();
    at(DAY0 + DAY + 4 * HOUR);
    b.take(&b.due().unwrap());
    let nightly = b.newest();
    std::fs::write(b.folder().join("README.txt"), b"an operator's note").unwrap();
    let files = b.files();
    let Building { hub, db, dir } = b;
    drop(hub);
    // The database of before that night is put back.
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{end}", db.display()));
    }
    std::fs::copy(&older, &db).unwrap();
    let again = Building {
        hub: hub_on(&db),
        db,
        dir,
    };
    assert_eq!(again.files(), files, "every file is still there");
    let list = again.hub.backups().unwrap();
    assert_eq!(list.backups.len(), 2);
    assert_eq!(list.backups[0].id, nightly, "the newest first");
    assert_eq!(list.backups[0].kind, BackupKind::Nightly);
    assert_eq!(list.backups[0].at, DAY0 + DAY + 4 * HOUR);
    assert_eq!(
        list.backups[0].bytes,
        std::fs::metadata(&list.backups[0].path).unwrap().len()
    );
}

#[cfg(unix)]
#[test]
fn a_folder_or_a_file_that_is_a_link_is_never_followed() {
    use std::os::unix::fs::symlink;
    let _clock = clock();
    let b = building();
    let elsewhere = b.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, b.folder()).unwrap();
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    b.take(&job);
    let reason = b.last_reason().unwrap();
    assert!(reason.contains("not a folder"), "{reason}");
    assert_eq!(
        files_in(&elsewhere),
        Vec::<String>::new(),
        "nothing went there"
    );
    let zip = crate::kept_zips::file_name("loca-nightly", DAY0, "00aa00aa00aa00aa");
    std::fs::write(elsewhere.join(format!("{zip}.part")), b"theirs").unwrap();
    std::fs::write(elsewhere.join(&zip), b"theirs").unwrap();
    b.hub.repair_backups();
    assert_eq!(
        files_in(&elsewhere).len(),
        2,
        "a start removes nothing there"
    );
    assert!(
        b.hub.backups().unwrap().backups.is_empty(),
        "and lists nothing"
    );

    std::fs::remove_file(b.folder()).unwrap();
    let id = b.by_hand();
    let path = newest_zip(&b);
    let outside = b.dir.path().join("outside.zip");
    std::fs::rename(&path, &outside).unwrap();
    symlink(&outside, &path).unwrap();
    assert!(b.hub.backups().unwrap().backups[0].missing);
    b.hub.delete_backup(&id).unwrap();
    assert!(outside.exists(), "the link went, not what it points to");

    // The copies of deleted locas behind a link are left out, not read.
    let theirs = b.dir.path().join("theirs");
    std::fs::create_dir(&theirs).unwrap();
    let name = crate::kept_zips::file_name("old-project", DAY0, "00bb00bb00bb00bb");
    std::fs::write(theirs.join(&name), b"theirs").unwrap();
    symlink(&theirs, b.hub.store.deleted_copies_dir().unwrap()).unwrap();
    b.sql()
        .execute(
            "INSERT INTO deleted_loca_copies VALUES ('c1', 'old-project', 'Old', ?1, 6, 'Ada', 1, 2)",
            [&name],
        )
        .unwrap();
    b.by_hand();
    let inside = entries(&newest_zip(&b));
    assert!(
        !inside.iter().any(|n| n.starts_with("deleted-locas")),
        "{inside:?}"
    );
}

#[test]
fn a_zip_that_reads_back_changed_is_not_kept() {
    let _clock = clock();
    let b = building();
    let good = b.by_hand();
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    b.take_with(&job, |step| {
        if step == Step::Written {
            // The disk gives back one byte other than it was given.
            let part = b.folder().join(
                b.files()
                    .into_iter()
                    .find(|name| name.ends_with(".zip.part"))
                    .unwrap(),
            );
            let mut bytes = std::fs::read(&part).unwrap();
            let shared = b"a file of the launch";
            let at = bytes.windows(shared.len()).position(|w| w == shared);
            bytes[at.expect("a stored file")] ^= 1;
            std::fs::write(&part, bytes).unwrap();
        }
        Ok(())
    });
    let reason = b.last_reason().unwrap();
    assert!(reason.contains("did not pass its check"), "{reason}");
    assert_eq!(b.files().len(), 1);
    assert_eq!(b.hub.backups().unwrap().backups[0].id, good);
}

#[test]
fn a_backup_that_breaks_off_ends_as_failed_and_the_next_one_goes() {
    let _clock = clock();
    let b = building();
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    b.take_with(&job, |step| match step {
        Step::FilesComplete => panic!("a fault in the code"),
        _ => Ok(()),
    });
    let list = b.hub.backups().unwrap();
    assert!(list.running_since.is_none());
    assert_eq!(list.last.unwrap().state, BackupState::Failed);
    // What it left goes at the next start, if not before.
    b.hub.repair_backups();
    assert_eq!(b.files(), Vec::<String>::new());
    b.by_hand();
}

#[test]
fn a_server_without_a_database_has_nothing_to_back_up() {
    let _clock = clock();
    let hub = hub_of(Store::open(None).unwrap());
    let list = hub.backups().unwrap();
    assert!(!list.kept_on_disk && list.backups.is_empty());
    assert_eq!(
        hub.back_up_now("Ada").unwrap_err(),
        BackupError::NothingToBackUp
    );
    let on = BackupChange {
        on: Some(true),
        ..Default::default()
    };
    assert_eq!(
        hub.change_backups(on, None).unwrap_err(),
        BackupError::NothingToBackUp
    );
}

/// The answer as the page gets it.
fn answer(b: &Building) -> serde_json::Value {
    serde_json::to_value(b.hub.backups().unwrap()).unwrap()
}

/// The ids listed, the newest first.
fn listed(b: &Building) -> Vec<String> {
    let list = b.hub.backups().unwrap().backups;
    list.into_iter().map(|k| k.id).collect()
}

/// One night's backup, taken at its time `day` days after the start.
fn night(b: &Building, day: u64) -> String {
    at(DAY0 + day * DAY + 4 * HOUR);
    b.take(&b.due().expect("the night is due"));
    b.newest()
}

/// The same files under a server started again.
fn started_again(b: Building) -> Building {
    let Building { hub, db, dir } = b;
    drop(hub);
    Building {
        hub: hub_on(&db),
        db,
        dir,
    }
}

#[test]
fn fewer_nights_make_room_for_the_next_one_and_take_none_when_the_number_is_changed() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(14));
    let nights: Vec<String> = (1..=3).map(|day| night(&b, day)).collect();
    at(DAY0 + 3 * DAY + 10 * HOUR);
    b.change(None, None, Some(1));
    assert_eq!(b.files().len(), 3, "typing a number deletes nothing");
    // The disk has room for a backup only once the older nights are gone.
    at(DAY0 + 4 * DAY + 4 * HOUR);
    let job = b.due().expect("the next night");
    let free = |dir: &Path| Some(if files_in(dir).len() > 1 { 1 } else { ROOMY });
    b.hub.run_backup(
        &job,
        &Watch {
            step: &|_| Ok(()),
            free: &free,
        },
    );
    let last = b.hub.backups().unwrap().last.unwrap();
    assert_eq!(last.state, BackupState::Done, "{last:?}");
    let left = listed(&b);
    assert_eq!(left.len(), 1, "then the new one is the newest: {left:?}");
    // One that fails after the older ones went leaves the newest good one.
    b.change(None, None, Some(2));
    let newest = night(&b, 5);
    b.change(None, None, Some(1));
    at(DAY0 + 6 * DAY + 4 * HOUR);
    b.fail(&b.due().unwrap());
    assert_eq!(listed(&b), [newest], "never less than the number");
    assert!(!nights.is_empty());
}

#[test]
fn a_disk_too_full_says_what_helps_and_what_will_go() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(14));
    for day in 1..=3 {
        night(&b, day);
    }
    let full = || {
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.hub.run_backup(
            &job,
            &Watch {
                step: &|_| Ok(()),
                free: &|_| Some(1),
            },
        );
        b.last_reason().unwrap()
    };
    let reason = full();
    assert!(
        reason.contains("Delete a backup in the list, or make room on the server")
            && !reason.contains("fewer nights"),
        "{reason}"
    );
    assert_eq!(answer(&b)["beyond"], 0);
    b.change(None, None, Some(1));
    assert_eq!(answer(&b)["beyond"], 2, "two wait for the next night");
    full();
    assert_eq!(b.files().len(), 3, "a backup by hand removes none of them");
    b.change(Some(false), None, None);
    assert_eq!(answer(&b)["beyond"], 0, "no next night, so none will go");
}

#[test]
fn a_zip_put_back_by_hand_takes_its_place_by_its_time_and_makes_no_night_go() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(3));
    let nights: Vec<String> = (1..=3).map(|day| night(&b, day)).collect();
    let path = newest_zip(&b);
    let taken_last = b.hub.backups().unwrap().last.unwrap().at;
    // One of last year, whole; a few bytes under yesterday's name; and one a
    // clock set ahead once named.
    let put = |at: u64, id: &str, bytes: Option<&[u8]>| {
        let to = b
            .folder()
            .join(crate::kept_zips::file_name("loca-nightly", at, id));
        match bytes {
            Some(bytes) => std::fs::write(to, bytes).map(|()| 0).unwrap(),
            None => std::fs::copy(&path, to).unwrap(),
        };
    };
    put(DAY0 - 300 * DAY, "00aa00aa00aa00aa", None);
    put(
        DAY0 + 3 * DAY + 5 * HOUR,
        "00bb00bb00bb00bb",
        Some(b"not a zip at all"),
    );
    put(DAY0 + 900 * DAY, "00cc00cc00cc00cc", None);
    at(DAY0 + 3 * DAY + 10 * HOUR);
    let b = started_again(b);
    let list = answer(&b);
    assert_eq!(
        list["last"]["at"], taken_last,
        "the last backup is the last one taken: {}",
        list["last"]
    );
    assert_eq!(
        listed(&b),
        [
            "00bb00bb00bb00bb",
            &nights[2],
            &nights[1],
            &nights[0],
            "00aa00aa00aa00aa",
            "00cc00cc00cc00cc"
        ],
        "in the order of their times, one of the future last"
    );
    for entry in list["backups"].as_array().unwrap() {
        let found = entry["id"].as_str().unwrap().starts_with("00");
        assert_eq!(entry["found"], found, "{entry}");
    }
    let fourth = night(&b, 4);
    let left = listed(&b);
    assert_eq!(
        left,
        [
            &fourth,
            "00bb00bb00bb00bb",
            &nights[2],
            &nights[1],
            "00aa00aa00aa00aa",
            "00cc00cc00cc00cc"
        ],
        "three nights taken here, and nothing found took the place of one"
    );
}

#[test]
fn a_time_moved_while_the_night_is_taken_takes_no_second_one() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), None);
    at(DAY0 + DAY + 4 * HOUR);
    let job = b.due().unwrap();
    // Ten past four, and the Master moves it to five past.
    at(DAY0 + DAY + 4 * HOUR + 10 * 60_000);
    b.change(None, Some(FOUR + 5), None);
    b.take(&job);
    at(DAY0 + DAY + 4 * HOUR + 11 * 60_000);
    assert!(b.due().is_none(), "this night has its backup");
    assert_eq!(
        b.hub.backups().unwrap().next_at,
        Some(DAY0 + 2 * DAY + 4 * HOUR + 5 * 60_000)
    );
}

/// The file `name` sent by `who` in a message of `room`, as a loca keeps it.
fn sent(b: &Building, room: &str, who: &str, name: &str, bytes: &[u8]) -> String {
    let sha = b.share(bytes);
    let c = b.sql();
    c.execute(
        "INSERT INTO messages (room, sender, sender_type, text, ts) VALUES (?1, ?2, 'user', 'x', ?3)",
        rusqlite::params![room, who, (DAY0 + 9 * HOUR) as i64],
    )
    .unwrap();
    c.execute(
        "INSERT INTO attachment_refs (room, message_id, sha, name, mime, size, created_at)
         VALUES (?1, ?2, ?3, ?4, 'text/plain', ?5, ?6)",
        rusqlite::params![
            room,
            c.last_insert_rowid(),
            sha,
            name,
            bytes.len() as i64,
            (DAY0 + 9 * HOUR) as i64
        ],
    )
    .unwrap();
    sha
}

#[test]
fn a_lost_file_is_told_by_its_name_its_loca_who_sent_it_and_what_repairs_it() {
    let _clock = clock();
    let b = building();
    let master = b.hub.resolve_authority(Some("backups-fixture-root"), None);
    let titled = super::super::IdentityEdit {
        title: Some("Design review".into()),
        ..Default::default()
    };
    b.hub
        .create_loca_with("design-review", &master, None, None, &titled)
        .unwrap();
    let sha = sent(&b, "design-review", "ada", "plan.pdf", b"the plan");
    let path = b.blob(&sha);
    std::fs::remove_file(&path).unwrap();
    let fail = || {
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.take(&job);
        b.last_reason().unwrap()
    };
    let reason = fail();
    for part in [
        "\"plan.pdf\"",
        "\"Design review\" (#design-review)",
        "sent by ada on 2024-10-04 09:00 UTC",
        "is missing",
        "Send the same file there again",
        "or delete the loca",
        &sha,
    ] {
        assert!(reason.contains(part), "no {part}: {reason}");
    }
    // What the sentence says repairs it.
    assert_eq!(
        b.hub
            .store
            .attachment_files()
            .unwrap()
            .turn()
            .put(b"the plan")
            .unwrap(),
        sha
    );
    b.by_hand();
    std::fs::write(&path, b"changed").unwrap();
    assert!(fail().contains("is damaged"));
    b.share(b"the plan");
    b.by_hand();
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_a_fault_of_reading_and_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let _clock = clock();
    let b = building();
    let sha = sent(&b, "product-team", "ada", "plan.pdf", b"the plan");
    let path = b.blob(&sha);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        return; // root reads everything
    }
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    b.take(&job);
    let reason = b.last_reason().unwrap();
    assert!(
        reason.contains("cannot be read") && reason.contains("plan.pdf"),
        "{reason}"
    );
    assert!(!reason.contains("written"), "{reason}");
}

#[test]
fn a_found_zip_survives_every_good_night_and_a_smaller_number_until_it_is_deleted() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(3));
    night(&b, 1);
    let path = newest_zip(&b);
    let found = ["00aa00aa00aa00aa", "00bb00bb00bb00bb", "00cc00cc00cc00cc"];
    for (id, at) in found
        .iter()
        .zip([DAY0 - 300 * DAY, DAY0 + DAY, DAY0 + 900 * DAY])
    {
        let name = crate::kept_zips::file_name("loca-nightly", at, id);
        std::fs::copy(&path, b.folder().join(name)).unwrap();
    }
    let b = started_again(b);
    let still = |b: &Building| {
        let there = listed(b);
        found
            .iter()
            .filter(|id| there.contains(&id.to_string()))
            .count()
    };
    for day in 2..=6 {
        night(&b, day);
        b.hub.sweep_tick();
        assert_eq!(still(&b), 3, "after night {day}: {:?}", b.files());
    }
    b.change(None, None, Some(1));
    let last = night(&b, 7);
    assert_eq!(still(&b), 3, "with a smaller number: {:?}", b.files());
    assert_eq!(listed(&b).len(), 4, "and one night of the server's own");
    assert!(listed(&b).contains(&last));
    assert_eq!(answer(&b)["beyond"], 0);
    for id in found {
        b.hub.delete_backup(id).unwrap();
    }
    assert_eq!(listed(&b), [last]);
    assert_eq!(b.files().len(), 1);
}

#[test]
fn a_night_whose_file_changed_its_size_since_is_not_one_of_those_kept() {
    let _clock = clock();
    let b = building();
    b.change(Some(true), Some(FOUR), Some(2));
    let whole = night(&b, 1);
    night(&b, 2);
    std::fs::OpenOptions::new()
        .write(true)
        .open(newest_zip(&b))
        .unwrap()
        .set_len(100)
        .unwrap();
    b.change(None, None, Some(1));
    at(DAY0 + 3 * DAY + 4 * HOUR);
    b.fail(&b.due().unwrap());
    assert!(
        listed(&b).contains(&whole),
        "the only whole one went before a night that failed: {:?}",
        b.files()
    );
    // The next good one is whole: then both older ones go.
    let newest = night(&b, 4);
    assert_eq!(listed(&b), [newest]);
}

/// `work` on a thread of its own, and a red test instead of a hung one.
fn within_a_minute(work: impl FnOnce() + Send + 'static) {
    let (done, ended) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        work();
        done.send(()).unwrap();
    });
    match ended.recv_timeout(std::time::Duration::from_secs(60)) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("it hangs"),
        _ => worker.join().unwrap(),
    }
}

#[test]
fn sweeps_that_come_while_a_backup_still_runs_go_on() {
    let _clock = clock();
    let b = building();
    b.share(&vec![7; 8 * 1024 * 1024]);
    b.change(Some(true), Some(FOUR), None);
    night(&b, 1);
    let name = crate::kept_zips::file_name("loca-nightly", DAY0, "00aa00aa00aa00aa");
    std::fs::copy(newest_zip(&b), b.folder().join(name)).unwrap();
    let b = started_again(b);
    // The next night is due, and the Master's own backup is in its way.
    at(DAY0 + 2 * DAY + 4 * HOUR);
    within_a_minute(move || {
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.take_with(&job, |step| {
            if step == Step::DatabaseCopied {
                for _ in 0..5 {
                    b.hub.sweep_tick();
                }
            }
            Ok(())
        });
        drop(job);
        let list = b.hub.backups().unwrap();
        assert!(list.running_since.is_none());
        assert_eq!(list.last.unwrap().state, BackupState::Done);
        b.take(&b.due().expect("then the night"));
    });
}

#[test]
fn the_sweep_settles_a_stopped_backup_and_leaves_a_running_one_alone() {
    let _clock = clock();
    let b = building();
    let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
    b.hub.sweep_tick();
    assert!(
        b.hub.backups().unwrap().running_since.is_some(),
        "it runs in this server"
    );
    // The server dies, and the start finds a database that takes no write.
    drop(job);
    b.sql()
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE ON building_backups
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
        )
        .unwrap();
    b.hub.repair_backups();
    b.hub.sweep_tick();
    assert!(b.hub.backups().unwrap().running_since.is_some());
    b.sql().execute_batch("DROP TRIGGER full").unwrap();
    b.hub.sweep_tick();
    let list = b.hub.backups().unwrap();
    assert!(list.running_since.is_none());
    assert!(list
        .last
        .unwrap()
        .reason
        .unwrap()
        .contains("server stopped"));
    b.by_hand();
}

#[test]
fn a_lost_file_in_two_locas_a_picture_and_a_private_one_are_each_told_as_they_may_be() {
    let _clock = clock();
    let b = building();
    let master = b.hub.resolve_authority(Some("backups-fixture-root"), None);
    for room in ["design-review", "product-team"] {
        b.hub.create_loca(room, &master, None).unwrap();
    }
    let reason = |sha: &str| {
        let path = b.blob(sha);
        let kept = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let job = b.hub.begin_backup(BackupKind::Hand, None, None).unwrap();
        b.take(&job);
        std::fs::write(&path, kept).unwrap();
        b.last_reason().unwrap()
    };
    // In two locas, and in a private conversation that is not mentioned.
    let two = sent(&b, "product-team", "ada", "plan.pdf", b"the plan");
    sent(&b, "design-review", "berk", "plan-2.pdf", b"the plan");
    let birebir = format!("{}{}", Hub::DM_PREFIX, "0".repeat(32));
    sent(&b, &birebir, "cem", "secret.pdf", b"the plan");
    let said = reason(&two);
    assert!(
        said.contains("\"plan-2.pdf\" in the loca #design-review, sent by berk"),
        "{said}"
    );
    assert!(said.contains("It is in #product-team too."), "{said}");
    assert!(said.contains("or delete those locas"), "{said}");
    assert!(
        !said.contains("cem") && !said.contains("secret") && !said.contains("private"),
        "{said}"
    );
    assert!(!said.contains(&birebir), "{said}");
    // Care is never deleted, so that is not offered.
    let care = sent(&b, "iye", "ada", "note.txt", b"a note");
    assert!(!reason(&care).contains("delete"));
    // A private one alone.
    let private = sent(&b, &birebir, "cem", "letter.pdf", b"a letter");
    let said = reason(&private);
    assert!(
        said.contains("A file in a private conversation, sent on 2024-10-04 UTC,"),
        "{said}"
    );
    assert!(
        said.contains(&private) && !said.contains("cem") && !said.contains("letter"),
        "{said}"
    );
    // A person's picture.
    let picture = b.share(b"a face");
    b.sql()
        .execute("UPDATE principals SET picture = ?1", [&picture])
        .unwrap();
    assert!(reason(&picture).contains("The profile picture of "));
}
