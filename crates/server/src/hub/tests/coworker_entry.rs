//! Coworker entry requests in the hub, on a clock the test moves: a call
//! that would seat an agent where its coworker is not waits once, ends by
//! itself after 72 hours, and once accepted seats both, the coworker by the
//! pass; turning the switch off ends that pass seat and keeps the agent's.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::super::{authority_from_principal, Hub};
use super::{critical_restart_hub, test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::hub::coworkers::rules::{Gate, RulesError};
use crate::store::{EntryState, Store};

const ROOT: &str = "entry-fixture-root";
const HOUR_MS: u64 = 60 * 60 * 1000;

struct Fixture {
    hub: Hub,
    agent_member: String,
    agent: String,
    human_member: String,
    human: String,
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("rover-entry", "agent", "master").unwrap();
    let human = hub.admit_member("wren-entry", "user", "master").unwrap();
    let agent_principal = hub.member_principal(&agent.id).unwrap();
    let human_principal = hub.member_principal(&human.id).unwrap();
    hub.set_coworker(&master, &agent_principal, Some(&human_principal))
        .unwrap();
    hub.create_loca("atelier", &master, None).unwrap();
    Fixture {
        hub,
        agent_member: agent.id,
        agent: agent_principal,
        human_member: human.id,
        human: human_principal,
        path,
        _dir: dir,
    }
}

#[test]
fn a_call_waits_once_expires_after_72_hours_and_once_accepted_seats_both() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);

    // Off: the call goes ahead as it always has.
    assert_eq!(
        hub.coworker_call_gate(&f.agent_member, "atelier", &master),
        Ok(Gate::Open)
    );
    assert!(turn(hub, &master, true).unwrap());

    // A person is never asked for; the agent is, once.
    assert_eq!(
        hub.coworker_call_gate(&f.human_member, "atelier", &master),
        Ok(Gate::Open)
    );
    let Ok(Gate::Pending(first)) = hub.coworker_call_gate(&f.agent_member, "atelier", &master)
    else {
        panic!("the call waits for the coworker");
    };
    assert_eq!(
        hub.coworker_call_gate(&f.agent_member, "atelier", &master),
        Ok(Gate::Pending(first)),
        "a second call finds the first request"
    );

    // Unanswered for 72 hours, it ends by itself; nobody is seated.
    TEST_NOW.fetch_add(72 * HOUR_MS - 1, Ordering::Relaxed);
    hub.expire_coworker_entry_requests();
    assert_eq!(
        hub.store.entry_request(first).unwrap().unwrap().state,
        EntryState::Pending
    );
    TEST_NOW.fetch_add(1, Ordering::Relaxed);
    hub.expire_coworker_entry_requests();
    assert_eq!(
        hub.store.entry_request(first).unwrap().unwrap().state,
        EntryState::Expired
    );
    assert!(!hub.principal_holds_invite("atelier", &f.agent));
    let human = authority_from_principal(hub.store.active_principal(&f.human)).unwrap();
    assert_eq!(
        hub.answer_entry_request(&human, &first.to_string(), true),
        Err(RulesError::NoSuchRequest),
        "an expired request cannot be accepted"
    );

    // Asked again, the coworker accepts: both sit, the coworker by the pass.
    let Ok(Gate::Pending(second)) = hub.coworker_call_gate(&f.agent_member, "atelier", &master)
    else {
        panic!("a new request");
    };
    assert_ne!(first, second);
    hub.answer_entry_request(&human, &second.to_string(), true)
        .unwrap();
    assert!(hub.principal_holds_invite("atelier", &f.agent));
    assert!(hub.principal_holds_invite("atelier", &f.human));
    // Seated together, a later call is no request.
    assert_eq!(
        hub.coworker_call_gate(&f.agent_member, "atelier", &master),
        Ok(Gate::Open)
    );

    // Off: the pass seat ends, the agent's seat from the call stays.
    assert!(turn(hub, &master, false).unwrap());
    assert!(!hub.principal_holds_invite("atelier", &f.human));
    assert!(hub.principal_holds_invite("atelier", &f.agent));
}

