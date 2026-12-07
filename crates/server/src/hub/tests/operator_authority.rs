//! Who may end or move a loca's Operator seat, at the hub: a caller the
//! server names no principal for is refused, as an appointment is.

use std::collections::HashSet;
use std::sync::Arc;

use protocol::RoomSettings;

use super::super::{BuildingRole, Hub, HubConfig, OperatorAssignmentError, RequestAuthority};
use crate::store::Store;

const ROOT: &str = "operator-authority-fixture-root";

fn hub_on(store: Arc<Store>) -> Hub {
    Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: true,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        store,
        RoomSettings::default(),
        1,
    )
}

#[test]
fn a_master_caller_without_a_principal_cannot_revoke_or_hand_over_the_seat() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(Some(dir.path().join("seat.db").to_str().unwrap())).unwrap());
    let hub = hub_on(store.clone());
    let master = hub.resolve_authority(Some(ROOT), None);
    let master_id = master.principal_id.clone().expect("the Master's principal");
    store
        .create_room_with_operator("seat-room", &RoomSettings::default(), &master_id, None, 2)
        .unwrap();
    let nameless = RequestAuthority {
        principal_id: None,
        display_name: None,
        kind: None,
        building_role: Some(BuildingRole::Master),
    };
    let seat = hub.loca_operator("seat-room").unwrap();
    assert!(!Hub::may_revoke(&seat, &nameless));
    assert!(!Hub::may_hand_over(&seat, &nameless));
    assert_eq!(
        hub.revoke_loca_operator("seat-room", &nameless),
        Err(OperatorAssignmentError::AuthorityRequired)
    );
    assert_eq!(
        hub.loca_operator("seat-room").unwrap().principal_id,
        master_id
    );
    assert!(Hub::may_revoke(&seat, &master));
    assert!(hub.revoke_loca_operator("seat-room", &master).is_ok());
}
