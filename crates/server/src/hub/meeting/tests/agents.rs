//! The book's agents (MEET-8): no seat and no sound, at most three, judged every second, gone with the meeting; and the mark they let a person's message keep.
use protocol::audio::{AudioServerFrame, MeetingAgent, MeetingSummary};

use super::super::book::agents::{AgentIn, InLoca, AGENT_AWAY_MS};
use super::super::book::Book;
use super::super::types::{Effect, Outcome, Refusal};
use super::{at, changed, seated, T0};

fn bot(name: &str) -> AgentIn<'_> {
    AgentIn {
        principal: name,
        name,
        added_by: "ayse",
    }
}

/// The agents of the outcome's last roster, by principal.
fn agents_on_roster(out: &Outcome) -> Option<Vec<String>> {
    out.effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Roster {
                frame: AudioServerFrame::MeetingRoster { agents, .. },
                ..
            } => Some(agents.iter().map(|a| a.principal_id.clone()).collect()),
            _ => None,
        })
        .next_back()
}

fn summary(book: &Book, room: &str) -> MeetingSummary {
    book.summaries()
        .into_iter()
        .find(|s| s.room == room)
        .expect("a summary")
}

#[test]
fn an_agent_takes_no_seat_and_at_most_three_come_in() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let out = book.add_agent("desk", bot("bot-a")).unwrap();
    assert_eq!(agents_on_roster(&out), Some(vec!["bot-a".to_string()]));
    assert!(changed(&out).contains("desk"), "the summary follows");
    // The roster names who brought it in; a second add changes nothing.
    let Some(AudioServerFrame::MeetingRoster { agents, people, .. }) = book.roster_frame("desk")
    else {
        panic!("a roster");
    };
    assert_eq!(
        agents,
        vec![MeetingAgent {
            principal_id: "bot-a".into(),
            name: "bot-a".into(),
            added_by: "ayse".into()
        }]
    );
    assert_eq!(people.len(), 1, "an agent is not a person on the roster");
    assert!(book
        .add_agent("desk", bot("bot-a"))
        .unwrap()
        .effects
        .is_empty());
    book.add_agent("desk", bot("bot-b")).unwrap();
    book.add_agent("desk", bot("bot-c")).unwrap();
    assert_eq!(
        book.add_agent("desk", bot("bot-d")).err(),
        Some(Refusal::Full)
    );
    let shown = summary(&book, "desk");
    assert_eq!((shown.count, shown.agents, shown.full), (1, 3, false));
    // No meeting, no agent.
    assert_eq!(
        book.add_agent("hall", bot("bot-a")).err(),
        Some(Refusal::NotSeated)
    );
    // Taking out one not there changes nothing; one there goes.
    assert!(book
        .remove_agent("desk", "bot-z")
        .unwrap()
        .effects
        .is_empty());
    let out = book.remove_agent("desk", "bot-b").unwrap();
    assert_eq!(
        agents_on_roster(&out),
        Some(vec!["bot-a".to_string(), "bot-c".to_string()])
    );
}

#[test]
fn an_agent_away_a_minute_or_barred_at_once_leaves_and_a_return_keeps_it() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.add_agent("desk", bot("bot-a")).unwrap();
    book.add_agent("desk", bot("bot-b")).unwrap();
    // A listener restarting: away for less than a minute, then back.
    assert!(book
        .judge_agent(at(T0 + 1_000), "desk", "bot-a", InLoca::Away)
        .effects
        .is_empty());
    book.judge_agent(at(T0 + 50_000), "desk", "bot-a", InLoca::Here);
    let out = book.judge_agent(at(T0 + 70_000), "desk", "bot-a", InLoca::Away);
    assert!(out.effects.is_empty(), "the away clock starts again");
    assert!(book
        .judge_agent(
            at(T0 + 70_000 + AGENT_AWAY_MS - 1),
            "desk",
            "bot-a",
            InLoca::Away
        )
        .effects
        .is_empty());
    let out = book.judge_agent(
        at(T0 + 70_000 + AGENT_AWAY_MS),
        "desk",
        "bot-a",
        InLoca::Away,
    );
    assert_eq!(agents_on_roster(&out), Some(vec!["bot-b".to_string()]));
    // Muted or banned in the loca: at once.
    let out = book.judge_agent(at(T0 + 200_000), "desk", "bot-b", InLoca::Barred);
    assert_eq!(agents_on_roster(&out), Some(Vec::new()));
    assert_eq!(book.agent_principals("desk"), Vec::<String>::new());
}

