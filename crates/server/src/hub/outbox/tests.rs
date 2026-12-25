//! The Outbox in the hub, on a clock the test moves: the line one agent's
//! messages keep in a loca, the 50-message limit, the 24-hour expiry by the
//! sweep, and a held file that outlives the pending-upload sweep until its
//! message is decided.

mod locas;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{MessageKind, OutboxPolicy, PostMessage, SenderType, ServerFrame};

use super::{OutboxCaller, OUTBOX_HOLD_MS, OUTBOX_PENDING_MAX};
use crate::hub::tests::{
    critical_restart_hub, test_now_ms, turn_coworker_rules, TEST_CLOCK_LOCK, TEST_NOW,
};
use crate::hub::{Hub, OperationScope, PostRank, PostReject};
use crate::store::Store;

const ROOT: &str = "outbox-fixture-root";
const HOUR_MS: u64 = 60 * 60 * 1000;
const BIG: u64 = 1 << 30;

struct Fixture {
    hub: Hub,
    agent: String,
    human: String,
    db: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outbox.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("tern-ob", "agent", "master").unwrap();
    let human = hub.admit_member("wren-ob", "user", "master").unwrap();
    let agent_member = agent.id.clone();
    let agent = hub.member_principal(&agent.id).unwrap();
    let human = hub.member_principal(&human.id).unwrap();
    hub.set_coworker(&master, &agent, Some(&human)).unwrap();
    for loca in ["atelier", "harbour"] {
        hub.create_loca(loca, &master, None).unwrap();
        // The agent sits there: a release asks the door for it again.
        hub.invite_member_to_room(&agent_member, loca, "master")
            .unwrap();
    }
    turn_coworker_rules(&hub, ROOT, true);
    Fixture {
        hub,
        agent,
        human,
        db: path,
        _dir: dir,
    }
}

impl Fixture {
    fn policy(&self, policy: OutboxPolicy) {
        let caller = self.wren();
        self.hub
            .set_outbox_policy(&caller, &self.agent, policy)
            .unwrap();
    }

    fn wren(&self) -> OutboxCaller {
        OutboxCaller {
            principal: self.human.clone(),
        }
    }

    fn say(&self, room: &str, text: &str, files: &[&str]) -> Result<u64, PostReject> {
        self.say_op(room, text, files, None)
    }

    fn say_op(
        &self,
        room: &str,
        text: &str,
        files: &[&str],
        op_id: Option<&str>,
    ) -> Result<u64, PostReject> {
        let body = PostMessage {
            kind: MessageKind::Say,
            sender: "tern-ob".into(),
            sender_type: SenderType::Agent,
            target: None,
            text: text.into(),
            reply_to: None,
            op_id: op_id.map(str::to_string),
            attachments: files.iter().map(|f| f.to_string()).collect(),
            voice: false,
            more: false,
            meeting: protocol::MeetingClaim::None,
            server: Default::default(),
        };
        let scope = OperationScope::stored(format!("pr:{}", self.agent), Some(self.agent.clone()));
        self.hub
            .post_ranked(
                room,
                body,
                PostRank::Member,
                &scope,
                Some(&self.agent),
                None,
            )
            .map(|message| message.id)
    }

    fn held(&self, room: &str, text: &str, files: &[&str]) -> i64 {
        match self.say(room, text, files) {
            Err(PostReject::Held(receipt)) => receipt.hold_id,
            other => panic!("{text} was not held: {other:?}"),
        }
    }

    fn column(&self, id: i64, column: &str) -> Option<String> {
        let row = self.hub.store.outbox_hold(id).unwrap().unwrap();
        match column {
            "state" => Some(row.state),
            "body" => row.body,
            "attachments" => row.attachments,
            _ => unreachable!(),
        }
    }
}