#[test]
fn a_request_whose_coworker_changed_ends_as_gone() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    turn(hub, &master, true).unwrap();
    let Ok(Gate::Pending(id)) = hub.coworker_call_gate(&f.agent_member, "atelier", &master) else {
        panic!("the call waits");
    };
    // The Master clears the relation: the request no longer stands.
    hub.set_coworker(&master, &f.agent, None).unwrap();
    hub.expire_coworker_entry_requests();
    assert_eq!(
        hub.store.entry_request(id).unwrap().unwrap().state,
        EntryState::Gone
    );
    // Now the Master is the coworker: the Master's own call goes ahead and
    // lets the agent in (review 3, decision 1).
    assert_eq!(
        hub.coworker_call_gate(&f.agent_member, "atelier", &master),
        Ok(Gate::Granted(crate::store::MASTER_GRANT.into()))
    );
}

fn human_of(f: &Fixture) -> crate::hub::RequestAuthority {
    authority_from_principal(f.hub.store.active_principal(&f.human)).unwrap()
}

/// Review 1, finding 5: an accept claimed while the switch was on, whose
/// seats are given after the switch went off, leaves no pass seat behind:
/// the off ended the pass seats before this one existed.
#[test]
fn an_accept_overtaken_by_the_switch_going_off_leaves_no_pass_seat() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    turn(hub, &master, true).unwrap();
    let Ok(Gate::Pending(id)) = hub.coworker_call_gate(&f.agent_member, "atelier", &master) else {
        panic!("the call waits");
    };
    // The accept's claim lands...
    assert!(hub
        .store
        .end_entry_request(id, EntryState::Accepted, &f.human, hub.now(), &[], true)
        .unwrap()
        .is_some());
    // ...the switch goes off before its seats are given...
    assert!(turn(hub, &master, false).unwrap());
    // ...and giving them now seats no coworker by a pass that is off.
    let req = hub.store.entry_request(id).unwrap().unwrap();
    let _ = hub.give_entry(&req, &f.human);
    assert!(
        !hub.principal_holds_invite("atelier", &f.human),
        "no pass seat outlives the switch"
    );
}

/// Review 1, finding 5: a request is never filed, and never claimed as
/// accepted, while the switch is off.
#[test]
fn nothing_is_filed_or_accepted_while_the_switch_is_off() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    turn(hub, &master, true).unwrap();
    let Ok(Gate::Pending(id)) = hub.coworker_call_gate(&f.agent_member, "atelier", &master) else {
        panic!("the call waits");
    };
    // The switch row alone goes (as a turn racing this answer would).
    rusqlite::Connection::open(&f.path)
        .unwrap()
        .execute_batch("DELETE FROM building_settings WHERE key = 'coworker_rules'")
        .unwrap();
    assert!(hub
        .store
        .end_entry_request(id, EntryState::Accepted, &f.human, hub.now(), &[], true)
        .unwrap()
        .is_none());
    assert_eq!(
        hub.answer_entry_request(&human_of(&f), &id.to_string(), true),
        Err(RulesError::RulesOff)
    );
    assert!(!hub.principal_holds_invite("atelier", &f.agent));
    // A call now is an ordinary call: no request is filed.
    assert_eq!(
        hub.coworker_call_gate(&f.agent_member, "atelier", &master),
        Ok(Gate::Open)
    );
}

/// Review 1, finding 5: a request whose agent, coworker or target cannot be
/// read is kept, not ended as gone.
#[test]
fn a_request_that_cannot_be_read_is_kept_not_ended() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keep.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("rover-keep", "agent", "master").unwrap();
    let human = hub.admit_member("wren-keep", "user", "master").unwrap();
    let agent_principal = hub.member_principal(&agent.id).unwrap();
    let human_principal = hub.member_principal(&human.id).unwrap();
    hub.set_coworker(&master, &agent_principal, Some(&human_principal))
        .unwrap();
    hub.create_loca("atelier", &master, None).unwrap();
    turn(&hub, &master, true).unwrap();
    let Ok(Gate::Pending(id)) = hub.coworker_call_gate(&agent.id, "atelier", &master) else {
        panic!("the call waits");
    };
    let side = rusqlite::Connection::open(&path).unwrap();
    side.execute_batch("ALTER TABLE coworkers RENAME TO coworkers_away")
        .unwrap();
    hub.expire_coworker_entry_requests();
    side.execute_batch("ALTER TABLE coworkers_away RENAME TO coworkers")
        .unwrap();
    assert_eq!(
        hub.store.entry_request(id).unwrap().unwrap().state,
        EntryState::Pending,
        "an unreadable relation keeps the request"
    );
}

