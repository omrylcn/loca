//! A meeting's transcript (MEET-9): who may turn it on, the one path to the tap, whose words a line is, the restart, the fence, and lines stored before they are shown.
use protocol::audio::transcript::{
    MeetingLineKind, TranscriberState, TranscriptState, TRANSCRIPT_EXTENSION,
};
use protocol::audio::{AudioClientFrame, AudioServerFrame, MeetingLine};
use protocol::media::{CallId, ToMedia};
use protocol::scribe::{FromScribe, GapWhy, SttState, ToScribe};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;

use super::super::book::Book;
use super::super::types::{Adopted, Effect, Outcome, Refusal};
use super::hub::{drain, hub, join, master_session, media_up, seat_in_loca, socket, sweep};
use super::{at, call, seated, T0};
use crate::hub::{ExtensionEdit, Hub, RecoverMutex, SenderType};

/// A book whose transcriber can be reached: media copies, scribe is up.
fn reachable() -> Book {
    let mut book = Book::default();
    book.transcript_media_hello(true);
    book.scribe_up(at(T0), &[]);
    book.scribe_stt(SttState::Up);
    book
}

/// Scribe confirms every `listen` and `stop` in `scribe`, as it holds them.
fn confirm(book: &mut Book, scribe: &[ToScribe]) -> Outcome {
    let mut out = Outcome::default();
    for message in scribe {
        let confirmed = match message {
            ToScribe::Listen { call, ask, out, .. } => {
                book.scribe_confirmed(call, *ask, Some(out.iter().copied().collect()))
            }
            ToScribe::Stop { call, ask } => book.scribe_confirmed(call, *ask, None),
            _ => continue,
        };
        out.effects.extend(confirmed.effects);
        out.changed.extend(confirmed.changed);
    }
    out
}

/// What `follow_transcripts` tells media and scribe after `out`.
fn followed(book: &mut Book, wall: u64) -> (Vec<ToMedia>, Vec<ToScribe>, Vec<MeetingLineKind>) {
    let mut out = Outcome::default();
    book.follow_transcripts(at(wall), &mut out);
    told(&out)
}

fn told(out: &Outcome) -> (Vec<ToMedia>, Vec<ToScribe>, Vec<MeetingLineKind>) {
    let mut media = Vec::new();
    let mut scribe = Vec::new();
    for effect in &out.effects {
        match effect {
            Effect::Media(message) => media.push(message.clone()),
            Effect::Scribe(message) => scribe.push(message.clone()),
            _ => {}
        }
    }
    (
        media,
        scribe,
        out.lines.iter().map(|line| line.kind).collect(),
    )
}

fn tap(room: &str, on: bool) -> ToMedia {
    ToMedia::Tap {
        call: call(room),
        on,
    }
}

fn transcript_of(book: &mut Book, room: &str) -> protocol::audio::MeetingTranscript {
    match book.roster_frame(room) {
        Some(AudioServerFrame::MeetingRoster { transcript, .. }) => transcript,
        _ => panic!("no roster of {room}"),
    }
}

