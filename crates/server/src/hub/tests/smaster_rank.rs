//! The Smaster rank belongs to the person (the principal), not to the code
//! it was first given: ending one key never strands the rank, removing the
//! rank ends every key, and the seven-day sweep of an unused code takes the
//! code, never a person who has another key.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::super::{BuildingRole, Hub};
use super::{critical_restart_hub, test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::Store;

fn record_named(hub: &Hub, name: &str) -> Option<crate::store::SmasterRecord> {
    hub.smasters()
        .into_iter()
        .find(|record| record.name == name)
}

#[test]
fn a_smaster_who_revoked_the_first_key_and_kept_a_backup_is_still_removable() {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(temp.path().join("rank.db").to_str()).unwrap());
    let hub = critical_restart_hub(store.clone(), "root");
    let code = hub.add_smaster("deputy").unwrap();
    let principal = hub
        .resolve_authority(Some(&code), None)
        .principal_id
        .unwrap();
    let (_, backup) = hub.create_profile_credential(&principal, "backup").unwrap();
    let original = hub
        .credentials_for(&principal)
        .into_iter()
        .find(|credential| credential.label == "Smaster access")
        .unwrap();
    hub.revoke_profile_credential(&principal, &original.id)
        .unwrap();

    // The key ended; the person and the rank did not.
    assert!(!hub.resolve_authority(Some(&code), None).is_building_admin());
    assert_eq!(
        hub.resolve_authority(Some(&backup), None).building_role,
        Some(BuildingRole::Smaster)
    );
    assert_eq!(
        hub.smaster_for_code(Some(&backup))
            .map(|record| record.principal_id),
        Some(principal.clone()),
        "the backup key is that Smaster's key"
    );
    assert!(
        record_named(&hub, "deputy").is_some(),
        "still in the registry"
    );

    // So after a restart too, and the Master can remove them.
    drop(hub);
    let hub = critical_restart_hub(store.clone(), "root");
    let record = record_named(&hub, "deputy").expect("the registry still lists them");
    let removal = hub
        .revoke_smaster_ref(&record.management_id)
        .unwrap()
        .expect("the Master removes them");
    assert_eq!(removal.name, "deputy");
    assert_eq!(removal.keys_ended, 1, "the backup key, the only live one");
    assert!(!hub
        .resolve_authority(Some(&backup), None)
        .is_building_admin());
    assert!(record_named(&hub, "deputy").is_none());
    assert!(store.active_principal(&principal).is_none());
    // Removing again finds nobody.
    assert!(hub
        .revoke_smaster_ref(&record.management_id)
        .unwrap()
        .is_none());
}

#[test]
fn the_unused_code_sweep_ends_the_code_not_a_person_with_another_key() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(temp.path().join("sweep2.db").to_str()).unwrap());
    TEST_NOW.store(1_000, Ordering::Relaxed);
    let mut hub = critical_restart_hub(store.clone(), "root");
    hub.now_ms = test_now_ms;
    let lone = hub.add_smaster("lone").unwrap();
    let kept = hub.add_smaster("kept").unwrap();
    // A second key, before anyone used the code (the Master giving a new
    // key does exactly this).
    let kept_principal = record_named(&hub, "kept").unwrap().principal_id;
    let (_, other) = hub
        .create_profile_credential(&kept_principal, "given")
        .unwrap();

    TEST_NOW.store(1_000 + Hub::SMASTER_USE_MS + 1, Ordering::Relaxed);
    hub.expire_unused_smasters();

    // Nobody behind the lone code: it was a code, not a person; it goes.
    assert!(record_named(&hub, "lone").is_none());
    assert!(!hub.resolve_authority(Some(&lone), None).is_building_admin());
    // The kept one: its unused code ended, the person did not.
    assert!(!hub.resolve_authority(Some(&kept), None).is_building_admin());
    assert!(record_named(&hub, "kept").is_some());
    assert_eq!(
        hub.resolve_authority(Some(&other), None).building_role,
        Some(BuildingRole::Smaster)
    );
    let states: Vec<(String, &str)> = hub
        .key_ledger()
        .unwrap()
        .into_iter()
        .filter(|k| k.kind == "smaster")
        .map(|k| (k.for_name.unwrap_or_default(), k.state))
        .collect();
    assert!(states.contains(&("kept".into(), "expired")), "{states:?}");
    assert!(states.contains(&("lone".into(), "expired")), "{states:?}");
    // A second sweep changes nothing.
    hub.expire_unused_smasters();
    assert!(record_named(&hub, "kept").is_some());
    drop(hub);
    let hub = critical_restart_hub(store, "root");
    assert!(record_named(&hub, "kept").is_some());
    assert!(hub
        .resolve_authority(Some(&other), None)
        .is_building_admin());
}

