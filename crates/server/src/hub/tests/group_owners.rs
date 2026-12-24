//! A floor's owners: several Smasters on the floor share its work (people,
//! name, archive, the log), any of them or the Master adds and removes the
//! others, the last one leaving gives the floor to the Master, and a
//! Smaster who loses the rank loses every ownership it held.

use std::sync::Arc;

use super::super::{GroupError, Hub, RequestAuthority};
use super::critical_restart_hub;
use crate::store::Store;

const ROOT: &str = "owners-fixture-root";

struct Fixture {
    hub: Hub,
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owners.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    Fixture {
        hub: critical_restart_hub(store, ROOT),
        path,
        _dir: dir,
    }
}

fn master(hub: &Hub) -> RequestAuthority {
    hub.resolve_authority(Some(ROOT), None)
}

/// A Smaster's authority and principal id.
fn smaster(hub: &Hub, name: &str) -> (RequestAuthority, String) {
    let code = hub.add_smaster(name).unwrap();
    let who = hub.resolve_authority(Some(&code), None);
    let id = who.principal_id.clone().unwrap();
    (who, id)
}

/// A Building member's principal id (`kind`: "user" or "agent").
fn member(hub: &Hub, name: &str, kind: &str) -> String {
    let record = hub.admit_member(name, kind, "master").unwrap();
    hub.member_principal(&record.id).unwrap()
}

fn owner_ids(hub: &Hub, group: &str) -> Vec<String> {
    hub.group_view(group, &master(hub))
        .unwrap()
        .owners
        .into_iter()
        .map(|o| o.id)
        .collect()
}

fn log_lines(hub: &Hub, group: &str) -> Vec<(String, Option<String>)> {
    hub.group_log(group, &master(hub))
        .unwrap()
        .into_iter()
        .map(|e| (e.action, e.subject))
        .collect()
}

#[test]
fn two_owners_both_manage_and_a_smaster_who_is_only_a_member_does_not() {
    let f = fixture();
    let hub = &f.hub;
    let (ada, ada_id) = smaster(hub, "ada-owner");
    let (bo, bo_id) = smaster(hub, "bo-owner");
    let (cy, cy_id) = smaster(hub, "cy-member");
    let dee = member(hub, "dee-person", "user");
    let eli = member(hub, "eli-person", "user");

    let floor = hub.create_group("harbour", &ada).unwrap();
    assert_eq!(
        owner_ids(hub, &floor.id),
        vec![ada_id.clone()],
        "the founder is the first owner"
    );
    hub.add_group_member(&floor.id, &cy_id, &ada).unwrap();

    // Making a Smaster owner who is not on the floor puts them on it too.
    let view = hub.add_group_owner(&floor.id, &bo_id, &ada).unwrap();
    assert!(view.members.iter().any(|m| m.principal_id == bo_id));
    assert_eq!(
        owner_ids(hub, &floor.id),
        vec![ada_id.clone(), bo_id.clone()]
    );

    // The second owner does everything the first one does.
    let seen = hub.group_view(&floor.id, &bo).unwrap();
    assert!(seen.can_manage);
    assert!(!seen.owned_by_master);
    hub.add_group_member(&floor.id, &dee, &bo).unwrap();
    hub.rename_group(&floor.id, "harbour-two", &bo).unwrap();
    assert!(hub.group_log(&floor.id, &bo).is_ok());

    // A Smaster on the floor who owns nothing adds nobody, names no owner.
    assert!(!hub.group_view(&floor.id, &cy).unwrap().can_manage);
    assert_eq!(
        hub.add_group_member(&floor.id, &eli, &cy).err(),
        Some(GroupError::NotOwner)
    );
    assert_eq!(
        hub.add_group_owner(&floor.id, &cy_id, &cy).err(),
        Some(GroupError::NotOwner)
    );
    assert_eq!(
        hub.group_log(&floor.id, &cy).err(),
        Some(GroupError::NotOwner)
    );

    // Each owner change is in the floor's record, by name.
    let lines = log_lines(hub, &floor.id);
    assert!(
        lines.contains(&("owner_added".into(), Some("ada-owner".into()))),
        "{lines:?}"
    );
    assert!(
        lines.contains(&("owner_added".into(), Some("bo-owner".into()))),
        "{lines:?}"
    );
}

#[test]
fn only_a_smaster_can_own_a_floor() {
    let f = fixture();
    let hub = &f.hub;
    let root = master(hub);
    let (ada, _) = smaster(hub, "ada-rank");
    let person = member(hub, "fen-person", "user");
    let agent = member(hub, "gus-agent", "agent");
    let floor = hub.create_group("quay", &ada).unwrap();
    hub.add_group_member(&floor.id, &person, &ada).unwrap();
    hub.add_group_member(&floor.id, &agent, &ada).unwrap();

    for who in [&person, &agent] {
        assert_eq!(
            hub.add_group_owner(&floor.id, who, &ada).err(),
            Some(GroupError::NotSmaster)
        );
    }
    let master_id = root.principal_id.clone().unwrap_or_else(|| "master".into());
    assert!(hub.add_group_owner(&floor.id, &master_id, &ada).is_err());
    assert_eq!(owner_ids(hub, &floor.id).len(), 1);

    // A floor the Master founds has no owner: the Master manages it.
    let own = hub.create_group("masters", &root).unwrap();
    assert!(own.owned_by_master);
    assert!(own.owners.is_empty());
}

