//! Routines at the store: a routine and its watchers land together and survive a reopen; a change is written only against
//! the revision it was read at; a renamed loca keeps its routines and periods, a deleted one loses them.

use protocol::CadenceKind;
use rusqlite::params;

use super::super::routines::{
    PeriodRecord, RoutineEffects, RoutineInsert, RoutineRecord, RoutineState,
};
use super::super::Store;

/// A clock shaped like a real one (milliseconds since the epoch).
const T0: u64 = 1_800_000_000_000;

fn weekly_report(room: &str) -> RoutineRecord {
    RoutineRecord {
        id: 0,
        room: room.into(),
        title: "Weekly report".into(),
        owner_principal: "pr_owner".into(),
        cadence_kind: CadenceKind::Weekly,
        cadence_day: 1,
        due_minute: 9 * 60,
        utc_offset_min: 180,
        watchers: vec!["pr_second".into(), "pr_first".into()],
        created_by: "opal".into(),
        created_principal: Some("pr_opal".into()),
        paused: false,
        owner_left: false,
        created_at: T0,
        rev: 1,
        next_due_at: Some(T0 + 1),
        held: false,
    }
}

fn keep(store: &Store, record: &RoutineRecord) -> RoutineRecord {
    match store.insert_routine(record, 50).unwrap() {
        RoutineInsert::Kept(kept) => kept,
        other => panic!("not kept: {other:?}"),
    }
}

fn period(key: &str, due_at: u64) -> PeriodRecord {
    PeriodRecord {
        key: key.into(),
        due_at,
        done_by: Some("pr_owner".into()),
        done_at: Some(due_at + 1),
        note: Some("sent".into()),
        reminded_at: Some(due_at),
        attempts: 2,
        remind_at: Some(due_at + 9),
        watchers_told: true,
    }
}

/// Add a period row beside `record`, as a change does.
fn add_period(store: &Store, record: &RoutineRecord) {
    let mut record = record.clone();
    record.rev += 1;
    let state = RoutineState {
        record,
        periods: vec![period("2026-W52", T0)],
    };
    assert!(store
        .commit_routine(&state, &RoutineEffects::default())
        .unwrap()
        .is_some());
}

fn periods(store: &Store, room: &str) -> i64 {
    store
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM routine_periods WHERE room = ?1",
            params![room],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_routine_and_its_watchers_are_kept_across_a_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("routines.db");
    let (first, second) = {
        let store = Store::open_at(path.to_str(), T0).unwrap();
        assert!(store.room_routines("atelier").unwrap().is_empty());
        let first = keep(&store, &weekly_report("atelier"));
        let invoice = RoutineRecord {
            title: "Invoice".into(),
            cadence_kind: CadenceKind::Monthly,
            cadence_day: 31,
            utc_offset_min: -300,
            watchers: Vec::new(),
            ..weekly_report("atelier")
        };
        let second = keep(&store, &invoice);
        keep(&store, &weekly_report("elsewhere"));
        (first, second)
    };
    assert!(second.id > first.id);
    let store = Store::open_at(path.to_str(), T0 + 10).unwrap();
    let kept: Vec<RoutineRecord> = store
        .room_routines("atelier")
        .unwrap()
        .into_iter()
        .map(|state| state.record)
        .collect();
    assert_eq!(kept, vec![first.clone(), second.clone()]);
    assert_eq!(kept[0].watchers, ["pr_second", "pr_first"]);
    assert_eq!(
        (
            kept[1].cadence_kind,
            kept[1].cadence_day,
            kept[1].utc_offset_min
        ),
        (CadenceKind::Monthly, 31, -300)
    );
    let read = store.routine("atelier", first.id).unwrap().unwrap();
    assert_eq!((read.record, read.periods), (first.clone(), Vec::new()));
    // An id is the loca's: another loca does not reach it by number.
    assert_eq!(store.routine("elsewhere", first.id).unwrap(), None);
}

