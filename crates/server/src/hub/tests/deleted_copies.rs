//! The copy the server keeps of a deleted loca, on the hub's test clock: the
//! zip is on disk before the records go, a copy that cannot be written stops
//! the delete, a failed delete leaves no copy behind, a copy ends after its
//! keep time (or later when the Master keeps it, or at once when the Master
//! deletes it), the Master alone is told where it is, and start-up removes
//! what a crash left. A loca changed while its copy is written is not
//! deleted, nor one already deleted; each database has its own folder; a
//! folder that is a link is never followed.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{MessageKind, PostMessage, RoomSettings, SenderType};

use super::super::loca_removal::copies::{notice_text, parse_keep_days, KEEP_DAYS_DEFAULT};
use super::super::{Hub, HubConfig, LocaRemovalError};
use super::{test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::Store;

const ROOT: &str = "copies-fixture-root";
const T0: u64 = 1_800_000_000_000;
const DAY: u64 = 24 * 60 * 60 * 1000;
const ROOM: &str = "product-team";

struct Building {
    hub: Hub,
    db: PathBuf,
    _dir: tempfile::TempDir,
}

impl Building {
    fn copies(&self) -> PathBuf {
        self.hub
            .store
            .deleted_copies_dir()
            .expect("a folder for copies")
    }

    fn count(&self, sql: &str) -> i64 {
        let conn = rusqlite::Connection::open(&self.db).unwrap();
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = match std::fs::read_dir(self.copies()) {
            Ok(entries) => entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        };
        names.sort();
        names
    }
}

fn hub_on(db: &Path) -> Hub {
    let mut hub = Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        Arc::new(Store::open(db.to_str()).unwrap()),
        RoomSettings::default(),
        1,
    );
    hub.now_ms = test_now_ms;
    hub
}

fn at(ms: u64) {
    TEST_NOW.store(T0 + ms, Ordering::Relaxed);
}

/// A Building with one closed loca that said something.
fn building() -> Building {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("loca.db");
    let hub = closed_loca_on(&db);
    Building { hub, db, _dir: dir }
}

fn closed_loca_on(db: &Path) -> Hub {
    at(0);
    let hub = hub_on(db);
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.create_loca(ROOM, &master, None).expect("loca");
    say(&hub, "the launch plan");
    close(&hub);
    hub
}

fn say(hub: &Hub, text: &str) {
    hub.post(
        ROOM,
        PostMessage {
            kind: MessageKind::Say,
            sender: "ada".into(),
            sender_type: SenderType::User,
            target: None,
            text: text.into(),
            reply_to: None,
            op_id: None,
            attachments: Vec::new(),
            voice: false,
            more: false,
            meeting: protocol::MeetingClaim::None,
            server: Default::default(),
        },
        true,
        &"ada".into(),
        None,
    )
    .expect("said");
}

fn close(hub: &Hub) {
    archive(hub, true);
}

fn archive(hub: &Hub, on: bool) {
    hub.set_settings(
        ROOM,
        None,
        None,
        None,
        Some(on),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("closed");
}

const MESSAGES: &str = "SELECT COUNT(*) FROM messages WHERE room = 'product-team'";
const COPIES: &str = "SELECT COUNT(*) FROM deleted_loca_copies";

#[test]
fn the_copy_is_on_disk_with_the_records_in_it_and_its_row_beside_the_delete() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b
        .hub
        .delete_loca(ROOM, Some("Master"))
        .expect("deleted")
        .expect("a copy is kept");
    assert_eq!(b.count(MESSAGES), 0, "the records are gone");
    assert_eq!(b.count(COPIES), 1);
    assert_eq!(copy.loca, ROOM);
    assert_eq!(
        copy.title, ROOM,
        "no title: the name people saw is the address"
    );
    assert_eq!(copy.deleted_by, "Master");
    assert_eq!(copy.expires_at, T0 + KEEP_DAYS_DEFAULT * DAY);
    assert_eq!(copy.days_left, KEEP_DAYS_DEFAULT);
    let path = PathBuf::from(&copy.path);
    assert_eq!(path.parent().unwrap(), b.copies());
    assert_eq!(b.files(), [path.file_name().unwrap().to_string_lossy()]);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), copy.bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "only the server's user reads the file");
        assert_eq!(mode(&b.copies()), 0o700, "nor lists the folder");
    }
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut transcript = String::new();
    zip.by_name("transcript.txt")
        .unwrap()
        .read_to_string(&mut transcript)
        .unwrap();
    assert!(transcript.contains("ada: the launch plan"), "{transcript}");
    let names: Vec<String> = zip
        .file_names()
        .map(|name| name.expect("an entry name").into_owned())
        .collect();
    assert!(
        !names
            .iter()
            .any(|n| n.contains("invites") || n.contains("vault")),
        "{names:?}"
    );
}

