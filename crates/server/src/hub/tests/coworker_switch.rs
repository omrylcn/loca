//! The coworker rules switch in the hub: off by default, turned only by
//! the Master, refused in a memory-only Building, and kept across a
//! restart; turning it off drops what waits and ends only the pass's seats.

use std::sync::Arc;

use super::super::{BuildingRole, CoworkerRulesError, Hub, RequestAuthority, SettingsRefusal};
use super::critical_restart_hub;
use crate::store::{EntryFiled, EntryKind, EntryState, NewEntryRequest, Store};

const ROOT: &str = "switch-fixture-root";

fn master(hub: &Hub) -> RequestAuthority {
    hub.resolve_authority(Some(ROOT), None)
}

fn ranked(role: BuildingRole) -> RequestAuthority {
    RequestAuthority {
        principal_id: Some("pr_someone".into()),
        display_name: Some("someone".into()),
        kind: Some(protocol::SenderType::User),
        building_role: Some(role),
    }
}

#[test]
fn the_switch_is_off_by_default_the_masters_alone_and_kept_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("switch.db");
    let open = || critical_restart_hub(Arc::new(Store::open(path.to_str()).unwrap()), ROOT);
    let hub = open();
    assert!(!hub.coworker_rules_on(), "off by default");
    for role in [
        BuildingRole::Smaster,
        BuildingRole::Member,
        BuildingRole::MasterAgent,
    ] {
        assert_eq!(
            turn(&hub, &ranked(role), true),
            Err(SettingsRefusal::Rules(CoworkerRulesError::MasterOnly))
        );
    }
    assert!(!hub.coworker_rules_on());
    assert_eq!(turn(&hub, &master(&hub), true), Ok(true));
    // The same value again changes nothing.
    assert_eq!(turn(&hub, &master(&hub), true), Ok(false));
    drop(hub);
    let hub = open();
    assert!(hub.coworker_rules_on(), "kept across a restart");
    assert_eq!(turn(&hub, &master(&hub), false), Ok(true));
    drop(hub);
    assert!(!open().coworker_rules_on(), "off is kept too");
}

#[test]
fn a_memory_only_building_refuses_the_switch_and_stays_off() {
    let hub = critical_restart_hub(Arc::new(Store::open(None).unwrap()), ROOT);
    assert_eq!(
        turn(&hub, &master(&hub), true),
        Err(SettingsRefusal::Rules(CoworkerRulesError::MemoryOnly))
    );
    assert!(!hub.coworker_rules_on());
    // Nothing waits there, and the sweep has nothing to do.
    hub.expire_coworker_entry_requests();
}

/// One waiting request per agent, kind and target: a second call finds the
/// first; an accept and an expiry racing change the row once.
#[test]
fn a_request_waits_once_and_ends_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("entry.db").to_str()).unwrap();
    store
        .write_building_settings(None, Some(true), (None, None), &[], None, 500)
        .unwrap();
    let new = new_request("pr_agent");
    let first = store.file_entry_request(&new, &[]).unwrap();
    let EntryFiled::New(id, _) = first else {
        panic!("a new request: {first:?}");
    };
    assert_eq!(
        store.file_entry_request(&new, &[]).unwrap(),
        EntryFiled::Waiting(id)
    );
    let req = store.entry_request(id).unwrap().unwrap();
    assert_eq!(req.expires_at, 1_000 + 72 * 60 * 60 * 1000);
    assert!(store
        .end_entry_request(id, EntryState::Accepted, "pr_human", 2_000, &[], true)
        .unwrap()
        .is_some());
    // The expiry that lost the race writes nothing.
    assert!(store
        .end_entry_request(id, EntryState::Expired, "loca", 2_001, &[], false)
        .unwrap()
        .is_none());
    assert_eq!(
        store.entry_request(id).unwrap().unwrap().state,
        EntryState::Accepted
    );
    // A full loca at accept: the request waits again, and a new ask
    // finds it.
    store.reopen_entry_request(id).unwrap();
    assert_eq!(
        store.file_entry_request(&new, &[]).unwrap(),
        EntryFiled::Waiting(id)
    );
}

/// The switch row removed behind the hub's back, as a turn racing an answer
/// would leave it between two statements.
fn switch_row_gone(path: &std::path::Path) {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("DELETE FROM building_settings WHERE key = 'coworker_rules'")
        .unwrap();
}

fn new_request(agent: &str) -> NewEntryRequest<'_> {
    NewEntryRequest {
        agent,
        coworker: Some("pr_human"),
        kind: EntryKind::Loca,
        target: "atelier",
        loca: None,
        asked_by: "pr_rank",
        asked_by_name: "rank",
        issuer: "master",
        at: 1_000,
    }
}

