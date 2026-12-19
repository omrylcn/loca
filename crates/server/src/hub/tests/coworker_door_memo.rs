//! The coworker door as a socket reads it (review 4): its answer is kept
//! per socket against the coworker epoch, so a frame costs one compare, and
//! every event that can narrow the door moves the epoch, the sweep too. And
//! what cannot be read shuts the door and refuses a floor write (L5).

use std::sync::Arc;

use super::super::{authority_from_principal, Hub, RequestAuthority};
use super::critical_restart_hub;
use crate::hub::coworkers::door::{Access, CoworkerDoor, DoorMemo};
use crate::hub::coworkers::pass::PassPlace;
use crate::hub::GroupError;
use crate::store::Store;

const ROOT: &str = "door-memo-root";

struct World {
    hub: Hub,
    master: RequestAuthority,
    agent: String,
    agent_member: String,
    human: String,
    human_member: String,
    other: String,
    loft: String,
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

/// An agent and its human coworker on floor Loft (the agent put there
/// beside its human, not by the Master), with the loca attic on it; a second
/// person not on the floor; the switch on.
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memo.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let hub = critical_restart_hub(store, ROOT);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("tern-memo", "agent", "master").unwrap();
    let human = hub.admit_member("wren-memo", "user", "master").unwrap();
    let other = hub.admit_member("heron-memo", "user", "master").unwrap();
    let principal = |id: &str| hub.member_principal(id).unwrap();
    let (a, h, o) = (
        principal(&agent.id),
        principal(&human.id),
        principal(&other.id),
    );
    hub.set_coworker(&master, &a, Some(&h)).unwrap();
    let loft = hub.create_group("Loft", &master).unwrap().id;
    hub.add_group_member(&loft, &h, &master).unwrap();
    hub.put_on_floor(&loft, &[(a.as_str(), h.as_str())])
        .unwrap();
    hub.create_loca_in("attic", &master, None, Some(&loft))
        .unwrap();
    hub.create_loca("den", &master, None).unwrap();
    hub.create_loca("nook", &master, None).unwrap();
    assert!(hub
        .apply_building_settings(
            &master,
            super::super::SettingsChange {
                rules: Some(true),
                ..Default::default()
            }
        )
        .is_ok());
    World {
        hub,
        master,
        agent: a,
        agent_member: agent.id,
        human: h,
        human_member: human.id,
        other: o,
        loft,
        path,
        _dir: dir,
    }
}

impl World {
    /// The door as a socket reads it, checked against the door itself.
    fn sees(&self, room: &str, memo: &DoorMemo) -> bool {
        let open = self.hub.coworker_door_memo(room, &self.agent, memo);
        let now = self.hub.coworker_door(room, &self.agent, Access::Read) == CoworkerDoor::Open;
        assert_eq!(open, now, "the memo answers what the door answers now");
        open
    }

    /// The Master calls the human into `room`, then the agent beside it:
    /// the Master's own grant lets it in (`Gate::Granted`).
    fn seat_beside(&self, room: &str) {
        let human = self.hub.member_by_id(&self.human_member).unwrap();
        self.hub
            .call_member_to_room(&human.id, room, &self.master)
            .unwrap();
        self.hub
            .call_member_to_room(&self.agent_member, room, &self.master)
            .unwrap();
        assert!(self.hub.principal_holds_invite(room, &self.agent));
    }

    /// The agent back on Loft beside its human, not by the Master's hand.
    fn agent_on_loft(&self) {
        self.hub
            .put_on_floor(&self.loft, &[(self.agent.as_str(), self.human.as_str())])
            .unwrap();
    }

    /// The Master calls the agent into `room`, its coworker not there: the
    /// coworker accepts, and its grant lets the agent in.
    fn let_in_by_coworker(&self, room: &str) {
        let Ok(crate::hub::coworkers::rules::Gate::Pending(id)) =
            self.hub
                .coworker_call_gate(&self.agent_member, room, &self.master)
        else {
            panic!("the call asks the coworker");
        };
        self.hub
            .answer_entry_request(&self.human_authority(), &id.to_string(), true)
            .unwrap();
        assert!(self.hub.principal_holds_invite(room, &self.agent));
    }

