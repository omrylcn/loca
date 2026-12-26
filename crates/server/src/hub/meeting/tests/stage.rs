//! The stage in an agent's hands (MEET-12): who gives and takes it, what ends it, who hears it and how often a view may change.
use protocol::audio::stage::{VIEW_BURST, VIEW_EVERY_MS};
use protocol::audio::{AudioServerFrame, MeetingView, MeetingViewKind};

use super::super::book::agents::{AgentIn, InLoca, AGENT_AWAY_MS};
use super::super::book::stage::{Given, ShowRefusal};
use super::super::book::Book;
use super::super::types::{Outcome, Refusal, SocketId};
use super::screen::{meeting, page};
use super::{at, frames_to, T0};

const BOT: &str = "bot-a";

/// `ada` (socket 1) and `deniz` (socket 2) in a meeting with two agents.
fn desk() -> Book {
    let mut book = meeting(&["ada", "deniz"]);
    for name in [BOT, "bot-b"] {
        let agent = AgentIn {
            principal: name,
            name,
            added_by: "ada",
        };
        book.add_agent("desk", agent).expect("an agent comes in");
    }
    book
}

/// `desk` with the stage given to [`BOT`] by ada.
fn staged() -> Book {
    let mut book = desk();
    let (_, given) = book.give_stage(1, "desk", BOT).expect("given");
    assert!(given.is_some());
    book
}

fn view(title: &str) -> MeetingView {
    MeetingView {
        kind: MeetingViewKind::Text,
        title: title.into(),
        body: "x".into(),
    }
}

/// The stage as `socket` last hears it in the outcome: (agent, by, title).
type Heard = (Option<String>, Option<String>, Option<String>);
fn heard(out: &Outcome, socket: SocketId) -> Option<Heard> {
    frames_to(out, socket, &[])
        .into_iter()
        .filter_map(|frame| match frame {
            AudioServerFrame::MeetingStage {
                agent, by, view, ..
            } => Some((agent, by, view.map(|v| v.title))),
            _ => None,
        })
        .next_back()
}

fn on(by: &str, title: Option<&str>) -> Option<Heard> {
    Some((Some(BOT.into()), Some(by.into()), title.map(Into::into)))
}

/// Nobody has it; `by` took it.
fn over(by: Option<&str>) -> Option<Heard> {
    Some((None, by.map(Into::into), None))
}

#[test]
fn a_seated_person_gives_the_stage_to_an_agent_of_the_meeting_and_everyone_hears_it() {
    let mut book = desk();
    let give = |book: &mut Book, socket, room: &str, agent: &str| {
        book.give_stage(socket, room, agent).map(|(out, _)| out)
    };
    // Not seated here; no such meeting; a person; an agent not in it.
    assert_eq!(
        give(&mut book, 9, "desk", BOT).err(),
        Some(Refusal::NotSeated)
    );
    assert_eq!(
        give(&mut book, 1, "hall", BOT).err(),
        Some(Refusal::NotSeated)
    );
    for who in ["deniz", "bot-z", ""] {
        assert_eq!(
            give(&mut book, 1, "desk", who).err(),
            Some(Refusal::Forbidden)
        );
    }
    let (out, given) = book.give_stage(1, "desk", BOT).expect("given");
    assert_eq!(
        given,
        Some(Given {
            agent: BOT.into(),
            by: "ada".into(),
            by_principal: "ada".into(),
            started_at: T0,
        })
    );
    for socket in [1, 2] {
        assert_eq!(heard(&out, socket), on("ada", None), "socket {socket}");
    }
    assert_eq!(heard(&out, 9), None);
}

#[test]
fn the_first_of_two_who_press_at_once_gave_it_and_a_second_press_wakes_nobody() {
    let mut book = staged();
    // The same agent, from the other person: nothing changes, nobody wakes.
    let (out, given) = book.give_stage(2, "desk", BOT).expect("already so");
    assert!(out.effects.is_empty() && given.is_none());
    assert_eq!(
        book.give_stage(2, "desk", "bot-b").err(),
        Some(Refusal::Sharing)
    );
    // Taken back by anyone seated: both hear who did.
    let out = book.take_stage(2, "desk").expect("taken");
    assert_eq!(heard(&out, 1), over(Some("deniz")));
    assert_eq!(heard(&out, 2), over(Some("deniz")));
    assert!(book
        .take_stage(1, "desk")
        .expect("again")
        .effects
        .is_empty());
    assert_eq!(book.take_stage(9, "desk").err(), Some(Refusal::NotSeated));
    assert!(book.give_stage(2, "desk", "bot-b").is_ok());
}

#[test]
fn a_person_who_shares_takes_the_stage_and_while_they_share_it_is_not_given() {
    let mut book = staged();
    book.show_view(at(T0), "desk", BOT, view("plan"))
        .expect("shown");
    let out = book.share(2, "desk", true).expect("deniz shares");
    assert_eq!(heard(&out, 1), over(Some("deniz")));
    assert!(!book.has_stage("desk", BOT));
    assert_eq!(
        book.show_view(at(T0), "desk", BOT, view("plan")).err(),
        Some(ShowRefusal::NotYours)
    );
    assert_eq!(
        book.give_stage(1, "desk", BOT).err(),
        Some(Refusal::Sharing)
    );
    book.share(2, "desk", false).expect("deniz stops");
    assert!(
        !book.has_stage("desk", BOT),
        "it does not come back by itself"
    );
    assert!(book.give_stage(1, "desk", BOT).is_ok());
}

