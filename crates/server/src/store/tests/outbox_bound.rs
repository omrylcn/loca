//! The Outbox model's bound and the coworker relation's writes, each met inside its own transaction: what a write reads there decides, not what a check read before.

use protocol::{OutboxCheck, OutboxPolicy};

use super::super::coworkers::manage::{AdmissionCoworker, AdmittedWith};
use super::super::outbox::model::{AgentChange, BuildingChange, ChoiceRefused};
use super::super::{AskLimit, Asked, CoworkerNotice, PersonAsked, SetOutcome, Store};

const LIMIT: AskLimit = AskLimit {
    max: 6,
    window_ms: 60 * 60 * 1000,
};

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("bound.db").to_str()).unwrap();
    // The Outbox works while the coworker rules are on.
    store
        .write_building_settings(None, Some(true), None, &[], None, 1)
        .unwrap();
    (store, dir)
}

fn principal(store: &Store, name: &str, kind: &str) -> String {
    store
        .add_member(&format!("mb_{name}-bound"), name, kind, 1, "master")
        .unwrap()
        .principal_id
        .unwrap()
}

fn least(store: &Store, least: OutboxPolicy, ruled: &[String]) -> Vec<String> {
    let change = BuildingChange {
        least_policy: Some(least),
        ..BuildingChange::default()
    };
    store
        .set_building_outbox(&change, ruled, "pr_master", (10, true))
        .unwrap()
        .unwrap()
}

fn policy(store: &Store, agent: &str) -> OutboxPolicy {
    store
        .outbox_policy(agent)
        .unwrap()
        .map_or(OutboxPolicy::Free, |s| s.value)
}

/// The race between an approver lowering an agent's policy and the Master
/// raising the least policy: the approver's check read the least as free,
/// the Master's raise came in between, and the approver's write meets the
/// least it reads in its own transaction: refused, nothing written.
#[test]
fn a_choice_below_the_least_is_refused_by_its_own_write() {
    let (store, _dir) = store();
    let agent = principal(&store, "tern", "agent");
    store
        .set_outbox_policy(&agent, Some("always"), "pr_wren", 1)
        .unwrap();
    least(&store, OutboxPolicy::Outside, std::slice::from_ref(&agent));
    let lowered = AgentChange {
        policy: Some(OutboxPolicy::Free),
        ..AgentChange::default()
    };
    let wrote = store
        .change_agents_outbox(
            std::slice::from_ref(&agent),
            &lowered,
            ("pr_wren", "set"),
            (11, true),
        )
        .unwrap();
    assert_eq!(wrote, Err(ChoiceRefused::BelowLeast(OutboxPolicy::Outside)));
    assert_eq!(
        policy(&store, &agent),
        OutboxPolicy::Always,
        "nothing written"
    );
    let send = AgentChange {
        check: Some(OutboxCheck::Send),
        ..AgentChange::default()
    };
    assert_eq!(
        store
            .change_agents_outbox(
                std::slice::from_ref(&agent),
                &send,
                ("pr_wren", "set"),
                (12, true)
            )
            .unwrap(),
        Err(ChoiceRefused::SendNotAllowed)
    );
}

/// Raising the least policy raises each agent below it, read in the raise's
/// own transaction (one lowered after the hub listed the agents included),
/// and never lowers one above it.
#[test]
fn raising_the_least_raises_only_the_agents_below_it_when_it_writes() {
    let (store, _dir) = store();
    let lowered = principal(&store, "tern", "agent");
    let strict = principal(&store, "plover", "agent");
    store
        .set_outbox_policy(&strict, Some("always"), "pr_wren", 1)
        .unwrap();
    let raised = least(
        &store,
        OutboxPolicy::Outside,
        &[lowered.clone(), strict.clone()],
    );
    assert_eq!(raised, vec![lowered.clone()]);
    assert_eq!(policy(&store, &lowered), OutboxPolicy::Outside);
    assert_eq!(
        policy(&store, &strict),
        OutboxPolicy::Always,
        "never lowered"
    );
}

