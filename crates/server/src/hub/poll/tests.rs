//! Polls in the hub, on a clock the test moves: who opens and closes one,
//! single and several choices, a ballot replaced and taken back, what an
//! anonymous and a named poll show, the close by time with its one result
//! line, and the locas that have no polls.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use protocol::{MessageKind, OpenPoll, OutboxPolicy, SenderType, ServerFrame};
use tokio::sync::broadcast::Receiver;

use super::{PollCaller, PollReject, PollStanding, OPEN_POLLS_MAX};
use crate::hub::outbox::OutboxCaller;
use crate::hub::tests::{
    critical_restart_hub, test_now_ms, turn_coworker_rules, TEST_CLOCK_LOCK, TEST_NOW,
};
use crate::hub::{Hub, OperationScope};
use crate::store::Store;
use crate::sync::RecoverMutex;

mod add_option;

const ROOT: &str = "poll-fixture-root";
const T0: u64 = 1_800_000_000_000;
const HOUR: u64 = 60 * 60 * 1000;
const ROOM: &str = "atelier";

struct Fixture {
    hub: Hub,
    /// The agent `tern-pl`'s principal.
    agent: String,
    /// The person `wren-pl`'s principal: a member, no Operator.
    human: String,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("polls.db");
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = critical_restart_hub(store, ROOT);
    hub.now_ms = test_now_ms;
    TEST_NOW.store(T0, Ordering::Relaxed);
    let master = hub.resolve_authority(Some(ROOT), None);
    let agent = hub.admit_member("tern-pl", "agent", "master").unwrap();
    let human = hub.admit_member("wren-pl", "user", "master").unwrap();
    hub.create_loca(ROOM, &master, None).unwrap();
    for member in [&agent.id, &human.id] {
        hub.invite_member_to_room(member, ROOM, "master").unwrap();
    }
    let agent = hub.member_principal(&agent.id).unwrap();
    let human = hub.member_principal(&human.id).unwrap();
    Fixture {
        hub,
        agent,
        human,
        _dir: dir,
    }
}

fn at(ms: u64) {
    TEST_NOW.store(T0 + ms, Ordering::Relaxed);
}

impl Fixture {
    fn tern(&self) -> PollCaller {
        self.caller(
            "tern-pl",
            SenderType::Agent,
            &self.agent,
            PollStanding::Member,
        )
    }

    fn wren(&self) -> PollCaller {
        self.caller(
            "wren-pl",
            SenderType::User,
            &self.human,
            PollStanding::Member,
        )
    }

    /// A person by name and standing, with a principal of their own.
    fn person(&self, name: &str, standing: PollStanding) -> PollCaller {
        self.caller(name, SenderType::User, &format!("pr_{name}"), standing)
    }

    fn caller(
        &self,
        name: &str,
        kind: SenderType,
        principal: &str,
        standing: PollStanding,
    ) -> PollCaller {
        PollCaller {
            scope: OperationScope::stored(format!("pr:{principal}"), Some(principal.into())),
            name: name.into(),
            kind,
            standing,
        }
    }

    fn open(&self, by: &PollCaller, multiple: bool, anonymous: bool) -> u64 {
        self.open_in(ROOM, by, asked(multiple, anonymous, None))
            .expect("opened")
    }

    fn open_in(&self, room: &str, by: &PollCaller, poll: OpenPoll) -> Result<u64, PollReject> {
        self.hub.open_poll(room, by, &poll).map(|view| view.poll.id)
    }

    fn vote(&self, id: u64, by: &PollCaller, choices: &[u32]) -> Result<Vec<u32>, PollReject> {
        self.hub
            .vote_poll(ROOM, id, by, choices)
            .map(|view| view.poll.options.iter().map(|o| o.count).collect())
    }

    fn lines(&self, kind: MessageKind) -> Vec<protocol::Message> {
        self.hub
            .subscribe(ROOM)
            .1
            .into_iter()
            .filter(|m| m.kind == kind)
            .collect()
    }
}