/// Off with the coworker rules, the Outbox holds nobody and refuses nobody,
/// whatever is stored, the least policy included; what waits already is not
/// let out by the switch, only by its approver; on again, the stored policy
/// holds again.
#[test]
fn with_the_coworker_rules_off_no_policy_holds_and_none_is_lost() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    let waiting = f.held("harbour", "written before", &[]);
    turn_coworker_rules(&f.hub, ROOT, false);
    assert!(!f.hub.outbox_available());
    f.say("atelier", "goes out", &[]).unwrap();
    f.say("harbour", "not behind it either", &[]).unwrap();
    assert_eq!(
        f.column(waiting, "state").as_deref(),
        Some("pending"),
        "the switch lets out nothing that waits"
    );
    // A stored policy refuses no unproven writer of the Building either.
    let unproven = PostMessage {
        sender: "nobody-ob".into(),
        sender_type: SenderType::Agent,
        text: "hello".into(),
        kind: MessageKind::Say,
        target: None,
        reply_to: None,
        op_id: None,
        attachments: vec![],
        voice: false,
        more: false,
        meeting: protocol::MeetingClaim::None,
        server: Default::default(),
    };
    assert!(!matches!(
        f.hub.outbox_gate(
            "atelier",
            &unproven,
            (PostRank::Member, None),
            None,
            &OperationScope::stored("test:nobody".into(), None),
            &[],
        ),
        Err(PostReject::SessionRequired)
    ));
    turn_coworker_rules(&f.hub, ROOT, true);
    f.held("atelier", "waits again", &[]);
}

#[test]
fn a_later_message_waits_behind_a_held_one_in_its_loca_and_only_there() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    assert!(f.say("atelier", "free to say", &[]).is_ok(), "free sends");
    f.policy(OutboxPolicy::Outside);
    let first = f.held("atelier", "one", &[]);
    // Relaxed: a new loca hears it at once, but the loca where a message
    // waits keeps the order it was written in.
    f.policy(OutboxPolicy::Free);
    assert!(f.say("harbour", "elsewhere", &[]).is_ok());
    let second = f.held("atelier", "two", &[]);
    assert!(second > first);
    let caller = f.wren();
    assert_eq!(
        f.hub.outbox_release(&caller, second, None).unwrap_err(),
        super::OutboxError::NotHead
    );
    f.hub.outbox_release(&caller, first, None).unwrap();
    f.hub.outbox_release(&caller, second, None).unwrap();
    for id in [first, second] {
        assert_eq!(f.column(id, "state").as_deref(), Some("approved"));
        assert_eq!(f.column(id, "body"), None, "approved words are not kept");
    }
    assert!(f.say("atelier", "three", &[]).is_ok(), "the line is empty");
}

#[test]
fn an_agent_waits_with_at_most_fifty_messages() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    for n in 0..OUTBOX_PENDING_MAX {
        f.held(
            if n % 2 == 0 { "atelier" } else { "harbour" },
            &format!("m{n}"),
            &[],
        );
    }
    assert_eq!(
        f.say("atelier", "one too many", &[]).unwrap_err(),
        PostReject::OutboxFull
    );
}

#[test]
fn a_message_that_waited_a_day_expires_by_the_sweep_and_its_words_go() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Outside);
    let (mut frames, _) = f.hub.subscribe("atelier");
    let id = f.held("atelier", "the secret plan", &[]);
    TEST_NOW.fetch_add(OUTBOX_HOLD_MS - 1, Ordering::Relaxed);
    f.hub.sweep_tick();
    assert_eq!(f.column(id, "state").as_deref(), Some("pending"));
    TEST_NOW.fetch_add(2, Ordering::Relaxed);
    f.hub.sweep_tick();
    assert_eq!(f.column(id, "state").as_deref(), Some("expired"));
    assert_eq!(f.column(id, "body"), None, "the words are not kept");
    assert_eq!(f.column(id, "attachments"), None);
    let mut states = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        if let ServerFrame::Outbox { line } = frame {
            assert_eq!(line.id, id);
            states.push(serde_json::to_value(line.state).unwrap());
        }
    }
    assert_eq!(states, ["waiting", "dropped"]);
    let page = crate::store::NotificationPage {
        since: None,
        before: None,
        limit: 50,
        oldest_first: false,
    };
    let (told, _) = f.hub.store.notifications_for(&f.agent, page).unwrap();
    let expired = told
        .iter()
        .find(|n| n.title == "Outbox: expired")
        .expect("the agent is told");
    assert!(!expired.body.contains("secret"), "{expired:?}");
    assert_eq!(
        f.hub.outbox_release(&f.wren(), id, None).unwrap_err(),
        super::OutboxError::Expired
    );
}