/// A person's ask is logged and limited apart from an agent's: six
/// asks one person makes fill neither the window of requests asked of that
/// person nor the asked agents' own; six asks agents make of a person do
/// not fill that person's own asks.
#[test]
fn a_persons_asks_and_the_agents_asks_are_limited_apart() {
    let (store, _dir) = store();
    let wren = principal(&store, "wren", "user");
    let heron = principal(&store, "heron", "user");
    let agents: Vec<String> = (0..7)
        .map(|i| principal(&store, &format!("agent{i}"), "agent"))
        .collect();
    for (i, agent) in agents.iter().take(6).enumerate() {
        let asked = store
            .ask_for_agent((agent, &wren), 10 + i as u64, LIMIT, &[])
            .unwrap()
            .unwrap();
        assert!(matches!(asked, PersonAsked::New { .. }), "{i}: {asked:?}");
    }
    let seventh = store
        .ask_for_agent((&agents[6], &wren), 20, LIMIT, &[])
        .unwrap()
        .unwrap();
    assert!(
        matches!(seventh, PersonAsked::Limited { .. }),
        "the person's own window: {seventh:?}"
    );
    let notice = |to: &str| CoworkerNotice {
        to: to.into(),
        title: "asks".into(),
        body: String::new(),
    };
    let asked = store
        .ask_coworker(&agents[6], &wren, &notice(&wren), 21, LIMIT)
        .unwrap()
        .unwrap();
    assert!(
        matches!(asked, Asked::New { .. }),
        "an agent may still ask that person: {asked:?}"
    );
    // The other way: six agents ask heron; heron may still ask for one.
    for (i, agent) in agents.iter().take(6).enumerate() {
        let asked = store
            .ask_coworker(agent, &heron, &notice(&heron), 30 + i as u64, LIMIT)
            .unwrap()
            .unwrap();
        assert!(matches!(asked, Asked::New { .. }), "{i}: {asked:?}");
    }
    let free = principal(&store, "agent-free", "agent");
    let asked = store
        .ask_for_agent((&free, &heron), 40, LIMIT, &[])
        .unwrap()
        .unwrap();
    assert!(matches!(asked, PersonAsked::New { .. }), "{asked:?}");
}

/// A person's ask meets "no coworker" inside its own transaction: once the
/// agent has one, nothing is written.
#[test]
fn a_persons_ask_for_an_agent_that_has_a_coworker_writes_nothing() {
    let (store, _dir) = store();
    let agent = principal(&store, "tern", "agent");
    let wren = principal(&store, "wren", "user");
    let heron = principal(&store, "heron", "user");
    store
        .set_coworker(&agent, Some(&heron), "pr_master", 5, |_| Vec::new())
        .unwrap();
    let asked = store
        .ask_for_agent((&agent, &wren), 6, LIMIT, &[])
        .unwrap()
        .unwrap();
    assert_eq!(asked, PersonAsked::HasCoworker);
    assert!(store.asks_of_person(&wren).unwrap().is_empty());
}

/// A hand-back is checked and written in one transaction: a coworker the
/// Master replaced a moment ago clears nothing.
#[test]
fn a_hand_back_by_a_replaced_coworker_clears_nothing() {
    let (store, _dir) = store();
    let agent = principal(&store, "tern", "agent");
    let wren = principal(&store, "wren", "user");
    let heron = principal(&store, "heron", "user");
    store
        .set_coworker(&agent, Some(&wren), "pr_master", 5, |_| Vec::new())
        .unwrap();
    let set = store
        .set_coworker(&agent, Some(&heron), "pr_master", 6, |_| Vec::new())
        .unwrap();
    assert!(matches!(set, Some(SetOutcome::Done(_))));
    let handed = store
        .hand_back_agent((&agent, &wren), 7, |_| Vec::new())
        .unwrap();
    assert_eq!(handed, Some(None), "not wren's any more");
    let record = store.coworker_record(&agent).unwrap();
    assert_eq!(
        record.accepted.map(|r| r.human_principal),
        Some(heron.clone())
    );
    let handed = store
        .hand_back_agent((&agent, &heron), 8, |_| Vec::new())
        .unwrap();
    assert!(matches!(handed, Some(Some(_))));
    assert!(store.coworker_record(&agent).unwrap().accepted.is_none());
}

/// An agent admitted with a coworker gets both in one transaction: a
/// coworker who is no longer active admits nobody.
#[test]
fn an_admission_with_a_coworker_writes_both_or_neither() {
    let (store, _dir) = store();
    let wren = principal(&store, "wren", "user");
    let notices = |_: &str| Vec::new();
    let with = |human| AdmissionCoworker {
        human,
        actor: "pr_master",
        notices: &notices,
    };
    let (agent, _) = store
        .add_member_with(
            "mb_tern-bound",
            ("tern", "agent"),
            (2, "master"),
            AdmittedWith {
                coworker: Some(with(&wren)),
                outbox: None,
            },
        )
        .unwrap();
    let agent = agent.principal_id.unwrap();
    assert_eq!(
        store
            .coworker_record(&agent)
            .unwrap()
            .accepted
            .map(|r| r.human_principal),
        Some(wren.clone())
    );
    let refused = store.add_member_with(
        "mb_plover-bound",
        ("plover", "agent"),
        (3, "master"),
        AdmittedWith {
            coworker: Some(with("pr_nobody-here")),
            outbox: None,
        },
    );
    assert!(refused.is_err(), "{refused:?}");
    assert!(
        !store
            .load_members()
            .unwrap()
            .iter()
            .any(|m| m.name == "plover"),
        "nobody was admitted"
    );
}