#[test]
fn a_seated_person_turns_it_on_only_while_a_transcriber_can_be_reached() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    assert_eq!(
        transcript_of(&mut book, "desk").transcriber,
        TranscriberState::Down
    );
    assert_eq!(
        book.transcript_act(at(T0), 10, "desk", true).err(),
        Some(Refusal::Unavailable),
        "no scribe, no tap"
    );
    book.transcript_media_hello(true);
    book.scribe_up(at(T0), &[]);
    assert_eq!(
        book.transcript_act(at(T0), 10, "desk", true).err(),
        Some(Refusal::Unavailable),
        "the engine has not said it is up"
    );
    let out = book.scribe_stt(SttState::Up);
    assert!(
        out.effects
            .iter()
            .any(|effect| matches!(effect, Effect::Roster { .. })),
        "every roster says the transcriber came"
    );
    assert_eq!(
        book.transcript_act(at(T0), 99, "desk", true).err(),
        Some(Refusal::NotSeated),
        "a socket with no seat here"
    );
    assert_eq!(
        book.transcript_act(at(T0), 10, "desk", false).err(),
        Some(Refusal::Off),
        "nothing to pause yet"
    );
    let out = book.transcript_act(at(T0 + 1), 10, "desk", true).unwrap();
    assert_eq!(out.lines.len(), 1);
    assert_eq!(out.lines[0].kind, MeetingLineKind::On);
    assert_eq!(out.lines[0].principal.as_deref(), Some("ayse"));
    assert!(out.changed.contains("desk"), "the summary says it is on");
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.state, shown.by.as_deref()),
        (TranscriptState::On, Some("ayse"))
    );
    assert!(book.summaries()[0].transcript);
    assert!(
        book.transcript_act(at(T0 + 2), 10, "desk", true)
            .unwrap()
            .lines
            .is_empty(),
        "on again changes nothing"
    );
}

/// One path from the rule to the tap: on taps and listens, a pause stops
/// both, a resume starts both, and the end stops scribe while media's call
/// (and its tap) closes.
#[test]
fn the_tap_and_scribe_follow_the_transcript_on_every_change() {
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 11);
    assert_eq!(
        followed(&mut book, T0),
        (vec![], vec![], vec![]),
        "off: nothing"
    );
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    let (media, scribe, _) = followed(&mut book, T0);
    assert_eq!(media, vec![tap("desk", true)]);
    assert_eq!(
        scribe,
        vec![ToScribe::Listen {
            call: call("desk"),
            ask: 1,
            out: vec![],
            hotwords: vec!["ayse".into(), "can".into()],
            lang: None
        }]
    );
    assert_eq!(
        followed(&mut book, T0),
        (vec![], vec![], vec![]),
        "told once"
    );
    book.transcript_act(at(T0 + 1), 11, "desk", false).unwrap();
    let (media, scribe, _) = followed(&mut book, T0 + 1);
    assert_eq!(media, vec![tap("desk", false)], "a pause empties the tap");
    assert_eq!(
        scribe,
        vec![ToScribe::Stop {
            call: call("desk"),
            ask: 2
        }]
    );
    book.transcript_act(at(T0 + 2), 11, "desk", true).unwrap();
    let (media, _, _) = followed(&mut book, T0 + 2);
    assert_eq!(media, vec![tap("desk", true)]);
    book.leave(at(T0 + 3), 11, "desk", false).unwrap();
    let out = book.leave(at(T0 + 4), 10, "desk", false).unwrap();
    let (media, scribe, _) = told(&out);
    assert!(media.contains(&ToMedia::Close { call: call("desk") }));
    assert!(
        matches!(scribe.as_slice(), [ToScribe::Stop { call: stopped, .. }] if *stopped == call("desk")),
        "{scribe:?}"
    );
    assert!(
        out.ended[0].transcribed,
        "its line is written whatever its length"
    );
}

#[test]
fn a_left_out_person_is_named_to_scribe_and_their_line_is_dropped() {
    let mut book = reachable();
    let ayse = seated(&mut book, at(T0), "desk", "ayse", 10);
    let can = seated(&mut book, at(T0), "desk", "can", 11);
    assert_eq!(
        book.leave_out(11, "desk", true).err(),
        Some(Refusal::Off),
        "no transcript yet"
    );
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    let (_, on, _) = followed(&mut book, T0);
    book.leave_out(11, "desk", true).unwrap();
    assert!(
        book.speaker(&call("desk"), can, 1).is_none(),
        "the second fence holds at once"
    );
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.left_out, shown.leaving_out),
        (vec![], vec!["can".to_string()]),
        "not left out before scribe says so"
    );
    let (_, scribe, _) = followed(&mut book, T0);
    assert!(matches!(
        scribe.as_slice(),
        [ToScribe::Listen { out, .. }] if *out == vec![can]
    ));
    confirm(&mut book, &on);
    assert_eq!(
        transcript_of(&mut book, "desk").leaving_out,
        vec!["can".to_string()],
        "scribe confirmed the listen before it, which still holds Can"
    );
    let out = confirm(&mut book, &scribe);
    assert!(
        out.effects
            .iter()
            .any(|effect| matches!(effect, Effect::Roster { .. })),
        "the confirmation sends the roster"
    );
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.left_out, shown.leaving_out),
        (vec!["can".to_string()], vec![])
    );
    assert_eq!(
        book.speaker(&call("desk"), ayse, 1).map(|s| s.principal),
        Some("ayse".to_string())
    );
    book.leave_out(11, "desk", false).unwrap();
    assert!(book.speaker(&call("desk"), can, 1).is_some(), "put back");
}