#[test]
fn a_held_file_outlives_the_upload_sweep_until_its_message_is_decided() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let store = &f.hub.store;
    let now = TEST_NOW.load(Ordering::Relaxed);
    let kept = store
        .put_pending_attachment(
            "atelier",
            "u",
            "plan.txt",
            "text/plain",
            b"plan",
            now,
            BIG,
            BIG,
        )
        .unwrap();
    let dropped = store
        .put_pending_attachment(
            "atelier",
            "u",
            "draft.txt",
            "text/plain",
            b"draft",
            now,
            BIG,
            BIG,
        )
        .unwrap();
    f.policy(OutboxPolicy::Always);
    let first = f.held("atelier", "see the plan", &[&kept.id]);
    let second = f.held("atelier", "see the draft", &[&dropped.id]);
    // Two hours later the pending-upload sweep (one hour) runs: both stay.
    TEST_NOW.fetch_add(2 * HOUR_MS, Ordering::Relaxed);
    let later = TEST_NOW.load(Ordering::Relaxed);
    store.sweep_attachments(later, HOUR_MS);
    assert!(store.resolve_room_attachment("atelier", &kept.id).is_some());
    assert!(store
        .resolve_room_attachment("atelier", &dropped.id)
        .is_some());

    let (_, message) = f.hub.outbox_release(&f.wren(), first, None).unwrap();
    assert_eq!(message.attachments.len(), 1);
    assert!(store.read_room_attachment("atelier", &kept.id).is_some());
    assert_eq!(f.column(first, "attachments"), None);
    f.hub.outbox_discard(&f.wren(), second).unwrap();
    assert_eq!(f.column(second, "attachments"), None);
    assert_eq!(f.column(second, "body"), None);
    store.sweep_attachments(later, HOUR_MS);
    assert!(
        store
            .resolve_room_attachment("atelier", &dropped.id)
            .is_none(),
        "a discarded message's file goes with the next sweep"
    );
    assert!(store.read_room_attachment("atelier", &kept.id).is_some());
}

#[test]
fn an_edit_told_to_the_agent_is_cut_to_a_notices_bounds() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    let id = f.held("atelier", "short", &[]);
    let long = "word ".repeat(1_000);
    let edit = super::OutboxEdit {
        text: long.clone(),
        attachments: None,
    };
    let (_, message) = f.hub.outbox_release(&f.wren(), id, Some(edit)).unwrap();
    assert_eq!(message.text, long, "the message itself is not cut");
    let page = crate::store::NotificationPage {
        since: None,
        before: None,
        limit: 50,
        oldest_first: false,
    };
    let (told, _) = f.hub.store.notifications_for(&f.agent, page).unwrap();
    let edited = told
        .iter()
        .find(|n| n.title == "Outbox: edited")
        .expect("the agent is told");
    let length = edited.body.chars().count();
    assert!(
        length <= crate::hub::notifications::NOTIFICATION_BODY_MAX,
        "{length} characters"
    );
    assert!(edited.body.ends_with("…\""), "{}", edited.body);
}

