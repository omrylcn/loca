//! The stage in an agent's hands through a real Hub (MEET-12): a lost seat, the loca's modes, the Outbox, the wait between two gives, a listener that broke off, and a full queue.
use protocol::audio::{AudioClientFrame, AudioServerFrame, MeetingViewKind};
use protocol::{ChatMode, ModAction, SenderType, ServerFrame};
use tokio::sync::{broadcast, mpsc};

use super::super::stage::StageReject;
use super::hub::{drain, hub, join, master_session, media_up, seat_in_loca, sweep, Media, ROOT};
use crate::hub::tests::turn_coworker_rules;
use crate::hub::{Hub, RecoverMutex};

const BOT: &str = "bot-a";
/// The agent's first connection to the loca.
const LINE: u64 = 700;

/// The Master in a meeting of `desk` with one agent that holds an invite.
struct Desk {
    hub: Hub,
    media: Media,
    socket: u64,
    heard: mpsc::Receiver<AudioServerFrame>,
    /// The agent: its membership and its principal.
    member: String,
    bot: String,
    /// What the loca's sockets are sent.
    loca: broadcast::Receiver<ServerFrame>,
    _dir: tempfile::TempDir,
}

impl Desk {
    /// `queue`: how many frames the person's page may leave unread.
    fn new(queue: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub(&dir);
        let mut media = media_up(&hub, Vec::new());
        let token = master_session(&hub);
        seat_in_loca(&hub, "desk", &token);
        let (tx, mut heard) = mpsc::channel(queue);
        let (socket, _) = hub.audio_register(token, tx).unwrap();
        drain(&mut heard);
        hub.audio_frame(socket, join("desk"));
        drain(&mut heard);
        media.pump(&hub);
        let member = hub.admit_member(BOT, "agent", "master").unwrap().id;
        hub.invite_member_to_room(&member, "desk", "master")
            .unwrap();
        let bot = hub.member_principal(&member).unwrap();
        let loca = hub.rooms.lock_or_recover()["desk"].tx.subscribe();
        let mut desk = Desk {
            hub,
            media,
            socket,
            heard,
            member,
            bot,
            loca,
            _dir: dir,
        };
        desk.listens(LINE);
        desk.bring_in();
        desk
    }

    /// `new`, the agent given the stage and told.
    fn staged(queue: usize) -> Self {
        let mut desk = Desk::new(queue);
        assert_eq!(desk.give(), None);
        assert_eq!(desk.told(), 1);
        desk
    }

    fn listens(&self, connection: u64) {
        let seat = format!("mb:{}", self.member);
        assert!(self.hub.join_proven(
            "desk",
            &seat,
            BOT,
            SenderType::Agent,
            connection,
            Some(&self.bot)
        ));
    }

    fn breaks_off(&self, connection: u64) {
        let seat = format!("mb:{}", self.member);
        self.hub.leave("desk", &seat, connection);
    }

