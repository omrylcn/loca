//! The kind layer's tests: every kind × every policy field against the checks it replaced, and the lookup order.

use std::collections::HashSet;
use std::sync::Arc;

use protocol::RoomSettings;

use super::{ExtensionSet, Founding, KindPolicy, LocaKind, Removal, SeatSource};
use crate::hub::{CreateLocaError, GroupError, Hub, HubConfig};
use crate::store::{Dm, Store};
use crate::sync::RecoverMutex;

const ALL: [LocaKind; 6] = [
    LocaKind::Lobby,
    LocaKind::Care,
    LocaKind::Ordinary,
    LocaKind::Group,
    LocaKind::Birebir,
    LocaKind::Reserved,
];

/// What the old predicates answered for a loca of each kind: `is_dm`,
/// `starts_with(DM_PREFIX)`, `is_group_loca`, `is_lobby_room`, `== home_room`,
/// and `is_reserved_room` (the Building's reservation, laid over any kind).
#[derive(Clone, Copy)]
struct Old {
    dm: bool,
    prefix: bool,
    group: bool,
    lobby: bool,
    home: bool,
    reserved: bool,
}

impl Old {
    fn of(kind: LocaKind, reserved: bool) -> Old {
        let none = Old {
            dm: false,
            prefix: false,
            group: false,
            lobby: false,
            home: false,
            reserved,
        };
        match kind {
            LocaKind::Lobby => Old {
                lobby: true,
                ..none
            },
            LocaKind::Care => Old { home: true, ..none },
            LocaKind::Ordinary => none,
            LocaKind::Group => Old {
                group: true,
                ..none
            },
            LocaKind::Birebir => Old {
                dm: true,
                prefix: true,
                ..none
            },
            LocaKind::Own => unreachable!("Own has no predecessor in the old predicate table"),
            LocaKind::Reserved => Old {
                prefix: true,
                ..none
            },
        }
    }

    /// Each field, as the call sites computed it before the layer.
    fn policy(self) -> KindPolicy {
        let Old {
            dm,
            prefix,
            group,
            lobby,
            home,
            reserved,
        } = self;
        let pair = dm || prefix;
        KindPolicy {
            // room.rs `room == LOBBY_ROOM`; invites.rs `is_lobby_room`, `is_group_loca`
            // (`Pair`, `Nobody` and `Invites` were answered alike).
            seats: if lobby {
                SeatSource::Building
            } else if group {
                SeatSource::Group
            } else if dm {
                SeatSource::Pair
            } else if prefix {
                SeatSource::Nobody
            } else {
                SeatSource::Invites
            },
            // profile.rs, notes.rs, routes/extensions.rs `may_manage`: `!is_dm`.
            operator: !dm,
            // moderation.rs: `is_lobby_room` → no appointment counts.
            appointed_operator: !lobby,
            // extensions.rs: `is_dm || starts_with(DM_PREFIX)`.
            extensions: if pair {
                ExtensionSet::Birebir
            } else {
                ExtensionSet::Chosen
            },
            // identity.rs, vault.rs, lessons.rs: `is_dm || starts_with(DM_PREFIX)`.
            has_identity: !pair,
            vault: !pair,
            lessons: !pair,
            // locas.rs: the prefix conflicts; `is_reserved_room || == home_room` on a floor.
            founding: if prefix {
                Founding::Refused
            } else if reserved || home {
                Founding::Ground
            } else {
                Founding::Anywhere
            },
            // loca_removal.rs: the prefix is no loca; home, reserved, Lobby protected.
            removal: if prefix {
                Removal::NotALoca
            } else if home || reserved || lobby {
                Removal::Protected
            } else {
                Removal::Allowed
            },
            // groups.rs: is_dm, prefix, reserved, home, Lobby → Excluded.
            on_floors: !(dm || prefix || reserved || home || lobby),
            // admin_console.rs, routes/rooms.rs bans, profile_card/seats.rs: `!is_dm`.
            listed: !dm,
            // runtime_health.rs: `dms.contains_key(room) || room == LOBBY_ROOM`.
            shown_as_where: !(dm || lobby),
            // ws.rs: `is_dm || is_group_loca` → no such loca; door.rs: a pair or a
            // group answered at its own door.
            existence_private: dm || group,
            // Told to the Master by no path before it: a pair or its id space.
            closed_to_master: pair,
            // lobby.rs `settle_lobby_call`, ws.rs `in_lobby`.
            all_call_by_rank: lobby,
            // routes/content.rs, ws.rs: `is_lobby_room` → session required.
            session_to_post: lobby,
            // ws.rs: `room != home_room` → the caretaker only watches.
            caretaker_sits: home,
            // admission/arrivals.rs: Care's passive lines.
            server_lines_wake: !home,
            // post.rs, attention/care_reply.rs: `== home_room || is_dm`.
            caretaker_summons: !(home || dm),
            // attention/owner.rs, scheduler.rs: `!= home_room && !is_group_loca`.
            caretaker_relay: !(home || group),
            // coworkers/rules.rs: `dm(room).is_none() && !is_lobby_room && !is_reserved_room`.
            coworker_rules: !(dm || lobby || reserved),
            // history.rs `special`, invites.rs `reserved_room`.
            reserved,
            // New with Meeting (frames-0.34): ordinary, Floor and Care locas;
            // never the Lobby, a pair or its id space.
            meeting: !(lobby || pair),
            // New with polls: where a Meeting may run, the same locas.
            polls: !(lobby || pair),
            // New with Routines: the same locas, each with seats of its own.
            routines: !(lobby || pair),
            // routes/dm.rs `dm_fence`: no setting of the Lobby or a pair is changed.
            live: !(lobby || pair),
        }
    }
}