#[test]
fn a_copy_that_cannot_be_written_deletes_nothing_and_says_why() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    // A file where the folder should be: no copy can be written there.
    std::fs::write(b.copies(), b"not a folder").unwrap();
    let refused = b.hub.delete_loca(ROOM, Some("Master")).unwrap_err();
    assert!(matches!(refused, LocaRemovalError::CopyNotWritten(_)));
    assert!(
        refused.message().contains("nothing was deleted"),
        "{}",
        refused.message()
    );
    assert_eq!(b.count(MESSAGES), 1, "the records are all still there");
    assert_eq!(b.count(COPIES), 0);
    assert!(!b.hub.is_deleted(ROOM), "the loca is not sealed either");
}

#[test]
fn a_delete_that_fails_in_the_database_leaves_no_copy_behind() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    rusqlite::Connection::open(&b.db)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE DELETE ON messages \
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
    let refused = b.hub.delete_loca(ROOM, Some("Master")).unwrap_err();
    assert_eq!(refused, LocaRemovalError::Storage);
    assert_eq!(b.count(MESSAGES), 1);
    assert_eq!(b.count(COPIES), 0);
    assert_eq!(
        b.files(),
        Vec::<String>::new(),
        "the zip written for it went"
    );
}

#[test]
fn keep_no_copy_writes_nothing_and_tells_nobody() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let before = b.count("SELECT COUNT(*) FROM notifications");
    assert!(b.hub.delete_loca(ROOM, None).expect("deleted").is_none());
    assert_eq!(b.count(MESSAGES), 0);
    assert_eq!(b.count(COPIES), 0);
    assert_eq!(b.files(), Vec::<String>::new());
    assert_eq!(b.count("SELECT COUNT(*) FROM notifications"), before);
}

#[test]
fn the_master_alone_is_told_which_loca_by_whom_until_when_and_where() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    assert!(
        b.hub.store.active_master_principal().is_some(),
        "the fixture has a Master principal"
    );
    let copy = b
        .hub
        .delete_loca(ROOM, Some("Ada Master"))
        .unwrap()
        .unwrap();
    let conn = rusqlite::Connection::open(&b.db).unwrap();
    let (title, body, receivers): (String, String, i64) = conn
        .query_row(
            "SELECT n.title, n.body, (SELECT COUNT(*) FROM notification_receipts r WHERE r.notification_id = n.id) \
             FROM notifications n WHERE n.sender_principal = 'loca' ORDER BY n.id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    let to: String = conn
        .query_row(
            "SELECT p.building_role FROM notification_receipts r JOIN principals p ON p.id = r.principal_id \
             JOIN notifications n ON n.id = r.notification_id WHERE n.sender_principal = 'loca' \
             ORDER BY n.id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(receivers, 1, "one receipt");
    assert_eq!(to, "master", "and it is the Master's");
    assert_eq!(
        title,
        "Loca \"product-team\" deleted — a copy is kept until 2027-02-14"
    );
    assert!(body.starts_with("Ada Master deleted the loca \"product-team\" (#product-team) on 2027-01-15 08:00:00 UTC."), "{body}");
    assert!(
        body.contains("kept on this server until 2027-02-14 08:00:00 UTC"),
        "{body}"
    );
    assert!(
        body.contains(&format!("\n{}\n", copy.path)),
        "the full path: {body}"
    );
    assert!(
        body.contains("Building → Settings → Data → Deleted locas"),
        "{body}"
    );
    assert!(body.contains("cannot be restored"), "{body}");
}

#[test]
fn a_copy_ends_after_its_keep_time_on_the_sweep() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b.hub.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    at(30 * DAY - 1);
    b.hub.sweep_tick();
    assert_eq!(b.count(COPIES), 1, "a millisecond before its end it stays");
    assert!(Path::new(&copy.path).exists());
    at(30 * DAY);
    b.hub.sweep_tick();
    assert_eq!(b.count(COPIES), 0);
    assert!(!Path::new(&copy.path).exists(), "row and file go together");
}