#[test]
fn an_operation_sent_whose_message_is_gone_is_never_sent_again() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    let id = match f.say_op("atelier", "once", &[], Some("op-a")) {
        Err(PostReject::Held(receipt)) => receipt.hold_id,
        other => panic!("not held: {other:?}"),
    };
    let (_, message) = f.hub.outbox_release(&f.wren(), id, None).unwrap();
    // The message is gone from the archive (and from the loca's memory, as
    // after a restart): the operation names it as sent, never a new copy.
    rusqlite::Connection::open(&f.db)
        .unwrap()
        .execute("DELETE FROM messages WHERE id = ?1", [message.id as i64])
        .unwrap();
    let restarted = critical_restart_hub(f.hub.store.clone(), ROOT);
    let replay = Fixture {
        hub: restarted,
        agent: f.agent.clone(),
        human: f.human.clone(),
        db: f.db.clone(),
        _dir: tempfile::tempdir().unwrap(),
    };
    assert_eq!(
        replay
            .say_op("atelier", "once", &[], Some("op-a"))
            .unwrap_err(),
        PostReject::OutboxSent {
            hold_id: id,
            message_id: Some(message.id)
        }
    );
    assert_eq!(
        f.say_op("atelier", "mine", &[], Some("outbox-9"))
            .unwrap_err(),
        PostReject::ReservedOperation,
        "a release's operation id is the server's"
    );
}

#[test]
fn a_deleted_loca_drops_what_waits_and_neither_its_archive_nor_its_copy_holds_it() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    let id = f.held("atelier", "the unsent secret", &[]);
    assert!(f.say("atelier", "behind it", &[]).is_err());
    let unzip = |bytes: Vec<u8>| -> String {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut all = String::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            all.push_str(&entry.name().unwrap());
            let mut text = String::new();
            let _ = std::io::Read::read_to_string(&mut entry, &mut text);
            all.push_str(&text);
        }
        all
    };
    let archive = unzip(f.hub.loca_archive("atelier").unwrap());
    assert!(
        !archive.contains("unsent secret"),
        "the archive holds a held message"
    );
    f.hub
        .set_settings(
            "atelier",
            None,
            None,
            None,
            Some(true),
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
            None,
            None,
        )
        .unwrap();
    let copy = f
        .hub
        .delete_loca("atelier", Some("Master"))
        .unwrap()
        .expect("a copy is kept");
    let kept = unzip(std::fs::read(&copy.path).unwrap());
    assert!(
        !kept.contains("unsent secret"),
        "the copy holds a held message"
    );
    // Dropped before the delete: told as discarded, then its record goes
    // with the loca's.
    let page = crate::store::NotificationPage {
        since: None,
        before: None,
        limit: 50,
        oldest_first: false,
    };
    let (told, _) = f.hub.store.notifications_for(&f.agent, page).unwrap();
    assert!(told.iter().any(|n| n.title == "Outbox: discarded"
        && n.body.contains(&format!("(hold {id})"))
        && !n.body.contains("secret")));
    assert!(f.hub.store.outbox_hold(id).unwrap().is_none());
}

#[test]
fn without_a_database_the_outbox_refuses_instead_of_pretending() {
    let store = Store::open(None).unwrap();
    assert!(store
        .set_outbox_policy("pr_agent", Some("outside"), "pr_master", 1)
        .is_err());
    let made = store.make_outbox_hold(
        &crate::store::outbox::NewHold {
            agent_principal: "pr_agent",
            room: "atelier",
            scope_key: "pr:pr_agent",
            op_id: None,
            body: "{}",
            attachments: "[]",
            pins: &[],
            text_len: 0,
            created_at: 1,
            summons: None,
        },
        OUTBOX_PENDING_MAX,
    );
    assert!(made.is_err(), "{made:?}");
}

#[test]
fn a_writer_that_is_no_longer_active_is_refused_while_words_are_reviewed() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Outside);
    let body = PostMessage {
        kind: MessageKind::Say,
        sender: "ghost-ob".into(),
        sender_type: SenderType::User,
        target: None,
        text: "from nobody now".into(),
        reply_to: None,
        op_id: None,
        attachments: Vec::new(),
        voice: false,
        more: false,
        meeting: protocol::MeetingClaim::None,
        server: Default::default(),
    };
    let scope = OperationScope::stored("pr:pr_ghost".into(), Some("pr_ghost".into()));
    assert_eq!(
        f.hub
            .post_ranked(
                "atelier",
                body,
                PostRank::Member,
                &scope,
                Some("pr_ghost"),
                None
            )
            .unwrap_err(),
        PostReject::SessionRequired
    );
}