/// S1: the sweep decides what to end inside the transaction that ends it. A
/// key the Master gives after the sweep read its list of unused codes makes
/// the holder a person: only the code ends, never the person with the key.
#[test]
fn a_key_given_after_the_sweep_read_its_list_survives_the_sweep() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(temp.path().join("race.db").to_str()).unwrap());
    TEST_NOW.store(1_000, Ordering::Relaxed);
    let mut hub = critical_restart_hub(store.clone(), "root");
    hub.now_ms = test_now_ms;
    let code = hub.add_smaster("racer").unwrap();
    let principal = record_named(&hub, "racer").unwrap().principal_id;
    TEST_NOW.store(1_000 + Hub::SMASTER_USE_MS + 1, Ordering::Relaxed);
    let due = store.unused_smaster_codes(1_000 + 1).unwrap();
    let candidate = due
        .into_iter()
        .find(|code| code.principal_id == principal)
        .expect("the code is due");
    assert!(!candidate.is_a_person, "read before the key was given");
    // The Master gives a key between the sweep's read and its act.
    let (_, given) = hub.create_profile_credential(&principal, "given").unwrap();
    hub.expire_unused_code(&candidate);
    assert!(!hub.resolve_authority(Some(&code), None).is_building_admin());
    assert!(record_named(&hub, "racer").is_some(), "the person stays");
    assert_eq!(
        hub.resolve_authority(Some(&given), None).building_role,
        Some(BuildingRole::Smaster)
    );
}

/// A key given at the same moment the person is removed never outlives
/// them: either the key is refused, or the removal ends it too.
#[test]
fn a_new_key_given_while_the_person_is_removed_never_outlives_them() {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(temp.path().join("both.db").to_str()).unwrap());
    let hub = critical_restart_hub(store.clone(), "root");
    let master = hub.resolve_authority(Some("root"), None);
    assert!(master.principal_id.is_some() && master.is_master());
    for round in 0..12 {
        let name = format!("both{round}");
        hub.add_smaster(&name).unwrap();
        let record = record_named(&hub, &name).unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let giver = {
            let (hub, master, barrier) = (hub.clone(), master.clone(), barrier.clone());
            let principal = record.principal_id.clone();
            std::thread::spawn(move || {
                barrier.wait();
                hub.give_new_key(&master, &principal, false)
            })
        };
        let remover = {
            let (hub, barrier) = (hub.clone(), barrier.clone());
            let smid = record.management_id.clone();
            std::thread::spawn(move || {
                barrier.wait();
                hub.revoke_smaster_ref(&smid).unwrap()
            })
        };
        let given = giver.join().unwrap();
        assert!(remover.join().unwrap().is_some(), "round {round}: removed");
        if let Ok(key) = given {
            assert!(
                !hub.resolve_authority(Some(&key.secret), None)
                    .is_building_admin(),
                "round {round}: a key outlived its removed person"
            );
        }
        assert!(store.active_principal(&record.principal_id).is_none());
    }
}
