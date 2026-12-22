//! When Live switches itself off, on a test clock: after `live_timeout_secs`
//! in which nobody wrote (`live-expired:<s>`, unchanged), and after
//! `live_people_idle_secs` in which no person wrote, however much the agents
//! did (`live-expired:<s>:people`).

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{MessageKind, PostMessage, RoomSettings, SenderType, ServerFrame};
use tokio::sync::broadcast;

use super::super::{Hub, HubConfig};
use super::{test_now_ms, TEST_CLOCK_LOCK, TEST_NOW};
use crate::store::Store;

const T0: u64 = 1_800_000_000_000;
const ROOM: &str = "table";
const MIN: u64 = 60_000;

fn hub_on(store: Arc<Store>) -> Hub {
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
        store,
        RoomSettings::default(),
        1,
    );
    hub.now_ms = test_now_ms;
    hub
}

fn hub() -> Hub {
    hub_on(Arc::new(Store::open(None).unwrap()))
}

fn at(ms: u64) {
    TEST_NOW.store(T0 + ms, Ordering::Relaxed);
}

fn say(hub: &Hub, who: &str, sender_type: SenderType) {
    post(hub, who, sender_type, MessageKind::Say);
}

fn post(hub: &Hub, who: &str, sender_type: SenderType, kind: MessageKind) {
    hub.post(
        ROOM,
        PostMessage {
            kind,
            sender: who.into(),
            sender_type,
            target: None,
            text: format!("{who} says something"),
            reply_to: None,
            op_id: None,
            attachments: Vec::new(),
            voice: false,
            more: false,
            meeting: protocol::MeetingClaim::None,
            server: Default::default(),
        },
        false,
        &who.into(),
        None,
    )
    .expect("accepted");
}

fn set(hub: &Hub, live: Option<bool>, people_idle: Option<u32>) {
    hub.set_settings(
        ROOM,
        None,
        None,
        live,
        None,
        None,
        people_idle,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("settings saved");
}

fn set_live(hub: &Hub, on: bool) {
    set(hub, Some(on), None);
}

/// Every `live-expired` control the room has sent since the last call.
fn expiries(events: &mut broadcast::Receiver<ServerFrame>) -> Vec<String> {
    let mut seen = Vec::new();
    while let Ok(frame) = events.try_recv() {
        if let ServerFrame::Control { cmd } = frame {
            if cmd.starts_with("live-expired") {
                seen.push(cmd);
            }
        }
    }
    seen
}

/// Two agents answer each other every 30 seconds from `from` to `to`
/// (milliseconds after T0), the sweep running after each message; returns
/// whether Live was still on at each probe time in `probes`.
fn agents_talk(hub: &Hub, from: u64, to: u64, probes: &[u64]) -> Vec<bool> {
    let mut on_at = Vec::new();
    let mut t = from;
    let mut turn = 0;
    while t <= to {
        at(t);
        say(
            hub,
            if turn % 2 == 0 { "ada" } else { "bo" },
            SenderType::Agent,
        );
        hub.expire_live();
        if probes.contains(&t) {
            on_at.push(hub.is_live(ROOM));
        }
        t += 30_000;
        turn += 1;
    }
    on_at
}

#[test]
fn agents_alone_end_live_after_ten_minutes() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let hub = hub();
    at(0);
    set_live(&hub, true);
    let (mut events, _) = hub.subscribe(ROOM);

    let on = agents_talk(
        &hub,
        30_000,
        11 * MIN,
        &[9 * MIN, 10 * MIN, 10 * MIN + 30_000],
    );

    assert_eq!(
        on,
        vec![true, true, false],
        "on at 9 and 10 minutes, off just after 10"
    );
    assert!(!hub.is_live(ROOM), "agents alone do not switch it back on");
    assert_eq!(
        expiries(&mut events),
        vec!["live-expired:600:people".to_string()]
    );
}

#[test]
fn a_person_writing_at_minute_nine_keeps_live_to_minute_nineteen() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let hub = hub();
    at(0);
    set_live(&hub, true);
    let (mut events, _) = hub.subscribe(ROOM);

    let before = agents_talk(&hub, 30_000, 9 * MIN - 30_000, &[]);
    assert!(before.is_empty());
    at(9 * MIN);
    say(&hub, "ayla", SenderType::User);
    hub.expire_live();
    let on = agents_talk(
        &hub,
        9 * MIN + 30_000,
        20 * MIN,
        &[18 * MIN, 19 * MIN, 20 * MIN],
    );

    assert_eq!(on, vec![true, true, false], "on at 18 and 19, off by 20");
    assert_eq!(
        expiries(&mut events),
        vec!["live-expired:600:people".to_string()]
    );
}