/// Review 1, finding 5: a floor accept puts both on the floor or neither.
#[test]
fn a_floor_accept_puts_both_on_the_floor_or_neither() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("floor.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("rover-floor", "agent", "master").unwrap();
    let human = hub.admit_member("wren-floor", "user", "master").unwrap();
    let agent_principal = hub.member_principal(&agent.id).unwrap();
    let human_principal = hub.member_principal(&human.id).unwrap();
    hub.set_coworker(&master, &agent_principal, Some(&human_principal))
        .unwrap();
    let floor = hub.create_group("Loft", &master).unwrap().id;
    turn(&hub, &master, true).unwrap();
    let Ok(Gate::Pending(id)) = hub.coworker_floor_gate(&floor, &agent_principal, &master) else {
        panic!("the floor add waits");
    };
    // The agent's row cannot be written: the human's must not stay alone.
    let side = rusqlite::Connection::open(&path).unwrap();
    side.execute_batch(&format!(
        "CREATE TRIGGER refuse_agent BEFORE INSERT ON group_members
           WHEN NEW.principal_id = '{agent_principal}'
           BEGIN SELECT RAISE(ABORT, 'refused'); END;"
    ))
    .unwrap();
    let as_human = authority_from_principal(hub.store.active_principal(&human_principal)).unwrap();
    assert!(hub
        .answer_entry_request(&as_human, &id.to_string(), true)
        .is_err());
    assert!(!hub.on_floor(&floor, &human_principal), "neither joined");
    assert!(!hub.on_floor(&floor, &agent_principal));
    assert_eq!(
        hub.store.entry_request(id).unwrap().unwrap().state,
        EntryState::Pending,
        "the request waits again"
    );
    side.execute_batch("DROP TRIGGER refuse_agent").unwrap();
    hub.answer_entry_request(&as_human, &id.to_string(), true)
        .unwrap();
    assert!(hub.on_floor(&floor, &human_principal) && hub.on_floor(&floor, &agent_principal));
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

fn pass_rows(path: &std::path::Path) -> i64 {
    rusqlite::Connection::open(path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM coworker_pass_seats", [], |r| r.get(0))
        .unwrap()
}

/// Review 2, L5: a pass seat is ended by the issuer it was given with, so
/// a change of the coworker's role after the seat does not keep it.
#[test]
fn a_pass_seat_ends_by_its_own_issuer_whatever_the_coworker_became() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.invite_member_to_room(&f.agent_member, "atelier", "master")
        .unwrap();
    turn(hub, &master, true).unwrap();
    // The pass opens what the coworker let its agent into (review 3).
    hub.grant_coworker_access(&f.agent, crate::store::Place::Loca("atelier"), &f.human);
    hub.coworker_pass_join(&human_of(&f), &f.agent, "atelier")
        .unwrap();
    assert!(hub.principal_holds_invite("atelier", &f.human));
    rusqlite::Connection::open(&f.path)
        .unwrap()
        .execute(
            "UPDATE principals SET building_role = 'smaster' WHERE id = ?1",
            [&f.human],
        )
        .unwrap();
    turn(hub, &master, false).unwrap();
    assert!(
        !hub.principal_holds_invite("atelier", &f.human),
        "the pass seat ended by the issuer it carries"
    );
    assert!(hub.principal_holds_invite("atelier", &f.agent));
}

/// Review 2, L5: a pass seat that ends another way leaves no record that
/// a later switch-off could act on.
#[test]
fn a_pass_seat_ended_otherwise_leaves_no_record() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.invite_member_to_room(&f.agent_member, "atelier", "master")
        .unwrap();
    turn(hub, &master, true).unwrap();
    // The pass opens what the coworker let its agent into (review 3).
    hub.grant_coworker_access(&f.agent, crate::store::Place::Loca("atelier"), &f.human);
    hub.coworker_pass_join(&human_of(&f), &f.agent, "atelier")
        .unwrap();
    assert_eq!(pass_rows(&f.path), 1);
    let seat = hub.invites_of_principal_in("atelier", &f.human).remove(0);
    hub.revoke_invite_by_hash(&seat.secret_hash).unwrap();
    assert_eq!(pass_rows(&f.path), 0, "the record went with the seat");
}

