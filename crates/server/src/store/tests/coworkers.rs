//! The coworker relation's rows: one accepted and one waiting row per agent
//! at most, every change logged, the limits and the decline cooldown read
//! from the log, every departure ending the relation in its own transaction
//! (a failing end fails the departure), nothing written for a principal no
//! longer active, and a database from before the tables gaining them empty.

use super::super::coworkers::DECLINE_COOLDOWN_MS;
use super::super::{AskLimit, Asked, CoworkerNotice, CoworkerRecord, SetOutcome, Store};

const LIMIT: AskLimit = AskLimit {
    max: 6,
    window_ms: 60 * 60 * 1000,
};

fn ask_notice(to: &str) -> CoworkerNotice {
    CoworkerNotice {
        to: to.to_string(),
        title: "asks".into(),
        body: String::new(),
    }
}

/// An agent and two people, by principal id.
fn people(store: &Store) -> (String, String, String, String) {
    let agent = store
        .add_member("mb_agent-fixture", "tern", "agent", 1, "master")
        .unwrap();
    let first = store
        .add_member("mb_first-fixture", "wren", "user", 1, "master")
        .unwrap();
    let second = store
        .add_member("mb_second-fixture", "heron", "user", 1, "master")
        .unwrap();
    (
        agent.principal_id.unwrap(),
        first.principal_id.unwrap(),
        second.principal_id.unwrap(),
        second.id,
    )
}

fn human_of(record: &CoworkerRecord) -> Option<&str> {
    record.accepted.as_ref().map(|r| r.human_principal.as_str())
}

#[test]
fn a_request_waits_is_replaced_answered_and_every_change_is_logged() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworkers.db").to_str()).unwrap();
    let (agent, wren, heron, _) = people(&store);

    let asked = store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 10, LIMIT)
        .unwrap()
        .unwrap();
    assert!(matches!(asked, Asked::New { .. }), "{asked:?}");
    // The same human again: nothing new is written.
    assert_eq!(
        store
            .ask_coworker(&agent, &wren, &ask_notice(&wren), 11, LIMIT)
            .unwrap(),
        Some(Asked::Waiting)
    );
    // Another human replaces the waiting request.
    store
        .ask_coworker(&agent, &heron, &ask_notice(&heron), 12, LIMIT)
        .unwrap();
    let record = store.coworker_record(&agent).unwrap();
    assert_eq!(human_of(&record), None, "nobody accepted yet");
    let pending = record.pending.expect("one request waits");
    assert_eq!(pending.human_principal, heron);

    // The replaced request is not wren's to accept any more.
    let first_id = pending.id - 1;
    let stale = store
        .answer_coworker_request(
            first_id,
            (&wren, &wren),
            (true, None, false),
            13,
            |_, _, _| Vec::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(stale, super::super::Answered::NotFound);
    // Nor is heron's request anyone else's.
    let not_wrens = store
        .answer_coworker_request(
            pending.id,
            (&wren, &wren),
            (true, None, false),
            13,
            |_, _, _| Vec::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(not_wrens, super::super::Answered::NotFound);

    store
        .answer_coworker_request(
            pending.id,
            (&heron, &heron),
            (true, None, false),
            14,
            |_, _, _| Vec::new(),
        )
        .unwrap()
        .unwrap();
    let record = store.coworker_record(&agent).unwrap();
    assert_eq!(human_of(&record), Some(heron.as_str()));
    assert!(record.pending.is_none());

    // Wren is asked and accepts: wren replaces heron.
    store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 15, LIMIT)
        .unwrap();
    let id = store.coworker_record(&agent).unwrap().pending.unwrap().id;
    store
        .answer_coworker_request(
            id,
            (&wren, &wren),
            (true, None, false),
            16,
            |_, _, handover| {
                assert_eq!(
                    handover.previous.map(|p| p.human_principal.clone()),
                    Some(heron.clone())
                );
                Vec::new()
            },
        )
        .unwrap();
    assert_eq!(
        human_of(&store.coworker_record(&agent).unwrap()),
        Some(wren.as_str())
    );

    // The Master clears it: the Master again.
    store
        .set_coworker(&agent, None, "master", 17, |_| Vec::new())
        .unwrap();
    assert_eq!(human_of(&store.coworker_record(&agent).unwrap()), None);

    let events: Vec<String> = store
        .coworker_log(&agent)
        .unwrap()
        .into_iter()
        .map(|(_, _, event, _, _)| event)
        .collect();
    assert_eq!(
        events,
        ["asked", "replaced", "asked", "accepted", "asked", "ended", "accepted", "cleared"]
    );
}