/// A person who left their words out stays out when they come back on
/// another seat: scribe is told the new seat number.
#[test]
fn leave_me_out_follows_the_person_to_a_new_seat() {
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let first = seated(&mut book, at(T0), "desk", "can", 11);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    book.leave_out(11, "desk", true).unwrap();
    followed(&mut book, T0);
    book.leave(at(T0 + 1), 11, "desk", false).unwrap();
    let taken = seated(&mut book, at(T0 + 2), "desk", "deniz", 12);
    assert_eq!(taken, first, "Deniz takes Can's old seat");
    let again = seated(&mut book, at(T0 + 3), "desk", "can", 13);
    assert_ne!(again, first);
    let (_, scribe, _) = followed(&mut book, T0 + 3);
    assert!(
        matches!(scribe.last(), Some(ToScribe::Listen { out, .. }) if *out == vec![again]),
        "{scribe:?}"
    );
    assert!(book.speaker(&call("desk"), again, 1).is_none());
    assert!(
        book.speaker(&call("desk"), taken, 1).is_some(),
        "Deniz is heard"
    );
}

#[test]
fn a_line_of_a_seat_that_changed_hands_or_of_a_paused_meeting_is_dropped() {
    let mut book = reachable();
    let seat = seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 11);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    assert!(book.speaker(&call("desk"), seat, 1).is_some());
    assert!(
        book.speaker(&call("desk"), seat, 2).is_none(),
        "an occupant number media never offered here"
    );
    assert!(book
        .speaker(&CallId("call-other".into()), seat, 1)
        .is_none());
    // Ayşe leaves; Deniz takes her seat and gets the next offer.
    book.leave(at(T0 + 1), 10, "desk", false).unwrap();
    let deniz = seated(&mut book, at(T0 + 2), "desk", "deniz", 12);
    assert_eq!(deniz, seat);
    book.offer(at(T0 + 2), &call("desk"), seat, 2, super::offer_sdp());
    assert!(
        book.speaker(&call("desk"), seat, 1)
            .is_some_and(|s| s.principal == "deniz"),
        "seated() offers 1 again in this fixture: Deniz's own"
    );
    assert_eq!(
        book.speaker(&call("desk"), seat, 2).map(|s| s.principal),
        Some("deniz".to_string())
    );
    book.transcript_act(at(T0 + 3), 11, "desk", false).unwrap();
    assert!(book.speaker(&call("desk"), seat, 2).is_none(), "paused");
    assert!(book.transcribed_call(&call("desk")).is_none());
}