#[test]
fn only_the_agent_with_the_stage_shows_and_each_view_replaces_the_last() {
    let mut book = desk();
    let refused = |out: Result<Outcome, ShowRefusal>| out.err();
    let show = |book: &mut Book, room: &str, agent: &str, title: &str| {
        book.show_view(at(T0), room, agent, view(title))
    };
    let no = Some(ShowRefusal::NotYours);
    assert_eq!(
        refused(show(&mut book, "desk", BOT, "one")),
        no,
        "not given"
    );
    assert!(book.give_stage(1, "desk", BOT).is_ok());
    assert_eq!(refused(show(&mut book, "desk", "bot-b", "one")), no);
    assert_eq!(refused(show(&mut book, "desk", "ada", "one")), no);
    assert_eq!(refused(show(&mut book, "hall", BOT, "one")), no);
    assert_eq!(book.end_view("desk", "bot-b").err(), no);
    for title in ["one", "two"] {
        let out = show(&mut book, "desk", BOT, title).expect("shown");
        assert_eq!(heard(&out, 1), on("ada", Some(title)));
        assert_eq!(heard(&out, 2), on("ada", Some(title)));
    }
    // The agent gives it up itself: nobody is named.
    let out = book.end_view("desk", BOT).expect("its own");
    assert_eq!(heard(&out, 2), over(None));
    assert_eq!(book.end_view("desk", BOT).err(), no);
}

#[test]
fn a_view_changes_once_a_second_with_a_small_burst() {
    let mut book = staged();
    let mut show = |after: u64| {
        book.show_view(at(T0 + after), "desk", BOT, view("n"))
            .is_ok()
    };
    for n in 0..VIEW_BURST {
        assert!(show(0), "burst {n}");
    }
    assert!(!show(0) && !show(VIEW_EVERY_MS - 1));
    assert!(show(VIEW_EVERY_MS) && !show(VIEW_EVERY_MS));
    // A long silence saves no more than the burst.
    let late = 60 * VIEW_EVERY_MS;
    for _ in 0..VIEW_BURST {
        assert!(show(late));
    }
    assert!(!show(late));
}

#[test]
fn a_page_that_joins_or_comes_back_hears_the_view_before_any_roster() {
    let mut book = staged();
    book.show_view(at(T0), "desk", BOT, view("plan"))
        .expect("shown");
    let new = book.join(at(T0), &page("kerem", "kerem", 3)).expect("in");
    let back = deniz_again(&mut book);
    for (out, socket) in [(new, 3), (back, 21)] {
        let frames = frames_to(&out, socket, &[socket]);
        let place = |t: fn(&AudioServerFrame) -> bool| frames.iter().position(t);
        let joined = place(|f| matches!(f, AudioServerFrame::MeetingJoined { .. }));
        let stage = place(|f| matches!(f, AudioServerFrame::MeetingStage { .. }));
        let roster = place(|f| matches!(f, AudioServerFrame::MeetingRoster { .. }));
        assert!(
            joined.is_some() && joined < stage && stage < roster,
            "{socket}"
        );
        assert_eq!(heard(&out, socket), on("ada", Some("plan")));
    }
    // With no agent on the stage a joiner is told nothing of it.
    book.take_stage(1, "desk").expect("taken");
    let out = book.join(at(T0), &page("lale", "lale", 4)).expect("in");
    assert_eq!(heard(&out, 4), None);
}

/// deniz's page comes back on socket 21 after a break.
fn deniz_again(book: &mut Book) -> Outcome {
    book.socket_lost(at(T0 + 10), 2);
    book.join(at(T0 + 20), &page("deniz", "deniz", 21))
        .expect("back in its seat")
}

#[test]
fn the_view_goes_with_its_agent_and_with_the_meeting() {
    let mut book = staged();
    // The other agent leaving changes nothing.
    let out = book.remove_agent("desk", "bot-b").expect("out");
    assert_eq!(heard(&out, 1), None);
    let out = book.remove_agent("desk", BOT).expect("taken out");
    assert_eq!(heard(&out, 1), over(None));
    // Brought back in, it does not have the stage again.
    let agent = AgentIn {
        principal: BOT,
        name: BOT,
        added_by: "ada",
    };
    book.add_agent("desk", agent).expect("back");
    assert!(!book.has_stage("desk", BOT));

    let mut book = staged();
    let out = book.judge_agent(at(T0), "desk", BOT, InLoca::Barred);
    assert_eq!(heard(&out, 2), over(None), "muted or banned");

    let mut book = staged();
    let out = book.judge_agent(at(T0), "desk", BOT, InLoca::Away);
    assert_eq!(heard(&out, 2), None, "a listener that restarts");
    assert!(book.has_stage("desk", BOT));
    let out = book.judge_agent(at(T0 + AGENT_AWAY_MS), "desk", BOT, InLoca::Away);
    assert_eq!(heard(&out, 2), over(None), "away a minute");

    let mut book = staged();
    book.end(at(T0), "desk", Some("ada")).expect("ended");
    assert!(!book.has_stage("desk", BOT) && book.staged_agents().is_empty());
}

#[test]
fn the_giver_leaving_does_not_end_the_view() {
    let mut book = staged();
    book.show_view(at(T0), "desk", BOT, view("plan"))
        .expect("shown");
    let out = book.leave(at(T0), 1, "desk", false).expect("ada leaves");
    assert_eq!(heard(&out, 2), None);
    assert!(book.has_stage("desk", BOT));
    let now = book.stage_now("desk", 2);
    assert!(matches!(
        &now,
        Some(AudioServerFrame::MeetingStage { view: Some(v), .. }) if v.title == "plan"
    ));
    assert!(book.stage_now("desk", 1).is_none(), "ada is not seated");
}
