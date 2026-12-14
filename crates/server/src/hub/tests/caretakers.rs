//! The caretaker binding through the hub: an older database binds the agent
//! that wears the configured name at its first start, once; a revoke ends
//! it; a newcomer under the name, a person under it and a restart bind
//! nothing.

use std::sync::Arc;

use std::sync::atomic::Ordering;

use protocol::{ReminderRecipient, RoomSettings};

use super::super::{Approve, Hub, HubConfig, JoinRequestCreate};
use crate::store::Store;

const ROOT: &str = "caretakers-fixture-root";

fn hub_on(store: Arc<Store>) -> Hub {
    hub_named(store, &["loca-care"])
}

/// A hub whose `LOCA_CARETAKERS` is `names`.
fn hub_named(store: Arc<Store>, names: &[&str]) -> Hub {
    Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: true,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: names.iter().map(|name| name.to_string()).collect(),
        },
        store,
        RoomSettings::default(),
        1,
    )
}

fn open(path: &str) -> Arc<Store> {
    Arc::new(Store::open(Some(path)).expect("store"))
}

/// The database as a server from before bindings left it.
fn drop_bindings(path: &str) {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("DROP TABLE caretakers")
        .unwrap();
}

/// A database from before bindings: a `loca-care` agent and no
/// `caretakers` table. The first start binds that agent, a second start
/// writes nothing more.
#[test]
fn an_older_database_binds_its_caretaker_at_the_first_start_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("older.db").to_string_lossy().to_string();
    let member = open(&path)
        .add_member("mb_older-care", "loca-care", "agent", 1_000, "master")
        .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE caretakers")
        .unwrap();

    let store = open(&path);
    assert!(store.caretaker_bindings().unwrap().is_empty());
    let hub = hub_on(store.clone());
    assert!(
        hub.caretaker(&member.id).is_some(),
        "bound at the first start"
    );
    let rows = store.caretaker_bindings().unwrap();
    assert_eq!(
        rows,
        vec![(member.principal_id.clone().unwrap(), "loca-care".into())]
    );
    drop(hub);

    let store = open(&path);
    let hub = hub_on(store.clone());
    assert!(hub.caretaker(&member.id).is_some(), "still bound");
    assert_eq!(store.caretaker_bindings().unwrap(), rows, "nothing new");
}

/// A revoked caretaker loses everything, and neither an agent admitted
/// under its name afterwards nor a restart makes that agent the caretaker.
#[test]
fn a_revoke_ends_the_binding_and_nothing_takes_it_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("revoke.db").to_string_lossy().to_string();
    let hub = hub_on(open(&path));
    let first = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&first.id).is_some());
    assert_eq!(hub.caretaker_names(), vec!["loca-care".to_string()]);

    assert!(hub.revoke_member(&first.id).unwrap());
    assert!(hub.caretaker(&first.id).is_none());
    assert!(hub.caretaker_names().is_empty());

    let second = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert_ne!(second.id, first.id);
    assert!(hub.caretaker(&second.id).is_none());
    assert!(!hub.summons_caretaker("loca-care"));
    drop(hub);

    let hub = hub_on(open(&path));
    assert!(
        hub.caretaker(&second.id).is_none(),
        "a restart binds nothing"
    );
}

/// A person who wears the name in a database from before is not bound, and
/// a person is not admitted under it.
#[test]
fn a_person_is_never_the_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("person.db").to_string_lossy().to_string();
    let person = open(&path)
        .add_member("mb_person-care", "loca-care", "user", 1_000, "master")
        .unwrap();
    let hub = hub_on(open(&path));
    assert!(hub.caretaker(&person.id).is_none());
    assert!(hub
        .caretaker_by_principal(person.principal_id.as_deref().unwrap())
        .is_none());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh.db").to_string_lossy().to_string();
    let hub = hub_on(open(&path));
    assert!(hub.admit_member("loca-care", "user", "master").is_err());
    assert!(hub.admit_member("Loca-Care", "agent", "master").is_err());
}