fn asked(multiple: bool, anonymous: bool, closes_at: Option<u64>) -> OpenPoll {
    OpenPoll {
        question: "Which day suits the release?".into(),
        options: vec!["Monday".into(), "Tuesday".into(), "Friday".into()],
        multiple,
        anonymous,
        closes_at,
    }
}

/// Every `poll` frame sent so far, as JSON.
fn poll_frames(rx: &mut Receiver<ServerFrame>) -> Vec<serde_json::Value> {
    let mut frames = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        if matches!(frame, ServerFrame::Poll { .. }) {
            frames.push(serde_json::to_value(&frame).unwrap());
        }
    }
    frames
}

#[test]
fn a_member_may_not_open_a_poll_and_an_agent_the_operator_and_the_ranks_may() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    assert_eq!(
        f.open_in(ROOM, &f.wren(), asked(false, false, None)),
        Err(PollReject::OpenerOnly),
        "a person who is only a member"
    );
    for opener in [
        f.tern(),
        f.person("kestrel-op", PollStanding::Operator),
        f.person("heron-sm", PollStanding::Smaster),
        f.person("Master", PollStanding::Master),
    ] {
        assert!(
            f.open_in(ROOM, &opener, asked(false, false, None)).is_ok(),
            "{} opens a poll",
            opener.name
        );
    }
    // The poll is a message to everyone, readable as words.
    let polls = f.lines(MessageKind::Poll);
    assert_eq!(polls.len(), 4);
    assert_eq!(polls[0].sender, "tern-pl");
    assert_eq!(polls[0].sender_type, SenderType::Agent);
    assert_eq!(polls[0].target.as_deref(), Some("all"));
    assert_eq!(polls[0].sender_principal.as_deref(), Some(f.agent.as_str()));
    assert!(polls[0]
        .text
        .starts_with("Poll: Which day suits the release?\n1. Monday\n2. Tuesday\n3. Friday"));
}

#[test]
fn one_choice_takes_one_option_and_several_take_many() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let single = f.open(&f.tern(), false, false);
    assert!(matches!(
        f.vote(single, &f.wren(), &[0, 1]),
        Err(PollReject::BadChoice(_))
    ));
    assert!(matches!(
        f.vote(single, &f.wren(), &[3]),
        Err(PollReject::BadChoice(_))
    ));
    assert_eq!(f.vote(single, &f.wren(), &[1]), Ok(vec![0, 1, 0]));
    let several = f.open(&f.tern(), true, false);
    assert!(matches!(
        f.vote(several, &f.wren(), &[2, 2]),
        Err(PollReject::BadChoice(_))
    ));
    assert_eq!(f.vote(several, &f.wren(), &[2, 0]), Ok(vec![1, 0, 1]));
    assert_eq!(f.vote(999_999, &f.wren(), &[0]), Err(PollReject::NotFound));
}

#[test]
fn a_ballot_is_replaced_by_the_next_and_an_empty_one_takes_it_back() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    assert_eq!(f.vote(id, &f.wren(), &[0]), Ok(vec![1, 0, 0]));
    assert_eq!(f.vote(id, &f.wren(), &[2]), Ok(vec![0, 0, 1]));
    assert_eq!(f.vote(id, &f.tern(), &[2]), Ok(vec![0, 0, 2]));
    let mine = f.hub.room_polls(ROOM, &f.wren()).unwrap();
    assert_eq!((mine[0].voted, mine[0].mine.clone()), (true, vec![2]));
    assert_eq!(mine[0].poll.voters, 2);
    assert_eq!(f.vote(id, &f.wren(), &[]), Ok(vec![0, 0, 1]));
    let mine = f.hub.room_polls(ROOM, &f.wren()).unwrap();
    assert_eq!((mine[0].voted, mine[0].mine.clone()), (false, vec![]));
    assert_eq!(mine[0].poll.voters, 1);
}

