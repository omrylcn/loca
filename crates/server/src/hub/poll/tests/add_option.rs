//! An option added to an open poll: at the end, so a ballot keeps its option;
//! one per person, ten in all; never in a closed poll; nobody named in an
//! anonymous poll; never by an agent whose words wait, nor where the loca
//! refuses the adder's words; one quiet line that no Lead and no Live turn
//! hears; two at once keep every bound.

use protocol::{AddPollOption, ChatMode, MessageKind, OpenPoll, OutboxLevel, OutboxPolicy};

use super::super::{PollCaller, PollReject, PollStanding};
use super::{asked, at, fixture, poll_frames, Fixture, HOUR, ROOM, ROOT, T0};
use crate::hub::outbox::OutboxCaller;
use crate::hub::tests::{turn_coworker_rules, TEST_CLOCK_LOCK};
use crate::hub::{PostReject, Room};
use crate::sync::RecoverMutex;

impl Fixture {
    fn add(&self, id: u64, by: &PollCaller, text: &str) -> Result<Vec<String>, PollReject> {
        self.hub
            .add_poll_option(ROOM, id, by, &AddPollOption { text: text.into() })
            .map(|view| view.poll.options.iter().map(|o| o.text.clone()).collect())
    }

    fn master(&self) -> PollCaller {
        self.person("Master", PollStanding::Master)
    }

    /// Poll `id`'s options as the store keeps them.
    fn options(&self, id: u64) -> Vec<String> {
        self.hub
            .store
            .poll(ROOM, id)
            .unwrap()
            .unwrap()
            .record
            .options
    }

    /// Change the loca's state in place.
    fn room<T>(&self, change: impl FnOnce(&mut Room) -> T) -> T {
        change(self.hub.rooms.lock_or_recover().get_mut(ROOM).unwrap())
    }
}

#[test]
fn an_option_is_added_last_and_a_ballot_keeps_the_option_it_chose() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let (mut rx, _) = f.hub.subscribe(ROOM);
    let id = f.open(&f.tern(), false, false);
    assert_eq!(f.vote(id, &f.wren(), &[2]), Ok(vec![0, 0, 1]), "Friday");
    poll_frames(&mut rx);
    let view = f
        .hub
        .add_poll_option(
            ROOM,
            id,
            &f.wren(),
            &AddPollOption {
                text: "  Saturday ".into(),
            },
        )
        .expect("added");
    let texts: Vec<&str> = view.poll.options.iter().map(|o| o.text.as_str()).collect();
    assert_eq!(texts, ["Monday", "Tuesday", "Friday", "Saturday"]);
    // The ballot cast before still names Friday.
    assert_eq!((view.voted, view.mine.clone()), (true, vec![2]));
    assert_eq!(view.poll.options[2].count, 1);
    assert!(view.added, "the adder reads that they added one");
    // A named poll says who added it, and only on the added option.
    assert_eq!(view.poll.options[3].added_by.as_deref(), Some("wren-pl"));
    assert!(view.poll.options[..3].iter().all(|o| o.added_by.is_none()));
    // Everyone's card follows: the frame carries the new option.
    let frames = poll_frames(&mut rx);
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!(frames[0]["poll"]["options"][3]["text"], "Saturday");
    assert_eq!(frames[0]["poll"]["options"][3]["added_by"], "wren-pl");
    // One quiet line: from `loca`, replying to the poll, addressed to nobody.
    let line = f.lines(MessageKind::Announce).pop().expect("the line");
    assert_eq!(line.text, "Option 4 added: Saturday");
    assert_eq!(line.sender, "loca");
    assert_eq!(line.target, None);
    assert_eq!(line.reply_to, Some(id));
    for name in ["tern-pl", "wren-pl", "all"] {
        assert!(!crate::ws::msg_addresses(&line, name, true, true), "{name}");
    }
    // The new option takes a vote, and the reader's read keeps it all.
    assert_eq!(f.vote(id, &f.tern(), &[3]), Ok(vec![0, 0, 1, 1]));
    let read = f.hub.room_polls(ROOM, &f.tern()).unwrap();
    assert_eq!(read[0].poll.options.len(), 4);
    assert!(!read[0].added, "tern added none");
}

