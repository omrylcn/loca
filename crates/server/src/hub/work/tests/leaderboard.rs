//! Leaderboards in the hub: an agent whose words wait for its coworker submits no attempt, as it adds no option to a
//! poll, nor does someone muted; an attempt carries its submitter's own name; attempts and changes at the same moment
//! keep the limit and reach a page in their order; the boards follow a loca that is renamed or deleted.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{
    Better, CreateLeaderboard, EditLeaderboard, Leaderboard, LeaderboardMetric, ModAction,
    OutboxPolicy, ServerFrame, SubmitAttempt, Takers,
};

use super::leaderboard::LeaderboardError;
use crate::hub::outbox::OutboxCaller;
use crate::hub::tests::{
    critical_restart_hub, test_now_ms, turn_coworker_rules, TEST_CLOCK_LOCK, TEST_NOW,
};
use crate::hub::Hub;
use crate::store::Store;

const ROOT: &str = "leaderboard-fixture-root";
const ROOM: &str = "workshop";

struct Fixture {
    hub: Hub,
    agent: String,
    human: String,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("leaderboards.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(1_800_000_000_000, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("kestrel-lb", "agent", "master").unwrap();
    let human = hub.admit_member("heron-lb", "user", "master").unwrap();
    hub.create_loca(ROOM, &master, None).unwrap();
    for member in [&agent.id, &human.id] {
        hub.invite_member_to_room(member, ROOM, "master").unwrap();
    }
    Fixture {
        agent: hub.member_principal(&agent.id).unwrap(),
        human: hub.member_principal(&human.id).unwrap(),
        hub,
        dir,
    }
}

impl Fixture {
    fn board(&self) -> u64 {
        self.board_with(None)
    }

    fn board_with(&self, attempt_limit: Option<u32>) -> u64 {
        let asked = CreateLeaderboard {
            title: "Parser speed".into(),
            description: None,
            metrics: vec![LeaderboardMetric {
                name: "runtime".into(),
                unit: Some("ms".into()),
                better: Better::Lower,
            }],
            takers: Takers::Everyone,
            named: Vec::new(),
            attempt_limit,
        };
        self.hub
            .create_leaderboard(ROOM, "master", None, asked)
            .unwrap()
            .id
    }

    fn submit(&self, id: u64, principal: &str, value: f64) -> Result<u32, LeaderboardError> {
        let asked = SubmitAttempt {
            values: vec![value],
            note: Some("cargo test -q\t(release)".into()),
        };
        let board = self.hub.submit_attempt(ROOM, id, principal, asked)?;
        Ok(board.standings.len() as u32)
    }

    fn read(&self, id: u64) -> Leaderboard {
        self.hub.leaderboard(ROOM, id).unwrap()
    }

    fn database(&self) -> std::path::PathBuf {
        self.dir.path().join("leaderboards.db")
    }
}

#[test]
fn an_agent_whose_words_wait_for_its_coworker_submits_no_attempt() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    let master = f.hub.resolve_authority(Some(ROOT), None);
    f.hub
        .set_coworker(&master, &f.agent, Some(&f.human))
        .unwrap();
    turn_coworker_rules(&f.hub, ROOT, true);
    let heron = OutboxCaller {
        principal: f.human.clone(),
    };
    f.hub
        .set_outbox_policy(&heron, &f.agent, OutboxPolicy::Always)
        .unwrap();
    assert_eq!(f.submit(id, &f.agent, 120.0), Err(LeaderboardError::Waits));
    assert!(f.hub.leaderboard(ROOM, id).unwrap().standings.is_empty());
    // A person is never held so; and the agent, once free, submits.
    assert_eq!(f.submit(id, &f.human, 150.0), Ok(1));
    f.hub
        .set_outbox_policy(&heron, &f.agent, OutboxPolicy::Free)
        .unwrap();
    assert_eq!(f.submit(id, &f.agent, 120.0), Ok(2));
    let board = f.hub.leaderboard(ROOM, id).unwrap();
    assert_eq!(board.standings[0].best.by, f.agent, "lower is better");
    assert_eq!(board.standings[0].best.name, "kestrel-lb");
}

#[test]
fn an_outsider_takes_no_part_and_a_value_must_be_a_finite_number() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    let outsider = f.hub.admit_member("plover-lb", "user", "master").unwrap();
    let outsider = f.hub.member_principal(&outsider.id).unwrap();
    assert_eq!(
        f.submit(id, &outsider, 1.0),
        Err(LeaderboardError::NotTaker)
    );
    for value in [f64::NAN, f64::INFINITY] {
        assert!(matches!(
            f.submit(id, &f.human, value),
            Err(LeaderboardError::Invalid(_))
        ));
    }
}