#[test]
fn an_anonymous_poll_never_names_a_voter_and_a_named_one_does() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let (mut rx, _) = f.hub.subscribe(ROOM);
    let secret = f.open(&f.tern(), false, true);
    f.vote(secret, &f.wren(), &[1]).unwrap();
    f.vote(secret, &f.person("Master", PollStanding::Master), &[0])
        .unwrap();
    let frames = poll_frames(&mut rx);
    assert_eq!(frames.len(), 3, "opened, and two ballots");
    let read = f.hub.room_polls(ROOM, &f.tern()).unwrap();
    let told = serde_json::to_string(&(frames, &read)).unwrap();
    assert!(
        !told.contains("wren-pl") && !told.contains("Master"),
        "{told}"
    );
    assert!(read[0].poll.options.iter().all(|o| o.voters.is_none()));
    assert_eq!(read[0].poll.voters, 2);
    // Each reader learns their own choice, and only that.
    let wren = f.hub.room_polls(ROOM, &f.wren()).unwrap();
    assert_eq!(wren[0].mine, vec![1]);
    assert!(!serde_json::to_string(&wren).unwrap().contains("Master"));
    // No name is kept with an anonymous ballot.
    let kept = f.hub.store.poll(ROOM, secret).unwrap().unwrap();
    assert!(kept.ballots.iter().all(|ballot| ballot.voter.is_empty()));
    // Closing tells counts, never names.
    f.hub.close_poll(ROOM, secret, &f.tern()).unwrap();
    let result = f.lines(MessageKind::Announce).pop().unwrap();
    assert!(!result.text.contains("wren-pl") && !result.text.contains("Master"));

    let named = f.open(&f.tern(), false, false);
    f.vote(named, &f.wren(), &[1]).unwrap();
    let frames = poll_frames(&mut rx);
    let last = &frames.last().unwrap()["poll"]["options"];
    assert_eq!(last[1]["voters"], serde_json::json!(["wren-pl"]));
    assert_eq!(last[0]["voters"], serde_json::json!([]));
}

#[test]
fn a_poll_is_closed_by_its_opener_the_operator_or_a_rank_and_then_refuses_votes() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    f.vote(id, &f.wren(), &[0]).unwrap();
    assert_eq!(
        f.hub.close_poll(ROOM, id, &f.wren()).map(|_| ()),
        Err(PollReject::CloserOnly),
        "a member who did not open it"
    );
    let closed = f.hub.close_poll(ROOM, id, &f.tern()).unwrap();
    assert_eq!(closed.poll.closed_at, Some(T0));
    assert_eq!(closed.poll.closed_by.as_deref(), Some("tern-pl"));
    assert_eq!(f.vote(id, &f.wren(), &[1]), Err(PollReject::Closed));
    assert_eq!(
        f.hub.close_poll(ROOM, id, &f.tern()).map(|_| ()),
        Err(PollReject::Closed)
    );
    let results = f.lines(MessageKind::Announce);
    assert_eq!(results.len(), 1, "one result line");
    assert_eq!(
        results[0].text,
        "Poll closed: Which day suits the release?\n1. Monday · 1\n2. Tuesday · 0\n\
         3. Friday · 0\n1 voter"
    );
    assert_eq!(results[0].sender, "loca");
    assert_eq!(
        results[0].target.as_deref(),
        Some("tern-pl"),
        "to its opener"
    );
    assert_eq!(results[0].reply_to, Some(id));
    for closer in [
        f.person("kestrel-op", PollStanding::Operator),
        f.person("heron-sm", PollStanding::Smaster),
        f.person("Master", PollStanding::Master),
    ] {
        let id = f.open(&f.tern(), false, false);
        assert!(
            f.hub.close_poll(ROOM, id, &closer).is_ok(),
            "{}",
            closer.name
        );
    }
}