#[test]
fn every_kind_answers_every_field_as_the_checks_it_replaced() {
    for kind in ALL {
        assert_eq!(*kind.policy(), Old::of(kind, false).policy(), "{kind:?}");
        assert_eq!(
            kind.policy().reserved(),
            Old::of(kind, true).policy(),
            "{kind:?} reserved by RESERVED_LOCA"
        );
    }
}

fn hub_on(store: Arc<Store>, home_room: &str, reserved_room: &str) -> Hub {
    Hub::build(
        HubConfig {
            admin_token: "kind-root".into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: home_room.into(),
            reserved_room: reserved_room.into(),
            caretakers: HashSet::new(),
        },
        store,
        RoomSettings::default(),
        1,
    )
}

fn hub(reserved_room: &str) -> Hub {
    hub_on(
        Arc::new(Store::open(None).expect("memory store")),
        "iye",
        reserved_room,
    )
}

/// The conversation between `p1` and `p2`, as `open_dm` records it.
fn pair() -> Dm {
    let room = Hub::dm_room_id("p1", "p2");
    Dm {
        room,
        a: "p1".into(),
        b: "p2".into(),
        opened_by: "p1".into(),
        opened_at: 1,
        master_called_by: None,
        master_since: None,
        master_since_ordered: true,
        history_a: false,
        history_b: false,
    }
}

/// A conversation in the map, as `open_dm` leaves it.
fn conversation(hub: &Hub) -> String {
    let dm = pair();
    let room = dm.room.clone();
    hub.dms.lock_or_recover().insert(room.clone(), dm);
    room
}

#[test]
fn the_lookup_names_each_kind_by_its_own_record() {
    let hub = hub("iye");
    let master = hub.resolve_authority(Some("kind-root"), None);
    let floor = hub.create_group("backend", &master).expect("group");
    hub.create_loca_in("api", &master, None, Some(&floor.id))
        .expect("group loca");
    hub.create_loca("atelier", &master, None).expect("loca");
    let pair = conversation(&hub);

    assert_eq!(hub.loca_kind("lobby"), LocaKind::Lobby);
    assert_eq!(hub.loca_kind("iye"), LocaKind::Care);
    assert_eq!(hub.loca_kind("atelier"), LocaKind::Ordinary);
    assert_eq!(hub.loca_kind("api"), LocaKind::Group);
    assert_eq!(hub.loca_kind(&pair), LocaKind::Birebir);
    assert_eq!(hub.loca_kind("bb-nobody"), LocaKind::Reserved);
    assert_eq!(
        hub.loca_kind("never-opened"),
        LocaKind::Ordinary,
        "an id that names nothing yet is asked as an ordinary loca"
    );
    // The Lobby's id in another letter case is not the Lobby.
    assert_eq!(hub.loca_kind("Lobby"), LocaKind::Ordinary);
    assert!(super::names_the_lobby("Lobby"));

    // Only the Lobby and Care are named by their id alone.
    assert_eq!(hub.named_kind("lobby"), Some(LocaKind::Lobby));
    assert_eq!(hub.named_kind("iye"), Some(LocaKind::Care));
    for room in ["atelier", "api", pair.as_str(), "bb-nobody"] {
        assert_eq!(hub.named_kind(room), None, "{room}");
    }
}

