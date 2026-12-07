//! Who opened a loca, and handing its Operator seat over, at the store.

use protocol::RoomSettings;

use super::super::{LocaOperatorError, Store};

fn store_with_people(path: &std::path::Path) -> (Store, String, String, String) {
    let store = Store::open(Some(path.to_str().unwrap())).unwrap();
    store
        .ensure_master_principal("fixture-root", "founder", 1)
        .unwrap();
    let master = store.active_master_principal().unwrap().id;
    let person = |key: &str, name: &str| {
        store.add_member(key, name, "user", 2, "founder").unwrap();
        store.principal_for_credential(key).unwrap().id
    };
    let ayse = person("seat-ayse-fixture", "ayse");
    let deniz = person("seat-deniz-fixture", "deniz");
    (store, master, ayse, deniz)
}

#[test]
fn the_opener_is_the_first_self_appointment_and_survives_a_hand_over() {
    let temp = tempfile::tempdir().unwrap();
    let (store, master, ayse, deniz) = store_with_people(&temp.path().join("founder.db"));
    store
        .create_room_with_operator("opened", &RoomSettings::default(), &master, None, 3)
        .unwrap();
    let founder = store.loca_founder("opened").unwrap();
    assert_eq!(founder.principal_id, master);
    assert_eq!(founder.appointed_at, 3);

    let seat = store.loca_operator("opened").unwrap();
    let handed = store
        .hand_over_loca_operator("opened", &seat, &ayse, &master, 4)
        .unwrap();
    assert_eq!(handed.principal_id, ayse);
    assert_eq!(handed.appointed_by_name, "founder");
    assert_eq!(store.loca_founder("opened").unwrap().principal_id, master);
    let history = store.loca_operator_history("opened");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].revoked_at, Some(4));

    // The seat the caller saw is gone: nothing is written.
    assert_eq!(
        store.hand_over_loca_operator("opened", &seat, &deniz, &master, 5),
        Err(LocaOperatorError::Conflict)
    );
    assert_eq!(store.loca_operator("opened").unwrap().principal_id, ayse);
    assert_eq!(store.loca_operator_history("opened").len(), 2);
}

#[test]
fn a_loca_whose_first_row_is_an_appointment_has_no_recorded_opener() {
    let temp = tempfile::tempdir().unwrap();
    let (store, master, ayse, _) = store_with_people(&temp.path().join("legacy.db"));
    store
        .appoint_loca_operator("older", &ayse, &master, 3)
        .unwrap();
    assert!(store.loca_founder("older").is_none());
    assert!(store.loca_founder("never-opened").is_none());
}