#[test]
fn a_change_is_written_only_against_the_revision_it_was_read_at() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open_at(directory.path().join("edit.db").to_str(), T0).unwrap();
    let kept = keep(&store, &weekly_report("atelier"));
    let edited = RoutineState {
        record: RoutineRecord {
            title: "Friday report".into(),
            owner_principal: "pr_other".into(),
            cadence_day: 5,
            due_minute: 17 * 60,
            watchers: vec!["pr_first".into()],
            paused: true,
            owner_left: true,
            next_due_at: None,
            held: true,
            created_by: "someone else".into(),
            created_at: T0 + 99,
            rev: 2,
            ..kept.clone()
        },
        periods: vec![period("2026-W53", T0 + 7), period("2026-W52", T0)],
    };
    let none = RoutineEffects::default();
    assert!(store.commit_routine(&edited, &none).unwrap().is_some());
    let read = store.routine("atelier", kept.id).unwrap().unwrap();
    // All of it, but who declared it and when.
    let mut expected = edited.clone();
    expected.record.created_by = "opal".into();
    expected.record.created_at = T0;
    assert_eq!(read, expected);

    // A second writer who read the first revision changes nothing: neither
    // the routine nor a period nor its Journal line.
    let entry = protocol::JournalEntry {
        id: 1,
        room: "atelier".into(),
        by: "opal".into(),
        by_type: protocol::SenderType::User,
        text: "routine done".into(),
        at: T0,
    };
    let mut late = edited.clone();
    late.record.title = "Lost".into();
    late.periods = vec![period("2027-W01", T0 + 14)];
    let effects = RoutineEffects {
        journal: Some(&entry),
        dropped: Some("2026-W52"),
        ..RoutineEffects::default()
    };
    assert!(store.commit_routine(&late, &effects).unwrap().is_none());
    assert_eq!(
        store.routine("atelier", kept.id).unwrap().unwrap(),
        expected
    );
    assert!(store.load_journal("atelier").unwrap().is_empty());
    // At the next revision it goes, and takes all of it along.
    late.record.rev = 3;
    assert!(store.commit_routine(&late, &effects).unwrap().is_some());
    let read = store.routine("atelier", kept.id).unwrap().unwrap();
    let keys: Vec<&str> = read.periods.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["2027-W01", "2026-W53"]);
    assert_eq!(store.load_journal("atelier").unwrap().len(), 1);

    // Another loca's id, or one that names nothing, changes nothing.
    let mut stray = late.clone();
    stray.record.rev = 4;
    stray.record.room = "elsewhere".into();
    assert!(store.commit_routine(&stray, &none).unwrap().is_none());
    stray.record.room = "atelier".into();
    stray.record.id += 50;
    assert!(store.commit_routine(&stray, &none).unwrap().is_none());
}

#[test]
fn a_loca_holds_so_many_routines_and_a_deleted_one_makes_room() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open_at(directory.path().join("cap.db").to_str(), T0).unwrap();
    let first = keep(&store, &weekly_report("atelier"));
    add_period(&store, &first);
    keep(&store, &weekly_report("atelier"));
    let full = store.insert_routine(&weekly_report("atelier"), 2).unwrap();
    assert_eq!(full, RoutineInsert::Full);
    // Counted by loca.
    assert!(matches!(
        store
            .insert_routine(&weekly_report("elsewhere"), 2)
            .unwrap(),
        RoutineInsert::Kept(_)
    ));
    assert!(!store.delete_routine("elsewhere", first.id, T0).unwrap());
    assert!(store.delete_routine("atelier", first.id, T0).unwrap());
    assert!(!store.delete_routine("atelier", first.id, T0).unwrap());
    assert_eq!(periods(&store, "atelier"), 0);
    assert!(matches!(
        store.insert_routine(&weekly_report("atelier"), 2).unwrap(),
        RoutineInsert::Kept(_)
    ));
}

#[test]
fn a_renamed_loca_keeps_its_routines_and_a_deleted_one_loses_them() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open_at(directory.path().join("move.db").to_str(), T0).unwrap();
    let kept = keep(&store, &weekly_report("atelier"));
    add_period(&store, &kept);
    let other = keep(&store, &weekly_report("neighbour"));
    add_period(&store, &other);

    assert!(store.rename_room("atelier", "workshop").unwrap());
    assert!(store.room_routines("atelier").unwrap().is_empty());
    let moved = store.routine("workshop", kept.id).unwrap().unwrap();
    assert_eq!(moved.record.watchers, kept.watchers);
    assert_eq!(
        (periods(&store, "atelier"), periods(&store, "workshop")),
        (0, 1)
    );

    store.delete_loca_records("workshop", T0 + 1, None).unwrap();
    assert!(store.room_routines("workshop").unwrap().is_empty());
    assert_eq!(periods(&store, "workshop"), 0);
    let watchers: i64 = store
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM routine_watchers WHERE routine_id = ?1",
            params![kept.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(watchers, 0);
    // The loca next door keeps its own.
    let next_door = store.room_routines("neighbour").unwrap();
    assert_eq!(next_door.len(), 1);
    assert_eq!(next_door[0].record.id, other.id);
    assert_eq!(periods(&store, "neighbour"), 1);
    // A deleted loca is sealed: nothing new is declared there.
    assert!(store
        .insert_routine(&weekly_report("workshop"), 50)
        .is_err());
}