/// Moved from `loca_name`'s tests with the prefix it reads: the names
/// refused under a conversation's kit key are that prefix's kit key.
#[test]
fn the_reserved_kit_key_prefix_is_the_conversation_prefix_kit_key() {
    use crate::hub::loca_name::{kit_key, RESERVED_KEY_PREFIX};
    assert_eq!(
        kit_key(Hub::DM_PREFIX).to_ascii_lowercase(),
        RESERVED_KEY_PREFIX,
        "the reserved prefix is the kit key of the conversation prefix"
    );
}

#[test]
fn the_reservation_lies_over_the_loca_it_names_and_no_other() {
    let reserved = hub("iye");
    assert_eq!(
        reserved.loca_policy("iye"),
        LocaKind::Care.policy().reserved()
    );
    assert!(reserved.loca_policy("iye").reserved);
    assert!(!reserved.loca_policy("iye").coworker_rules);
    assert_eq!(reserved.loca_policy("lobby"), *LocaKind::Lobby.policy());

    // Without RESERVED_LOCA, Care is its row as it is (V-7).
    let open = hub("");
    assert_eq!(open.loca_policy("iye"), *LocaKind::Care.policy());
    assert!(open.loca_policy("iye").coworker_rules);
    assert_eq!(open.loca_policy(""), *LocaKind::Ordinary.policy());

    // A reservation of another id reserves that id, as `is_reserved_room` did.
    let elsewhere = hub("vault-room");
    assert_eq!(
        elsewhere.loca_policy("vault-room"),
        LocaKind::Ordinary.policy().reserved()
    );
    assert_eq!(elsewhere.loca_policy("iye"), *LocaKind::Care.policy());
}

/// Care's id names no other kind, or the server refuses to start: the
/// lookup takes Care first, so the other kind's rules would be lost.
#[test]
#[should_panic(expected = "it is the Lobby room's id")]
fn care_under_the_lobby_id_refuses_to_start() {
    hub_on(
        Arc::new(Store::open(None).expect("memory store")),
        "lobby",
        "",
    );
}

#[test]
#[should_panic(expected = "private conversations' id space")]
fn care_in_the_conversation_id_space_refuses_to_start() {
    hub_on(
        Arc::new(Store::open(None).expect("memory store")),
        "bb-care",
        "",
    );
}

#[test]
#[should_panic(expected = "private conversations' id space")]
fn care_that_is_a_birebir_refuses_to_start() {
    let dir = tempfile::tempdir().expect("dir");
    let store = Arc::new(Store::open(dir.path().join("kind.db").to_str()).expect("store"));
    let dm = store
        .create_dm(&pair(), &RoomSettings::default())
        .expect("conversation");
    hub_on(store, &dm.room, "");
}

#[test]
fn care_that_is_a_group_loca_refuses_to_start_and_says_what_to_do() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("kind.db");
    {
        let store = Arc::new(Store::open(path.to_str()).expect("store"));
        let hub = hub_on(store, "iye", "");
        let master = hub.resolve_authority(Some("kind-root"), None);
        let floor = hub.create_group("backend", &master).expect("group");
        hub.create_loca_in("api", &master, None, Some(&floor.id))
            .expect("group loca");
    }
    let refused = std::panic::catch_unwind(|| {
        let store = Arc::new(Store::open(path.to_str()).expect("store"));
        hub_on(store, "api", "");
    })
    .expect_err("a group loca is not Care");
    let said = refused
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(said.contains("LOCA_AGENT_ROOM='api'"), "{said}");
    assert!(said.contains("move it to the Ground floor"), "{said}");
    assert!(said.contains("Set LOCA_AGENT_ROOM to another id"), "{said}");
}