#[test]
fn each_person_adds_one_option_a_poll_holds_ten_and_an_option_is_checked_as_at_opening() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    for (text, why) in [
        ("", "empty"),
        ("   ", "blank"),
        (&*"x".repeat(81), "long"),
        (" monday", "Monday is there"),
        ("Satur\nday", "two lines"),
        ("Sat\u{200B}urday", "a hidden character"),
    ] {
        assert!(
            matches!(f.add(id, &f.wren(), text), Err(PollReject::Invalid(_))),
            "{why}"
        );
    }
    assert!(f.add(id, &f.wren(), "Saturday").is_ok());
    assert_eq!(
        f.add(id, &f.wren(), "Sunday"),
        Err(PollReject::AddedAlready),
        "one each"
    );
    // The opener adds one too, as anyone who may vote.
    assert!(f.add(id, &f.tern(), "Sunday").is_ok());
    assert_eq!(
        f.add(999_999, &f.master(), "Sunday"),
        Err(PollReject::NotFound)
    );

    let nine = OpenPoll {
        question: "Which number?".into(),
        options: (1..=9).map(|n| format!("n{n}")).collect(),
        multiple: false,
        anonymous: false,
        closes_at: None,
    };
    let full = f.open_in(ROOM, &f.master(), nine).unwrap();
    assert_eq!(f.add(full, &f.wren(), "n10").map(|o| o.len()), Ok(10));
    assert_eq!(f.add(full, &f.tern(), "n11"), Err(PollReject::Full));
    let kept = f.hub.store.poll(ROOM, full).unwrap().unwrap();
    assert_eq!(kept.record.options.len(), 10);
}

#[test]
fn a_closed_poll_takes_no_option_and_one_past_its_time_closes() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    f.hub.close_poll(ROOM, id, &f.tern()).unwrap();
    assert_eq!(f.add(id, &f.wren(), "Saturday"), Err(PollReject::Closed));
    let timed = f
        .hub
        .open_poll(ROOM, &f.tern(), &asked(false, false, Some(T0 + HOUR)))
        .unwrap()
        .poll
        .id;
    at(HOUR);
    assert_eq!(f.add(timed, &f.wren(), "Saturday"), Err(PollReject::Closed));
    let lines = f.lines(MessageKind::Announce);
    assert_eq!(lines.len(), 2, "two result lines, no added line: {lines:?}");
    assert!(lines.iter().all(|l| l.text.starts_with("Poll closed")));
    let kept = f.hub.store.poll(ROOM, timed).unwrap().unwrap();
    assert_eq!(kept.record.options.len(), 3);
    assert!(
        kept.record.closed_at.is_some(),
        "the add closed it by its time"
    );
}

#[test]
fn an_anonymous_poll_never_names_who_added_an_option() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let (mut rx, _) = f.hub.subscribe(ROOM);
    let id = f.open(&f.tern(), false, true);
    let added = f
        .hub
        .add_poll_option(
            ROOM,
            id,
            &f.wren(),
            &AddPollOption {
                text: "Saturday".into(),
            },
        )
        .unwrap();
    assert!(added.added);
    assert!(added.poll.options.iter().all(|o| o.added_by.is_none()));
    let frames = poll_frames(&mut rx);
    let read = f.hub.room_polls(ROOM, &f.tern()).unwrap();
    let lines = f.lines(MessageKind::Announce);
    let told = serde_json::to_string(&(&frames, &read, &added, &lines)).unwrap();
    assert!(!told.contains("wren-pl"), "{told}");
    assert!(!told.contains("added_by"), "{told}");
    assert_eq!(
        frames.last().unwrap()["poll"]["options"][3]["text"],
        "Saturday"
    );
    // No name is kept with it; the key alone holds the one option each.
    let kept = f.hub.store.poll(ROOM, id).unwrap().unwrap();
    assert_eq!(kept.added.len(), 1);
    assert!(kept.added[0].adder.is_empty());
    assert_eq!(
        f.add(id, &f.wren(), "Sunday"),
        Err(PollReject::AddedAlready)
    );
}

