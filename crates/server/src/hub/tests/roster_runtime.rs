//! An agent seat whose runtime stopped reporting is away on the roster, on a test clock: the frame and the REST roster agree, both transitions are sent once, delivery is unchanged.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{Member, PostMessage, RoomSettings, RuntimeHealthUpdate, SenderType, ServerFrame};
use tokio::sync::broadcast;

use super::super::{Hub, HubConfig};
use super::{test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::Store;

const T0: u64 = 1_800_000_000_000;
const ROOM: &str = "table";
/// The sweep's period in `main.rs`.
const TICK: u64 = 15_000;

fn hub() -> Hub {
    let mut hub = Hub::build(
        HubConfig {
            admin_token: "MASTER".into(),
            room_token: String::new(),
            require_sessions: false,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        Arc::new(Store::open(None).unwrap()),
        RoomSettings::default(),
        1,
    );
    hub.now_ms = test_now_ms;
    hub
}

fn at(ms: u64) {
    TEST_NOW.store(T0 + ms, Ordering::Relaxed);
}

fn health(wake: &str) -> RuntimeHealthUpdate {
    RuntimeHealthUpdate {
        wake: wake.into(),
        ack: if wake == "IDLE" { "IDLE" } else { "PENDING" }.into(),
        delivery_id: None,
        attention_id: None,
        stored: false,
        accepted: false,
        first_response: false,
        final_response: false,
        turn_completed: false,
    }
}

/// A person, an agent whose runtime reports, and an agent that never does.
fn seated(hub: &Hub) {
    assert!(hub.join(ROOM, "name:host", "host", SenderType::User, 1));
    assert!(hub.join(ROOM, "name:worker", "worker", SenderType::Agent, 2));
    assert!(hub.join(ROOM, "name:hooked", "hooked", SenderType::Agent, 3));
}

/// Every roster frame the loca has sent since the last call.
fn rosters(events: &mut broadcast::Receiver<ServerFrame>) -> Vec<Vec<Member>> {
    let mut seen = Vec::new();
    while let Ok(frame) = events.try_recv() {
        if let ServerFrame::Members { members } = frame {
            seen.push(members);
        }
    }
    seen
}

/// The seats a roster marks stale, by name.
fn stale(members: &[Member]) -> Vec<String> {
    members
        .iter()
        .filter(|m| m.runtime_stale)
        .map(|m| m.name.clone())
        .collect()
}

#[test]
fn a_runtime_that_stopped_reporting_is_away_until_its_next_report() {
    let _clock = TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let hub = hub();
    at(0);
    seated(&hub);
    hub.report_runtime_health("worker", health("IDLE"))
        .expect("worker reports");
    // A person's name that reports is still a person: never marked.
    hub.report_runtime_health("host", health("IDLE"))
        .expect("host reports");
    let (mut events, _) = hub.subscribe(ROOM);

    // A minute without a report is the margin, not past it.
    at(60_000);
    hub.sweep_tick();
    assert!(rosters(&mut events).is_empty(), "nothing changed yet");
    assert!(stale(&hub.members(ROOM)).is_empty());

    at(60_001);
    hub.sweep_tick();
    let sent = rosters(&mut events);
    assert_eq!(sent.len(), 1, "one roster when the runtime went quiet");
    assert_eq!(stale(&sent[0]), vec!["worker".to_string()]);
    assert_eq!(
        stale(&hub.members(ROOM)),
        vec!["worker".to_string()],
        "the REST roster says what the frame said"
    );
    // The seat is still there: three seats, one of them away.
    assert_eq!(hub.members(ROOM).len(), 3);
    let wire = serde_json::to_value(&sent[0]).unwrap();
    let by_name = |name: &str| {
        wire.as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(by_name("worker")["runtime_stale"], true);
    assert!(
        by_name("hooked").get("runtime_stale").is_none(),
        "the field is left out where it is false"
    );

    // Later sweeps change nothing and send nothing.
    for tick in 1..=4 {
        at(60_001 + tick * TICK);
        hub.sweep_tick();
    }
    assert!(rosters(&mut events).is_empty(), "no roster on every tick");

    // The next report brings it back at once, without waiting for a sweep.
    hub.report_runtime_health("worker", health("IDLE"))
        .expect("worker reports again");
    let sent = rosters(&mut events);
    assert_eq!(sent.len(), 1, "one roster when the runtime came back");
    assert!(stale(&sent[0]).is_empty());
    assert!(stale(&hub.members(ROOM)).is_empty());
    hub.sweep_tick();
    assert!(rosters(&mut events).is_empty());
}

#[test]
fn a_busy_runtime_that_keeps_reporting_stays_at_the_table() {
    let _clock = TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let hub = hub();
    at(0);
    seated(&hub);
    let (mut events, _) = hub.subscribe(ROOM);
    rosters(&mut events);
    // Three minutes of one long turn: RUNNING with no progress, reported
    // every five seconds, the sweep running every fifteen.
    let mut t = 0;
    while t <= 180_000 {
        at(t);
        hub.report_runtime_health("worker", health("RUNNING"))
            .expect("worker reports");
        if t % TICK == 0 {
            hub.sweep_tick();
        }
        t += 5_000;
    }
    let busy = hub.runtime_health_for("worker").expect("a record");
    assert!(!busy.ready, "the runtime is degraded, not ready");
    assert!(rosters(&mut events).is_empty());
    assert!(stale(&hub.members(ROOM)).is_empty());
}

#[test]
fn an_agent_that_never_reported_and_every_person_stay_as_they_were() {
    let _clock = TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let hub = hub();
    at(0);
    seated(&hub);
    let (mut events, _) = hub.subscribe(ROOM);
    // An hour of sweeps: a bare listener, an older kit, or a server that
    // restarted after the last report has nothing to be stale against.
    for tick in 0..=240 {
        at(tick * TICK);
        hub.sweep_tick();
    }
    assert!(rosters(&mut events).is_empty());
    assert!(stale(&hub.members(ROOM)).is_empty());
}

#[test]
fn a_stale_agent_keeps_its_seat_and_still_gets_its_mention() {
    let _clock = TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let hub = hub();
    at(0);
    seated(&hub);
    hub.report_runtime_health("worker", health("IDLE"))
        .expect("worker reports");
    at(120_000);
    hub.sweep_tick();
    assert_eq!(stale(&hub.members(ROOM)), vec!["worker".to_string()]);

    let (mut events, _) = hub.subscribe(ROOM);
    let posted = hub
        .post(
            ROOM,
            PostMessage {
                kind: Default::default(),
                sender: "host".into(),
                sender_type: SenderType::User,
                target: Some("worker".into()),
                text: "@worker are you there?".into(),
                reply_to: None,
                op_id: None,
                attachments: Vec::new(),
                voice: false,
                more: false,
                meeting: protocol::MeetingClaim::None,
                server: Default::default(),
            },
            false,
            &"host".into(),
            None,
        )
        .expect("a mention to a stale agent is accepted");
    assert_eq!(posted.target.as_deref(), Some("worker"));
    let delivered = std::iter::from_fn(|| events.try_recv().ok())
        .any(|frame| matches!(frame, ServerFrame::Msg { message } if message.id == posted.id));
    assert!(delivered, "the mention goes to the open socket as before");
    // The seat is held: a second connection of the same identity is the
    // same seat, and leaving frees it as before.
    assert!(hub.join(ROOM, "name:worker", "worker", SenderType::Agent, 4));
    assert_eq!(hub.members(ROOM).len(), 3);
}

#[test]
fn a_revoked_agents_name_worn_again_does_not_start_out_away() {
    let _clock = TEST_CLOCK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let hub = hub();
    at(0);
    let member = hub
        .admit_member("worker", "agent", "master")
        .expect("admitted");
    seated(&hub);
    hub.report_runtime_health("worker", health("IDLE"))
        .expect("worker reports");
    at(120_000);
    hub.sweep_tick();
    assert_eq!(stale(&hub.members(ROOM)), vec!["worker".to_string()]);

    // The membership ends, and its runtime's last report with it.
    assert!(hub.revoke_member(&member.id).expect("revoked"));
    assert!(hub.runtime_health_for("worker").is_none());
    // Whoever sits under the name next has never reported here.
    assert!(hub.join(ROOM, "name:worker", "worker", SenderType::Agent, 9));
    hub.sweep_tick();
    assert!(stale(&hub.members(ROOM)).is_empty());
}