/// A person's announcement is a person speaking; the line the server writes
/// when the Lead changes is not, though it is an announcement by "loca".
#[test]
fn an_announcement_by_a_person_restarts_the_clock_and_a_server_line_does_not() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let hub = hub();
    at(0);
    set_live(&hub, true);
    let (mut events, _) = hub.subscribe(ROOM);
    agents_talk(&hub, 30_000, 4 * MIN - 30_000, &[]);
    at(4 * MIN);
    post(&hub, "ayla", SenderType::User, MessageKind::Announce);
    agents_talk(&hub, 4 * MIN + 30_000, 9 * MIN - 30_000, &[]);
    at(9 * MIN);
    hub.set_lead(ROOM, Some("ada".into()), "ayla")
        .expect("lead set");

    let on = agents_talk(
        &hub,
        9 * MIN + 30_000,
        15 * MIN,
        &[11 * MIN, 14 * MIN, 14 * MIN + 30_000],
    );

    assert_eq!(on, vec![true, true, false], "counted from the announcement");
    assert_eq!(
        expiries(&mut events),
        vec!["live-expired:600:people".to_string()]
    );
}

#[test]
fn silence_still_ends_live_after_its_timeout_with_the_old_frame() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let hub = hub();
    at(0);
    set_live(&hub, true);
    let (mut events, _) = hub.subscribe(ROOM);
    at(10_000);
    say(&hub, "ayla", SenderType::User);

    at(130_000);
    hub.expire_live();
    assert!(
        hub.is_live(ROOM),
        "120 seconds of silence exactly is not past it"
    );
    at(130_001);
    hub.expire_live();
    assert!(!hub.is_live(ROOM));
    assert_eq!(expiries(&mut events), vec!["live-expired:120".to_string()]);
}

#[test]
fn with_the_people_rule_off_agents_keep_live_on() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let hub = hub();
    at(0);
    set(&hub, Some(true), Some(0));
    let (mut events, _) = hub.subscribe(ROOM);

    let on = agents_talk(&hub, 30_000, 30 * MIN, &[11 * MIN, 30 * MIN]);

    assert_eq!(on, vec![true, true], "only silence ends it, as before");
    assert!(expiries(&mut events).is_empty());
}

#[test]
fn switching_live_off_and_on_restarts_the_people_clock() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let hub = hub();
    at(0);
    set_live(&hub, true);
    let (mut events, _) = hub.subscribe(ROOM);
    agents_talk(&hub, 30_000, 5 * MIN - 30_000, &[]);
    at(5 * MIN);
    set_live(&hub, false);
    set_live(&hub, true);

    let on = agents_talk(
        &hub,
        5 * MIN + 30_000,
        16 * MIN,
        &[10 * MIN + 30_000, 15 * MIN, 15 * MIN + 30_000],
    );

    assert_eq!(
        on,
        vec![true, true, false],
        "counted from the second switch"
    );
    assert_eq!(
        expiries(&mut events),
        vec!["live-expired:600:people".to_string()]
    );
}

/// After a restart the people clock starts at the first sweep: the moment
/// Live was switched on is not stored, and guessing it from history could end
/// Live early.
#[test]
fn after_a_restart_the_people_clock_starts_again() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.db");
    let store = Arc::new(Store::open_at(path.to_str(), T0).unwrap());
    let first = hub_on(store);
    at(0);
    set_live(&first, true);
    agents_talk(&first, 30_000, 9 * MIN, &[]);
    drop(first);

    at(9 * MIN + 30_000);
    let store = Arc::new(Store::open_at(path.to_str(), T0).unwrap());
    let hub = hub_on(store);
    assert!(hub.is_live(ROOM), "Live survives the restart");
    hub.expire_live();
    let (mut events, _) = hub.subscribe(ROOM);

    let on = agents_talk(
        &hub,
        10 * MIN,
        20 * MIN,
        &[11 * MIN, 19 * MIN, 19 * MIN + 30_000, 20 * MIN],
    );

    assert_eq!(
        on,
        vec![true, true, true, false],
        "ten minutes from the restart"
    );
    assert_eq!(
        expiries(&mut events),
        vec!["live-expired:600:people".to_string()]
    );
}
