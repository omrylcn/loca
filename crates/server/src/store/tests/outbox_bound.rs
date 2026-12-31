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
        .write_building_settings(None, Some(true), (None, None), &[], None, 1)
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
        .agents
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

/// A loca's level that is not free reviews the agent's words for the writes
/// that ask whether they are reviewed anywhere (a person's accept, an
/// unproven writer); a level chosen free reviews nothing.
#[test]
fn a_loca_level_that_is_not_free_reviews_the_agent() {
    use super::super::outbox::locas::LevelChange;
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let other = principal(&store, "kite", "agent");
    let set = |who: &str, level: Option<protocol::OutboxLevel>| {
        let change = LevelChange {
            agent: who,
            room: "ground",
            level,
            outside: true,
        };
        store
            .set_outbox_loca_level(&change, "pr_wren", (5, true))
            .unwrap()
            .unwrap();
    };
    let reviewed = |who: &str| {
        let mut conn = store.conn().unwrap();
        let tx = conn.transaction().unwrap();
        super::super::outbox::reviewed(&tx, who, true).unwrap()
    };
    set(&agent, Some(protocol::OutboxLevel::Free));
    assert!(
        !store.any_outbox_policy(true).unwrap(),
        "free reviews nothing"
    );
    assert!(!reviewed(&agent));
    set(&agent, Some(protocol::OutboxLevel::Me));
    assert!(store.any_outbox_policy(true).unwrap(), "one loca reviews");
    assert!(reviewed(&agent), "its own level");
    assert!(!reviewed(&other), "not another agent's");
    set(&agent, None);
    assert!(
        !store.any_outbox_policy(true).unwrap(),
        "back to the default"
    );
    assert!(!reviewed(&agent));
}

/// A level is met with the Building's bound in its own transaction: free
/// where the least holds, a model step the Master does not allow, and any
/// level that holds where the Outbox cannot work are refused unwritten.
#[test]
fn a_loca_level_meets_the_buildings_bound() {
    use super::super::outbox::locas::LevelChange;
    use protocol::OutboxLevel::{Free, Me, Send};
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let set = |level, outside, available| {
        let change = LevelChange {
            agent: &agent,
            room: "ground",
            level: Some(level),
            outside,
        };
        store
            .set_outbox_loca_level(&change, "pr_wren", (5, available))
            .unwrap()
    };
    assert_eq!(set(Send, true, true), Err(ChoiceRefused::SendNotAllowed));
    assert_eq!(set(Me, true, false), Err(ChoiceRefused::Unavailable));
    least(&store, OutboxPolicy::Outside, &[]);
    assert_eq!(
        set(Free, true, true),
        Err(ChoiceRefused::BelowLeast(OutboxPolicy::Outside))
    );
    assert_eq!(
        set(Free, false, true),
        Ok(()),
        "the least holds no place of theirs"
    );
    least(&store, OutboxPolicy::Always, &[]);
    assert_eq!(
        set(Free, false, true),
        Err(ChoiceRefused::BelowLeast(OutboxPolicy::Always))
    );
    assert_eq!(store.outbox_loca_levels(&agent).unwrap().len(), 1);
}

/// The levels offered for a loca are the ones its write takes, for every
/// least policy, in the approver's own places and outside them.
#[test]
fn the_levels_offered_are_the_ones_the_write_takes() {
    use super::super::outbox::locas::LevelChange;
    use protocol::OutboxLevel::{self, Advise, Free, Me};
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    for (least_policy, outside, offered) in [
        (OutboxPolicy::Free, true, vec![Free, Me, Advise]),
        (OutboxPolicy::Outside, true, vec![Me, Advise]),
        (OutboxPolicy::Outside, false, vec![Free, Me, Advise]),
        (OutboxPolicy::Always, true, vec![Me, Advise]),
        (OutboxPolicy::Always, false, vec![Me, Advise]),
    ] {
        least(&store, least_policy, &[]);
        let settings = store.outbox_settings(true).unwrap();
        assert_eq!(settings.levels(outside), offered, "{least_policy:?}");
        for level in OutboxLevel::ALL {
            let change = LevelChange {
                agent: &agent,
                room: "ground",
                level: Some(level),
                outside,
            };
            let taken = store
                .set_outbox_loca_level(&change, "pr_wren", (5, true))
                .unwrap()
                .is_ok();
            assert_eq!(
                taken,
                offered.contains(&level),
                "{level:?} at least {least_policy:?}, outside {outside}"
            );
        }
    }
}

/// A level written after its loca's records were deleted leaves no row: the
/// write reads that the loca is gone in its own transaction. A row kept from
/// before can still be taken away.
#[test]
fn a_level_for_a_loca_deleted_meanwhile_is_not_written() {
    use super::super::outbox::locas::LevelChange;
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let set = |level| {
        let change = LevelChange {
            agent: &agent,
            room: "ground",
            level,
            outside: true,
        };
        store
            .set_outbox_loca_level(&change, "pr_wren", (5, true))
            .unwrap()
    };
    assert_eq!(set(Some(protocol::OutboxLevel::Me)), Ok(()));
    store.delete_loca_records("ground", 6, None).unwrap();
    assert!(store.outbox_loca_levels(&agent).unwrap().is_empty());
    assert_eq!(
        set(Some(protocol::OutboxLevel::Me)),
        Err(ChoiceRefused::NoSuchLoca)
    );
    assert!(store.outbox_loca_levels(&agent).unwrap().is_empty());
    assert_eq!(set(None), Ok(()), "going back to the default stays free");
}