#[test]
fn an_agent_asks_at_most_six_times_an_hour() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-limit.db").to_str()).unwrap();
    let (agent, wren, heron, _) = people(&store);
    for at in 0..6u64 {
        let to = if at % 2 == 0 { &wren } else { &heron };
        let asked = store
            .ask_coworker(&agent, to, &ask_notice(to), 100 + at, LIMIT)
            .unwrap()
            .unwrap();
        assert!(matches!(asked, Asked::New { .. }), "ask {at}: {asked:?}");
    }
    let refused = store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 200, LIMIT)
        .unwrap()
        .unwrap();
    assert!(matches!(refused, Asked::Limited { .. }), "{refused:?}");
    // Once the first leaves the window, one more fits.
    let later = 100 + LIMIT.window_ms + 1;
    let asked = store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), later, LIMIT)
        .unwrap()
        .unwrap();
    assert!(matches!(asked, Asked::New { .. }), "{asked:?}");
}

#[test]
fn a_revoke_ends_the_relation_and_a_failed_one_leaves_it_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-leave.db").to_str()).unwrap();
    let (agent, wren, heron, heron_member) = people(&store);
    store
        .set_coworker(&agent, Some(&heron), "master", 1, |_| Vec::new())
        .unwrap();
    store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 2, LIMIT)
        .unwrap();

    // The relation's end fails: the revoke fails whole, heron stays.
    store
        .conn()
        .unwrap()
        .execute_batch(
            "CREATE TEMP TRIGGER keep_coworkers BEFORE DELETE ON coworkers
             BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
        )
        .unwrap();
    assert!(store.revoke_member_cascade(&heron_member, 3).is_err());
    assert!(
        store.active_principal(&heron).is_some(),
        "heron was not revoked"
    );
    assert_eq!(
        human_of(&store.coworker_record(&agent).unwrap()),
        Some(heron.as_str())
    );
    store
        .conn()
        .unwrap()
        .execute_batch("DROP TRIGGER keep_coworkers;")
        .unwrap();

    store.revoke_member_cascade(&heron_member, 4).unwrap();
    let record = store.coworker_record(&agent).unwrap();
    assert_eq!(
        human_of(&record),
        None,
        "the agent falls back to the Master"
    );
    assert!(record.pending.is_some(), "wren's request still waits");
    let log = store.coworker_log(&agent).unwrap();
    let last = log.last().unwrap();
    assert_eq!(
        (last.1.as_deref(), last.2.as_str(), last.3.as_str()),
        (Some(heron.as_str()), "left", heron.as_str())
    );
}

#[test]
fn a_smasters_removal_a_master_agents_revoke_and_a_promotion_end_the_relation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-ranks.db").to_str()).unwrap();
    let (agent, _, _, _) = people(&store);
    let kite = store.add_smaster("sm_kite-fixture", "kite", 1).unwrap();
    store
        .set_coworker(&agent, Some(&kite.principal_id), "master", 2, |_| {
            Vec::new()
        })
        .unwrap();
    assert!(store
        .remove_smaster(&kite.principal_id, 3)
        .unwrap()
        .is_some());
    assert_eq!(human_of(&store.coworker_record(&agent).unwrap()), None);

    // A Master Agent's own relation ends with its revoke.
    let human = store
        .add_member("mb_lark-fixture", "lark", "user", 4, "master")
        .unwrap()
        .principal_id
        .unwrap();
    let appointed = store
        .add_master_agent("ma_auto-fixture", "auto", "master", 5)
        .unwrap();
    store
        .set_coworker(&appointed.principal_id, Some(&human), "master", 6, |_| {
            Vec::new()
        })
        .unwrap();
    assert!(store
        .revoke_master_agent(&appointed.id, 7)
        .unwrap()
        .is_some());
    assert_eq!(
        store.coworker_record(&appointed.principal_id).unwrap(),
        CoworkerRecord::default()
    );

    // An agent made the Master Agent leaves its relation and its request.
    let scout = store
        .add_member("mb_scout-fixture", "scout", "agent", 8, "master")
        .unwrap();
    let scout_id = scout.principal_id.clone().unwrap();
    store
        .set_coworker(&scout_id, Some(&human), "master", 9, |_| Vec::new())
        .unwrap();
    let other = store
        .add_member("mb_other-fixture", "other", "user", 9, "master")
        .unwrap()
        .principal_id
        .unwrap();
    store
        .ask_coworker(&scout_id, &other, &ask_notice(&other), 10, LIMIT)
        .unwrap();
    assert!(store
        .promote_member_to_master_agent(&scout.id, "ma_scout-fixture", "master", 11)
        .unwrap()
        .is_some());
    assert_eq!(
        store.coworker_record(&scout_id).unwrap(),
        CoworkerRecord::default()
    );
    assert_eq!(
        store.coworker_log(&scout_id).unwrap().last().unwrap().2,
        "left"
    );
}

