//! The meeting mark's lock discipline (R16, DATA-10): an agent's post never takes `audio`, so an Outbox release under `DECIDING` cannot invert the lock order.
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use protocol::{MessageKind, OutboxPolicy, PostMessage, SenderType};

use crate::hub::outbox::OutboxCaller;
use crate::hub::tests::{
    critical_restart_hub, test_now_ms, turn_coworker_rules, TEST_CLOCK_LOCK, TEST_NOW,
};
use crate::hub::{Hub, OperationScope, PostRank, PostReject};
use crate::store::Store;

const ROOT: &str = "mark-fixture-root";

/// Long enough for a post that does not wait to finish on a loaded runner.
const DONE_WITHIN: Duration = Duration::from_secs(20);

fn marked(sender: &str, sender_type: SenderType, target: &str) -> PostMessage {
    PostMessage {
        kind: MessageKind::Say,
        sender: sender.into(),
        sender_type,
        target: Some(target.into()),
        text: format!("@{target} is 412 merged?"),
        reply_to: None,
        op_id: None,
        attachments: Vec::new(),
        voice: false,
        // An agent's: kept where Meeting is on, and judged without `audio`.
        more: true,
        meeting: protocol::MeetingClaim::Running,
        server: Default::default(),
    }
}

fn post_as(
    hub: &Hub,
    room: &str,
    body: PostMessage,
    principal: &str,
) -> Result<protocol::Message, PostReject> {
    let scope = OperationScope::stored(format!("pr:{principal}"), Some(principal.to_string()));
    hub.post_ranked(room, body, PostRank::Member, &scope, Some(principal), None)
}

/// Run `work` on another thread while this one holds the `audio` lock:
/// `Some` with its answer when it finished without taking the lock.
fn while_audio_held<T: Send + 'static>(
    hub: &Arc<Hub>,
    wait: Duration,
    work: impl FnOnce(&Hub) -> T + Send + 'static,
) -> (Option<T>, mpsc::Receiver<T>) {
    let guard = hub.audio_lock();
    let (tx, rx) = mpsc::channel();
    let worker = hub.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work(&worker));
    });
    let done = rx.recv_timeout(wait).ok();
    drop(guard);
    (done, rx)
}

#[test]
fn the_meeting_mark_never_takes_audio_under_another_lock() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("mark.db").to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("tern-mk", "agent", "master").unwrap();
    let human = hub.admit_member("wren-mk", "user", "master").unwrap();
    let agent_member = agent.id.clone();
    let human_member = human.id.clone();
    let agent = hub.member_principal(&agent.id).unwrap();
    let human = hub.member_principal(&human.id).unwrap();
    hub.set_coworker(&master, &agent, Some(&human)).unwrap();
    hub.create_loca("atelier", &master, None).unwrap();
    hub.invite_member_to_room(&agent_member, "atelier", "master")
        .unwrap();
    hub.invite_member_to_room(&human_member, "atelier", "master")
        .unwrap();
    turn_coworker_rules(&hub, ROOT, true);
    let caller = OutboxCaller {
        principal: human.clone(),
    };
    hub.set_outbox_policy(&caller, &agent, OutboxPolicy::Always)
        .unwrap();
    let hub = Arc::new(hub);

    // The agent claims the mark; its message waits in the Outbox with the
    // body as written, `meeting: true` included.
    let held = match post_as(
        &hub,
        "atelier",
        marked("tern-mk", SenderType::Agent, "wren-mk"),
        &agent,
    ) {
        Err(PostReject::Held(receipt)) => receipt.hold_id,
        other => panic!("the agent's message was not held: {other:?}"),
    };
    // Its release posts under `outbox::DECIDING`. With `audio` held
    // elsewhere it must still finish: the writer is an agent, so the mark
    // is dropped before `audio` is asked.
    let (released, _) = while_audio_held(&hub, DONE_WITHIN, move |hub| {
        hub.outbox_release(&caller, held, None)
    });
    let (_, message) = released
        .expect("the release waited for the audio lock: the mark took `audio` under DECIDING")
        .expect("released");
    assert_eq!(message.meeting, None, "an agent's post keeps no mark");

    // A person's marked post is the one that asks `audio` (with no other
    // lock held): the test's lock is the one the mark takes.
    let asker = human.clone();
    let (early, rx) = while_audio_held(&hub, Duration::from_millis(300), move |hub| {
        post_as(
            hub,
            "atelier",
            marked("wren-mk", SenderType::User, "tern-mk"),
            &asker,
        )
    });
    assert!(
        early.is_none(),
        "a person's marked post asks the audio lock"
    );
    let posted = rx
        .recv_timeout(DONE_WITHIN)
        .expect("it goes on once the lock is free");
    // No meeting runs: the mark is dropped, the message is ordinary.
    assert_eq!(posted.expect("posted").meeting, None);
}