/// A memory-only Building binds by membership the same way.
#[test]
fn a_memory_only_building_binds_the_first_agent_too() {
    let hub = hub_on(Arc::new(Store::open(None).unwrap()));
    let first = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&first.id).is_some());
    assert!(hub.revoke_member(&first.id).unwrap());
    let second = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&second.id).is_none());
}

/// A name taken out of `LOCA_CARETAKERS` makes nobody the caretaker; its
/// binding stays on disk, so configuring it again brings back the same
/// identity, never whoever wears the name.
#[test]
fn a_name_taken_out_of_the_configuration_makes_nobody_the_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("deconfigured.db")
        .to_string_lossy()
        .to_string();
    let hub = hub_on(open(&path));
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&care.id).is_some());
    drop(hub);

    let store = open(&path);
    let hub = hub_named(store.clone(), &[]);
    assert!(hub.caretaker(&care.id).is_none(), "no longer configured");
    assert!(hub.caretaker_names().is_empty());
    assert_eq!(store.caretaker_bindings().unwrap().len(), 1, "kept on disk");
    drop(hub);

    let hub = hub_on(open(&path));
    assert!(
        hub.caretaker(&care.id).is_some(),
        "configured again: the same one"
    );
}

/// A database upgraded after its caretaker was revoked: nobody active wears
/// the name, so the start binds the revoked principal that wore it (a
/// tombstone), and the next agent admitted under the name is not bound.
#[test]
fn an_older_database_whose_caretaker_was_revoked_binds_no_newcomer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("revoked-before.db")
        .to_string_lossy()
        .to_string();
    let hub = hub_on(open(&path));
    let first = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.revoke_member(&first.id).unwrap());
    drop(hub);
    drop_bindings(&path);

    let store = open(&path);
    let hub = hub_on(store.clone());
    assert_eq!(
        store.caretaker_bindings().unwrap(),
        vec![(first.principal_id.clone().unwrap(), "loca-care".into())],
        "the revoked principal holds the name"
    );
    assert!(hub.caretaker_names().is_empty());
    let second = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&second.id).is_none());
}

/// A caretaker suspended at the first start is bound all the same: it is no
/// caretaker while suspended, it is again once resumed, and its revoke
/// leaves nothing for a newcomer.
#[test]
fn a_caretaker_suspended_at_the_first_start_is_bound_and_resumes_as_the_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("suspended.db")
        .to_string_lossy()
        .to_string();
    let hub = hub_on(open(&path));
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.set_member_suspended(&care.id, true, "away").unwrap());
    drop(hub);
    drop_bindings(&path);

    let hub = hub_on(open(&path));
    assert!(hub.caretaker(&care.id).is_none(), "suspended");
    assert!(hub.set_member_suspended(&care.id, false, "").unwrap());
    assert!(
        hub.caretaker(&care.id).is_some(),
        "resumed, without a restart"
    );
    assert!(hub.revoke_member(&care.id).unwrap());
    let newcomer = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&newcomer.id).is_none());
}

/// A join request of a person under a caretaker name is refused when it is
/// filed, and refused at approval when it was filed before the name was
/// configured; the caretaker can still be admitted under its name.
#[test]
fn a_join_request_cannot_seat_a_person_under_the_caretakers_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("join.db").to_string_lossy().to_string();
    let ip: std::net::IpAddr = "10.0.0.9".parse().unwrap();
    let hub = hub_named(open(&path), &[]);
    let filed = match hub.create_join_request("loca-care", "user", ip) {
        JoinRequestCreate::Created { request_id, .. } => request_id,
        other => panic!("not filed: {other:?}"),
    };
    drop(hub);

    let hub = hub_on(open(&path));
    hub.mint_admission_stock(2, 3_600_000, None);
    assert_eq!(
        hub.approve_join_request(&filed, "master", None),
        Approve::NameWorn
    );
    assert!(hub.member_by_name("loca-care").is_none());
    assert!(hub.deny_join_request(&filed, "master"));
    assert!(matches!(
        hub.create_join_request("loca-care", "user", ip),
        JoinRequestCreate::NameWorn
    ));
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&care.id).is_some());
}