    fn human_authority(&self) -> RequestAuthority {
        authority_from_principal(self.hub.store.active_principal(&self.human)).unwrap()
    }
}

/// Every event that can narrow the door moves the epoch: the socket's kept
/// answer flips at once, before any sweep. Unmoved, it costs no SQLite. (A
/// refused answer ends its socket, so a widening needs no epoch: after one,
/// a new socket starts with a new memo, as here.)
#[test]
fn the_door_epoch_flips_at_every_event_that_narrows_the_door() {
    let w = world();
    let hub = &w.hub;
    let memo = DoorMemo::default();
    assert!(w.sees("attic", &memo));
    crate::sync::work::take();
    assert!(hub.coworker_door_memo("attic", &w.agent, &memo));
    assert_eq!(
        crate::sync::work::take().1,
        0,
        "a kept answer reads no SQLite"
    );

    // Suspend, resume.
    hub.set_member_suspended(&w.human_member, true, "a test")
        .unwrap();
    assert!(!w.sees("attic", &memo), "suspend");
    hub.set_member_suspended(&w.human_member, false, "a test")
        .unwrap();
    assert!(w.sees("attic", &memo), "resume");

    // The coworker taken off the floor (its agent leaves with it).
    hub.remove_group_member(&w.loft, &w.human, &w.master)
        .unwrap();
    assert!(!w.sees("attic", &memo), "floor removal");
    hub.add_group_member(&w.loft, &w.human, &w.master).unwrap();
    w.agent_on_loft();
    let memo = DoorMemo::default();
    assert!(w.sees("attic", &memo));

    // A new coworker, off the floor.
    hub.set_coworker(&w.master, &w.agent, Some(&w.other))
        .unwrap();
    assert!(!w.sees("attic", &memo), "coworker change");
    hub.set_coworker(&w.master, &w.agent, Some(&w.human))
        .unwrap();
    w.agent_on_loft();
    let memo = DoorMemo::default();
    assert!(w.sees("attic", &memo));

    // A loca moved onto a floor its coworker is not on.
    let den = DoorMemo::default();
    w.seat_beside("den");
    assert!(w.sees("den", &den));
    let annex = hub.create_group("Annex", &w.master).unwrap().id;
    hub.set_loca_group("den", Some(&annex), &w.master).unwrap();
    assert!(!w.sees("den", &den), "loca move");

    // The coworker takes its agent out.
    let nook = DoorMemo::default();
    w.seat_beside("nook");
    assert!(w.sees("nook", &nook));
    hub.coworker_pass_leave(
        &w.human_authority(),
        &w.agent,
        &PassPlace::Loca("nook".into()),
    )
    .unwrap();
    assert!(!w.sees("nook", &nook), "take out");

    // A change no event reports (the database, behind the server): the
    // sweep moves the epoch and the kept answer follows.
    w.seat_beside("nook");
    let behind = DoorMemo::default();
    assert!(w.sees("nook", &behind));
    rusqlite::Connection::open(&w.path)
        .unwrap()
        .execute("DELETE FROM coworker_grants WHERE room = 'nook'", [])
        .unwrap();
    assert!(
        hub.coworker_door_memo("nook", &w.agent, &behind),
        "kept until the sweep"
    );
    hub.sweep_tick();
    assert!(!w.sees("nook", &behind), "the sweep");

    // The coworker leaves the Building: its agent is held on the floor
    // (it stays a member), and the coworker's grants stop counting.
    hub.create_loca("cellar", &w.master, None).unwrap();
    w.let_in_by_coworker("cellar");
    let gone = DoorMemo::default();
    assert!(w.sees("cellar", &gone));
    hub.revoke_member(&w.human_member).unwrap();
    assert!(!w.sees("attic", &memo), "revoke");
    assert!(!w.sees("cellar", &gone), "revoke");

    // The switch off opens every door again.
    assert!(hub
        .apply_building_settings(
            &w.master,
            super::super::SettingsChange {
                rules: Some(false),
                ..Default::default()
            }
        )
        .is_ok());
    assert!(w.sees("cellar", &gone), "switch off");
}

