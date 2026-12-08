//! Operator seats a database kept for people no longer in the Building, or
//! suspended, end once when the store opens.

use protocol::RoomSettings;

use super::super::Store;

const T0: u64 = 1_800_000_000_000;

#[test]
fn seats_kept_by_disabled_people_end_once_at_start() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("seats.db");
    let (left, stayed) = {
        let store = Store::open(Some(path.to_str().unwrap())).unwrap();
        store
            .ensure_master_principal("fixture-root", "founder", T0)
            .unwrap();
        let master = store.active_master_principal().unwrap().id;
        let person = |key: &str, name: &str| {
            store.add_member(key, name, "user", T0, "founder").unwrap();
            store.principal_for_credential(key).unwrap().id
        };
        let left = person("seat-left-fixture", "left");
        let stayed = person("seat-stayed-fixture", "stayed");
        for (room, holder) in [("kept", &left), ("held", &stayed)] {
            store
                .create_room_with_operator(room, &RoomSettings::default(), &master, None, T0 + 1)
                .unwrap();
            store
                .appoint_loca_operator(room, holder, &master, T0 + 2)
                .unwrap();
        }
        // As an older server left it: the principal disabled, the seat open,
        // and this fix not yet run on the file.
        let c = store.conn().unwrap();
        c.execute(
            "UPDATE principals SET disabled_at = ?2 WHERE id = ?1",
            rusqlite::params![left, T0 + 5],
        )
        .unwrap();
        c.execute(
            "DELETE FROM building_settings WHERE key = 'operator_seats_of_disabled_closed'",
            [],
        )
        .unwrap();
        let open: i64 = c
            .query_row(
                "SELECT count(*) FROM room_operator_assignments WHERE revoked_at IS NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(open, 2);
        (left, stayed)
    };

    let ended_at = |store: &Store| {
        store
            .loca_operator_history("kept")
            .into_iter()
            .find(|row| row.principal_id == left)
            .unwrap()
            .revoked_at
    };
    let store = Store::open(Some(path.to_str().unwrap())).unwrap();
    assert_eq!(ended_at(&store), Some(T0 + 5), "ended when it was disabled");
    assert!(store.loca_operator("kept").is_none());
    assert_eq!(store.loca_operator("held").unwrap().principal_id, stayed);
    assert_eq!(store.loca_operator_history("kept").len(), 2);
    drop(store);

    let store = Store::open(Some(path.to_str().unwrap())).unwrap();
    assert_eq!(
        ended_at(&store),
        Some(T0 + 5),
        "a second opening changes nothing"
    );
    assert_eq!(store.loca_operator("held").unwrap().principal_id, stayed);
    assert_eq!(store.loca_operator_history("kept").len(), 2);
}