#[test]
fn an_agent_whose_words_wait_for_its_coworker_adds_no_option() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.master(), false, false);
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
    assert_eq!(f.add(id, &f.tern(), "Saturday"), Err(PollReject::AddWaits));
    assert_eq!(
        f.hub
            .store
            .poll(ROOM, id)
            .unwrap()
            .unwrap()
            .record
            .options
            .len(),
        3
    );
    f.hub
        .set_outbox_policy(&wren, &f.agent, OutboxPolicy::Free)
        .unwrap();
    assert!(f.add(id, &f.tern(), "Saturday").is_ok());
}

/// An added option is a line in the loca: it counts in the rate window as
/// opening a poll does (a rank is past it).
#[test]
fn adding_an_option_counts_in_the_locas_rate_window() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let limit = f.hub.default_settings.rate_limit;
    let id = f.open(&f.master(), false, false);
    for _ in 0..limit {
        f.open(&f.tern(), false, false);
    }
    assert!(matches!(
        f.add(id, &f.tern(), "Saturday"),
        Err(PollReject::Refused(refused)) if refused.is_rate_limit()
    ));
    assert!(f.add(id, &f.master(), "Sunday").is_ok());
}

/// A database from before options could be added opens, and its polls read
/// with no option added.
#[test]
fn a_database_from_before_added_options_opens_with_its_polls() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    let path = f._dir.path().join("polls.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE poll_added_options")
        .unwrap();
    let reopened = crate::store::Store::open(path.to_str()).expect("an older database opens");
    let kept = reopened.poll(ROOM, id).unwrap().expect("its poll");
    assert_eq!(kept.record.options.len(), 3);
    assert!(kept.added.is_empty());
}

/// The other half of the window: an addition uses one of the lines a member
/// may write in it.
#[test]
fn an_added_option_uses_one_of_the_members_lines_in_the_window() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let limit = f.hub.default_settings.rate_limit;
    let id = f.open(&f.master(), false, false);
    for _ in 1..limit {
        f.open(&f.tern(), false, false);
    }
    assert!(f.add(id, &f.tern(), "Saturday").is_ok(), "the last one");
    assert!(matches!(
        f.open_in(ROOM, &f.tern(), asked(false, false, None)),
        Err(PollReject::Refused(refused)) if refused.is_rate_limit()
    ));
}

/// Adding an option is speaking in the loca: a ban, a mute and the loca's
/// mode refuse it as they refuse a message, and nothing is added.
#[test]
fn a_ban_a_mute_and_the_locas_mode_refuse_an_option() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    let refused = |why: PostReject| {
        assert_eq!(
            f.add(id, &f.wren(), "Saturday"),
            Err(PollReject::Refused(why))
        );
    };
    f.room(|r| r.banned.insert("wren-pl".into()));
    refused(PostReject::Banned);
    f.room(|r| r.banned.clear());
    f.room(|r| r.muted.insert("wren-pl".into()));
    refused(PostReject::Muted);
    f.room(|r| r.muted.clear());
    f.room(|r| r.mode = ChatMode::Paused);
    refused(PostReject::Paused);
    f.room(|r| {
        r.mode = ChatMode::Restricted {
            allow: vec!["tern-pl".into()],
        }
    });
    refused(PostReject::NotAllowed);
    f.room(|r| r.mode = ChatMode::Free);
    assert_eq!(f.options(id).len(), 3, "nothing was added");
    assert!(f.lines(MessageKind::Announce).is_empty());
    assert!(f.add(id, &f.wren(), "Saturday").is_ok());
}

/// A closed loca is read-only and a deleted one is gone: neither takes an
/// option, from the Master either.
#[test]
fn a_closed_or_deleted_loca_takes_no_option() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.tern(), false, false);
    f.room(|r| r.settings.archived = true);
    for by in [f.wren(), f.master()] {
        assert_eq!(f.add(id, &by, "Saturday"), Err(PollReject::ReadOnly));
    }
    assert_eq!(f.options(id).len(), 3);
    assert_eq!(f.hub.delete_room(ROOM), Ok(true));
    for by in [f.wren(), f.master()] {
        assert_eq!(f.add(id, &by, "Saturday"), Err(PollReject::ReadOnly));
    }
}