/// Review 1, finding 5: with the switch off nothing is filed (the call is
/// an ordinary one), and a claim as accepted is refused.
#[test]
fn the_store_files_and_accepts_only_while_the_switch_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("off.db");
    let store = Store::open(path.to_str()).unwrap();
    assert_eq!(
        store
            .file_entry_request(&new_request("pr_agent"), &[])
            .unwrap(),
        EntryFiled::RulesOff
    );
    store
        .write_building_settings(None, Some(true), (None, None), &[], None, 500)
        .unwrap();
    let EntryFiled::New(id, _) = store
        .file_entry_request(&new_request("pr_agent"), &[])
        .unwrap()
    else {
        panic!("filed while on");
    };
    // The switch row alone goes (a turn racing this claim).
    switch_row_gone(&path);
    assert!(store
        .end_entry_request(id, EntryState::Accepted, "pr_human", 700, &[], true)
        .unwrap()
        .is_none());
    // Ending it any other way needs no switch.
    assert!(store
        .end_entry_request(id, EntryState::Dropped, "master", 700, &[], false)
        .unwrap()
        .is_some());
}

/// Review 1, finding 5: an accept that could not seat anyone waits again,
/// unless a new request for the same entry waits already: then it stays
/// accepted, with nobody seated, and the new one is the one that waits.
#[test]
fn a_reopen_never_makes_two_requests_wait_for_one_entry() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("reopen.db").to_str()).unwrap();
    store
        .write_building_settings(None, Some(true), (None, None), &[], None, 500)
        .unwrap();
    let EntryFiled::New(first, _) = store
        .file_entry_request(&new_request("pr_agent"), &[])
        .unwrap()
    else {
        panic!("filed");
    };
    store
        .end_entry_request(first, EntryState::Accepted, "pr_human", 2_000, &[], true)
        .unwrap()
        .unwrap();
    let EntryFiled::New(second, _) = store
        .file_entry_request(&new_request("pr_agent"), &[])
        .unwrap()
    else {
        panic!("a second request while the first is claimed");
    };
    store.reopen_entry_request(first).unwrap();
    assert_eq!(
        store.entry_request(first).unwrap().unwrap().state,
        EntryState::Accepted
    );
    assert_eq!(
        store.entry_request(second).unwrap().unwrap().state,
        EntryState::Pending
    );
}

/// Review 1, finding 5: a loca renamed carries its waiting requests; a
/// floor's request with the same text as a target is not a loca's.
#[test]
fn a_renamed_loca_keeps_its_entry_requests() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rename.db");
    let hub = critical_restart_hub(Arc::new(Store::open(path.to_str()).unwrap()), ROOT);
    hub.create_loca("atelier", &master(&hub), None).unwrap();
    hub.store
        .write_building_settings(None, Some(true), (None, None), &[], None, 500)
        .unwrap();
    let EntryFiled::New(loca, _) = hub
        .store
        .file_entry_request(&new_request("pr_agent"), &[])
        .unwrap()
    else {
        panic!("filed");
    };
    let floor_request = NewEntryRequest {
        kind: EntryKind::Floor,
        ..new_request("pr_other")
    };
    let EntryFiled::New(floor, _) = hub.store.file_entry_request(&floor_request, &[]).unwrap()
    else {
        panic!("filed");
    };
    drop(hub);
    let store = Store::open(path.to_str()).unwrap();
    assert!(store.rename_room("atelier", "studio").unwrap());
    assert_eq!(store.entry_request(loca).unwrap().unwrap().target, "studio");
    assert_eq!(
        store.entry_request(floor).unwrap().unwrap().target,
        "atelier"
    );
}

/// Review 1, finding 8: the name and the switch change together or not at
/// all.
#[test]
fn the_name_and_the_switch_change_together_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.db");
    let hub = critical_restart_hub(Arc::new(Store::open(path.to_str()).unwrap()), ROOT);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_switch BEFORE INSERT ON building_settings
               WHEN NEW.key = 'coworker_rules'
               BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
    assert!(hub
        .apply_building_settings(
            &master(&hub),
            super::super::SettingsChange {
                name: Some("Gull House"),
                rules: Some(true),
                ..Default::default()
            }
        )
        .is_err());
    assert_eq!(hub.building_name(), None, "the name did not change alone");
    assert!(!hub.coworker_rules_on());
    // A name that is refused changes nothing either.
    assert!(hub
        .apply_building_settings(
            &master(&hub),
            super::super::SettingsChange {
                name: Some("a\nb"),
                rules: Some(false),
                ..Default::default()
            }
        )
        .is_err());
    let applied = hub
        .apply_building_settings(
            &master(&hub),
            super::super::SettingsChange {
                name: Some("Gull House"),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(applied.name, Some(Some("Gull House".to_string())));
    assert_eq!(hub.building_name().as_deref(), Some("Gull House"));
}

/// The switch alone, as `PUT /building/settings {"coworker_rules"}` turns
/// it: whether it changed.
fn turn(
    hub: &Hub,
    actor: &crate::hub::RequestAuthority,
    on: bool,
) -> Result<bool, crate::hub::SettingsRefusal> {
    hub.apply_building_settings(
        actor,
        super::super::SettingsChange {
            rules: Some(on),
            ..Default::default()
        },
    )
    .map(|applied| applied.rules_changed == Some(true))
}