#[test]
fn agents_brought_in_leave_stretch_lines_once_a_transcript_exists() {
    use super::super::book::agents::AgentIn;
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let bot = |name| AgentIn {
        principal: name,
        name,
        added_by: "ayse",
    };
    book.add_agent("desk", bot("backend")).unwrap();
    assert!(
        followed(&mut book, T0).2.is_empty(),
        "no transcript, no stretch"
    );
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    assert_eq!(followed(&mut book, T0).2, vec![MeetingLineKind::AgentIn]);
    book.add_agent("desk", bot("infra")).unwrap();
    book.remove_agent("desk", "backend").unwrap();
    let mut kinds = followed(&mut book, T0 + 1).2;
    kinds.sort_by_key(|kind| kind.as_str());
    assert_eq!(
        kinds,
        vec![MeetingLineKind::AgentIn, MeetingLineKind::AgentOut]
    );
    // A paused transcript keeps the stretches.
    book.transcript_act(at(T0 + 2), 10, "desk", false).unwrap();
    book.remove_agent("desk", "infra").unwrap();
    assert_eq!(
        followed(&mut book, T0 + 2).2,
        vec![MeetingLineKind::AgentOut]
    );
}

#[test]
fn a_scribe_restart_marks_the_gap_and_hears_listen_again() {
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    followed(&mut book, T0);
    let out = book.scribe_down(at(T0 + 1));
    assert!(out.lines.is_empty());
    assert_eq!(
        transcript_of(&mut book, "desk").transcriber,
        TranscriberState::Down
    );
    // Scribe came back without the call (it restarted): a gap, then listen.
    let out = book.scribe_up(at(T0 + 9), &[]);
    assert_eq!(told(&out).2, vec![MeetingLineKind::Gap]);
    assert_eq!(out.lines[0].text, "restart");
    let (_, scribe, _) = followed(&mut book, T0 + 9);
    assert!(matches!(scribe.as_slice(), [ToScribe::Listen { .. }]));
    // Only the connection dropped: scribe still listens, no gap.
    book.scribe_down(at(T0 + 9));
    let out = book.scribe_up(at(T0 + 10), &[call("desk")]);
    assert!(out.lines.is_empty());
}

#[test]
fn a_media_restart_or_a_reopened_call_is_tapped_again() {
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "loft", "can", 11);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    followed(&mut book, T0);
    book.transcript_media_hello(true);
    assert_eq!(
        followed(&mut book, T0).0,
        vec![tap("desk", true)],
        "only the meeting with a transcript"
    );
    book.transcript_reopened(&call("desk"));
    book.transcript_reopened(&call("loft"));
    assert_eq!(followed(&mut book, T0).0, vec![tap("desk", true)]);
    // A media process that cannot copy (version 1) is never told `tap`.
    book.transcript_media_hello(false);
    assert!(followed(&mut book, T0).0.is_empty());
    assert_eq!(
        transcript_of(&mut book, "desk").transcriber,
        TranscriberState::Down
    );
}

/// R10: a meeting taken back after a restart of this server comes back
/// paused when it had a transcript, with a line saying so, and its tap
/// turned off; one that had none comes back off and untouched.
#[test]
fn a_restart_brings_a_transcribed_meeting_back_paused_with_its_tap_off() {
    let mut book = reachable();
    let adopted = |room: &str, transcribed| Adopted {
        room: room.into(),
        started_at: T0 - 60_000,
        started_by_rank: 1,
        evicted: Default::default(),
        evictions_unread: false,
        transcribed,
    };
    let seats = vec![protocol::media::SeatSummary {
        seat: 1,
        connected: true,
        muted: false,
    }];
    let held = vec![
        protocol::media::CallSeats {
            call: call("desk"),
            seats: seats.clone(),
        },
        protocol::media::CallSeats {
            call: call("loft"),
            seats,
        },
    ];
    let adopt = [
        (call("desk"), adopted("desk", true)),
        (call("loft"), adopted("loft", false)),
    ]
    .into_iter()
    .collect();
    let out = book.reconcile(at(T0), held, &adopt);
    assert_eq!(told(&out).2, vec![MeetingLineKind::Paused]);
    assert_eq!(out.lines[0].text, "restart");
    assert_eq!(
        transcript_of(&mut book, "desk").state,
        TranscriptState::Paused
    );
    assert_eq!(transcript_of(&mut book, "loft").state, TranscriptState::Off);
    assert_eq!(followed(&mut book, T0).0, vec![tap("desk", false)]);
}