#[test]
fn a_decline_keeps_that_agent_from_asking_that_human_for_a_day() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-decline.db").to_str()).unwrap();
    let (agent, wren, heron, _) = people(&store);
    store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 100, LIMIT)
        .unwrap();
    let id = store.coworker_record(&agent).unwrap().pending.unwrap().id;
    store
        .answer_coworker_request(id, (&wren, &wren), (false, None, false), 200, |_, _, _| {
            Vec::new()
        })
        .unwrap();
    let again = store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 300, LIMIT)
        .unwrap()
        .unwrap();
    assert_eq!(
        again,
        Asked::Declined {
            retry_after_ms: 200 + DECLINE_COOLDOWN_MS - 300,
            by_master: false,
        }
    );
    // Another human may be asked at once; wren again once the day is over.
    let other = store
        .ask_coworker(&agent, &heron, &ask_notice(&heron), 300, LIMIT)
        .unwrap()
        .unwrap();
    assert!(matches!(other, Asked::New { .. }), "{other:?}");
    let later = store
        .ask_coworker(
            &agent,
            &wren,
            &ask_notice(&wren),
            201 + DECLINE_COOLDOWN_MS,
            LIMIT,
        )
        .unwrap()
        .unwrap();
    assert!(matches!(later, Asked::New { .. }), "{later:?}");
}

#[test]
fn at_most_six_asks_an_hour_reach_one_human_from_all_agents() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-human-limit.db").to_str()).unwrap();
    let (_, wren, _, _) = people(&store);
    for n in 0..7u64 {
        let agent = store
            .add_member(
                &format!("mb_swarm-{n}-fixture"),
                &format!("swarm-{n}"),
                "agent",
                1,
                "master",
            )
            .unwrap()
            .principal_id
            .unwrap();
        let asked = store
            .ask_coworker(&agent, &wren, &ask_notice(&wren), 10 + n, LIMIT)
            .unwrap()
            .unwrap();
        if n < 6 {
            assert!(matches!(asked, Asked::New { .. }), "ask {n}: {asked:?}");
        } else {
            assert!(matches!(asked, Asked::Limited { .. }), "ask {n}: {asked:?}");
        }
    }
}

#[test]
fn nothing_is_written_for_a_principal_no_longer_active() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-gone.db").to_str()).unwrap();
    let (agent, wren, _, _) = people(&store);
    let gone = store
        .add_member("mb_gone-fixture", "gone", "user", 1, "master")
        .unwrap();
    let gone_id = gone.principal_id.unwrap();
    store.revoke_member_cascade(&gone.id, 2).unwrap();
    assert_eq!(
        store
            .ask_coworker(&agent, &gone_id, &ask_notice(&gone_id), 3, LIMIT)
            .unwrap(),
        Some(Asked::Gone)
    );
    assert_eq!(
        store
            .set_coworker(&agent, Some(&gone_id), "master", 4, |_| Vec::new())
            .unwrap(),
        Some(SetOutcome::Gone)
    );
    // The failed set changed nothing it had begun: wren's request still waits.
    store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 5, LIMIT)
        .unwrap();
    store
        .set_coworker(&agent, Some(&gone_id), "master", 6, |_| Vec::new())
        .unwrap();
    assert!(store.coworker_record(&agent).unwrap().pending.is_some());
}

#[test]
fn a_database_from_before_the_relation_gains_its_tables_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("before-coworkers.db");
    let path = path.to_str().unwrap();
    let agent = {
        let store = Store::open(Some(path)).unwrap();
        let (agent, ..) = people(&store);
        store
            .conn()
            .unwrap()
            .execute_batch("DROP TABLE coworkers; DROP TABLE coworker_log;")
            .unwrap();
        agent
    };
    let store = Store::open(Some(path)).unwrap();
    assert_eq!(
        store.coworker_record(&agent).unwrap(),
        CoworkerRecord::default()
    );
    assert_eq!(store.agents_with_no_coworker().unwrap().len(), 1);
}

/// An agent and a person, each with its membership id and principal.
fn pair(store: &Store, tag: &str) -> ((String, String), (String, String)) {
    let agent = store
        .add_member(
            &format!("mb_{tag}-agent-fixture"),
            &format!("{tag}-bot"),
            "agent",
            1,
            "master",
        )
        .unwrap();
    let human = store
        .add_member(
            &format!("mb_{tag}-human-fixture"),
            &format!("{tag}-person"),
            "user",
            1,
            "master",
        )
        .unwrap();
    (
        (agent.id, agent.principal_id.unwrap()),
        (human.id, human.principal_id.unwrap()),
    )
}