/// A caretaker's held answer is let out by its summons' own rule, which
/// only `summons_answerable` asks: a summons past its window refuses it,
/// though the hold itself has not waited a day and the loca is open.
#[test]
fn a_held_care_answer_is_not_let_out_once_its_summons_is_too_old() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("care.db").to_str()).unwrap());
    let mut hub = Hub::build(
        crate::hub::HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: true,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: ["loca-care".to_string()].into_iter().collect(),
        },
        store,
        protocol::RoomSettings::default(),
        1,
    );
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let master_id = master.principal_id.clone().expect("the Master's principal");
    let care = hub.admit_member("loca-care", "agent", "master").unwrap();
    let care_id = care.principal_id.clone().unwrap();
    hub.create_loca("atelier", &master, None).unwrap();
    turn_coworker_rules(&hub, ROOT, true);
    let caller = OutboxCaller {
        principal: master_id,
    };
    hub.set_outbox_policy(&caller, &care_id, OutboxPolicy::Outside)
        .unwrap();
    let summons = hub
        .post(
            "atelier",
            PostMessage {
                kind: MessageKind::Say,
                sender: "visitor".into(),
                sender_type: SenderType::User,
                target: None,
                text: "@loca-care who runs this?".into(),
                reply_to: None,
                op_id: None,
                attachments: Vec::new(),
                voice: false,
                more: false,
                meeting: protocol::MeetingClaim::None,
                server: Default::default(),
            },
            true,
            &OperationScope::stored("label:user:visitor".into(), None),
            None,
        )
        .unwrap();
    let signal = format!("summon:atelier:{}:loca-care", summons.id);
    // An hour later the caretaker answers; it is held.
    TEST_NOW.fetch_add(HOUR_MS, Ordering::Relaxed);
    let scope = OperationScope::stored(format!("pr:{care_id}"), Some(care_id.clone()));
    let held = match hub.answer_summons(
        "loca-care",
        Some(&care_id),
        &signal,
        "the Master".into(),
        &scope,
    ) {
        Err(crate::hub::attention::SummonsAnswerError::Post(PostReject::Held(receipt))) => {
            receipt.hold_id
        }
        other => panic!("the answer was not held: {other:?}"),
    };
    // A day after the summons, 23 hours after the hold.
    TEST_NOW.fetch_add(23 * HOUR_MS + 60_000, Ordering::Relaxed);
    let refused = hub.outbox_release(&caller, held, None).unwrap_err();
    assert!(
        matches!(&refused, super::OutboxError::Refused(why) if why.contains("older than a day")),
        "{refused:?}"
    );
}

impl Fixture {
    /// The model on at a loopback address nobody answers, with one rule,
    /// and the agent's check `advise`: a check runs as far as the model.
    fn model_on(&self) {
        use crate::store::outbox::model::{AgentChange, BuildingChange};
        let change = BuildingChange {
            enabled: Some(true),
            address: Some("http://127.0.0.1:9/v1".into()),
            model: Some("unit/d1".into()),
            rules: Some(vec!["No keys.".into()]),
            ..BuildingChange::default()
        };
        self.hub
            .store
            .set_building_outbox(&change, &[], "pr_master", (1, true))
            .unwrap()
            .unwrap();
        let advise = AgentChange {
            check: Some(protocol::OutboxCheck::Advise),
            ..AgentChange::default()
        };
        self.hub
            .store
            .change_agents_outbox(
                std::slice::from_ref(&self.agent),
                &advise,
                (&self.human, "set"),
                (1, true),
            )
            .unwrap()
            .unwrap();
    }

    fn judge(&self, id: i64) -> crate::store::outbox::judge::JudgeRow {
        self.hub.store.judge_of(id).unwrap()
    }
}

