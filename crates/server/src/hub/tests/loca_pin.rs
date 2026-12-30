//! A loca's pin in the hub: one per loca, replaced by the next, only of the loca's own messages, gone with its message,
//! told to the open pages, and following a loca that is renamed or deleted.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{PostMessage, SenderType, ServerFrame};

use super::PinError;
use crate::hub::tests::{critical_restart_hub, test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::hub::Hub;
use crate::store::Store;

const ROOT: &str = "loca-pin-fixture-root";
const ROOM: &str = "workshop";
const OTHER: &str = "annex";

struct Fixture {
    hub: Hub,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pins.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.create_loca(ROOM, &master, None).unwrap();
    hub.create_loca(OTHER, &master, None).unwrap();
    Fixture { hub, dir }
}

impl Fixture {
    fn say(&self, room: &str, text: &str) -> u64 {
        self.hub
            .post(
                room,
                PostMessage {
                    kind: Default::default(),
                    sender: "operator".into(),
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
                &"operator".into(),
                None,
            )
            .expect("posted")
            .id
    }

    fn pinned(&self, room: &str) -> Option<u64> {
        self.hub.loca_pin(room).unwrap().map(|pin| pin.message.id)
    }

    fn database(&self) -> std::path::PathBuf {
        self.dir.path().join("pins.db")
    }
}

#[test]
fn one_pin_per_loca_replaced_by_the_next_and_told_to_the_open_pages() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let first = f.say(ROOM, "Release checklist:\n1. tag\n2. notes");
    let second = f.say(ROOM, "Freeze starts Friday");
    let (mut page, _) = f.hub.subscribe(ROOM);
    assert_eq!(f.pinned(ROOM), None);

    let pin = f
        .hub
        .pin_for_everyone(ROOM, first, "ayse-op", Some("pr_ayse"))
        .unwrap();
    assert_eq!(pin.message.id, first);
    assert_eq!(pin.by, "ayse-op");
    assert_eq!(pin.at, 1_800_000_000_000);
    match page.try_recv().unwrap() {
        ServerFrame::Pin { pin: Some(pin) } => assert_eq!(pin.message.id, first),
        other => panic!("a pin frame, not {other:?}"),
    }

    f.hub
        .pin_for_everyone(ROOM, second, "ayse-op", None)
        .unwrap();
    assert_eq!(f.pinned(ROOM), Some(second), "a new pin replaces the old");
    assert!(matches!(
        page.try_recv().unwrap(),
        ServerFrame::Pin { pin: Some(_) }
    ));

    f.hub.unpin_for_everyone(ROOM).unwrap();
    assert_eq!(f.pinned(ROOM), None);
    assert!(matches!(
        page.try_recv().unwrap(),
        ServerFrame::Pin { pin: None }
    ));
    f.hub.unpin_for_everyone(ROOM).unwrap();
    assert!(page.try_recv().is_err(), "nothing pinned: nothing told");
}

#[test]
fn a_pin_names_only_a_message_of_its_own_loca() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let here = f.say(ROOM, "ours");
    let elsewhere = f.say(OTHER, "theirs");
    f.hub.pin_for_everyone(ROOM, here, "ayse-op", None).unwrap();
    assert_eq!(
        f.hub
            .pin_for_everyone(ROOM, elsewhere, "ayse-op", None)
            .unwrap_err(),
        PinError::NoSuchMessage
    );
    assert_eq!(
        f.hub
            .pin_for_everyone(ROOM, elsewhere + 1000, "ayse-op", None)
            .unwrap_err(),
        PinError::NoSuchMessage
    );
    assert_eq!(f.pinned(ROOM), Some(here), "a refused pin changes nothing");
    assert_eq!(f.pinned(OTHER), None);
}

#[test]
fn a_pin_goes_with_its_message() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.say(ROOM, "soon gone");
    f.hub.pin_for_everyone(ROOM, id, "ayse-op", None).unwrap();
    let database = rusqlite::Connection::open(f.database()).unwrap();
    database.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    database
        .execute("DELETE FROM messages WHERE id = ?1", [id as i64])
        .unwrap();
    assert_eq!(f.pinned(ROOM), None, "no message, no pin");
    let left: i64 = database
        .query_row("SELECT COUNT(*) FROM loca_pins", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0, "the row went with its message");
}

#[test]
fn the_pin_follows_a_loca_renamed_and_goes_with_one_deleted() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.say(ROOM, "keep me on top");
    f.hub.pin_for_everyone(ROOM, id, "ayse-op", None).unwrap();
    let path = f.database();
    let Fixture { hub, dir: _dir } = f;
    drop(hub);
    let store = Store::open(path.to_str()).unwrap();
    assert!(store.rename_room(ROOM, "atelier").unwrap());
    assert!(store.loca_pin(ROOM).unwrap().is_none());
    assert_eq!(store.loca_pin("atelier").unwrap().unwrap().message.id, id);
    store.delete_loca_records("atelier", 0, None).unwrap();
    assert!(store.loca_pin("atelier").unwrap().is_none());
    let database = rusqlite::Connection::open(&path).unwrap();
    let left: i64 = database
        .query_row("SELECT COUNT(*) FROM loca_pins", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}