/// The upgrade end to end, three databases from before bindings: an active
/// caretaker is bound; a revoked one holds its name; a person wearing the
/// name is not bound, and nobody can be admitted under it while it wears it.
#[test]
fn the_upgrade_binds_an_active_caretaker_holds_a_revoked_ones_name_and_skips_a_person() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().to_string();

    let active = path("active.db");
    let care = open(&active)
        .add_member("mb_active-care", "loca-care", "agent", 1_000, "master")
        .unwrap();
    drop_bindings(&active);
    let hub = hub_on(open(&active));
    assert!(hub.caretaker(&care.id).is_some());
    assert_eq!(hub.caretaker_names(), vec!["loca-care".to_string()]);

    let revoked = path("revoked.db");
    let store = open(&revoked);
    let gone = store
        .add_member("mb_gone-care", "loca-care", "agent", 1_000, "master")
        .unwrap();
    store.revoke_member_cascade(&gone.id, 2_000).unwrap();
    drop(store);
    drop_bindings(&revoked);
    let store = open(&revoked);
    let hub = hub_on(store.clone());
    assert_eq!(
        store.caretaker_bindings().unwrap(),
        vec![(gone.principal_id.unwrap(), "loca-care".into())]
    );
    let later = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&later.id).is_none());

    let person = path("person.db");
    let wearer = open(&person)
        .add_member("mb_person-care", "loca-care", "user", 1_000, "master")
        .unwrap();
    drop_bindings(&person);
    let store = open(&person);
    let hub = hub_on(store.clone());
    assert!(hub.caretaker(&wearer.id).is_none());
    assert!(
        store.caretaker_bindings().unwrap().is_empty(),
        "a person is not bound"
    );
    assert!(
        hub.caretaker_names().is_empty(),
        "a person's lines wear no badge"
    );
    assert!(!hub.summons_caretaker("loca-care"));
    let (found, key) = hub
        .admit_member_once("loca-care", "agent", "master")
        .unwrap();
    assert_eq!(
        (found.id, key),
        (wearer.id, None),
        "the person still wears it"
    );
}

/// Defensive: the start-up clean-up of the reserved loca does not take a
/// bound caretaker's seat that an older server left standing through a
/// suspension. (Suspension itself ends the Care seat: see
/// `suspension_ends_the_care_seat_and_resume_does_not_restore_it`.)
#[test]
fn the_start_up_clean_up_keeps_a_care_seat_an_older_server_left_a_suspended_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seat.db").to_string_lossy().to_string();
    let hub = hub_on(open(&path));
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    hub.invite_member_to_room(&care.id, "iye", "master")
        .expect("Care seat");
    let principal = care.principal_id.clone().unwrap();
    assert!(hub.set_member_suspended(&care.id, true, "away").unwrap());
    drop(hub);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE invites SET revoked_at = NULL WHERE member_id = ?1",
            [&care.id],
        )
        .unwrap();

    let hub = hub_on(open(&path));
    assert!(hub.caretaker(&care.id).is_none(), "suspended");
    assert!(
        hub.principal_holds_invite("iye", &principal),
        "the restart keeps it"
    );
    assert!(hub.set_member_suspended(&care.id, false, "").unwrap());
    assert!(hub.caretaker(&care.id).is_some());
    assert!(hub.principal_holds_invite("iye", &principal));
}