/// A database from before the rules' column was named
/// `scope` (an unreleased build) opens, and keeps its rules; a fresh one
/// opens too.
#[test]
fn a_database_whose_rules_name_their_owner_opens_with_its_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("older.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE outbox_rules (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 owner TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 text TEXT NOT NULL,
                 set_by TEXT NOT NULL,
                 set_at INTEGER NOT NULL
             );
             CREATE INDEX outbox_rules_owner ON outbox_rules(owner, position);
             INSERT INTO outbox_rules (owner, position, text, set_by, set_at)
             VALUES ('building', 0, 'No keys.', 'pr_master', 1);",
        )
        .unwrap();
    }
    let store = Store::open(path.to_str()).unwrap();
    assert_eq!(
        store.outbox_rules_of("building").unwrap().0,
        vec!["No keys."]
    );
    let (fresh, _dir) = self::store();
    assert!(fresh.outbox_rules_of("building").unwrap().0.is_empty());
}

/// Each claim of a check is numbered; only the latest claim's verdict
/// is written.
#[test]
fn only_the_latest_claims_verdict_is_written() {
    use super::super::outbox::judge::JudgeRow;
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let conn = rusqlite::Connection::open(_dir.path().join("bound.db")).unwrap();
    conn.execute(
        "INSERT INTO outbox_holds (agent_principal, room, state, scope_key, text_len,
            attachment_count, created_at) VALUES (?1, 'ground', 'pending', 'k', 1, 0, 1)",
        [&agent],
    )
    .unwrap();
    let id = conn.last_insert_rowid();
    let first = store.claim_judge(id, 10, false).unwrap().unwrap();
    assert_eq!(
        store.claim_judge(id, 11, true).unwrap(),
        None,
        "queued: not again"
    );
    // As a lost claim: the sweep claims it again.
    conn.execute("UPDATE outbox_holds SET judge_at = 1 WHERE id = ?1", [id])
        .unwrap();
    let second = store.claim_judge(id, 200_000, false).unwrap().unwrap();
    assert_ne!(first, second);
    let pass = JudgeRow {
        state: Some(protocol::JudgeState::Pass),
        ..JudgeRow::default()
    };
    assert!(
        !store.record_judge(id, first, &pass).unwrap(),
        "an older claim"
    );
    assert!(store.record_judge(id, second, &pass).unwrap(), "the latest");
}

/// A least policy above free reviews every agent's words though no agent
/// has a row of its own, where the Outbox can work: the writes that ask
/// whether words are reviewed (a person's accept, an unproven writer) read
/// the least too. Where it cannot, the least holds nobody.
#[test]
fn a_least_policy_alone_reviews_every_agent_where_the_outbox_works() {
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    assert!(!store.any_outbox_policy(true).unwrap(), "free and no row");
    assert!(
        least(&store, OutboxPolicy::Outside, &[]).is_empty(),
        "none raised"
    );
    assert!(store.any_outbox_policy(true).unwrap(), "the least reviews");
    assert!(
        !store.any_outbox_policy(false).unwrap(),
        "where it cannot work"
    );
    let mut conn = store.conn().unwrap();
    let tx = conn.transaction().unwrap();
    assert!(
        super::super::outbox::reviewed(&tx, &agent, true).unwrap(),
        "no row of its own"
    );
    assert!(
        !super::super::outbox::reviewed(&tx, &agent, false).unwrap(),
        "where it cannot work"
    );
}

/// Where the Outbox cannot work the least holds nobody: the policy in force
/// is the stored one, free may be chosen, and a choice made before lands free.
#[test]
fn where_the_outbox_cannot_work_the_least_holds_nobody() {
    use protocol::OutboxDefault;
    let (store, _dir) = self::store();
    least(&store, OutboxPolicy::Always, &[]);
    let settings = store.outbox_settings(false).unwrap();
    assert_eq!(
        settings.least_policy,
        OutboxPolicy::Always,
        "kept as stored"
    );
    assert_eq!(settings.in_force(OutboxPolicy::Free), OutboxPolicy::Free);
    assert_eq!(settings.policies(), vec![OutboxPolicy::Free]);
    assert_eq!(settings.allows(Some(OutboxPolicy::Free), None), Ok(()));
    let landed = settings.bounded(OutboxDefault {
        policy: OutboxPolicy::Free,
        check: OutboxCheck::Me,
    });
    assert_eq!(landed.policy, OutboxPolicy::Free);
    let asked_always = settings.bounded(OutboxDefault {
        policy: OutboxPolicy::Always,
        check: OutboxCheck::Advise,
    });
    assert_eq!(
        asked_always.policy,
        OutboxPolicy::Free,
        "nothing but free lands"
    );
    let available = store.outbox_settings(true).unwrap();
    assert_eq!(available.in_force(OutboxPolicy::Free), OutboxPolicy::Always);
}