#[test]
fn keep_longer_adds_the_keep_time_and_delete_now_removes_it_at_once() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b.hub.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    at(10 * DAY);
    let kept = b.hub.keep_deleted_loca_copy(&copy.id).unwrap();
    assert_eq!(
        kept.expires_at,
        T0 + 60 * DAY,
        "30 more days on what was left"
    );
    assert_eq!(kept.days_left, 50);
    at(59 * DAY);
    b.hub.sweep_tick();
    assert!(
        Path::new(&copy.path).exists(),
        "kept past the first 30 days"
    );
    b.hub.delete_deleted_loca_copy(&copy.id).unwrap();
    assert_eq!(b.count(COPIES), 0);
    assert!(!Path::new(&copy.path).exists());
    assert!(
        b.hub.delete_deleted_loca_copy(&copy.id).is_err(),
        "gone is gone"
    );
    assert!(b.hub.deleted_loca_copies().unwrap().copies.is_empty());
}

#[test]
fn start_up_removes_what_a_crash_left_and_keeps_what_a_row_names() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b.hub.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    // A crash between "zip written" and "records deleted": a zip no row
    // names. One during the write: a `.part` file.
    std::fs::write(
        b.copies()
            .join("other-20270115-080000-00aa00aa00aa00aa.zip"),
        b"PK",
    )
    .unwrap();
    std::fs::write(
        b.copies()
            .join("other-20270115-080000-00bb00bb00bb00bb.zip.part"),
        b"PK",
    )
    .unwrap();
    // A file the server did not write is never its to remove.
    std::fs::write(b.copies().join("README.txt"), b"an operator's note").unwrap();
    // A row whose file was removed by hand.
    let conn = rusqlite::Connection::open(&b.db).unwrap();
    conn.execute(
        "INSERT INTO deleted_loca_copies (id, room, title, file, bytes, deleted_by, deleted_at, expires_at) \
         VALUES ('lost', 'gone-by-hand', 'gone-by-hand', 'gone-by-hand-x.zip', 1, 'Master', ?1, ?2)",
        [T0 as i64, (T0 + 30 * DAY) as i64],
    )
    .unwrap();
    drop(conn);
    let again = hub_on(&b.db);
    let mut left = vec![
        PathBuf::from(&copy.path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        "README.txt".to_string(),
    ];
    left.sort();
    assert_eq!(
        b.files(),
        left,
        "the copy a row names and a stranger's file stay"
    );
    let list = again.deleted_loca_copies().unwrap().copies;
    assert_eq!(
        list.len(),
        2,
        "an entry whose file is gone stays, to be seen"
    );
    let lost = list.iter().find(|c| c.id == "lost").unwrap();
    assert!(lost.missing, "and says its file is missing");
    assert!(!list.iter().find(|c| c.id == copy.id).unwrap().missing);
    again.sweep_tick();
    assert_eq!(
        again.deleted_loca_copies().unwrap().copies.len(),
        2,
        "the sweep drops nothing unexpired"
    );
}

#[test]
fn the_keep_time_is_thirty_days_unless_set_and_zero_keeps_none() {
    assert_eq!(parse_keep_days(None), 30);
    assert_eq!(parse_keep_days(Some("7")), 7);
    assert_eq!(parse_keep_days(Some(" 0 ")), 0);
    assert_eq!(parse_keep_days(Some("thirty")), 30);
    assert_eq!(parse_keep_days(Some("99999")), 3650);
}

#[test]
fn a_long_title_and_path_still_fit_a_notification() {
    let copy = crate::store::loca_removal::copies::DeletedLocaCopy {
        id: "id".into(),
        room: "r".into(),
        title: "x".repeat(500),
        file: "f.zip".into(),
        bytes: 1,
        deleted_by: "Master".into(),
        deleted_at: T0,
        expires_at: T0 + DAY,
    };
    let (title, body) = notice_text(&copy, &PathBuf::from("/".to_string() + &"d/".repeat(1500)));
    assert!(title.chars().count() <= 120);
    assert!(body.chars().count() <= 2000);
}