/// A sealed loca takes its levels with it, in the seal's own transaction,
/// and none is written there after.
#[test]
fn a_sealed_loca_takes_its_levels_and_no_more_are_written() {
    use super::super::outbox::locas::{LevelChange, OwnLevels};
    use protocol::OutboxLevel::{Free, Me};
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let set = |room, level| {
        let change = LevelChange {
            agent: &agent,
            room,
            level: Some(level),
            outside: true,
        };
        store
            .set_outbox_loca_level(&change, "pr_wren", (5, true))
            .unwrap()
    };
    assert_eq!(set("ground", Me), Ok(()));
    assert_eq!(set("annex", Free), Ok(()));
    let own = |count, held| OwnLevels { count, held };
    assert_eq!(store.outbox_own_levels(&agent).unwrap(), own(2, true));
    store.seal_room("ground", 6).unwrap();
    assert_eq!(store.outbox_own_levels(&agent).unwrap(), own(1, false));
    for level in [Me, Free] {
        assert_eq!(set("ground", level), Err(ChoiceRefused::NoSuchLoca));
    }
    assert_eq!(store.outbox_loca_levels(&agent).unwrap().len(), 1);
}

/// Keeping the default is one write for all: a loca with a level and a
/// sealed one are passed over, a second time finds nothing, and a sealed
/// loca takes the record with it.
#[test]
fn a_kept_default_passes_over_a_chosen_and_a_sealed_loca() {
    use super::super::outbox::locas::LevelChange;
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let change = LevelChange {
        agent: &agent,
        room: "chosen",
        level: Some(protocol::OutboxLevel::Me),
        outside: true,
    };
    assert_eq!(
        store
            .set_outbox_loca_level(&change, "pr_wren", (5, true))
            .unwrap(),
        Ok(())
    );
    store.seal_room("sealed", 5).unwrap();
    let keep = || {
        let rooms = ["chosen", "ground", "sealed"].map(str::to_string);
        store
            .keep_outbox_default(&agent, rooms, ("pr_wren", 6))
            .unwrap()
    };
    let kept = || -> Vec<(String, u64)> {
        let rows = store.outbox_loca_kept(&agent).unwrap();
        rows.into_iter()
            .map(|(room, by)| (room, by.set_at))
            .collect()
    };
    assert_eq!(keep(), 1);
    assert_eq!(kept(), vec![("ground".to_string(), 6)]);
    assert_eq!(keep(), 0);
    assert_eq!(store.outbox_loca_levels(&agent).unwrap().len(), 1);
    // Back to the default in a sealed loca records nothing there.
    let sealed = LevelChange {
        room: "sealed",
        level: None,
        ..change
    };
    let _ = store
        .set_outbox_loca_level(&sealed, "pr_wren", (7, true))
        .unwrap();
    assert_eq!(kept().len(), 1);
    store.seal_room("ground", 8).unwrap();
    assert!(kept().is_empty());
}

/// An accept that does not stand puts back what its level replaced, a level
/// or a kept default or neither, but never over a choice made since.
#[test]
fn an_undone_accept_restores_each_loca_but_one_chosen_since() {
    use super::super::outbox::locas::{EntryLevel, LevelChange};
    use protocol::OutboxLevel::{Advise, Free, Me};
    let (store, _dir) = self::store();
    let agent = principal(&store, "tern", "agent");
    let set = |room: &str, level, at| {
        let change = LevelChange {
            agent: &agent,
            room,
            level,
            outside: true,
        };
        store
            .set_outbox_loca_level(&change, "pr_wren", (at, true))
            .unwrap()
            .unwrap();
    };
    set("free", Some(Free), 1);
    set("kept", None, 2);
    let rooms = ["bare", "free", "kept", "since"].map(str::to_string);
    let entry = EntryLevel {
        agent: &agent,
        rooms: &rooms,
        level: Me,
    };
    let written = store
        .set_outbox_entry_level(&entry, "pr_wren", (3, true))
        .unwrap()
        .unwrap();
    assert_eq!(store.outbox_loca_levels(&agent).unwrap().len(), 4);
    assert!(store.outbox_loca_kept(&agent).unwrap().is_empty());
    set("since", Some(Advise), 4);
    store.undo_outbox_entry_level(&written, 5).unwrap();
    let levels: Vec<_> = store
        .outbox_loca_levels(&agent)
        .unwrap()
        .into_iter()
        .map(|(room, level)| (room, level.value, level.set_at))
        .collect();
    assert_eq!(
        levels,
        vec![
            ("free".to_string(), Free, 1),
            ("since".to_string(), Advise, 4)
        ]
    );
    let kept = store.outbox_loca_kept(&agent).unwrap();
    assert_eq!((kept.len(), kept[0].1.set_at), (1, 2));
}