#[test]
fn while_its_human_is_suspended_an_agent_is_among_the_masters() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-suspended.db").to_str()).unwrap();
    let ((_, agent), (human_member, human)) = pair(&store, "moss");
    store
        .set_coworker(&agent, Some(&human), "master", 2, |_| Vec::new())
        .unwrap();
    let masters = |store: &Store| -> Vec<String> {
        store
            .agents_with_no_coworker()
            .unwrap()
            .into_iter()
            .map(|(id, _, _)| id)
            .collect()
    };
    assert!(!masters(&store).contains(&agent));
    assert!(store.suspend_member(&human_member, "fixture", 3).unwrap());
    assert!(masters(&store).contains(&agent), "shown with the Master");
    assert_eq!(human_of(&store.coworker_record(&agent).unwrap()), None);
    assert!(store.resume_member(&human_member).unwrap());
    assert!(!masters(&store).contains(&agent), "the relation is back");
    assert_eq!(
        human_of(&store.coworker_record(&agent).unwrap()),
        Some(human.as_str())
    );
}

#[test]
fn a_suspended_agents_request_cannot_be_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-agent-suspended.db").to_str()).unwrap();
    let ((agent_member, agent), (_, human)) = pair(&store, "fern");
    store
        .ask_coworker(&agent, &human, &ask_notice(&human), 2, LIMIT)
        .unwrap();
    let id = store.coworker_record(&agent).unwrap().pending.unwrap().id;
    assert!(store.suspend_member(&agent_member, "fixture", 3).unwrap());
    assert_eq!(
        store
            .answer_coworker_request(id, (&human, &human), (true, None, false), 4, |_, _, _| {
                Vec::new()
            })
            .unwrap(),
        Some(super::super::Answered::NotFound)
    );
    assert!(store.resume_member(&agent_member).unwrap());
    store
        .answer_coworker_request(id, (&human, &human), (true, None, false), 5, |_, _, _| {
            Vec::new()
        })
        .unwrap();
    assert_eq!(
        human_of(&store.coworker_record(&agent).unwrap()),
        Some(human.as_str())
    );
}

#[test]
fn clearing_an_agent_that_has_the_master_already_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-clear.db").to_str()).unwrap();
    let ((_, agent), _) = pair(&store, "reed");
    assert_eq!(
        store
            .set_coworker(&agent, None, "master", 2, |_| Vec::new())
            .unwrap(),
        Some(SetOutcome::Done(Vec::new()))
    );
    assert!(store.coworker_log(&agent).unwrap().is_empty());
}

/// While an agent's words are reviewed, its human's accept of a new
/// coworker is not written: the policy is read in the accept's own
/// transaction, so one set a moment before counts; one set after does not
/// undo it; the Master's own decision is written.
#[test]
fn an_accept_is_not_written_while_the_agents_outbox_is_on() {
    use super::super::Answered;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("coworker-outbox.db").to_str()).unwrap();
    store
        .write_building_settings(None, Some(true), (None, None), &[], None, 1)
        .unwrap();
    let (agent, wren, heron, _) = people(&store);
    store
        .ask_coworker(&agent, &wren, &ask_notice(&wren), 1, LIMIT)
        .unwrap();
    let id = store.coworker_record(&agent).unwrap().pending.unwrap().id;
    store
        .set_outbox_policy(&agent, Some("outside"), "pr_master", 2)
        .unwrap();
    assert_eq!(
        store
            .answer_coworker_request(id, (&wren, &wren), (true, None, false), 3, |_, _, _| {
                Vec::new()
            })
            .unwrap(),
        Some(Answered::OutboxOn {
            agent_principal: agent.clone()
        })
    );
    assert_eq!(human_of(&store.coworker_record(&agent).unwrap()), None);
    // The Master's own decision (the actor is not the human) is written.
    assert!(matches!(
        store
            .answer_coworker_request(
                id,
                (&wren, "pr_master"),
                (true, None, false),
                4,
                |_, _, _| { Vec::new() }
            )
            .unwrap(),
        Some(Answered::Done { .. })
    ));
    assert_eq!(
        human_of(&store.coworker_record(&agent).unwrap()),
        Some(wren.as_str())
    );
    // Free again, then the accept first and the policy after: written.
    store
        .set_outbox_policy(&agent, None, "pr_master", 5)
        .unwrap();
    store
        .ask_coworker(&agent, &heron, &ask_notice(&heron), 6, LIMIT)
        .unwrap();
    let next = store.coworker_record(&agent).unwrap().pending.unwrap().id;
    assert!(matches!(
        store
            .answer_coworker_request(next, (&heron, &heron), (true, None, false), 7, |_, _, _| {
                Vec::new()
            })
            .unwrap(),
        Some(Answered::Done { .. })
    ));
    store
        .set_outbox_policy(&agent, Some("always"), "pr_master", 8)
        .unwrap();
    assert_eq!(
        human_of(&store.coworker_record(&agent).unwrap()),
        Some(heron.as_str())
    );
}