const NOTICES: &str = "SELECT COUNT(*) FROM notifications WHERE sender_principal = 'loca' AND title LIKE 'Loca %deleted%'";

#[test]
fn a_loca_reopened_and_written_while_its_copy_is_written_is_not_deleted() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let written = b.hub.write_loca_copy(ROOM, "Master").unwrap().unwrap();
    // Inside the window: a rank reopens it and someone writes.
    archive(&b.hub, false);
    say(&b.hub, "words the copy does not hold");
    let refused = b.hub.delete_with_copy(ROOM, Some(&written));
    assert!(
        refused.is_err(),
        "the delete must not go ahead: {refused:?}"
    );
    assert_eq!(b.count(MESSAGES), 2, "both messages are still there");
    assert_eq!(b.count(COPIES), 0);
    assert_eq!(b.count(NOTICES), 0);
    assert_eq!(b.files(), Vec::<String>::new(), "the stale zip went");
}

#[test]
fn two_deletes_of_one_loca_at_once_make_one_copy_one_row_one_notice() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let first = b.hub.write_loca_copy(ROOM, "Master").unwrap().unwrap();
    let second = b.hub.write_loca_copy(ROOM, "Master").unwrap().unwrap();
    b.hub
        .delete_with_copy(ROOM, Some(&first))
        .expect("the first deletes");
    assert_eq!(
        b.hub.delete_with_copy(ROOM, Some(&second)),
        Err(LocaRemovalError::AlreadyDeleted)
    );
    assert_eq!(b.count(COPIES), 1);
    assert_eq!(b.count(NOTICES), 1);
    assert_eq!(b.files().len(), 1);
}

#[test]
fn deleting_a_deleted_loca_again_writes_nothing_and_tells_nobody() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    b.hub.delete_loca(ROOM, Some("Master")).unwrap();
    let again = b.hub.delete_loca(ROOM, Some("Master")).unwrap_err();
    assert_eq!(again, LocaRemovalError::AlreadyDeleted);
    assert_eq!(again.message(), "this loca is already deleted");
    assert_eq!(
        b.hub.delete_loca(ROOM, None).unwrap_err(),
        LocaRemovalError::AlreadyDeleted
    );
    assert_eq!(b.count(COPIES), 1);
    assert_eq!(b.count(NOTICES), 1);
    assert_eq!(b.files().len(), 1);
}

#[test]
fn two_buildings_whose_databases_share_a_folder_keep_their_own_copies() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let one = closed_loca_on(&dir.path().join("one.db"));
    let copy = one.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    let other = closed_loca_on(&dir.path().join("other.db"));
    assert_ne!(
        other.store.deleted_copies_dir(),
        one.store.deleted_copies_dir()
    );
    other.repair_deleted_loca_copies();
    other.sweep_tick();
    assert!(
        Path::new(&copy.path).exists(),
        "another database's copy is never touched"
    );
}

#[test]
fn a_memory_only_server_says_it_keeps_no_copy() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut hub = Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        Arc::new(Store::open(None).unwrap()),
        RoomSettings::default(),
        1,
    );
    hub.now_ms = test_now_ms;
    let list = hub.deleted_loca_copies().unwrap();
    assert_eq!(
        list.keep_days, 0,
        "nothing is kept on disk, so it keeps nothing"
    );
    assert!(!list.kept_on_disk);
    assert!(list.copies.is_empty());
}

#[test]
fn the_sweep_removes_only_what_is_still_expired_when_it_acts() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b.hub.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    at(30 * DAY);
    // The sweep read the list; then the Master kept it longer.
    let read = b.hub.store.deleted_loca_copies().unwrap();
    b.hub.keep_deleted_loca_copy(&copy.id).unwrap();
    b.hub.expire_listed_copies(&read);
    assert_eq!(b.count(COPIES), 1, "kept means kept");
    assert!(Path::new(&copy.path).exists());
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_is_never_followed() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b.hub.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let theirs = elsewhere
        .path()
        .join("theirs-20270115-080000-00aa00aa00aa00aa.zip");
    std::fs::write(&theirs, b"PK").unwrap();
    let real = b.copies();
    std::fs::rename(&real, real.with_extension("moved")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), &real).unwrap();
    b.hub.repair_deleted_loca_copies();
    b.hub.sweep_tick();
    assert!(theirs.exists(), "repair never removes through a link");
    assert!(
        b.hub.deleted_loca_copy_file(&copy.id).is_err(),
        "nor a download"
    );
    assert!(
        b.hub.delete_deleted_loca_copy(&copy.id).is_err(),
        "nor a delete now"
    );
    assert!(theirs.exists());
}