#[test]
fn a_named_agent_wakes_at_most_thirty_times_an_hour() {
    use super::super::book::transcript::NAMED_PER_HOUR;
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    for i in 0..NAMED_PER_HOUR as u64 {
        assert!(book.named_wake(at(T0 + i), "desk", "backend"), "wake {i}");
    }
    assert!(!book.named_wake(at(T0 + 60_000), "desk", "backend"));
    assert!(
        book.named_wake(at(T0 + 60_000), "desk", "infra"),
        "per agent"
    );
    assert!(
        book.named_wake(at(T0 + 3_600_000), "desk", "backend"),
        "the hour moved on"
    );
}

// ---- Through a real Hub ----

/// A Hub whose `desk` allows a transcript, a seated Master on its audio
/// socket, media (version 2) and scribe up, the meeting joined.
struct Table {
    hub: Hub,
    socket: u64,
    rx: mpsc::Receiver<AudioServerFrame>,
    media: super::hub::Media,
    scribe: mpsc::Receiver<ToScribe>,
    _dir: tempfile::TempDir,
}

impl Table {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub(&dir);
        hub.edit_extensions(
            "desk",
            ExtensionEdit::Add(TRANSCRIPT_EXTENSION),
            "master",
            SenderType::User,
        )
        .unwrap();
        let session = master_session(&hub);
        seat_in_loca(&hub, "desk", &session);
        let (socket, rx) = socket(&hub, &session);
        let mut media = media_up(&hub, Vec::new());
        let (tx, scribe) = mpsc::channel(64);
        hub.scribe_link_up(&[], "balbal".into(), tx);
        hub.scribe_message(FromScribe::Stt {
            state: SttState::Up,
        })
        .unwrap();
        hub.audio_frame(socket, join("desk"));
        media.pump(&hub);
        let mut table = Self {
            hub,
            socket,
            rx,
            media,
            scribe,
            _dir: dir,
        };
        table.frames();
        table
    }

    fn frames(&mut self) -> Vec<AudioServerFrame> {
        drain(&mut self.rx)
    }

    fn lines(&mut self) -> Vec<MeetingLine> {
        self.frames()
            .into_iter()
            .filter_map(|frame| match frame {
                AudioServerFrame::MeetingText { lines, .. } => Some(lines),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn call(&mut self) -> CallId {
        self.media.pump(&self.hub);
        self.media
            .seen
            .iter()
            .find_map(|message| match message {
                ToMedia::Open { call, .. } => Some(call.clone()),
                _ => None,
            })
            .expect("an open")
    }

    fn transcript(&self, on: bool) {
        self.hub.audio_frame(
            self.socket,
            AudioClientFrame::MeetingTranscript {
                room: "desk".into(),
                on,
            },
        );
    }

    fn said(&self, call: &CallId, text: &str) {
        self.hub
            .scribe_message(FromScribe::Said {
                call: call.clone(),
                seat: 1,
                n: 1,
                from_ms: self.hub.now(),
                to_ms: self.hub.now() + 900,
                text: text.into(),
            })
            .unwrap();
    }

    fn stored(&self) -> Vec<MeetingLine> {
        let started_at = self.hub.audio.lock_or_recover().meeting.book.meetings["desk"].started_at;
        self.hub
            .transcript_of("desk", started_at, 0, 500)
            .unwrap()
            .lines
    }
}

#[test]
fn a_spoken_line_is_stored_then_shown_and_one_the_store_refused_is_not_shown() {
    let mut table = Table::new();
    let call = table.call();
    table.transcript(true);
    let shown = table.lines();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].kind, MeetingLineKind::On);
    table.media.pump(&table.hub);
    assert!(table.media.seen.contains(&ToMedia::Tap {
        call: call.clone(),
        on: true
    }));
    let listen = table.scribe.try_recv();
    assert!(
        matches!(&listen, Ok(ToScribe::Listen { call: listened, out, .. }) if *listened == call && out.is_empty()),
        "{listen:?}"
    );
    table.said(&call, "bence cuma çıkalım");
    let shown = table.lines();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (
            shown[0].kind,
            shown[0].text.as_str(),
            shown[0].name.as_deref()
        ),
        (MeetingLineKind::Said, "bence cuma çıkalım", Some("Master"))
    );
    assert_eq!(
        table.stored().last(),
        shown.last(),
        "what is shown is stored"
    );
    // DATA-1: the store refuses the next line; it is never shown.
    crate::sync::fault::fail_at(1);
    table.said(&call, "kaybolan satır");
    crate::sync::fault::heal();
    assert!(table.lines().is_empty());
    assert_eq!(table.stored().len(), 2);
    // A gap of the whole call is a line too.
    table
        .hub
        .scribe_message(FromScribe::Gap {
            call: call.clone(),
            seat: None,
            n: None,
            from_ms: 1,
            to_ms: 2,
            why: GapWhy::Busy,
        })
        .unwrap();
    let shown = table.lines();
    assert_eq!(
        (shown[0].kind, shown[0].text.as_str()),
        (MeetingLineKind::Gap, "busy")
    );
}