/// An agent that wears a revoked caretaker's name is an ordinary member, and
/// like any member it acknowledges its own reminders: a row that records its
/// owner's principal is decided by that principal alone.
#[test]
fn an_agent_wearing_a_revoked_caretakers_name_acks_its_own_reminder() {
    let _clock = super::TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(|lock| lock.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut hub = Hub::build(
        HubConfig {
            admin_token: "MASTER".into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: ["loca-care".to_string()].into_iter().collect(),
        },
        open(dir.path().join("ack.db").to_str().unwrap()),
        RoomSettings {
            care_silence_secs: 1,
            care_cooldown_secs: 0,
            care_max_attempts: 3,
            care_recipient: ReminderRecipient::All,
            ..RoomSettings::default()
        },
        1,
    );
    hub.now_ms = super::test_now_ms;
    super::TEST_NOW.store(1_000, Ordering::Relaxed);
    hub.create_loca("proj", &hub.resolve_authority(Some("MASTER"), None), None)
        .expect("loca");
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.revoke_member(&care.id).unwrap());
    let newcomer = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&newcomer.id).is_none());
    let alice = hub.admit_member("alice", "agent", "master").unwrap();
    for member in [&newcomer, &alice] {
        hub.invite_member_to_room(&member.id, "proj", "master")
            .unwrap();
    }
    super::arm_silence(&hub, "proj", "alice");
    super::TEST_NOW.store(5_000, Ordering::Relaxed);
    hub.tick_care();

    let principal = newcomer.principal_id.clone().unwrap();
    let own = hub
        .pending_care_scoped("proj", "loca-care", Some(&principal))
        .into_iter()
        .find(|signal| signal.owner_principal_id.as_deref() == Some(principal.as_str()))
        .expect("its own per-member reminder");
    assert!(hub
        .ack_care(&own.id, "loca-care", Some(&principal))
        .unwrap());
    assert!(hub
        .pending_care_scoped("proj", "loca-care", Some(&principal))
        .is_empty());
}

/// An upgrade where a person wears the name from before still holds the
/// name for the agent that wore it last: once the person is revoked, the
/// next agent admitted under the name is not the caretaker.
#[test]
fn an_upgrade_where_a_person_wears_the_name_still_holds_it_for_the_former_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("person-then.db")
        .to_string_lossy()
        .to_string();
    let hub = hub_on(open(&path));
    let real = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.revoke_member(&real.id).unwrap());
    drop(hub);
    drop_bindings(&path);
    let person = open(&path)
        .add_member("mb_person-under-name", "loca-care", "user", 5_000, "master")
        .unwrap();

    let store = open(&path);
    let hub = hub_on(store.clone());
    assert_eq!(
        store.caretaker_bindings().unwrap(),
        vec![(real.principal_id.clone().unwrap(), "loca-care".into())]
    );
    assert!(hub.revoke_member(&person.id).unwrap());
    let newcomer = hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker(&newcomer.id).is_none());
}

/// A caretaker is admitted only by a rank at `/members`: a join request for
/// a caretaker name is refused for an agent too, filed or approved.
#[test]
fn a_join_request_cannot_take_a_caretaker_name_as_an_agent_either() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("join-agent.db")
        .to_string_lossy()
        .to_string();
    let ip: std::net::IpAddr = "10.0.0.9".parse().unwrap();
    let hub = hub_named(open(&path), &[]);
    let filed = match hub.create_join_request("loca-care", "agent", ip) {
        JoinRequestCreate::Created { request_id, .. } => request_id,
        other => panic!("not filed: {other:?}"),
    };
    drop(hub);

    let hub = hub_on(open(&path));
    hub.mint_admission_stock(2, 3_600_000, None);
    assert_eq!(
        hub.approve_join_request(&filed, "master", None),
        Approve::NameWorn
    );
    assert!(hub.member_by_name("loca-care").is_none());
    assert!(hub.deny_join_request(&filed, "master"));
    assert!(matches!(
        hub.create_join_request("loca-care", "agent", ip),
        JoinRequestCreate::NameWorn
    ));
}
/// A summons is answered only by the principal it records: the outbox row
/// of a caretaker's summons is read by that principal, never by its name.
#[test]
fn a_summons_row_is_read_by_the_principal_it_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("summons.db").to_string_lossy().to_string();
    let store = open(&path);
    let signal = protocol::CareSignal {
        id: "summon:kll:7:loca-care".into(),
        attention_id: "attention:kll:summon:7:loca-care".into(),
        room: "iye".into(),
        source_room: "kll".into(),
        reason: protocol::CareReason::DirectSummon,
        audience: protocol::AttentionAudience::Person {
            name: "loca-care".into(),
        },
        owner: Some("loca-care".into()),
        owner_principal_id: Some("pr_first".into()),
        group: None,
        target: Some("loca-care".into()),
        participants: vec![],
        subject: "summoned".into(),
        created_by: "visitor".into(),
        context: vec![],
        attempt: 1,
        at: 1_000,
        escalated: false,
        state: protocol::ReminderState::Running,
    };
    store.enqueue_care("iye", &signal).unwrap();
    let read = |principal: Option<&str>| {
        store
            .care_delivery(&signal.id, "loca-care", principal)
            .unwrap()
            .is_some()
    };
    assert!(read(Some("pr_first")));
    assert!(!read(Some("pr_second")), "another principal under the name");
    assert!(!read(None));
}