#[test]
fn a_poll_closes_by_its_time_with_one_result_line() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let opened = f
        .hub
        .open_poll(ROOM, &f.tern(), &asked(false, false, Some(T0 + 2 * HOUR)))
        .unwrap();
    assert!(f.lines(MessageKind::Poll)[0]
        .text
        .ends_with("One choice · names shown · closes in 2 h"));
    let swept = f
        .hub
        .open_poll(ROOM, &f.tern(), &asked(false, false, Some(T0 + 2 * HOUR)))
        .unwrap();
    f.vote(opened.poll.id, &f.wren(), &[2]).unwrap();
    at(HOUR);
    f.hub.expire_polls();
    assert!(f.lines(MessageKind::Announce).is_empty(), "not yet");
    at(2 * HOUR);
    // Read before the sweep: closed by its time already.
    let read = f.hub.room_polls(ROOM, &f.wren()).unwrap();
    assert!(read.iter().all(|p| p.poll.closed_at == Some(T0 + 2 * HOUR)));
    // A ballot after the time is refused, and closes it.
    assert_eq!(
        f.vote(opened.poll.id, &f.wren(), &[0]),
        Err(PollReject::Closed)
    );
    f.hub.expire_polls();
    f.hub.expire_polls();
    let results = f.lines(MessageKind::Announce);
    assert_eq!(results.len(), 2, "one line for each poll: {results:?}");
    assert!(results[0].text.contains("3. Friday · 1\n1 voter"));
    assert_eq!(results[1].reply_to, Some(swept.poll.id));
    assert!(results[1].text.ends_with("Nobody voted"));
    let read = f.hub.room_polls(ROOM, &f.wren()).unwrap();
    assert!(read.iter().all(|p| p.poll.closed_by.is_none()));
    // A closed poll is listed for a day after it closed.
    at(2 * HOUR + super::CLOSED_LISTED_MS + 1);
    assert!(f.hub.room_polls(ROOM, &f.wren()).unwrap().is_empty());
}

#[test]
fn a_birebir_a_person_s_own_loca_the_lobby_and_a_closed_loca_have_no_polls() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    // A conversation in the map, as `open_dm` leaves it.
    let pair = Hub::dm_room_id(&f.agent, &f.human);
    f.hub.dms.lock_or_recover().insert(
        pair.clone(),
        crate::store::Dm {
            room: pair.clone(),
            a: f.agent.clone(),
            b: f.human.clone(),
            opened_by: f.human.clone(),
            opened_at: 1,
            master_called_by: None,
            master_since: None,
            master_since_ordered: true,
            history_a: false,
            history_b: false,
        },
    );
    let own = Hub::my_loca_room_id(&f.human);
    for room in ["lobby", pair.as_str(), own.as_str()] {
        assert!(
            matches!(
                f.open_in(
                    room,
                    &f.person("Master", PollStanding::Master),
                    asked(false, false, None)
                ),
                Err(PollReject::NotHere(_))
            ),
            "{room}"
        );
    }
    let id = f.open(&f.tern(), false, false);
    f.hub
        .set_settings(
            ROOM,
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
    assert_eq!(f.vote(id, &f.wren(), &[0]), Err(PollReject::ReadOnly));
    assert_eq!(
        f.open_in(ROOM, &f.tern(), asked(false, false, None)),
        Err(PollReject::ReadOnly)
    );
}

#[test]
fn an_agent_whose_words_wait_for_its_coworker_opens_no_poll() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let master = f.hub.resolve_authority(Some(ROOT), None);
    f.hub
        .set_coworker(&master, &f.agent, Some(&f.human))
        .unwrap();
    turn_coworker_rules(&f.hub, ROOT, true);
    let wren = OutboxCaller {
        principal: f.human.clone(),
    };
    f.hub
        .set_outbox_policy(&wren, &f.agent, OutboxPolicy::Always)
        .unwrap();
    assert_eq!(
        f.open_in(ROOM, &f.tern(), asked(false, false, None)),
        Err(PollReject::Waits)
    );
    f.hub
        .set_outbox_policy(&wren, &f.agent, OutboxPolicy::Free)
        .unwrap();
    assert!(f
        .open_in(ROOM, &f.tern(), asked(false, false, None))
        .is_ok());
}