/// A claimed check that cannot run ends in `error` with its reason, and is
/// never left `queued`: here the Building's Outbox cannot be read.
#[test]
fn a_check_that_cannot_run_ends_in_error_and_is_never_left_queued() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    f.model_on();
    let id = f.held("atelier", "words to check", &[]);
    let n = f
        .hub
        .store
        .claim_judge(id, test_now_ms(), true)
        .unwrap()
        .unwrap();
    let conn = rusqlite::Connection::open(&f.db).unwrap();
    conn.execute(
        "UPDATE outbox_model SET enabled = 'broken' WHERE id = 1",
        [],
    )
    .unwrap();
    f.hub.outbox_judge_job(super::judge::Claim { id, n });
    let judged = f.judge(id);
    assert_eq!(
        judged.state,
        Some(protocol::JudgeState::Error),
        "{judged:?}"
    );
    assert_eq!(
        judged.reason.as_deref(),
        Some("the Building's Outbox could not be read")
    );
}

/// Words that cannot be read are never judged as an empty message:
/// the check is skipped, saying why, and a person decides.
#[test]
fn words_that_cannot_be_read_are_skipped_never_judged_empty() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    f.model_on();
    let id = f.held("atelier", "words to check", &[]);
    let n = f
        .hub
        .store
        .claim_judge(id, test_now_ms(), true)
        .unwrap()
        .unwrap();
    let conn = rusqlite::Connection::open(&f.db).unwrap();
    conn.execute(
        "UPDATE outbox_holds SET body = '{not a post' WHERE id = ?1",
        [id],
    )
    .unwrap();
    f.hub.outbox_judge_job(super::judge::Claim { id, n });
    let judged = f.judge(id);
    assert_eq!(
        judged.state,
        Some(protocol::JudgeState::Skipped),
        "{judged:?}"
    );
    assert_eq!(
        judged.reason.as_deref(),
        Some("its words could not be read")
    );
}

/// A pass the model judged behind a head that expires follows the
/// line, by the same limits as after a release.
#[test]
fn a_pass_behind_an_expired_head_follows() {
    use crate::store::outbox::judge::JudgeRow;
    use crate::store::outbox::model::{AgentChange, BuildingChange};
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    let change = BuildingChange {
        enabled: Some(true),
        address: Some("http://127.0.0.1:9/v1".into()),
        model: Some("unit/d1".into()),
        may_send: Some(true),
        rules: Some(vec!["No keys.".into()]),
        ..BuildingChange::default()
    };
    f.hub
        .store
        .set_building_outbox(&change, &[], "pr_master", (1, true))
        .unwrap()
        .unwrap();
    let send = AgentChange {
        check: Some(protocol::OutboxCheck::Send),
        ..AgentChange::default()
    };
    f.hub
        .store
        .change_agents_outbox(
            std::slice::from_ref(&f.agent),
            &send,
            (&f.human, "set"),
            (1, true),
        )
        .unwrap()
        .unwrap();
    let head = f.held("atelier", "the head", &[]);
    TEST_NOW.fetch_add(23 * HOUR_MS, Ordering::Relaxed);
    let behind = f.held("atelier", "behind it", &[]);
    let n = f
        .hub
        .store
        .claim_judge(behind, test_now_ms(), true)
        .unwrap()
        .unwrap();
    let pass = JudgeRow {
        state: Some(protocol::JudgeState::Pass),
        at: Some(test_now_ms()),
        model: Some("unit/d1".into()),
        rules: Some(super::judge::verdict::rules_hash(
            &["No keys.".into()],
            "send",
            "unit/d1",
        )),
        ..JudgeRow::default()
    };
    assert!(f.hub.store.record_judge(behind, n, &pass).unwrap());
    TEST_NOW.fetch_add(2 * HOUR_MS, Ordering::Relaxed);
    f.hub.expire_outbox();
    assert_eq!(f.column(head, "state").as_deref(), Some("expired"));
    assert_eq!(
        f.column(behind, "state").as_deref(),
        Some("approved"),
        "the pass behind it followed"
    );
}