/// Nor does Care join a floor while the server runs: it is neither moved
/// onto one nor founded on one, so the kinds stay apart.
#[test]
fn care_is_never_moved_or_founded_onto_a_floor() {
    let hub = hub("");
    let master = hub.resolve_authority(Some("kind-root"), None);
    let floor = hub.create_group("backend", &master).expect("group");
    assert_eq!(
        hub.set_loca_group("iye", Some(&floor.id), &master),
        Err(GroupError::Excluded)
    );
    assert!(matches!(
        hub.loca_group_move_preview("iye", Some(&floor.id), &master),
        Err(GroupError::Excluded)
    ));
    assert!(matches!(
        hub.create_loca_in("iye", &master, None, Some(&floor.id)),
        Err(CreateLocaError::Group(GroupError::Excluded))
    ));
    assert_eq!(hub.loca_kind("iye"), LocaKind::Care);
}

#[test]
fn own_has_private_personal_seats_without_rank_or_care_relay() {
    let row = LocaKind::Own.policy();
    assert_eq!(row.seats, SeatSource::Own);
    assert!(!row.seats.limits_capacity());
    assert!(row.closed_to_master);
    assert!(row.existence_private);
    assert!(!row.operator && !row.appointed_operator && !row.has_identity);
    assert!(!row.listed && !row.shown_as_where && !row.on_floors);
    assert!(!row.caretaker_relay && !row.caretaker_sits && !row.coworker_rules);
    assert!(row.caretaker_summons && row.server_lines_wake);
    assert_eq!(row.extensions, ExtensionSet::Birebir);
    assert_eq!(row.founding, Founding::Refused);
    assert_eq!(row.removal, Removal::NotALoca);
}

fn personal_loca() -> (tempfile::TempDir, Hub, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("own.db").to_str()).unwrap());
    let hub = Hub::build(
        HubConfig {
            admin_token: "kind-root".into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::from(["loca-care".into()]),
        },
        store,
        RoomSettings::default(),
        1,
    );
    hub.admit_member("owner-kind", "user", "master").unwrap();
    let owner = hub
        .store
        .active_principals()
        .into_iter()
        .find(|p| p.display_name == "owner-kind")
        .unwrap()
        .id;
    let room = hub.ensure_my_loca(&owner).unwrap();
    (dir, hub, room)
}

#[test]
fn own_uses_its_record_after_restart_and_has_no_ordinary_seat_limit() {
    let (dir, hub, room) = personal_loca();
    assert_eq!(hub.loca_kind(&room), LocaKind::Own);
    assert_eq!(hub.named_kind(&room), None);
    hub.rooms
        .lock_or_recover()
        .get_mut(&room)
        .unwrap()
        .settings
        .seats = Some(1);
    assert!(hub.join(
        &room,
        "seat:owner",
        "owner-kind",
        protocol::SenderType::User,
        1
    ));
    assert!(hub.join(
        &room,
        "seat:one",
        "one-kind",
        protocol::SenderType::Agent,
        2
    ));
    assert!(hub.join(
        &room,
        "seat:two",
        "two-kind",
        protocol::SenderType::Agent,
        3
    ));
    drop(hub);
    let restored = hub_on(
        Arc::new(Store::open(dir.path().join("own.db").to_str()).unwrap()),
        "iye",
        "iye",
    );
    assert_eq!(restored.loca_kind(&room), LocaKind::Own);
    assert!(!restored.loca_policy(&room).listed);
}

#[test]
fn own_reminders_stay_out_of_care_but_an_ordinary_loca_still_relays() {
    let (_dir, hub, room) = personal_loca();
    hub.admit_member("loca-care", "agent", "master").unwrap();
    assert!(hub.caretaker_owns(Some("loca-care")));
    let mut signal = protocol::CareSignal {
        id: "own-reminder".into(),
        attention_id: "own-attention".into(),
        room: room.clone(),
        source_room: room.clone(),
        reason: protocol::CareReason::GoalReminder,
        audience: Default::default(),
        owner: Some("loca-care".into()),
        owner_principal_id: None,
        group: None,
        target: None,
        participants: Vec::new(),
        subject: "private reminder".into(),
        created_by: "owner-kind".into(),
        context: Vec::new(),
        attempt: 1,
        at: 1,
        escalated: false,
        state: Default::default(),
    };
    assert!(hub.locas_kept_from_care().contains(&room));
    hub.rehome_caretaker_signal(&mut signal, &room);
    assert_eq!(signal.room, room);
    hub.rehome_caretaker_signal(&mut signal, "ordinary-kind");
    assert_eq!(signal.room, "iye", "control: an ordinary loca still relays");
}