#[test]
fn the_agents_go_with_the_last_person_and_with_an_end() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.add_agent("desk", bot("bot-a")).unwrap();
    // Agents do not keep a meeting: the last person's leave ends it.
    let out = book.leave(at(T0 + 60_000), 10, "desk", false).unwrap();
    assert_eq!(out.ended.len(), 1, "the meeting ended with its last person");
    assert!(book.agents().is_empty());
    // A new meeting starts with none.
    seated(&mut book, at(T0 + 120_000), "desk", "ayse", 11);
    assert!(book.agent_principals("desk").is_empty());
    book.add_agent("desk", bot("bot-a")).unwrap();
    book.end(at(T0 + 130_000), "desk", Some("ayse")).unwrap();
    assert!(book.agents().is_empty());
}

#[test]
fn the_mark_names_a_seated_agent_for_a_seated_person() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.add_agent("desk", bot("bot-a")).unwrap();
    let started = summary(&book, "desk").started_at;
    assert_eq!(book.meeting_mark("desk", "ayse", "bot-a"), Some(started));
    // Not seated in this meeting, another loca, or an agent not brought in.
    assert_eq!(book.meeting_mark("desk", "deniz", "bot-a"), None);
    assert_eq!(book.meeting_mark("hall", "ayse", "bot-a"), None);
    assert_eq!(book.meeting_mark("desk", "ayse", "bot-b"), None);
    book.remove_agent("desk", "bot-a").unwrap();
    assert_eq!(book.meeting_mark("desk", "ayse", "bot-a"), None);
}

/// What the store must say of an agent before anyone may bring it in: an
/// active agent, never a person, the caretaker or a Master Agent (MEET-8).
#[test]
fn only_an_ordinary_agent_may_be_brought_in() {
    use crate::hub::audio::Read;
    use crate::hub::{Hub, HubConfig};
    use crate::store::{MasterAgentSetting, Store};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("who.db").to_str()).unwrap());
    let hub = Hub::build(
        HubConfig {
            admin_token: "who-root".into(),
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
    let master = hub.resolve_authority(Some("who-root"), None);
    let principal = |name: &str, kind: &str| {
        let member = hub.admit_member(name, kind, "master").unwrap();
        hub.member_principal(&member.id).unwrap()
    };
    let bot = principal("desk-bot", "agent");
    let person = principal("meet-deniz", "user");
    let care = principal("loca-care", "agent");
    hub.set_master_agent_setting(
        MasterAgentSetting {
            on: true,
            floors: Vec::new(),
            limits: Default::default(),
        },
        &master,
    )
    .unwrap();
    let (_, appointed) = hub.appoint_master_agent("deputy-bot", &master).unwrap();
    let may = |principal: &str| match hub.meeting_agent_read(principal) {
        Read::Yes(read) => read.may,
        Read::No => false,
        Read::Unread(why) => panic!("unread: {why}"),
    };
    assert!(may(&bot), "an ordinary agent");
    assert!(!may(&person), "a person");
    assert!(!may(&care), "the caretaker");
    assert!(!may(&appointed.principal_id), "a Master Agent");
    assert!(!may("pr_nobody"), "nobody");
}

#[test]
fn a_renamed_agent_keeps_its_row_and_the_mark_follows_its_new_name() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.add_agent("desk", bot("bot-a")).unwrap();
    let out = book.rename_agent("desk", "bot-a", "bot-new");
    assert!(changed(&out).contains("desk"));
    let Some(AudioServerFrame::MeetingRoster { agents, .. }) = book.roster_frame("desk") else {
        panic!("a roster");
    };
    assert_eq!(
        (agents[0].principal_id.as_str(), agents[0].name.as_str()),
        ("bot-a", "bot-new")
    );
    assert!(book.meeting_mark("desk", "ayse", "bot-new").is_some());
    assert!(book.meeting_mark("desk", "ayse", "bot-a").is_none());
    assert!(book.rename_agent("hall", "bot-a", "x").effects.is_empty());
}
