//! Who may enter a loca has one answer: what the coworker code asks by a person's principal is what the door tells that person's own session.

use std::sync::Arc;

use super::super::{EnterDecision, Hub};
use super::{admit_with_key, critical_admin_session, critical_restart_hub};
use crate::store::Store;

const ROOT: &str = "person-door-root";

struct Person {
    name: &'static str,
    principal: String,
    session: String,
}

#[test]
fn the_door_asked_by_principal_answers_as_it_does_to_the_persons_session() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("door.db").to_str()).unwrap());
    let hub = critical_restart_hub(store, ROOT);
    let master_session = critical_admin_session(&hub, ROOT);
    let master = hub.resolve_authority(Some(ROOT), None);
    let loft = hub.create_group("Loft", &master).unwrap().id;
    hub.create_loca("yard", &master, None).unwrap();
    hub.create_loca_in("attic", &master, None, Some(&loft))
        .unwrap();

    let mut people = vec![Person {
        name: "master",
        principal: master.principal_id.clone().unwrap(),
        session: master_session,
    }];
    for name in ["guest", "seated", "operator", "floorer", "barred"] {
        let (member, key) = admit_with_key(&hub, name, "user", "master");
        let principal = hub.member_principal(&member.id).unwrap();
        match name {
            "seated" => drop(
                hub.invite_member_to_room(&member.id, "yard", "master")
                    .unwrap(),
            ),
            "operator" => drop(
                hub.appoint_loca_operator("yard", &principal, &master)
                    .unwrap(),
            ),
            "floorer" => drop(hub.add_group_member(&loft, &principal, &master).unwrap()),
            "barred" => {
                hub.invite_member_to_room(&member.id, "yard", "master")
                    .unwrap();
                hub.add_group_member(&loft, &principal, &master).unwrap();
            }
            _ => {}
        }
        let session = critical_admin_session(&hub, &key);
        people.push(Person {
            name,
            principal,
            session,
        });
    }
    for name in ["deputy", "barred-deputy"] {
        let code = hub.add_smaster(name).unwrap();
        people.push(Person {
            name,
            principal: hub.smaster_for_code(Some(&code)).unwrap().principal_id,
            session: critical_admin_session(&hub, &code),
        });
    }
    {
        use crate::sync::RecoverMutex;
        let mut rooms = hub.rooms.lock_or_recover();
        for room in ["yard", "attic"] {
            let banned = &mut rooms.get_mut(room).unwrap().banned;
            banned.insert("barred".into());
            banned.insert("barred-deputy".into());
        }
    }

    use EnterDecision::{Allowed, Banned, Denied};
    // (who, a Ground loca, a floor's loca)
    let expected = [
        ("master", Allowed, Allowed),
        ("guest", Denied, Denied),
        ("seated", Allowed, Denied),
        ("operator", Allowed, Denied),
        ("floorer", Denied, Allowed),
        ("barred", Banned, Banned),
        // A Smaster's rank opens Ground, never a floor they are not on.
        ("deputy", Allowed, Denied),
        ("barred-deputy", Banned, Denied),
    ];
    assert_eq!(people.len(), expected.len());
    for (who, yard, attic) in expected {
        let person = people.iter().find(|p| p.name == who).unwrap();
        for (room, want) in [("yard", yard), ("attic", attic)] {
            let session = hub.session_identity(Some(&person.session));
            let told = hub.enter_decision(room, None, None, session.as_ref(), None);
            assert_eq!(told, want, "the door, to {who}'s session in {room}");
            assert_eq!(
                hub.person_door(room, &person.principal),
                told,
                "the door, asked about {who} in {room}"
            );
        }
        // Were the floor's loca on Ground: a rank enters it, a ban holds.
        let moved = match who {
            "master" | "deputy" => Allowed,
            "barred" | "barred-deputy" => Banned,
            _ => Denied,
        };
        assert_eq!(
            hub.person_door_on_ground("attic", &person.principal),
            moved,
            "{who}, were attic on Ground"
        );
    }
    assert_eq!(hub.person_door("yard", "pr_nobody"), Denied);
}

/// The seat list offers what the door and the pass would do: Open where the
/// door lets its coworker in, Join where only the pass does.
#[test]
fn a_seat_says_whether_its_coworker_may_open_or_join_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("seat.db").to_str()).unwrap());
    let hub = critical_restart_hub(store, ROOT);
    let master = hub.resolve_authority(Some(ROOT), None);
    let (agent, _) = admit_with_key(&hub, "tern-seat", "agent", "master");
    let (human, key) = admit_with_key(&hub, "wren-seat", "user", "master");
    let agent_id = hub.member_principal(&agent.id).unwrap();
    let human_id = hub.member_principal(&human.id).unwrap();
    hub.set_coworker(&master, &agent_id, Some(&human_id))
        .unwrap();
    hub.create_loca("den", &master, None).unwrap();
    assert!(hub
        .apply_building_settings(
            &master,
            super::super::SettingsChange {
                rules: Some(true),
                ..Default::default()
            }
        )
        .is_ok());
    let token = critical_admin_session(&hub, &key);
    let wren = hub.resolve_authority(Some(&token), None);
    let wren = if wren.principal_id.is_some() {
        wren
    } else {
        hub.resolve_authority(None, Some(&token))
    };
    hub.call_member_to_room(&agent.id, "den", &wren).unwrap();
    let offered = |viewer| {
        let view = hub.coworker_agents(viewer, false).unwrap();
        let seat = view["agents"][0]["seats"][0].clone();
        assert_eq!(seat["loca"], "den", "{view}");
        (seat["can_open"].as_bool(), seat["can_join"].as_bool())
    };
    assert_eq!(offered(&wren), (Some(false), Some(true)), "only the pass");
    hub.coworker_pass_join(&wren, &agent_id, "den").unwrap();
    assert_eq!(offered(&wren), (Some(true), Some(false)), "seated there");
}

/// Not asked of an inactive person: the door would end their session too.
#[test]
fn a_suspended_person_enters_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("gone.db").to_str()).unwrap());
    let hub: Hub = critical_restart_hub(store, ROOT);
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.create_loca("yard", &master, None).unwrap();
    let (member, _) = admit_with_key(&hub, "away", "user", "master");
    let principal = hub.member_principal(&member.id).unwrap();
    hub.invite_member_to_room(&member.id, "yard", "master")
        .unwrap();
    assert!(hub.person_door("yard", &principal).is_allowed());
    assert!(hub.set_member_suspended(&member.id, true, "test").unwrap());
    assert!(!hub.person_door("yard", &principal).is_allowed());
}