#[test]
fn an_attempt_carries_its_submitters_own_name_and_the_one_they_have_now() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    f.submit(id, &f.agent, 120.0).unwrap();
    let board = f.read(id);
    let attempt = &board.attempts.as_ref().unwrap()[0];
    assert_eq!(attempt.name, "kestrel-lb");
    assert_eq!(
        attempt.note.as_deref(),
        Some("cargo test -q (release)"),
        "a tab in a pasted note is a space"
    );
    assert_eq!(
        board.standings[0].best.note, None,
        "the notes are in the attempts, not again in the table"
    );
    let database = rusqlite::Connection::open(f.database()).unwrap();
    let renamed = database.execute(
        "UPDATE principals SET display_name = 'merlin-lb' WHERE id = ?1",
        [&f.agent],
    );
    assert_eq!(renamed.unwrap(), 1);
    let board = f.read(id);
    assert_eq!(board.standings[0].best.name, "merlin-lb");
    assert_eq!(board.attempts.unwrap()[0].name, "merlin-lb");
}

#[test]
fn someone_muted_submits_no_attempt_until_the_mute_is_lifted() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    let master = f.hub.resolve_authority(Some(ROOT), None);
    let moderate = |action| {
        f.hub.moderate(ROOM, action, "kestrel-lb", &master).unwrap();
    };
    moderate(ModAction::Mute);
    assert_eq!(f.submit(id, &f.agent, 120.0), Err(LeaderboardError::Muted));
    assert_eq!(f.submit(id, &f.human, 150.0), Ok(1), "only the one muted");
    moderate(ModAction::Unmute);
    assert_eq!(f.submit(id, &f.agent, 120.0), Ok(2));
}

#[test]
fn a_zero_has_no_sign_so_it_does_not_rank_below_another_zero() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    f.submit(id, &f.human, 0.0).unwrap();
    f.submit(id, &f.agent, -0.0).unwrap();
    let board = f.read(id);
    assert_eq!(board.standings[0].best.by, f.human, "the earlier attempt");
    let values = |place: usize| board.standings[place].best.values[0].is_sign_negative();
    assert!(!values(0) && !values(1));
}

#[test]
fn two_attempts_at_the_limit_at_once_leave_one() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    for _ in 0..10 {
        let id = f.board_with(Some(1));
        let mut said = std::thread::scope(|scope| {
            let asked = [1.0, 2.0].map(|value| {
                let f = &f;
                scope.spawn(move || f.submit(id, &f.agent, value))
            });
            asked.map(|one| one.join().unwrap())
        });
        said.sort_by_key(|answer| answer.is_err());
        assert_eq!(said, [Ok(1), Err(LeaderboardError::OverLimit(1))]);
        assert_eq!(f.read(id).attempts.unwrap().len(), 1);
        f.hub.delete_leaderboard(ROOM, id).unwrap();
    }
}

#[test]
fn a_page_gets_the_board_in_the_order_it_changed_and_ends_on_the_last() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    let mut page = f.hub.subscribe(ROOM).0;
    std::thread::scope(|scope| {
        for principal in [&f.agent, &f.human] {
            let f = &f;
            scope.spawn(move || {
                for value in 0..15 {
                    f.submit(id, principal, f64::from(value)).unwrap();
                }
            });
        }
        scope.spawn(|| {
            for open in 0..10 {
                let asked = EditLeaderboard {
                    title: Some(format!("Parser speed {open}")),
                    ..EditLeaderboard::default()
                };
                f.hub.edit_leaderboard(ROOM, id, asked).unwrap();
            }
        });
    });
    let mut told: Vec<Leaderboard> = Vec::new();
    while let Ok(frame) = page.try_recv() {
        if let ServerFrame::Leaderboard { leaderboard } = frame {
            told.push(leaderboard);
        }
    }
    assert!(
        told.windows(2).all(|two| two[0].rev <= two[1].rev),
        "{:?}",
        told.iter().map(|board| board.rev).collect::<Vec<_>>()
    );
    let last = told.last().expect("a frame");
    assert_eq!(last.rev, 41, "30 attempts and 10 changes after the first");
    let mut kept = f.read(id);
    kept.attempts = None;
    assert_eq!(*last, kept);
}

#[test]
fn the_boards_follow_a_loca_renamed_and_go_with_one_deleted() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.board();
    f.submit(id, &f.agent, 120.0).unwrap();
    f.submit(id, &f.human, 150.0).unwrap();
    let path = f.database();
    let Fixture { hub, dir: _dir, .. } = f;
    drop(hub);
    let store = Store::open(path.to_str()).unwrap();
    assert!(store.rename_room(ROOM, "atelier").unwrap());
    assert!(store.room_leaderboards(ROOM).unwrap().is_empty());
    let (_, attempts) = store
        .leaderboard_table("atelier", id, true)
        .unwrap()
        .unwrap();
    assert_eq!(attempts.len(), 2);

    let records = store.loca_records("atelier").unwrap();
    let archived = |table: &str| {
        let kept = records.tables.iter().find(|(name, _)| *name == table);
        kept.map_or(0, |(_, rows)| rows.len())
    };
    assert_eq!(archived("leaderboards"), 1);
    assert_eq!(archived("leaderboard_attempts"), 2);
    store.delete_loca_records("atelier", 0, None).unwrap();
    let database = rusqlite::Connection::open(&path).unwrap();
    for table in ["leaderboards", "leaderboard_attempts"] {
        let left: i64 = database
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}
