//! Every answer that says an agent is online agrees with its seat at the table, on a test clock: a quiet runtime is not online anywhere.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{NewMentatRoom, RuntimeHealthUpdate, SenderType};
use serde_json::Value;

use super::super::{Hub, IdentityEdit};
use super::{critical_restart_hub, test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::Store;

const ROOT: &str = "presence-fixture-root";
const T0: u64 = 1_800_000_000_000;
const AGENT: &str = "rover-presence";
const MENTAT_ROOM: &str = "presence-sage";

fn at(ms: u64) {
    TEST_NOW.store(T0 + ms, Ordering::Relaxed);
}

fn idle() -> RuntimeHealthUpdate {
    RuntimeHealthUpdate {
        wake: "IDLE".into(),
        ack: "IDLE".into(),
        delivery_id: None,
        attention_id: None,
        stored: false,
        accepted: false,
        first_response: false,
        final_response: false,
        turn_completed: false,
    }
}

/// Each place that says whether the agent is online, read now: the Master's
/// Building › Coworker (the agent has no other coworker), its `/residents` row,
/// a person's My loca Agents tab (where it may be added) and the mentat
/// directory; the residents row's socket bit beside them.
struct Said {
    coworker_tab: Value,
    resident_online: bool,
    resident_stale: bool,
    my_loca: Value,
    mentat_directory: bool,
}

fn said(hub: &Hub, person: &str) -> Said {
    let tab = hub
        .coworker_agents(&hub.resolve_authority(Some(ROOT), None), false)
        .unwrap();
    let resident = hub
        .residents()
        .into_iter()
        .find(|r| r.name == AGENT)
        .expect("the agent is a resident");
    let my_loca = hub
        .my_loca_agents_view(person)
        .expect("a person's Agents tab");
    let row = my_loca["agents"]
        .as_array()
        .into_iter()
        .chain(my_loca["addable"].as_array())
        .flatten()
        .find(|row| row["name"] == AGENT)
        .cloned()
        .unwrap_or_else(|| panic!("the agent is on the Agents tab: {my_loca}"));
    Said {
        coworker_tab: tab["unclaimed"][0]["online"].clone(),
        resident_online: resident.online,
        resident_stale: resident.runtime_stale,
        my_loca: row["online"].clone(),
        mentat_directory: hub
            .mentat_directory()
            .iter()
            .find(|listing| listing.room == MENTAT_ROOM)
            .expect("the mentat room is listed")
            .online,
    }
}

/// Release 0.32.6 drew an agent away at its table once its runtime went
/// quiet, while Building › Coworker, My loca's Agents tab and the mentat
/// directory still said online from the open socket alone.
#[test]
fn an_agent_whose_runtime_went_quiet_is_online_nowhere_until_it_reports() {
    let _clock = TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("presence.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    at(0);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member(AGENT, "agent", "master").unwrap();
    let person = hub.admit_member("wren-presence", "user", "master").unwrap();
    let agent_principal = hub.member_principal(&agent.id).unwrap();
    let person = hub.member_principal(&person.id).unwrap();
    hub.found_mentat_room(
        MENTAT_ROOM,
        &master,
        None,
        &IdentityEdit::default(),
        &NewMentatRoom {
            topic: "Questions about presence".into(),
            mentat: Some(AGENT.into()),
        },
    )
    .expect("a mentat room is founded");
    // The listener's sockets: its Lobby line and its seat as the mentat.
    hub.lobby_join(&agent.id);
    assert!(hub.join_proven(
        MENTAT_ROOM,
        &format!("pid:{agent_principal}"),
        AGENT,
        SenderType::Agent,
        7,
        Some(&agent_principal),
    ));
    hub.report_runtime_health(AGENT, idle())
        .expect("the runtime reports");

    let now = said(&hub, &person);
    assert_eq!(now.coworker_tab, true);
    assert_eq!(now.my_loca, true);
    assert!(now.mentat_directory);
    assert!(now.resident_online && !now.resident_stale);

    // A minute and a sweep later the table draws its seat away.
    at(60_001);
    hub.sweep_tick();
    assert!(
        hub.members(MENTAT_ROOM)
            .iter()
            .any(|m| m.name == AGENT && m.runtime_stale),
        "the table says away"
    );
    let quiet = said(&hub, &person);
    assert_eq!(
        quiet.coworker_tab, false,
        "Building › Coworker says what the table says"
    );
    assert_eq!(
        quiet.my_loca, false,
        "My loca's Agents tab says what the table says"
    );
    assert!(
        !quiet.mentat_directory,
        "the mentat directory says what the table says"
    );
    assert!(
        quiet.resident_online && quiet.resident_stale,
        "the residents row keeps the socket and carries the mark"
    );

    // Its next report brings it back everywhere at once.
    hub.report_runtime_health(AGENT, idle())
        .expect("the runtime reports again");
    let back = said(&hub, &person);
    assert_eq!(back.coworker_tab, true);
    assert_eq!(back.my_loca, true);
    assert!(back.mentat_directory);
    assert!(back.resident_online && !back.resident_stale);
}