#[test]
fn the_last_owner_leaving_gives_the_floor_to_the_master() {
    let f = fixture();
    let hub = &f.hub;
    let (ada, ada_id) = smaster(hub, "ada-last");
    let (bo, bo_id) = smaster(hub, "bo-last");
    let floor = hub.create_group("pier", &ada).unwrap();
    hub.add_group_owner(&floor.id, &bo_id, &ada).unwrap();

    // An owner may step down; the other stays owner.
    hub.remove_group_owner(&floor.id, &ada_id, &ada).unwrap();
    assert_eq!(owner_ids(hub, &floor.id), vec![bo_id.clone()]);
    let view = hub.group_view(&floor.id, &ada).unwrap();
    assert!(!view.can_manage, "a former owner is a member now");
    assert_eq!(view.owner_id.as_deref(), Some(bo_id.as_str()));

    // The last one too: the floor is the Master's.
    let view = hub.remove_group_owner(&floor.id, &bo_id, &bo).unwrap();
    assert!(view.owned_by_master);
    assert!(view.owners.is_empty());
    assert_eq!(view.owner_id, None);
    assert!(!hub.group_view(&floor.id, &bo).unwrap().can_manage);
    assert!(hub.group_view(&floor.id, &master(hub)).unwrap().can_manage);
    // Both stay on the floor as members.
    assert_eq!(
        hub.group_view(&floor.id, &master(hub))
            .unwrap()
            .members
            .len(),
        2
    );

    // The Master names an owner again.
    hub.add_group_owner(&floor.id, &ada_id, &master(hub))
        .unwrap();
    assert_eq!(owner_ids(hub, &floor.id), vec![ada_id.clone()]);
    let lines = log_lines(hub, &floor.id);
    assert!(
        lines.contains(&("owner_removed".into(), Some("bo-last".into()))),
        "{lines:?}"
    );
}

#[test]
fn an_owner_is_removed_as_owner_before_it_leaves_the_floor() {
    let f = fixture();
    let hub = &f.hub;
    let (ada, ada_id) = smaster(hub, "ada-stays");
    let (_, bo_id) = smaster(hub, "bo-stays");
    let floor = hub.create_group("dock", &ada).unwrap();
    hub.add_group_owner(&floor.id, &bo_id, &ada).unwrap();

    assert_eq!(
        hub.remove_group_member(&floor.id, &bo_id, &ada).err(),
        Some(GroupError::OwnerStays)
    );
    assert_eq!(
        hub.remove_group_member(&floor.id, &ada_id, &master(hub))
            .err(),
        Some(GroupError::OwnerStays)
    );
    hub.remove_group_owner(&floor.id, &bo_id, &ada).unwrap();
    let view = hub.remove_group_member(&floor.id, &bo_id, &ada).unwrap();
    assert!(!view.members.iter().any(|m| m.principal_id == bo_id));
}

#[test]
fn revoking_a_smaster_ends_its_ownerships_and_keeps_the_other_owners() {
    let f = fixture();
    let hub = &f.hub;
    let (ada, _) = smaster(hub, "ada-revoked");
    let (_, bo_id) = smaster(hub, "bo-kept");
    let shared = hub.create_group("shared", &ada).unwrap();
    hub.add_group_owner(&shared.id, &bo_id, &ada).unwrap();
    let alone = hub.create_group("alone", &ada).unwrap();

    let record = hub
        .smasters()
        .into_iter()
        .find(|r| r.name == "ada-revoked")
        .unwrap();
    hub.revoke_smaster_ref(&record.management_id)
        .unwrap()
        .expect("removed");

    assert_eq!(owner_ids(hub, &shared.id), vec![bo_id.clone()]);
    assert!(
        !hub.group_view(&shared.id, &master(hub))
            .unwrap()
            .owned_by_master
    );
    let alone = hub.group_view(&alone.id, &master(hub)).unwrap();
    assert!(alone.owned_by_master, "nobody is left: the Master's");
    for floor in [&shared.id, &alone.id] {
        let lines = log_lines(hub, floor);
        assert!(
            lines.iter().any(|(action, _)| action == "owner_passed"),
            "{lines:?}"
        );
    }
}

#[test]
fn owners_are_seeded_once_from_the_old_owner_column() {
    let f = fixture();
    let (_, ada_id) = smaster(&f.hub, "ada-seed");
    let path = f.path.clone();
    drop(f.hub);
    // A floor as a server before owners wrote it: `groups.owner` only.
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute(
            "INSERT INTO groups (id, name, founder, owner, created_at) VALUES ('grp_old', 'old', ?1, ?1, 5)",
            [&ada_id],
        )
        .unwrap();
        c.execute(
            "INSERT INTO groups (id, name, founder, owner, created_at) VALUES ('grp_mst', 'mst', 'master', NULL, 6)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO group_members (group_id, principal_id, added_by, added_at) VALUES ('grp_old', ?1, ?1, 5)",
            [&ada_id],
        )
        .unwrap();
    }
    for _ in 0..2 {
        let hub = critical_restart_hub(Arc::new(Store::open(path.to_str()).unwrap()), ROOT);
        assert_eq!(owner_ids(&hub, "grp_old"), vec![ada_id.clone()]);
        assert!(owner_ids(&hub, "grp_mst").is_empty());
        let ada = hub
            .smasters()
            .into_iter()
            .find(|r| r.name == "ada-seed")
            .unwrap();
        assert_eq!(ada.principal_id, ada_id);
    }
    let c = rusqlite::Connection::open(&path).unwrap();
    let rows: i64 = c
        .query_row("SELECT count(*) FROM group_owners", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1, "seeded once");
}