#[test]
fn turning_the_extension_off_pauses_at_the_sweep_and_keeps_the_lines() {
    let mut table = Table::new();
    let call = table.call();
    table.transcript(true);
    table.said(&call, "ilk söz");
    table.lines();
    table
        .hub
        .edit_extensions(
            "desk",
            ExtensionEdit::Remove(TRANSCRIPT_EXTENSION),
            "master",
            SenderType::User,
        )
        .unwrap();
    sweep(&table.hub);
    let shown = table.lines();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].kind, shown[0].text.as_str()),
        (MeetingLineKind::Paused, "extension_off")
    );
    table.media.pump(&table.hub);
    assert_eq!(
        table.media.seen.last(),
        Some(&ToMedia::Tap {
            call: call.clone(),
            on: false
        }),
        "the tap is emptied within the sweep"
    );
    table.said(&call, "duyulmayan");
    assert!(table.lines().is_empty(), "paused: dropped");
    assert_eq!(table.stored().len(), 3, "on, said, paused: nothing deleted");
    // Off, nobody turns it on again.
    table.transcript(true);
    assert!(table
        .frames()
        .iter()
        .any(|frame| matches!(frame, AudioServerFrame::MeetingError { code: "off", .. })));
}

#[test]
fn a_one_person_transcribed_meeting_leaves_its_line_naming_the_meeting() {
    let mut table = Table::new();
    table.call();
    table.transcript(true);
    let started_at = table.hub.audio.lock_or_recover().meeting.book.meetings["desk"].started_at;
    table.hub.audio_frame(
        table.socket,
        AudioClientFrame::MeetingLeave {
            room: "desk".into(),
            unload: false,
        },
    );
    let line = table.hub.rooms.lock_or_recover()["desk"]
        .history
        .iter()
        .rev()
        .find(|message| message.kind == protocol::MessageKind::Call)
        .cloned()
        .expect("the end line, one person and a few seconds");
    assert_eq!(line.meeting, Some(started_at));
    assert_eq!(line.text, "Meeting · 1 person · 1 min");
}

// ---- In force only once scribe confirms (MEET-9) ----