/// L5. A switch that cannot be read counts as on for the door and for a
/// floor write: a ruled agent is refused rather than let through.
#[test]
fn an_unreadable_switch_shuts_the_door_and_refuses_a_floor_write() {
    let w = world();
    let hub = &w.hub;
    assert!(hub
        .apply_building_settings(
            &w.master,
            super::super::SettingsChange {
                rules: Some(false),
                ..Default::default()
            }
        )
        .is_ok());
    assert_eq!(
        hub.coworker_door("den", &w.agent, Access::Read),
        CoworkerDoor::Open
    );
    rusqlite::Connection::open(&w.path)
        .unwrap()
        .execute_batch("ALTER TABLE building_settings RENAME TO building_settings_gone")
        .unwrap();
    assert_ne!(
        hub.coworker_door("den", &w.agent, Access::Read),
        CoworkerDoor::Open
    );
    let annex = hub.create_group("Annex", &w.master).unwrap().id;
    assert_eq!(
        hub.put_on_floor(&annex, &[(w.agent.as_str(), "master")]),
        Err(GroupError::CoworkerNotOnFloor)
    );
}

/// L5. An agent whose principal cannot be read counts as ruled: the door
/// does not open for it on a guess.
#[test]
fn an_unreadable_principal_counts_as_ruled_at_the_door() {
    let w = world();
    let hub = &w.hub;
    assert_eq!(
        hub.coworker_door("attic", &w.agent, Access::Read),
        CoworkerDoor::Open
    );
    rusqlite::Connection::open(&w.path)
        .unwrap()
        .execute_batch("ALTER TABLE principals RENAME TO principals_gone")
        .unwrap();
    assert_ne!(
        hub.coworker_door("attic", &w.agent, Access::Read),
        CoworkerDoor::Open
    );
}

/// Final review, L-d. A coworker taken off a floor moves the epoch even
/// when its agents cannot be read: a kept answer is read again (and the
/// door, reading nothing, shuts).
#[test]
fn ld_a_floor_removal_moves_the_epoch_when_the_agents_cannot_be_read() {
    let w = world();
    let hub = &w.hub;
    let memo = DoorMemo::default();
    assert!(w.sees("attic", &memo));
    rusqlite::Connection::open(&w.path)
        .unwrap()
        .execute_batch("ALTER TABLE coworkers RENAME TO coworkers_gone")
        .unwrap();
    hub.remove_group_member(&w.loft, &w.human, &w.master)
        .unwrap();
    assert!(!w.sees("attic", &memo));
}

/// Hardening (final review). A memo kept for one principal is never the
/// answer for another, even at the same epoch.
#[test]
fn a_memo_kept_for_one_principal_is_not_read_for_another() {
    let w = world();
    let hub = &w.hub;
    let memo = DoorMemo::default();
    assert!(hub.coworker_door_memo("attic", &w.agent, &memo));
    let stranger = hub.admit_member("gull-memo", "agent", "master").unwrap();
    let stranger = hub.member_principal(&stranger.id).unwrap();
    assert!(matches!(
        hub.coworker_door("attic", &stranger, Access::Read),
        CoworkerDoor::Refused(_)
    ));
    assert!(!hub.coworker_door_memo("attic", &stranger, &memo));
}

/// Hardening (final review). A coworker whose suspension cannot be read is
/// not taken for the Master: the door shuts, though the Master's own grant
/// would open it to an agent whose coworker the Master is.
#[test]
fn an_unreadable_suspension_shuts_the_door_rather_than_falling_back_to_the_master() {
    let w = world();
    let hub = &w.hub;
    w.seat_beside("nook");
    hub.grant_coworker_access(
        &w.agent,
        crate::store::Place::Loca("nook"),
        crate::store::MASTER_GRANT,
    );
    assert_eq!(
        hub.coworker_door("nook", &w.agent, Access::Read),
        CoworkerDoor::Open
    );
    rusqlite::Connection::open(&w.path)
        .unwrap()
        .execute_batch("ALTER TABLE member_suspensions RENAME TO member_suspensions_gone")
        .unwrap();
    assert_ne!(
        hub.coworker_door("nook", &w.agent, Access::Read),
        CoworkerDoor::Open
    );
}