/// An `@name` in an option stays in the poll as written and calls nobody
/// from the line that says it was added.
#[test]
fn an_at_name_in_an_option_calls_nobody() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.master(), false, false);
    f.add(id, &f.wren(), "Ask @tern-pl or @all").unwrap();
    assert_eq!(f.options(id)[3], "Ask @tern-pl or @all");
    let line = f.lines(MessageKind::Announce).pop().expect("the line");
    assert!(line.text.starts_with("Option 4 added: Ask "), "{line:?}");
    for name in ["tern-pl", "wren-pl"] {
        assert!(!crate::ws::msg_addresses(&line, name, true, true), "{name}");
    }
}

/// The added line is passive: the Lead's overview and Live leave it out,
/// while the result line and what people say still reach them.
#[test]
fn an_added_options_line_is_in_no_overview() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.master(), false, false);
    f.add(id, &f.wren(), "Saturday").unwrap();
    f.hub.close_poll(ROOM, id, &f.master()).unwrap();
    let [added, result] = f
        .lines(MessageKind::Announce)
        .try_into()
        .expect("two lines");
    let said = protocol::Message {
        sender: "wren-pl".into(),
        kind: MessageKind::Announce,
        ..added.clone()
    };
    let hears = |line| f.hub.overview_hears(ROOM, "tern-pl", line);
    assert!(!hears(&result), "no Lead and no Live yet");
    f.room(|r| r.settings.lead = Some("tern-pl".into()));
    assert!(!hears(&added), "the Lead");
    assert!(hears(&result) && hears(&said), "the Lead hears the rest");
    f.room(|r| r.settings.lead = None);
    f.room(|r| r.settings.live = true);
    assert!(!hears(&added), "Live");
    assert!(hears(&result) && hears(&said), "Live carries the rest");
}

/// Two at once: a poll with room for one more takes one, and a person who
/// asks twice adds one.
#[test]
fn two_options_added_at_once_keep_ten_in_all_and_one_each() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let of = |count: usize| OpenPoll {
        question: "Which number?".into(),
        options: (1..=count).map(|n| format!("n{n}")).collect(),
        multiple: false,
        anonymous: false,
        closes_at: None,
    };
    let both = |id: u64, first: &PollCaller, second: &PollCaller| {
        let start = std::sync::Barrier::new(2);
        let one = |by: &PollCaller, text: &str| {
            start.wait();
            f.add(id, by, text).map(|options| options.len())
        };
        std::thread::scope(|s| {
            let left = s.spawn(|| one(first, "left"));
            let right = s.spawn(|| one(second, "right"));
            [left.join().unwrap(), right.join().unwrap()]
        })
    };
    let (kestrel, heron) = (
        f.person("kestrel-sm", PollStanding::Smaster),
        f.person("heron-sm", PollStanding::Smaster),
    );
    for _ in 0..20 {
        let nine = f.open_in(ROOM, &f.master(), of(9)).unwrap();
        let mut got = both(nine, &kestrel, &heron);
        got.sort_by_key(Result::is_err);
        assert_eq!(got, [Ok(10), Err(PollReject::Full)]);
        assert_eq!(f.options(nine).len(), 10);
        f.hub.close_poll(ROOM, nine, &f.master()).unwrap();

        let three = f.open_in(ROOM, &f.master(), of(3)).unwrap();
        let mut got = both(three, &kestrel, &kestrel);
        got.sort_by_key(Result::is_err);
        assert_eq!(got, [Ok(4), Err(PollReject::AddedAlready)]);
        assert_eq!(f.options(three).len(), 4);
        f.hub.close_poll(ROOM, three, &f.master()).unwrap();
    }
}

/// An option asks what holds in its own loca, as a poll does: a loca set to
/// `me` refuses one though the agent's own setting is free, and a loca set
/// free takes one though that setting is always.
#[test]
fn an_option_asks_the_level_of_its_loca_not_the_agents_own_setting() {
    let _clock = TEST_CLOCK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let id = f.open(&f.master(), false, false);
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
    level(OutboxLevel::Me);
    assert_eq!(
        f.add(id, &f.tern(), "Saturday"),
        Err(PollReject::AddWaits),
        "its default is free"
    );
    f.hub
        .set_outbox_policy(&wren, &f.agent, OutboxPolicy::Always)
        .unwrap();
    level(OutboxLevel::Free);
    assert!(f.add(id, &f.tern(), "Saturday").is_ok());
}