#[test]
fn a_waiting_entry_request_does_not_make_the_first_delete_fail() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    rusqlite::Connection::open(&b.db)
        .unwrap()
        .execute(
            "INSERT INTO coworker_entry_requests (agent_principal, kind, room, asked_by, \
             asked_by_name, issuer, asked_at, expires_at) \
             VALUES ('pr_rover', 'loca', ?1, 'master', 'Master', 'master', ?2, ?3)",
            rusqlite::params![ROOM, T0 as i64, (T0 + 3 * DAY) as i64],
        )
        .unwrap();
    let copy = b.hub.delete_loca(ROOM, Some("Master"));
    assert!(
        matches!(copy, Ok(Some(_))),
        "the first delete goes through: {copy:?}"
    );
    assert_eq!(b.count(MESSAGES), 0);
    assert_eq!(b.count(COPIES), 1);
    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(copy.unwrap().unwrap().path).unwrap()).unwrap();
    let mut entries = String::new();
    zip.by_name("data/coworker_entry_requests.json")
        .unwrap()
        .read_to_string(&mut entries)
        .unwrap();
    assert!(
        entries.contains("\"gone\""),
        "the copy holds the ended request: {entries}"
    );
}

#[test]
fn a_sealed_loca_that_still_has_records_is_not_taken_for_deleted() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    // A legacy loca: messages and no `rooms` row; a seal then writes one
    // with `settings = '{}'`.
    rusqlite::Connection::open(&b.db)
        .unwrap()
        .execute(
            "INSERT INTO messages (room, sender, sender_type, text, ts, kind) \
             SELECT 'legacy-room', sender, sender_type, text, ts, kind FROM messages WHERE room = ?1",
            [ROOM],
        )
        .unwrap();
    b.hub.store.seal_room("legacy-room", T0).unwrap();
    assert!(!b.hub.store.loca_already_deleted("legacy-room").unwrap());
    assert!(matches!(
        b.hub
            .store
            .delete_loca_records("legacy-room", T0, None)
            .unwrap(),
        crate::store::loca_removal::DeleteOutcome::Deleted { .. }
    ));
    assert_eq!(
        b.count("SELECT COUNT(*) FROM messages WHERE room = 'legacy-room'"),
        0
    );
    assert!(b.hub.store.loca_already_deleted("legacy-room").unwrap());
}

#[test]
fn rows_still_go_when_the_whole_folder_is_gone() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let b = building();
    let copy = b.hub.delete_loca(ROOM, Some("Master")).unwrap().unwrap();
    // A restore without the folder, or an `rm -r`.
    std::fs::remove_dir_all(b.copies()).unwrap();
    assert!(b.hub.deleted_loca_copies().unwrap().copies[0].missing);
    // Delete now removes the entry.
    b.hub
        .delete_deleted_loca_copy(&copy.id)
        .expect("the entry goes");
    assert_eq!(b.count(COPIES), 0);
    // And the sweep removes an expired one.
    close_again_and_delete(&b);
    std::fs::remove_dir_all(b.copies()).unwrap();
    at(31 * DAY);
    b.hub.sweep_tick();
    assert_eq!(b.count(COPIES), 0, "an expired entry goes, folder or not");
}

/// One more loca, deleted with a copy, in the same Building.
fn close_again_and_delete(b: &Building) {
    let master = b.hub.resolve_authority(Some(ROOT), None);
    b.hub
        .create_loca("design-review", &master, None)
        .expect("loca");
    b.hub
        .set_settings(
            "design-review",
            None,
            None,
            None,
            Some(true),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .expect("closed");
    assert_eq!(b.count(COPIES), 0);
    b.hub
        .delete_loca("design-review", Some("Master"))
        .unwrap()
        .unwrap();
    assert_eq!(b.count(COPIES), 1);
}