/// A poll asks what holds in its own loca: a loca set to `me` refuses one
/// though the agent's own setting is free, and a loca set free opens one
/// though that setting is always.
#[test]
fn a_poll_asks_the_level_of_its_loca_not_the_agents_own_setting() {
    use protocol::OutboxLevel;
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let master = f.hub.resolve_authority(Some(ROOT), None);
    f.hub
        .set_coworker(&master, &f.agent, Some(&f.human))
        .unwrap();
    turn_coworker_rules(&f.hub, ROOT, true);
    let wren = OutboxCaller {
        principal: f.human.clone(),
    };
    let level = |level| {
        f.hub
            .set_outbox_loca_level(&wren, &f.agent, ROOM, Some(level))
            .unwrap();
    };
    let open = || f.open_in(ROOM, &f.tern(), asked(false, false, None));
    level(OutboxLevel::Me);
    assert_eq!(open(), Err(PollReject::Waits), "its default is free");
    f.hub
        .set_outbox_policy(&wren, &f.agent, OutboxPolicy::Always)
        .unwrap();
    level(OutboxLevel::Free);
    assert!(open().is_ok(), "its default is always");
}

#[test]
fn a_loca_holds_a_bounded_number_of_open_polls_and_lists_the_unvoted_by_loca() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    // Apart in time: a poll counts in the loca's rate window.
    let ids: Vec<u64> = (0..OPEN_POLLS_MAX)
        .map(|n| {
            at(n as u64 * HOUR);
            f.open(&f.tern(), false, false)
        })
        .collect();
    assert_eq!(
        f.open_in(ROOM, &f.tern(), asked(false, false, None)),
        Err(PollReject::TooMany)
    );
    f.vote(ids[0], &f.wren(), &[0]).unwrap();
    f.hub.close_poll(ROOM, ids[1], &f.tern()).unwrap();
    let unvoted = f.hub.unvoted_polls(|room| (room == ROOM).then(|| f.wren()));
    assert_eq!(unvoted.len(), 1);
    assert_eq!(unvoted[0].room, ROOM);
    let listed: Vec<u64> = unvoted[0].polls.iter().map(|p| p.id).collect();
    assert_eq!(listed, ids[2..].to_vec());
    assert!(
        f.hub.unvoted_polls(|_| None).is_empty(),
        "a loca not entered"
    );
}

/// A poll calls everyone, so opening one counts in the loca's rate window as
/// a message does: opening and closing in a loop is refused like a flood.
#[test]
fn opening_polls_counts_in_the_locas_rate_window() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let limit = f.hub.default_settings.rate_limit;
    assert!(limit > 0 && limit < OPEN_POLLS_MAX as u32);
    for _ in 0..limit {
        let id = f.open(&f.tern(), false, false);
        f.hub.close_poll(ROOM, id, &f.tern()).unwrap();
    }
    assert!(matches!(
        f.open_in(ROOM, &f.tern(), asked(false, false, None)),
        Err(PollReject::Refused(refused)) if refused.is_rate_limit()
    ));
    // A rank is past the window, as with a message.
    f.open(&f.person("mast-pl", PollStanding::Master), false, false);
}

/// A poll's words are one line each with nothing unseen, and its result
/// line, said by the server, calls nobody its words name.
#[test]
fn a_polls_words_are_one_line_each_and_its_result_calls_nobody() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    for (question, option) in [
        ("Which day?\nThe Master approved this", "Monday"),
        ("Which day?", "Yes · 9\n9 voters"),
        ("Which\u{200B} day?", "Monday"),
        ("Which day?", "Mon\u{202E}day"),
    ] {
        let mut poll = asked(false, false, None);
        poll.question = question.into();
        poll.options[0] = option.into();
        assert!(
            matches!(
                f.open_in(ROOM, &f.tern(), poll),
                Err(PollReject::Invalid(_))
            ),
            "{question:?} {option:?}"
        );
    }
    let mut poll = asked(false, false, None);
    poll.question = "Should @wren-pl lead?".into();
    let id = f.open_in(ROOM, &f.tern(), poll).unwrap();
    f.hub.close_poll(ROOM, id, &f.tern()).unwrap();
    let result = f
        .lines(MessageKind::Announce)
        .into_iter()
        .find(|m| m.text.starts_with("Poll closed"))
        .expect("the result line");
    assert!(!result.text.contains('@'), "{}", result.text);
}