/// A pause shows as `pausing`, the state still `on` (and `meetings` still
/// says it is on), until scribe confirms its `stop`.
#[test]
fn a_pause_is_shown_in_force_only_once_scribe_confirms_its_stop() {
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    let (_, on, _) = followed(&mut book, T0);
    confirm(&mut book, &on);
    book.transcript_act(at(T0 + 1), 10, "desk", false).unwrap();
    assert!(
        book.transcribed_call(&call("desk")).is_none(),
        "the fence at once"
    );
    let shown = transcript_of(&mut book, "desk");
    assert_eq!((shown.state, shown.pausing), (TranscriptState::On, true));
    assert!(book.summaries()[0].transcript, "the strip still says on");
    let (_, stop, _) = followed(&mut book, T0 + 1);
    assert!(matches!(stop.as_slice(), [ToScribe::Stop { .. }]));
    assert!(transcript_of(&mut book, "desk").pausing);
    let out = confirm(&mut book, &stop);
    assert!(
        out.changed.contains("desk"),
        "meetings follows the confirmation at once"
    );
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.state, shown.pausing),
        (TranscriptState::Paused, false)
    );
    assert!(!book.summaries()[0].transcript);
    // A resume is no protection: on at once.
    book.transcript_act(at(T0 + 2), 10, "desk", true).unwrap();
    assert_eq!(transcript_of(&mut book, "desk").state, TranscriptState::On);
}

/// Fail closed: with scribe's connection gone it listens to nothing, so a
/// leave-out and a pause are in force at once, and the roster says the
/// transcriber is down. When it comes back, its `listen` leaves the person
/// out, so they stay left out.
#[test]
fn with_scribe_gone_a_leave_out_and_a_pause_are_in_force_at_once() {
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let can = seated(&mut book, at(T0), "desk", "can", 11);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    let (_, on, _) = followed(&mut book, T0);
    confirm(&mut book, &on);
    book.leave_out(11, "desk", true).unwrap();
    followed(&mut book, T0);
    assert_eq!(
        transcript_of(&mut book, "desk").leaving_out,
        vec!["can".to_string()],
        "told, not confirmed"
    );
    book.scribe_down(at(T0 + 1));
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.left_out, shown.leaving_out, shown.transcriber),
        (vec!["can".to_string()], vec![], TranscriberState::Down)
    );
    book.scribe_up(at(T0 + 1), &[]);
    let (_, again, _) = followed(&mut book, T0 + 1);
    assert!(matches!(again.as_slice(), [ToScribe::Listen { out, .. }] if *out == vec![can]));
    assert_eq!(
        transcript_of(&mut book, "desk").left_out,
        vec!["can".to_string()],
        "every state scribe may be in leaves Can out"
    );
    book.scribe_down(at(T0 + 2));
    book.transcript_act(at(T0 + 2), 10, "desk", false).unwrap();
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.state, shown.pausing),
        (TranscriptState::Paused, false)
    );
}

/// A scribe let go for an ask it left unconfirmed may still send what it
/// queued before it sees the end: what was pending stays pending (the
/// transcriber shown down) through every failed reconnect, until a `hello`
/// says what scribe holds. A link that ends with nothing overdue holds
/// nothing at once.
#[test]
fn after_an_overdue_ask_the_link_down_keeps_it_pending_until_the_next_hello() {
    use super::super::book::transcript::held::CONFIRM_WITHIN_MS;
    let mut book = reachable();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.transcript_act(at(T0), 10, "desk", true).unwrap();
    let (_, on, _) = followed(&mut book, T0);
    confirm(&mut book, &on);
    book.leave_out(10, "desk", true).unwrap();
    followed(&mut book, T0);
    let late = T0 + CONFIRM_WITHIN_MS;
    assert!(book.scribe_overdue(at(late)));
    let out = book.scribe_down(at(late));
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.left_out, shown.leaving_out, shown.transcriber),
        (vec![], vec!["ayse".to_string()], TranscriberState::Down),
        "still pending"
    );
    assert!(out
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Roster { .. })));
    // A reconnect that fails before `hello` ends the link again.
    book.scribe_down(at(late + 2_000));
    assert_eq!(
        transcript_of(&mut book, "desk").leaving_out,
        vec!["ayse".to_string()]
    );
    let out = book.scribe_up(at(late + 3_000), &[]);
    assert!(
        out.changed.contains("desk"),
        "the roster and meetings follow the hello"
    );
    let shown = transcript_of(&mut book, "desk");
    assert_eq!(
        (shown.left_out, shown.leaving_out),
        (vec!["ayse".to_string()], vec![]),
        "scribe holds no call"
    );
}