/// Suspension ends the caretaker's Care seat (PRINCIPLES, AUTH-14), and
/// Resume does not restore it, with a restart or without: after Resume the
/// Master calls the caretaker into Care again.
#[test]
fn suspension_ends_the_care_seat_and_resume_does_not_restore_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("suspend-seat.db")
        .to_string_lossy()
        .to_string();
    let hub = hub_on(open(&path));
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    hub.invite_member_to_room(&care.id, "iye", "master")
        .expect("Care seat");
    let principal = care.principal_id.clone().unwrap();
    assert!(hub.set_member_suspended(&care.id, true, "away").unwrap());
    assert!(hub.set_member_suspended(&care.id, false, "").unwrap());
    assert!(!hub.principal_holds_invite("iye", &principal));
    drop(hub);
    let hub = hub_on(open(&path));
    assert!(hub.caretaker(&care.id).is_some());
    assert!(!hub.principal_holds_invite("iye", &principal));
    hub.invite_member_to_room(&care.id, "iye", "master")
        .expect("the Master calls it into Care again");
    assert!(hub.principal_holds_invite("iye", &principal));
}

/// Each delivery is decided by its own outbox row: an older delivery of a
/// caretaker's attention that records no principal is acknowledged only by
/// the identity bound to the name, never by a newcomer under the name, even
/// after a retry recorded the principal on the attention.
#[test]
fn an_older_delivery_without_a_principal_is_acked_only_by_the_bound_caretaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("older-delivery.db")
        .to_string_lossy()
        .to_string();
    let store = open(&path);
    let hub = hub_on(store.clone());
    hub.create_loca("proj", &hub.resolve_authority(Some(ROOT), None), None)
        .expect("loca");
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    let real = care.principal_id.clone().unwrap();
    let delivery = |id: &str, principal: Option<String>| protocol::CareSignal {
        id: id.into(),
        attention_id: "attention:proj:legacy-wait".into(),
        room: "proj".into(),
        source_room: String::new(),
        reason: protocol::CareReason::GoalReminder,
        audience: protocol::AttentionAudience::Lead,
        owner: Some("loca-care".into()),
        owner_principal_id: principal,
        group: None,
        target: None,
        participants: vec![],
        subject: "stalled".into(),
        created_by: "care".into(),
        context: vec![],
        attempt: 1,
        at: 1_000,
        escalated: false,
        state: protocol::ReminderState::Running,
    };
    // Attempt 1 recorded no principal; the retry recorded the caretaker's.
    store
        .enqueue_care("iye", &delivery("delivery_old", None))
        .unwrap();
    store
        .enqueue_care("iye", &delivery("delivery_new", Some(real)))
        .unwrap();
    assert!(hub.revoke_member(&care.id).unwrap());
    let newcomer = hub.admit_member("loca-care", "agent", "master").unwrap();
    let principal = newcomer.principal_id.clone().unwrap();
    assert!(!hub
        .ack_care("delivery_new", "loca-care", Some(&principal))
        .unwrap());
    assert!(
        !hub.ack_care("delivery_old", "loca-care", Some(&principal))
            .unwrap(),
        "the older delivery is not the newcomer's"
    );
}