    /// The code the server refused `frame` with, if it did.
    fn send(&mut self, frame: AudioClientFrame) -> Option<&'static str> {
        drain(&mut self.heard);
        self.hub.audio_frame(self.socket, frame);
        drain(&mut self.heard).iter().find_map(|frame| match frame {
            AudioServerFrame::MeetingError { code, .. } => Some(*code),
            _ => None,
        })
    }

    fn bring_in(&mut self) {
        let agent = self.bot.clone();
        let refused = self.send(AudioClientFrame::MeetingAgent {
            room: "desk".into(),
            agent,
            seated: true,
        });
        assert_eq!(refused, None);
    }

    fn give(&mut self) -> Option<&'static str> {
        let agent = self.bot.clone();
        self.send(AudioClientFrame::MeetingStageGive {
            room: "desk".into(),
            agent,
        })
    }

    fn take(&mut self) -> Option<&'static str> {
        self.send(AudioClientFrame::MeetingStageTake {
            room: "desk".into(),
        })
    }

    fn show(&self, title: &str) -> Result<(), StageReject> {
        self.hub
            .show_on_stage("desk", &self.bot, (MeetingViewKind::Text, title, "x"))
    }

    /// How often the agent was told of the stage since last asked.
    fn told(&mut self) -> usize {
        let mut told = 0;
        while let Ok(frame) = self.loca.try_recv() {
            told += usize::from(matches!(frame, ServerFrame::MeetingStageGiven { .. }));
        }
        told
    }

    fn has_it(&self) -> bool {
        self.hub.has_stage("desk", &self.bot)
    }

    fn pass(&self, ms: u64) {
        self.hub.audio.lock_or_recover().meeting.skew += ms;
    }

    fn sweep(&mut self) {
        sweep(&self.hub);
        self.media.pump(&self.hub);
    }

    /// The titles shown on the stage in what the page has read, in order;
    /// `None` where nobody has it or nothing is shown.
    fn views(&mut self) -> Vec<Option<String>> {
        drain(&mut self.heard)
            .into_iter()
            .filter_map(|frame| match frame {
                AudioServerFrame::MeetingStage { view, .. } => Some(view.map(|v| v.title)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn an_agent_that_lost_its_seat_loses_the_view_at_the_next_sweep_and_one_reconnecting_keeps_it() {
    type Loss = fn(&Desk);
    let kick: Loss = |d| {
        let master = d.hub.resolve_authority(Some(ROOT), None);
        d.hub
            .moderate("desk", ModAction::Kick, BOT, &master)
            .unwrap();
    };
    let ban: Loss = |d| {
        let master = d.hub.resolve_authority(Some(ROOT), None);
        d.hub
            .moderate("desk", ModAction::Ban, BOT, &master)
            .unwrap();
    };
    let release: Loss = |d| d.hub.revoke_invites_for("desk", BOT).unwrap();
    let key_ended: Loss = |d| assert!(d.hub.revoke_member(&d.member).unwrap());
    for (how, lose) in [
        ("kick", kick),
        ("ban", ban),
        ("release", release),
        ("key ended", key_ended),
    ] {
        let mut d = Desk::staged(512);
        assert_eq!(d.show("plan"), Ok(()));
        lose(&d);
        d.breaks_off(LINE);
        assert_eq!(d.show("more"), Err(StageReject::NotYours), "{how}");
        d.views();
        d.sweep();
        assert!(!d.has_it(), "{how}");
        assert_eq!(d.views(), vec![None], "{how}: everyone hears it end");
        d.pass(3_000);
        assert_eq!(d.give(), Some("forbidden"), "{how}: out of the meeting");
    }

    // Its listener restarts: the seat is still its own.
    let mut d = Desk::staged(512);
    assert_eq!(d.show("plan"), Ok(()));
    d.breaks_off(LINE);
    d.sweep();
    assert!(d.has_it());
    d.listens(LINE + 1);
    d.pass(1_000);
    d.sweep();
    assert_eq!(d.show("more"), Ok(()));
}

#[test]
fn a_loca_that_refuses_the_agents_messages_refuses_its_view_but_for_round_robin() {
    let mut d = Desk::staged(512);
    let mode = |d: &Desk, mode: ChatMode| d.hub.set_mode("desk", mode).unwrap();
    let refused = |why: &str| Err(StageReject::Refused(why.into()));
    mode(&d, ChatMode::Paused);
    assert_eq!(d.show("a"), refused("chat is paused by the admin"));
    mode(
        &d,
        ChatMode::Restricted {
            allow: vec!["master".into()],
        },
    );
    assert_eq!(
        d.show("a"),
        refused("restricted mode: you are not on the allowlist")
    );
    d.views();
    mode(
        &d,
        ChatMode::Restricted {
            allow: vec![BOT.into()],
        },
    );
    assert_eq!(d.show("allowed"), Ok(()));
    mode(
        &d,
        ChatMode::RoundRobin {
            order: vec!["master".into(), BOT.into()],
            turn: 0,
        },
    );
    assert_eq!(d.show("not its turn"), Ok(()));
    assert_eq!(
        d.views(),
        vec![Some("allowed".into()), Some("not its turn".into())]
    );
}

#[test]
fn a_view_ends_when_its_agents_messages_begin_to_wait_for_approval() {
    let mut d = Desk::staged(512);
    turn_coworker_rules(&d.hub, ROOT, true);
    assert_eq!(d.show("plan"), Ok(()));
    d.sweep();
    assert!(d.has_it(), "nothing waits yet");
    d.hub
        .store
        .set_outbox_policy(&d.bot, Some("always"), "pr_deniz", 1)
        .unwrap();
    assert_eq!(d.show("more"), Err(StageReject::Held));
    d.views();
    d.sweep();
    assert!(!d.has_it());
    assert_eq!(d.views(), vec![None]);
    d.pass(3_000);
    assert_eq!(d.give(), Some("held"));
}

#[test]
fn a_view_ends_when_its_agents_membership_is_suspended() {
    let mut d = Desk::staged(512);
    assert_eq!(d.show("plan"), Ok(()));
    assert!(d
        .hub
        .set_member_suspended(&d.member, true, "a pause")
        .unwrap());
    d.breaks_off(LINE);
    d.sweep();
    assert!(!d.has_it());
}

#[test]
fn an_agent_is_given_the_stage_once_in_three_seconds_whoever_presses() {
    let mut d = Desk::staged(512);
    assert_eq!(d.give(), None, "it has it: nothing to do");
    assert_eq!(d.take(), None);
    d.pass(2_000);
    assert_eq!(d.give(), Some("rate"));
    assert_eq!(d.told(), 0, "nobody is woken by a take or a refusal");
    d.pass(1_000);
    assert_eq!(d.give(), None);
    assert_eq!(d.told(), 1);
}

#[test]
fn a_listener_that_broke_off_as_the_stage_was_given_is_told_once_more() {
    let mut d = Desk::staged(512);
    d.sweep();
    assert_eq!(d.told(), 0, "still on the connection it was told on");
    d.breaks_off(LINE);
    d.sweep();
    assert_eq!(d.told(), 0, "nobody is there to hear it");
    d.listens(LINE + 1);
    d.sweep();
    assert_eq!(d.told(), 1);
    d.breaks_off(LINE + 1);
    d.listens(LINE + 2);
    d.sweep();
    assert_eq!(d.told(), 0, "once more, not at every break");

    // One that shows something has heard it.
    let mut d = Desk::staged(512);
    assert_eq!(d.show("plan"), Ok(()));
    d.breaks_off(LINE);
    d.listens(LINE + 1);
    d.sweep();
    assert_eq!(d.told(), 0);
}

#[test]
fn a_page_whose_queue_was_full_gets_the_view_as_it_is_at_the_next_flush() {
    let mut d = Desk::staged(8);
    drain(&mut d.heard);
    for n in 1..=12 {
        d.pass(1_000);
        assert_eq!(d.show(&format!("view {n}")), Ok(()));
    }
    let read = d.views();
    assert_eq!(read.last(), Some(&Some("view 8".into())), "a full queue");
    d.hub.meeting_flush_rosters();
    assert_eq!(d.views(), vec![Some("view 12".into())], "the newest alone");
    d.hub.meeting_flush_rosters();
    assert_eq!(d.views(), vec![], "sent once");
}
