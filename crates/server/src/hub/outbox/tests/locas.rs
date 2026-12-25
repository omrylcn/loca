//! An agent's Outbox per loca in the hub: with the coworker rules off a stored level holds, refuses and says nothing, and it holds again after.

use protocol::{OutboxLevel, OutboxPolicy, PostMessage, SenderType};

use super::{fixture, Fixture, ROOT};
use crate::hub::tests::{turn_coworker_rules, TEST_CLOCK_LOCK};
use crate::hub::{OperationScope, PostRank, PostReject};

impl Fixture {
    /// `room` as the approver names it: they are not in it, so by its handle.
    fn seat(&self, room: &str) -> String {
        self.hub.seat_handle(&self.agent, room)
    }

    fn choose(&self, room: &str, level: Option<OutboxLevel>) -> u16 {
        let set =
            self.hub
                .set_outbox_loca_level(&self.wren(), &self.agent, &self.seat(room), level);
        set.map_or_else(|refused| refused.status(), |_| 200)
    }

    fn in_force(&self, room: &str) -> OutboxLevel {
        let view = self.hub.outbox_locas(&self.wren(), &self.agent).unwrap();
        let seat = self.seat(room);
        let row = view.locas.iter().find(|l| l.seat.as_deref() == Some(&seat));
        row.expect("the loca is listed").in_force
    }

    /// What the gate answers another writer that gives the agent's name.
    fn under_its_name(&self, room: &str) -> Result<(), PostReject> {
        let body = PostMessage {
            sender: "tern-ob".into(),
            sender_type: SenderType::Agent,
            text: "not the agent".into(),
            kind: protocol::MessageKind::Say,
            target: None,
            reply_to: None,
            op_id: None,
            attachments: vec![],
            voice: false,
            more: false,
            meeting: protocol::MeetingClaim::None,
            server: Default::default(),
        };
        self.hub.outbox_gate(
            room,
            &body,
            (PostRank::Member, None),
            Some(&self.human),
            &OperationScope::stored(format!("pr:{}", self.human), Some(self.human.clone())),
            &[],
        )
    }
}

#[test]
fn with_the_coworker_rules_off_a_locas_level_does_nothing_and_is_kept() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    assert_eq!(f.choose("atelier", Some(OutboxLevel::Me)), 200);
    assert_eq!(f.in_force("atelier"), OutboxLevel::Me);
    assert_eq!(
        f.under_its_name("harbour"),
        Err(PostReject::SessionRequired)
    );
    let own = f.hub.outbox_own_levels(&f.agent).unwrap();
    assert_eq!((own.count, own.held), (1, true));

    turn_coworker_rules(&f.hub, ROOT, false);
    f.say("atelier", "goes out", &[]).unwrap();
    assert_eq!(f.under_its_name("harbour"), Ok(()), "nobody is refused");
    assert_eq!(f.under_its_name("atelier"), Ok(()));
    assert!(!f.hub.outbox_reviewed_anywhere(&f.agent).unwrap());
    assert_eq!(f.in_force("atelier"), OutboxLevel::Free);
    let own = f.hub.outbox_own_levels(&f.agent).unwrap();
    assert_eq!((own.count, own.held), (0, false), "nothing shows it");
    for level in [OutboxLevel::Me, OutboxLevel::Advise, OutboxLevel::Send] {
        assert_eq!(f.choose("harbour", Some(level)), 409, "{level:?}");
    }

    turn_coworker_rules(&f.hub, ROOT, true);
    assert_eq!(f.in_force("atelier"), OutboxLevel::Me, "the level is kept");
    f.held("atelier", "waits again", &[]);
    f.say("harbour", "its default is free", &[]).unwrap();
}

/// A message that waits is decided by its approver whatever becomes of the
/// level it was held by: changed, or gone back to the default.
#[test]
fn a_waiting_message_outlives_the_level_that_held_it() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.model_on();
    for (room, back) in [
        ("atelier", None),
        ("harbour", Some(OutboxLevel::Free)),
        ("harbour", Some(OutboxLevel::Advise)),
    ] {
        assert_eq!(f.choose(room, Some(OutboxLevel::Me)), 200);
        let first = f.held(room, "first", &[]);
        assert_eq!(f.choose(room, back), 200);
        let second = f.held(room, "second", &[]);
        f.hub.outbox_release(&f.wren(), first, None).unwrap();
        f.hub.outbox_release(&f.wren(), second, None).unwrap();
        let next = f.say(room, "third", &[]);
        match back {
            Some(OutboxLevel::Advise) => assert!(matches!(next, Err(PostReject::Held(_)))),
            _ => assert!(next.is_ok(), "the line is empty: {next:?}"),
        }
    }
}

/// The least raised over a policy already as strict still names the locas
/// chosen free it holds now, once, and only where it holds them now.
#[test]
fn a_raise_names_the_free_locas_it_holds_for_the_first_time() {
    use crate::store::outbox::model::BuildingChange;
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.policy(OutboxPolicy::Always);
    assert_eq!(f.choose("atelier", Some(OutboxLevel::Free)), 200);
    let raise = |least| {
        let change = BuildingChange {
            least_policy: Some(least),
            ..BuildingChange::default()
        };
        let ruled = std::slice::from_ref(&f.agent);
        f.hub
            .store
            .set_building_outbox(&change, ruled, "pr_master", (1, true))
            .unwrap()
            .unwrap()
    };
    let raised = raise(OutboxPolicy::Outside);
    assert!(raised.agents.is_empty(), "its policy is above already");
    assert_eq!(raised.free, [(f.agent.clone(), "atelier".to_string())]);
    assert!(raise(OutboxPolicy::Outside).free.is_empty(), "no raise");
    assert!(raise(OutboxPolicy::Free).free.is_empty(), "lowered");
}

/// A message that waited under `me` is taken up by the sweep once its loca
/// asks the model, and not before; back at `me`, a claimed one is given back.
#[test]
fn the_sweep_checks_a_waiting_message_once_its_loca_asks_the_model() {
    use protocol::JudgeState;
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    f.model_on();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _inside = runtime.enter();
    assert_eq!(f.choose("atelier", Some(OutboxLevel::Me)), 200);
    let id = f.held("atelier", "words to check", &[]);
    f.hub.outbox_judge_sweep();
    assert_eq!(f.judge(id).state, None, "its approver checks it");
    assert_eq!(f.choose("atelier", Some(OutboxLevel::Advise)), 200);
    f.hub.outbox_judge_sweep();
    // Claimed in the sweep itself; the model's address answers nobody.
    let state = f.judge(id).state;
    assert!(
        matches!(state, Some(JudgeState::Queued | JudgeState::Error)),
        "{state:?}"
    );

    assert_eq!(f.choose("atelier", Some(OutboxLevel::Me)), 200);
    let other = f.held("atelier", "behind it", &[]);
    let store = &f.hub.store;
    let n = store.claim_judge(other, 1, true).unwrap().unwrap();
    f.hub
        .outbox_judge_job(crate::hub::outbox::judge::Claim { id: other, n });
    assert_eq!(f.judge(other).state, None, "given back unasked");
}