/// Round 4, item 1: the floor write every internal path uses (a Master
/// Agent's admission among them) puts no ruled agent on a floor its
/// coworker is not on while the rules are on.
#[test]
fn no_internal_floor_write_puts_an_agent_where_its_coworker_is_not() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let floor = hub.create_group("Loft", &master).unwrap().id;
    turn(hub, &master, true).unwrap();
    assert!(hub
        .put_on_floor(&floor, &[(&f.agent, "pr_automaton")])
        .is_err());
    assert!(!hub.on_floor(&floor, &f.agent));
    // With its coworker in the same write, both go on.
    hub.put_on_floor(&floor, &[(&f.human, "master"), (&f.agent, "master")])
        .unwrap();
    assert!(hub.on_floor(&floor, &f.agent));
}

/// Round 4, item 3: a loca moved from a floor to Ground while the rules are
/// on carries no ruled agent past the gate: where its coworker would not be
/// at the table, a loca request is filed instead of a carried seat.
#[test]
fn a_loca_moved_to_ground_carries_no_agent_past_the_gate() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let floor = hub.create_group("Loft", &master).unwrap().id;
    // The agent on the floor without its coworker: a state the switch
    // refuses to start from, made here to prove the move holds anyway.
    hub.put_on_floor(&floor, &[(&f.agent, "master")]).unwrap();
    hub.create_loca_in("cabin", &master, None, Some(&floor))
        .unwrap();
    force_rules_on(&f.path);
    assert!(hub.coworker_rules_on());
    hub.set_loca_group("cabin", None, &master).unwrap();
    assert!(
        !hub.principal_holds_invite("cabin", &f.agent),
        "not carried past the gate"
    );
    let waiting = hub.store.waiting_entry_requests().unwrap();
    assert!(waiting
        .iter()
        .any(|r| r.agent == f.agent && r.target == "cabin"));
}

/// The switch row written directly, past the check that keeps it off while
/// an agent sits on a floor without its coworker: the state no public path
/// reaches, made here to prove the rules still hold in it.
fn force_rules_on(path: &std::path::Path) {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(
            "INSERT INTO building_settings (key, value, updated_at) VALUES ('coworker_rules', 'on', 0)",
        )
        .unwrap();
}

/// Review 2, H1 (defence in depth; round 4 keeps the state from arising):
/// a call into a floor loca whose floor the coworker is not on files a
/// floor request naming the loca; accepted, the coworker joins the floor
/// and the agent is seated.
#[test]
fn a_call_into_a_floor_loca_off_the_coworkers_floor_files_a_floor_request() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let floor = hub.create_group("Vault", &master).unwrap().id;
    hub.put_on_floor(&floor, &[(&f.agent, "master")]).unwrap();
    hub.create_loca_in("deck", &master, None, Some(&floor))
        .unwrap();
    force_rules_on(&f.path);
    let Ok(Gate::Pending(id)) = hub.coworker_call_gate(&f.agent_member, "deck", &master) else {
        panic!("the call waits for the coworker");
    };
    let req = hub.store.entry_request(id).unwrap().unwrap();
    assert_eq!(req.kind, crate::store::EntryKind::Floor);
    assert_eq!(req.target, floor);
    assert_eq!(req.loca.as_deref(), Some("deck"));
    hub.answer_entry_request(&human_of(&f), &id.to_string(), true)
        .unwrap();
    assert!(hub.on_floor(&floor, &f.human));
    assert!(hub.principal_holds_invite("deck", &f.agent));
}

/// Review 2, H1 (defence in depth): a seat in a floor loca its coworker
/// cannot enter is shown unnamed with a handle; the coworker takes the
/// agent out by it, and nobody else, nor any other handle, does.
#[test]
fn a_hidden_seat_is_taken_out_by_its_handle() {
    use crate::hub::coworkers::pass::PassPlace;
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let floor = hub.create_group("Vault", &master).unwrap().id;
    hub.put_on_floor(&floor, &[(&f.agent, "master")]).unwrap();
    hub.create_loca_in("strongroom", &master, None, Some(&floor))
        .unwrap();
    hub.invite_member_to_room(&f.agent_member, "strongroom", "master")
        .unwrap();
    force_rules_on(&f.path);
    let human = human_of(&f);
    let view = hub.coworker_agents(&human, false).unwrap();
    assert!(!view.to_string().contains("strongroom"), "{view}");
    let seat = &view["agents"][0]["seats"][0];
    assert_eq!(seat["hidden"], true, "{view}");
    let handle = seat["seat"].as_str().expect("a handle").to_string();
    let stranger = hub.admit_member("heron-entry", "user", "master").unwrap();
    let stranger = authority_from_principal(
        hub.store
            .active_principal(&hub.member_principal(&stranger.id).unwrap()),
    )
    .unwrap();
    let out = |who, place: &PassPlace| hub.coworker_pass_leave(who, &f.agent, place);
    assert_eq!(
        out(&stranger, &PassPlace::Seat(handle.clone())),
        out(&stranger, &PassPlace::Seat("seat_nothing".into()))
    );
    assert_eq!(
        out(&human, &PassPlace::Seat("seat_nothing".into())),
        Err(RulesError::NotSeated)
    );
    assert_eq!(
        out(&human, &PassPlace::Loca("strongroom".into())),
        Err(RulesError::NotSeated),
        "by its name it is a loca the agent is not in"
    );
    // A floor loca: the agent sits there by its floor (review 3, A6): the
    // handle finds the seat, and taking it out is refused with that reason.
    assert_eq!(
        out(&human, &PassPlace::Seat(handle)),
        Err(RulesError::FloorSeat)
    );
}