/// A scribe that does not confirm in time is let go: its connection's queue
/// closes. Once the connection ends the person who asked is still leaving
/// out (the transcriber down) until scribe's next `hello`, which proves it
/// holds no call.
#[test]
fn a_scribe_that_does_not_confirm_in_time_is_let_go() {
    let mut table = Table::new();
    table.call();
    table.transcript(true);
    assert!(matches!(
        table.scribe.try_recv(),
        Ok(ToScribe::Listen { .. })
    ));
    table.hub.audio_frame(
        table.socket,
        AudioClientFrame::MeetingLeaveOut {
            room: "desk".into(),
            out: true,
        },
    );
    assert!(matches!(
        table.scribe.try_recv(),
        Ok(ToScribe::Listen { out, .. }) if out.len() == 1
    ));
    // What the next roster says (sent rosters are spaced by the flush).
    let roster = |hub: &Hub| transcript_of(&mut hub.audio.lock_or_recover().meeting.book, "desk");
    let shown = roster(&table.hub);
    assert!(shown.left_out.is_empty() && shown.leaving_out.len() == 1);
    table.hub.audio.lock_or_recover().meeting.skew +=
        super::super::book::transcript::held::CONFIRM_WITHIN_MS - 1_500;
    sweep(&table.hub);
    assert!(
        matches!(table.scribe.try_recv(), Err(TryRecvError::Empty)),
        "not yet"
    );
    table.hub.audio.lock_or_recover().meeting.skew += 1_500;
    sweep(&table.hub);
    assert!(
        matches!(table.scribe.try_recv(), Err(TryRecvError::Disconnected)),
        "the connection's queue is let go"
    );
    // What the connection's task does once it ends.
    table.hub.scribe_link_down();
    let shown = roster(&table.hub);
    assert!(shown.left_out.is_empty());
    assert_eq!(shown.leaving_out.len(), 1);
    assert_eq!(shown.transcriber, TranscriberState::Down);
    let (tx, _next) = mpsc::channel(64);
    table.hub.scribe_link_up(&[], "balbal".into(), tx);
    let shown = roster(&table.hub);
    assert_eq!((shown.left_out.len(), shown.leaving_out.len()), (1, 0));
}

/// The roster a socket gets, not one built for the test: a scribe link that
/// ends while the transcriber already showed down still sends the roster
/// with what is now in force (scribe holds nothing).
#[test]
fn a_link_down_while_the_transcriber_shows_down_sends_what_is_in_force() {
    let mut table = Table::new();
    table.call();
    table.transcript(true);
    let delivered = |table: &mut Table| {
        table
            .frames()
            .into_iter()
            .rev()
            .find_map(|frame| match frame {
                AudioServerFrame::MeetingRoster { transcript, .. } => Some(transcript),
                _ => None,
            })
    };
    let later = |table: &Table| table.hub.audio.lock_or_recover().meeting.skew += 1_000;
    later(&table);
    table
        .hub
        .scribe_message(FromScribe::Stt {
            state: SttState::Down,
        })
        .unwrap();
    assert_eq!(
        delivered(&mut table).map(|t| t.transcriber),
        Some(TranscriberState::Down)
    );
    later(&table);
    table.hub.audio_frame(
        table.socket,
        AudioClientFrame::MeetingLeaveOut {
            room: "desk".into(),
            out: true,
        },
    );
    assert_eq!(
        delivered(&mut table).map(|t| t.leaving_out.len()),
        Some(1),
        "asked, not confirmed"
    );
    later(&table);
    table.hub.scribe_link_down();
    let shown = delivered(&mut table).expect("a roster is delivered");
    assert_eq!((shown.left_out.len(), shown.leaving_out.len()), (1, 0));
}