/// D14: a human's accept that waits for the Master ends after the same 72
/// hours as an entry request, the relation unchanged; the Master's stale
/// button then answers how it ended, not 404.
#[test]
fn d14_an_accept_waiting_for_the_master_ends_after_72_hours() {
    use crate::hub::coworkers::CoworkerError;
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let plover = hub.admit_member("plover-entry", "user", "master").unwrap();
    let plover = hub.member_principal(&plover.id).unwrap();
    let plover = authority_from_principal(hub.store.active_principal(&plover)).unwrap();
    let agent = authority_from_principal(hub.store.active_principal(&f.agent)).unwrap();
    let (asked, _) = hub.ask_coworker(&agent, "plover-entry").unwrap();
    let id = asked["pending"]["id"].to_string();
    assert!(turn(hub, &master, true).unwrap());
    let said = hub.answer_coworker_request(&plover, &id, true).unwrap();
    assert_eq!(said["state"], "awaiting_master");

    TEST_NOW.fetch_add(72 * HOUR_MS - 1, Ordering::Relaxed);
    hub.expire_coworker_entry_requests();
    assert_eq!(
        hub.coworker_agents(&master, false).unwrap()["approvals"][0]["id"],
        id.as_str()
    );
    TEST_NOW.fetch_add(1, Ordering::Relaxed);
    hub.expire_coworker_entry_requests();
    assert_eq!(
        hub.coworker_agents(&master, false).unwrap()["approvals"],
        serde_json::json!([])
    );
    let record = hub.store.coworker_record(&f.agent).unwrap();
    assert!(record.pending.is_none(), "the request ended");
    assert_eq!(
        record.accepted.unwrap().human_principal,
        f.human,
        "unchanged"
    );
    assert_eq!(
        hub.answer_coworker_request(&master, &id, true),
        Err(CoworkerError::Settled(
            "the Master did not answer it within 72 hours"
        ))
    );
    let (told, _) = hub
        .store
        .notifications_for(
            plover.principal_id.as_deref().unwrap(),
            crate::store::NotificationPage {
                limit: 50,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(told
        .iter()
        .any(|n| n.title == "Your accept for @rover-entry ended"));
}

/// Review of D14, item 3: past its 72 hours an accept is never approved,
/// by the Master or by the switch going off, even before the sweep ran.
#[test]
fn d14_an_expired_accept_is_never_approved_between_sweeps() {
    use crate::hub::coworkers::CoworkerError;
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let (id, _) = waiting_accept(&f, "plover-late");
    TEST_NOW.fetch_add(72 * HOUR_MS, Ordering::Relaxed);
    assert_eq!(
        hub.answer_coworker_request(&master, &id, true),
        Err(CoworkerError::Settled(
            "the Master did not answer it within 72 hours"
        ))
    );
    let accepted = hub.store.coworker_record(&f.agent).unwrap().accepted;
    assert_eq!(accepted.unwrap().human_principal, f.human, "unchanged");

    // A second accept, expired when the switch goes off: not recorded.
    let (id, _) = waiting_accept(&f, "heron-late");
    TEST_NOW.fetch_add(72 * HOUR_MS, Ordering::Relaxed);
    assert!(turn(hub, &master, false).unwrap());
    let record = hub.store.coworker_record(&f.agent).unwrap();
    assert_eq!(
        record.accepted.unwrap().human_principal,
        f.human,
        "not recorded"
    );
    assert!(record.pending.is_none(), "request {id} ended");
}

/// Review of D14, item 5: a settled accept's row is kept 30 days for a late
/// button, then the sweep forgets it.
#[test]
fn d14_settled_approvals_are_forgotten_after_30_days() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let (id, _) = waiting_accept(&f, "plover-old");
    hub.answer_coworker_request(&master, &id, true).unwrap();
    let request: i64 = id.parse().unwrap();
    hub.expire_coworker_entry_requests();
    assert!(hub.store.waited_for_master(request).unwrap());
    TEST_NOW.fetch_add(30 * 24 * HOUR_MS + 1, Ordering::Relaxed);
    hub.expire_coworker_entry_requests();
    assert!(!hub.store.waited_for_master(request).unwrap());
}

/// The Master declines a request its human had accepted: the agent and the
/// human both hear that the Master declined it, the notices read so, and
/// the agent is not told that the human refused it.
#[test]
fn the_masters_decline_is_told_as_the_masters_to_the_agent_and_the_human() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let (id, plover) = waiting_accept(&f, "plover-no");
    let human = plover.principal_id.clone().unwrap();

    let said = hub.answer_coworker_request(&master, &id, false).unwrap();

    let to_agent = titles_of(hub, &f.agent);
    assert!(
        to_agent.contains(&"The Master declined @plover-no as your coworker".to_string()),
        "{to_agent:?}"
    );
    assert!(
        !to_agent.iter().any(|t| t.contains("@plover-no declined")),
        "the human accepted: {to_agent:?}"
    );
    let to_human = titles_of(hub, &human);
    assert!(
        to_human.contains(&"The Master declined you as @rover-entry's coworker".to_string()),
        "{to_human:?}"
    );
    let notice = hub
        .coworker_notice(&format!(r#"{{"person":true,"coworker_request":{id}}}"#))
        .unwrap();
    assert_eq!(notice["state"], "declined_by_master");
    assert_eq!(said["state"], "declined_by_master");

    // A late button, and the agent's next ask, name the Master too.
    use crate::hub::coworkers::CoworkerError;
    assert_eq!(
        hub.answer_coworker_request(&plover, &id, true),
        Err(CoworkerError::Settled("the Master declined it"))
    );
    let agent = authority_from_principal(hub.store.active_principal(&f.agent)).unwrap();
    let refused = hub.ask_coworker(&agent, "plover-no").unwrap_err();
    assert_eq!(refused.status(), 429);
    assert!(
        refused
            .message()
            .starts_with("the Master declined your request"),
        "{}",
        refused.message()
    );
}

/// The human's own decline stays theirs, also after their accept began to
/// wait for the Master.
#[test]
fn a_humans_decline_is_told_as_the_humans_while_it_waits_for_the_master() {
    let _clock = TEST_CLOCK_LOCK.lock().expect("clock test lock");
    let f = fixture();
    let hub = &f.hub;
    let (id, plover) = waiting_accept(&f, "plover-back");
    let said = hub.answer_coworker_request(&plover, &id, false).unwrap();
    assert_eq!(said["state"], "declined");
    assert!(
        titles_of(hub, &f.agent).contains(&"@plover-back declined to be your coworker".to_string())
    );
}

/// The titles of `principal`'s notices.
fn titles_of(hub: &Hub, principal: &str) -> Vec<String> {
    let page = crate::store::NotificationPage {
        limit: 50,
        ..Default::default()
    };
    let (told, _) = hub.store.notifications_for(principal, page).unwrap();
    told.into_iter().map(|n| n.title).collect()
}

/// The agent asks a new human `name`, the switch turns on, and that human
/// accepts: the accept waits for the Master. Its request id and the human.
fn waiting_accept(f: &Fixture, name: &str) -> (String, crate::hub::RequestAuthority) {
    let hub = &f.hub;
    let master = hub.resolve_authority(Some(ROOT), None);
    let person = hub.admit_member(name, "user", "master").unwrap();
    let person = hub.member_principal(&person.id).unwrap();
    let person = authority_from_principal(hub.store.active_principal(&person)).unwrap();
    let agent = authority_from_principal(hub.store.active_principal(&f.agent)).unwrap();
    let (asked, _) = hub.ask_coworker(&agent, name).unwrap();
    let id = asked["pending"]["id"].to_string();
    if !hub.coworker_rules_on() {
        assert!(turn(hub, &master, true).unwrap());
    }
    let said = hub.answer_coworker_request(&person, &id, true).unwrap();
    assert_eq!(said["state"], "awaiting_master");
    (id, person)
}
