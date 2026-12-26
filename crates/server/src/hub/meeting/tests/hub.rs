//! Meetings through a real Hub: where one may run, the extension's place, the end line, the busy book shared with Birebir calls, the frame limit, and a restart taking a call back, with an in-process media end on the link's queue.
use std::collections::HashSet;
use std::sync::Arc;

use protocol::audio::{AudioClientFrame, AudioServerFrame};
use protocol::media::{CallSeats, FromMedia, SeatLink, SeatSummary, ToMedia};
use tokio::sync::mpsc;

use super::super::eligibility::Place;
use super::super::types::Ended;
use super::super::{FRAMES, FRAMES_SEATED};
use super::offer_sdp;
use crate::hub::{ExtensionError, Hub, HubConfig, IdentityEdit, RecoverMutex, SenderType};
use crate::store::Store;

pub(super) const ROOT: &str = "meeting-unit-root";

pub(super) fn hub(dir: &tempfile::TempDir) -> Hub {
    let store = Arc::new(Store::open(dir.path().join("meeting.db").to_str()).unwrap());
    let hub = Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: true,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        store,
        protocol::RoomSettings::default(),
        1,
    );
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.create_loca("desk", &master, Some(vec!["meeting".into()]))
        .unwrap();
    hub.create_loca("loft", &master, Some(vec!["notes".into()]))
        .unwrap();
    hub
}

/// A Master session, a human one.
pub(super) fn master_session(hub: &Hub) -> String {
    hub.create_session_scoped(
        protocol::CreateSession {
            name: "untrusted".into(),
            kind: Some(SenderType::User),
            runtime: None,
            capabilities: vec![],
        },
        None,
        hub.admin_session_grant(Some(ROOT), Hub::ADMIN_SESSION_TTL_MS),
        false,
        None,
    )
    .unwrap()
    .unwrap()
    .session_token
}

/// The media end of the link: what the server queued, and a reply to each
/// `admit` (an offer) as media would make it.
pub(super) struct Media {
    rx: mpsc::Receiver<ToMedia>,
    pub(super) seen: Vec<ToMedia>,
}

pub(super) fn media_up(hub: &Hub, calls: Vec<CallSeats>) -> Media {
    let (tx, rx) = mpsc::channel(256);
    let adopt = hub.adoptable(&calls);
    hub.media_link_up((7, protocol::media::MEDIA_PROTO), calls, tx, adopt);
    Media {
        rx,
        seen: Vec::new(),
    }
}

impl Media {
    /// Take what is queued; answer each admit with an offer.
    pub(super) fn pump(&mut self, hub: &Hub) {
        while let Ok(message) = self.rx.try_recv() {
            if let ToMedia::Admit { call, seat, .. } = &message {
                let offer = FromMedia::Offer {
                    call: call.clone(),
                    seat: *seat,
                    n: 1,
                    sdp: offer_sdp(),
                };
                hub.media_message(offer).unwrap();
            }
            self.seen.push(message);
        }
    }
}

/// A seat in the loca: the Master's socket on `room`.
pub(super) fn seat_in_loca(hub: &Hub, room: &str, session: &str) {
    let principal = hub
        .session_identity(Some(session))
        .unwrap()
        .principal_id
        .unwrap();
    assert!(hub.join_proven(
        room,
        &format!("pr:{principal}"),
        "master",
        SenderType::User,
        1,
        Some(&principal)
    ));
}

pub(super) fn socket(hub: &Hub, session: &str) -> (u64, mpsc::Receiver<AudioServerFrame>) {
    let (tx, rx) = mpsc::channel(512);
    let (id, _) = hub.audio_register(session.to_string(), tx).unwrap();
    (id, rx)
}

pub(super) fn drain(rx: &mut mpsc::Receiver<AudioServerFrame>) -> Vec<AudioServerFrame> {
    let mut frames = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        frames.push(frame);
    }
    frames
}

fn error_code(frames: &[AudioServerFrame]) -> Option<&'static str> {
    frames.iter().find_map(|frame| match frame {
        AudioServerFrame::MeetingError { code, .. } => Some(*code),
        _ => None,
    })
}

pub(super) fn join(room: &str) -> AudioClientFrame {
    AudioClientFrame::MeetingJoin {
        room: room.into(),
        conn: "page-1".into(),
        replace: false,
        seat: None,
        key: None,
        muted: false,
        hand: false,
        rejoin: false,
        screen: false,
    }
}

#[test]
fn a_meeting_runs_only_where_its_kind_allows_one_and_its_extension_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    assert_eq!(hub.meeting_place("desk"), Place::Open);
    assert_eq!(hub.meeting_place("loft"), Place::Off);
    assert_eq!(hub.meeting_place("lobby"), Place::Never);
    assert_eq!(hub.meeting_place("nowhere"), Place::Never);
    let master = hub.resolve_authority(Some(ROOT), None);
    let topic = protocol::NewMentatRoom {
        topic: "where the release questions are asked".into(),
        mentat: None,
    };
    hub.found_mentat_room("oracle", &master, None, &IdentityEdit::default(), &topic)
        .unwrap();
    hub.edit_extensions(
        "oracle",
        crate::hub::ExtensionEdit::Add("notes"),
        "master",
        SenderType::User,
    )
    .unwrap();
    assert_eq!(
        hub.meeting_place("oracle"),
        Place::Never,
        "never a mentat room"
    );
    // The extension cannot even be turned on where a meeting never runs.
    let refused = hub.edit_extensions(
        "lobby",
        crate::hub::ExtensionEdit::Add("meeting"),
        "master",
        SenderType::User,
    );
    assert_eq!(
        refused.err(),
        Some(ExtensionError::NotHere("Meeting".into()))
    );
    let replaced = hub.set_extensions(
        "lobby",
        &["notes".into(), "meeting".into()],
        "master",
        SenderType::User,
    );
    assert_eq!(
        replaced.err(),
        Some(ExtensionError::NotHere("Meeting".into()))
    );
    assert!(hub
        .edit_extensions(
            "loft",
            crate::hub::ExtensionEdit::Add("meeting"),
            "master",
            SenderType::User
        )
        .is_ok());
    assert_eq!(hub.meeting_place("loft"), Place::Open);
}

#[test]
fn the_extension_is_off_in_a_new_loca_and_in_one_from_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.create_loca("plain", &master, None).unwrap();
    assert!(!hub.extension_enabled("plain", "meeting"), "the legacy set");
    assert!(!protocol::extension_spec("meeting").unwrap().default_on_new);
    assert!(!protocol::LEGACY_EXTENSIONS.contains(&"meeting"));
}

#[test]
fn without_media_the_feature_is_absent_and_a_join_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    seat_in_loca(&hub, "desk", &session);
    seat_in_loca(&hub, "loft", &session);
    let (id, mut rx) = socket(&hub, &session);
    assert!(hub.audio_features().is_empty());
    hub.audio_frame(id, join("desk"));
    assert_eq!(error_code(&drain(&mut rx)), Some("unavailable"));
    let mut media = media_up(&hub, Vec::new());
    assert_eq!(
        hub.audio_features(),
        vec![
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ]
    );
    let told = drain(&mut rx);
    assert!(
        told.iter().any(|f| matches!(
            f,
            AudioServerFrame::MeetingAvailable {
                available: true,
                ..
            }
        )),
        "an open page hears that Meeting came"
    );
    hub.audio_frame(id, join("loft"));
    assert_eq!(
        error_code(&drain(&mut rx)),
        Some("off"),
        "the extension is off there"
    );
    hub.audio_frame(id, join("lobby"));
    assert_eq!(error_code(&drain(&mut rx)), Some("forbidden"));
    hub.audio_frame(id, join("desk"));
    media.pump(&hub);
    let frames = drain(&mut rx);
    assert!(frames
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingJoined { seat: 1, .. })));
    assert!(frames
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingOffer { n: 1, .. })));
    assert!(media.seen.iter().any(|m| matches!(m, ToMedia::Open { .. })));
    hub.media_link_down();
    assert_eq!(
        hub.audio_features(),
        vec![
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ],
        "what was last announced, inside the window"
    );
    let announce = || hub.announce_media(&mut hub.audio.lock_or_recover());
    announce();
    assert!(
        !drain(&mut rx)
            .iter()
            .any(|f| matches!(f, AudioServerFrame::MeetingAvailable { .. })),
        "a link down for less than two seconds is not announced"
    );
    hub.audio.lock_or_recover().meeting.skew += super::super::AVAILABLE_SETTLE_MS;
    announce();
    let told = drain(&mut rx);
    assert!(told.iter().any(|f| matches!(
        f,
        AudioServerFrame::MeetingAvailable {
            available: false,
            ..
        }
    )));
    assert!(hub.audio_features().is_empty());
    announce();
    assert!(drain(&mut rx).is_empty(), "told once");
}

/// A media process from before screens takes the place of one that carries
/// them: open pages hear the features anew, though Meeting never went.
#[test]
fn the_features_follow_the_media_process_that_came() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    let (_id, mut rx) = socket(&hub, &session);
    let come = |version: u32| {
        let (tx, _rx) = mpsc::channel(256);
        hub.media_link_up((7, version), Vec::new(), tx, Default::default());
    };
    let mut told = || {
        let frames = drain(&mut rx).into_iter();
        let of = frames.filter_map(|f| match f {
            AudioServerFrame::MeetingAvailable { features, .. } => Some(features),
            _ => None,
        });
        of.collect::<Vec<_>>()
    };
    come(2);
    assert_eq!(told(), [["meeting", "meeting_stage", "meeting_voice"]]);
    come(3);
    assert_eq!(
        told(),
        [[
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ]]
    );
    come(3);
    assert!(told().is_empty(), "nothing changed");
    come(2);
    assert_eq!(told(), [["meeting", "meeting_stage", "meeting_voice"]]);
    assert_eq!(
        hub.audio_features(),
        ["meeting", "meeting_stage", "meeting_voice"]
    );
}

/// Review 2, S3; contract item 13. A page opened while the link is down but
/// not yet announced gets the feature everyone else still has, so when the
/// link comes back inside the window, with nothing announced, it is not
/// left without Meeting.
#[test]
fn a_page_opened_inside_the_window_hears_what_everyone_else_was_told() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let _media = media_up(&hub, Vec::new());
    assert_eq!(
        hub.audio_features(),
        vec![
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ]
    );
    hub.media_link_down();
    hub.audio.lock_or_recover().meeting.skew += super::super::AVAILABLE_SETTLE_MS / 2;
    assert_eq!(
        hub.audio_features(),
        vec![
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ],
        "opened inside the window"
    );
    let _back = media_up(&hub, Vec::new());
    assert_eq!(
        hub.audio_features(),
        vec![
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ]
    );

    hub.media_link_down();
    hub.audio.lock_or_recover().meeting.skew += super::super::AVAILABLE_SETTLE_MS;
    hub.announce_media(&mut hub.audio.lock_or_recover());
    assert!(hub.audio_features().is_empty(), "once the pages were told");
}

/// A seat media never offers for goes on its own, its page told `lost`,
/// while media keeps talking; the whole control channel is let go only
/// when media has said nothing at all (review S7).
#[test]
fn an_admit_media_does_not_answer_loses_that_seat_not_the_channel() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    seat_in_loca(&hub, "desk", &session);
    let (id, mut rx) = socket(&hub, &session);
    let _media = media_up(&hub, Vec::new());
    hub.audio_frame(id, join("desk"));
    drain(&mut rx);
    hub.audio.lock_or_recover().meeting.skew += 6_000;
    // Media spoke a moment ago (about another seat): only this seat goes.
    let now = {
        let audio = hub.audio.lock_or_recover();
        audio.meeting.now(hub.now()).mono
    };
    hub.audio.lock_or_recover().meeting.link.heard_at = Some(now);
    sweep(&hub);
    assert!(drain(&mut rx)
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingLeft { reason: "lost", .. })));
    assert!(
        hub.audio.lock_or_recover().meeting.link.up(),
        "the channel stays"
    );
    // Media silent with an admit waiting: the channel is let go.
    hub.audio_frame(id, join("desk"));
    hub.audio.lock_or_recover().meeting.skew += 6_000;
    sweep(&hub);
    assert!(!hub.audio.lock_or_recover().meeting.link.up());
}

/// The first `hello`'s calls are opened without the `audio` lock: taking
/// the link up reads no store under it (review S7).
#[test]
fn taking_calls_back_reads_no_store_under_the_audio_lock() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let key = hub.audio.lock_or_recover().meeting.book.key.clone();
    let calls: Vec<CallSeats> = (0..100)
        .map(|i| CallSeats {
            call: key.seal("desk", hub.now() - i, 1),
            seats: vec![SeatSummary {
                seat: 1,
                connected: true,
                muted: false,
            }],
        })
        .collect();
    let adopt = hub.adoptable(&calls);
    assert_eq!(
        adopt.len(),
        protocol::media::MAX_CALLS,
        "no more calls opened than media can hold"
    );
    let (tx, _rx) = mpsc::channel(4096);
    crate::sync::work::take();
    hub.media_link_up((7, protocol::media::MEDIA_PROTO), calls, tx, adopt);
    let (_, reads) = crate::sync::work::take();
    assert_eq!(reads, 0);
}

#[test]
fn a_seated_socket_may_send_three_hundred_frames_in_ten_seconds_others_one_hundred_sixty() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    let (id, mut rx) = socket(&hub, &session);
    for _ in 0..FRAMES - 1 {
        assert!(hub.audio_text(id, r#"{"t":"meeting_hand","room":"desk","raised":true}"#));
    }
    drain(&mut rx);
    seat_in_loca(&hub, "desk", &session);
    let mut media = media_up(&hub, Vec::new());
    assert!(hub.audio_text(
        id,
        &serde_json::json!({"t":"meeting_join","room":"desk","conn":"p"}).to_string()
    ));
    media.pump(&hub);
    for _ in 0..FRAMES_SEATED - FRAMES {
        assert!(hub.audio_text(id, r#"{"t":"meeting_hand","room":"desk","raised":true}"#));
    }
    assert!(
        !hub.audio_text(id, r#"{"t":"meeting_hand","room":"desk","raised":false}"#),
        "the 301st is cut"
    );
    assert!(!hub.audio_connected(id));
    let book = &hub.audio.lock_or_recover().meeting.book;
    assert_eq!(
        book.room_of(
            &hub.session_identity(Some(&session))
                .unwrap()
                .principal_id
                .unwrap()
        ),
        Some("desk"),
        "the seat is held for the page"
    );
}

#[test]
fn the_end_line_is_a_call_line_of_the_server_that_addresses_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let started = hub.now() - 5 * 60_000;
    assert!(!hub.meeting_line_written("desk", started));
    hub.write_meeting_lines(vec![Ended {
        room: "desk".into(),
        started_at: started,
        ended_at: hub.now(),
        peak: 3,
        transcribed: false,
    }]);
    let line = hub.rooms.lock_or_recover()["desk"]
        .history
        .last()
        .cloned()
        .unwrap();
    assert_eq!(line.text, "Meeting · 3 people · 5 min");
    assert_eq!(line.kind, protocol::MessageKind::Call);
    assert_eq!(
        (
            line.sender.as_str(),
            line.target.clone(),
            line.sender_principal.clone()
        ),
        ("loca", None, None)
    );
    assert!(protocol::audio::meeting::is_meeting_line_text(&line.text));
    assert!(hub.meeting_line_written("desk", started));
    assert!(
        !hub.meeting_line_written("desk", hub.now() + 1),
        "a later meeting has none"
    );
    // Too short or too small: nothing.
    let before = hub.rooms.lock_or_recover()["desk"].history.len();
    hub.write_meeting_lines(vec![
        Ended {
            room: "desk".into(),
            started_at: hub.now(),
            ended_at: hub.now() + 29_999,
            peak: 5,
            transcribed: false,
        },
        Ended {
            room: "desk".into(),
            started_at: started,
            ended_at: hub.now(),
            peak: 1,
            transcribed: false,
        },
    ]);
    assert_eq!(hub.rooms.lock_or_recover()["desk"].history.len(), before);
}

#[test]
fn a_person_in_a_meeting_is_in_meeting_for_a_birebir_call_and_a_ringing_call_yields() {
    let (hub, _dir, a, b, dm) = crate::hub::audio::tests::two_people();
    let master = hub.resolve_authority(Some("audio-unit-root"), None);
    hub.create_loca("desk", &master, Some(vec!["meeting".into()]))
        .unwrap();
    seat_in_loca(&hub, "desk", &a);
    let (sa, mut ra) = socket(&hub, &a);
    let (sb, mut rb) = socket(&hub, &b);
    let mut media = media_up(&hub, Vec::new());
    // A ringing call yields to the meeting: the caller's own is cancelled.
    hub.audio_frame(sa, AudioClientFrame::Invite { room: dm.clone() });
    drain(&mut rb);
    hub.audio_frame(sa, join("desk"));
    media.pump(&hub);
    assert!(drain(&mut ra).iter().any(|f| matches!(
        f,
        AudioServerFrame::Ended {
            reason: "cancelled",
            ..
        }
    )));
    // Seated: neither side of a Birebir call can be rung, and the caller
    // is told why (contract item 17): `in_meeting`, not `busy`.
    hub.audio_frame(sb, AudioClientFrame::Invite { room: dm.clone() });
    assert!(drain(&mut rb).iter().any(|f| matches!(
        f,
        AudioServerFrame::Error {
            code: "in_meeting",
            ..
        }
    )));
    // Past the invite rate of the one who called before.
    hub.audio.lock_or_recover().invites.clear();
    hub.audio_frame(sa, AudioClientFrame::Invite { room: dm });
    assert!(drain(&mut ra).iter().any(|f| matches!(
        f,
        AudioServerFrame::Error {
            code: "in_meeting",
            ..
        }
    )));
}

#[test]
fn a_person_in_an_answered_birebir_call_is_busy_for_a_meeting() {
    let (hub, _dir, a, b, dm) = crate::hub::audio::tests::two_people();
    let master = hub.resolve_authority(Some("audio-unit-root"), None);
    hub.create_loca("desk", &master, Some(vec!["meeting".into()]))
        .unwrap();
    seat_in_loca(&hub, "desk", &a);
    let (sa, mut ra) = socket(&hub, &a);
    let (sb, mut rb) = socket(&hub, &b);
    let _media = media_up(&hub, Vec::new());
    hub.audio_frame(sa, AudioClientFrame::Invite { room: dm });
    let ring = drain(&mut rb);
    let id = ring
        .iter()
        .find_map(|f| f.call_id().map(str::to_string))
        .unwrap();
    hub.audio_frame(sb, AudioClientFrame::Accept { call_id: id });
    drain(&mut ra);
    hub.audio_frame(sa, join("desk"));
    assert_eq!(error_code(&drain(&mut ra)), Some("busy"));
}

#[test]
fn a_restart_takes_back_a_call_this_building_sealed_and_closes_any_other() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let key = super::super::callid::CallKey::from_root(ROOT);
    // An earlier meeting of the loca left its line, then this one started.
    let ended = key.seal("desk", hub.now() - 600_000, 1);
    hub.write_meeting_lines(vec![Ended {
        room: "desk".into(),
        started_at: hub.now() - 600_000,
        ended_at: hub.now() - 120_000,
        peak: 2,
        transcribed: false,
    }]);
    let line_at = hub.rooms.lock_or_recover()["desk"]
        .history
        .last()
        .unwrap()
        .ts;
    let ours = key.seal("desk", line_at + 1, 3);
    let off = key.seal("loft", hub.now() - 60_000, 1);
    let foreign =
        super::super::callid::CallKey::from_root("another-building").seal("desk", hub.now(), 1);
    hub.audio.lock_or_recover().meeting.book.key = key;
    let seats = vec![
        SeatSummary {
            seat: 1,
            connected: true,
            muted: false,
        },
        SeatSummary {
            seat: 2,
            connected: true,
            muted: false,
        },
    ];
    let calls = [&ours, &ended, &off, &foreign]
        .iter()
        .map(|call| CallSeats {
            call: (*call).clone(),
            seats: seats.clone(),
        })
        .collect();
    let mut media = media_up(&hub, calls);
    media.pump(&hub);
    for gone in [&ended, &foreign] {
        assert!(
            media.seen.contains(&ToMedia::Close { call: gone.clone() }),
            "{gone}"
        );
    }
    // The extension switched off in a loca does not end its meeting (M2).
    for kept in [&ours, &off] {
        assert!(
            !media.seen.contains(&ToMedia::Close { call: kept.clone() }),
            "{kept}"
        );
    }
    let audio = hub.audio.lock_or_recover();
    let summary = audio.meeting.book.summaries();
    let desk = summary.iter().find(|s| s.room == "desk").unwrap();
    assert_eq!(desk.count, 2);
    assert_eq!(audio.meeting.book.started_by_rank("desk"), Some(3));
    drop(audio);
    // A second hello takes nothing back: the book already knows its calls.
    hub.media_link_down();
    let stranger = key_seal(&hub, "loft");
    let mut media = media_up(
        &hub,
        vec![CallSeats {
            call: stranger.clone(),
            seats: seats.clone(),
        }],
    );
    media.pump(&hub);
    assert!(media.seen.contains(&ToMedia::Close { call: stranger }));
    let lost = FromMedia::SeatState {
        call: ours,
        seat: 1,
        state: SeatLink::Lost,
    };
    hub.media_message(lost).unwrap();
    assert!(hub
        .media_message(FromMedia::Hello {
            proto: 1,
            media_boot: 1,
            calls: Vec::new()
        })
        .is_err());
}

fn key_seal(hub: &Hub, room: &str) -> protocol::media::CallId {
    hub.audio
        .lock_or_recover()
        .meeting
        .book
        .key
        .seal(room, hub.now(), 1)
}

/// A Building with `meetings` meetings of twelve, each seat a member with
/// a session (no invites: an open house, so the door lets members in).
fn crowded(dir: &tempfile::TempDir, meetings: usize) -> Hub {
    let store = Arc::new(Store::open(dir.path().join("crowded.db").to_str()).unwrap());
    let hub = Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        store,
        protocol::RoomSettings::default(),
        1,
    );
    let master = hub.resolve_authority(Some(ROOT), None);
    let _media = media_up(&hub, Vec::new());
    for m in 0..meetings {
        let room = format!("hall-{m}");
        hub.create_loca(&room, &master, Some(vec!["meeting".into()]))
            .unwrap();
        for s in 0..12 {
            let name = format!("p-{m}-{s}");
            let (_, key) = hub.admit_member_once(&name, "user", "master").unwrap();
            let token = hub
                .create_session_scoped(
                    protocol::CreateSession {
                        name: name.clone(),
                        kind: Some(SenderType::User),
                        runtime: None,
                        capabilities: vec![],
                    },
                    None,
                    hub.admin_session_grant(key.as_deref(), Hub::ADMIN_SESSION_TTL_MS),
                    false,
                    None,
                )
                .unwrap()
                .unwrap()
                .session_token;
            let session = hub.session_identity(Some(&token)).unwrap();
            let principal = session.principal_id.clone().unwrap();
            let mut audio = hub.audio.lock_or_recover();
            let now = audio.meeting.now(hub.now());
            let mut join = super::request(&room, &principal, "page", 10_000 + (m * 12 + s) as u64);
            join.name = &name;
            // Sealed as a running server seals it, so a restart reads it back.
            audio.meeting.book.key = super::super::callid::CallKey::from_root(ROOT);
            join.call = audio.meeting.book.key.seal(&room, now.wall, 1);
            audio.meeting.book.join(now, &join).unwrap();
            audio.meeting.access.insert(
                principal,
                super::super::SeatAccess {
                    room: room.clone(),
                    conn: "page".into(),
                    token,
                    expires_at: session.expires_at,
                },
            );
        }
    }
    hub
}

/// The sweep reads the store only without the `audio` lock (review S4):
/// counted per step at 1, 5 and 16 meetings of twelve. Run with
/// `--nocapture` for the times.
#[test]
fn the_sweep_reads_no_store_while_it_holds_the_audio_lock() {
    // Media holds at most MAX_CALLS (16) meetings at once.
    for meetings in [1usize, 5, protocol::media::MAX_CALLS] {
        let dir = tempfile::tempdir().unwrap();
        let hub = crowded(&dir, meetings);
        let mut held = Vec::new();
        let mut reads = 0;
        let mut judging = Vec::new();
        for _ in 0..5 {
            crate::sync::work::take();
            let at = std::time::Instant::now();
            let mut audio = hub.audio.lock_or_recover();
            let work = hub.meeting_sweep(&mut audio).unwrap();
            drop(audio);
            let copy = at.elapsed();
            let (_, copied) = crate::sync::work::take();
            let at = std::time::Instant::now();
            let judged = hub.meeting_judge(work);
            judging.push(at.elapsed());
            let (_, judged_reads) = crate::sync::work::take();
            let at = std::time::Instant::now();
            hub.meeting_apply(&mut hub.audio.lock_or_recover(), judged);
            held.push(copy + at.elapsed());
            let (_, applied) = crate::sync::work::take();
            assert_eq!(
                (copied, applied),
                (0, 0),
                "{meetings} meetings: no store read under the lock"
            );
            reads = judged_reads;
        }
        held.sort();
        judging.sort();
        let seated: usize = hub
            .audio
            .lock_or_recover()
            .meeting
            .book
            .summaries()
            .iter()
            .map(|s| s.count as usize)
            .sum();
        assert_eq!(seated, meetings * 12, "every seat stays");
        eprintln!(
            "meetings {meetings} seats {}: store reads per tick {reads}, audio lock held per tick median {:?} max {:?}, judging without the lock median {:?}",
            meetings * 12,
            held[2],
            held[4],
            judging[2]
        );
    }
}

/// While meeting sweeps run back to back on another thread, a Birebir
/// frame's turn at the `audio` lock is measured (`--nocapture`).
#[test]
fn a_birebir_frame_waits_on_no_meeting_store_read() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, protocol::media::MAX_CALLS);
    let sweeping = hub.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopping = stop.clone();
    let sweeper = std::thread::spawn(move || {
        let mut ticks = 0;
        while !stopping.load(std::sync::atomic::Ordering::Relaxed) {
            let mut audio = sweeping.audio.lock_or_recover();
            let work = sweeping.meeting_sweep(&mut audio).unwrap();
            drop(audio);
            let judged = sweeping.meeting_judge(work);
            sweeping.meeting_apply(&mut sweeping.audio.lock_or_recover(), judged);
            ticks += 1;
        }
        ticks
    });
    let mut waits = Vec::new();
    for _ in 0..400 {
        let at = std::time::Instant::now();
        drop(hub.audio.lock_or_recover());
        waits.push(at.elapsed());
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let ticks = sweeper.join().unwrap();
    waits.sort();
    eprintln!(
        "192 seats, {ticks} sweeps meanwhile: audio lock wait median {:?} p99 {:?} max {:?}",
        waits[200], waits[396], waits[399]
    );
    assert!(ticks > 0);
}

/// One full sweep, as `audio_sweep` runs it.
pub(super) fn sweep(hub: &Hub) {
    let mut audio = hub.audio.lock_or_recover();
    let work = hub.meeting_sweep(&mut audio).unwrap();
    drop(audio);
    let judged = hub.meeting_judge(work);
    hub.meeting_apply(&mut hub.audio.lock_or_recover(), judged);
}

fn seated_count(hub: &Hub) -> usize {
    hub.audio
        .lock_or_recover()
        .meeting
        .book
        .summaries()
        .iter()
        .map(|s| s.count as usize)
        .sum()
}

/// A store that cannot answer is never read as a lost right (review S2):
/// every seat waits, and the next sweep after the store is back judges
/// them as before.
#[test]
fn a_failing_store_read_takes_nobody_out() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 2);
    let side = rusqlite::Connection::open(dir.path().join("crowded.db")).unwrap();
    side.execute_batch("ALTER TABLE principals RENAME TO principals_away")
        .unwrap();
    sweep(&hub);
    assert_eq!(
        seated_count(&hub),
        24,
        "nobody is taken out by a read that failed"
    );
    side.execute_batch("ALTER TABLE principals_away RENAME TO principals")
        .unwrap();
    sweep(&hub);
    assert_eq!(seated_count(&hub), 24);
}

/// A seat whose session ran out (its page still connected to media) is
/// still taken out by a ban or a mute in the loca within the second
/// (review S1); without either it waits for its page.
#[test]
fn a_ban_or_mute_takes_a_seat_whose_session_ran_out() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let tokens: Vec<String> = hub
        .audio
        .lock_or_recover()
        .meeting
        .access
        .values()
        .map(|access| access.token.clone())
        .collect();
    for token in &tokens {
        let hash = crate::store::secret_hash(token);
        hub.sessions
            .lock_or_recover()
            .get_mut(&hash)
            .unwrap()
            .expires_at = 1;
    }
    for access in hub.audio.lock_or_recover().meeting.access.values_mut() {
        access.expires_at = 1;
    }
    sweep(&hub);
    assert_eq!(
        seated_count(&hub),
        12,
        "a session that ran out waits for its page"
    );
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.moderate("hall-0", protocol::ModAction::Ban, "p-0-3", &master)
        .unwrap();
    hub.moderate("hall-0", protocol::ModAction::Mute, "p-0-4", &master)
        .unwrap();
    sweep(&hub);
    assert_eq!(seated_count(&hub), 10, "banned and muted, out");
}

/// A call ringing for someone who takes a meeting seat ends; the caller is
/// told `declined` as before, and the Birebir's line says not answered: the
/// person never declined (review N12).
#[test]
fn a_call_ringing_for_someone_who_joins_a_meeting_is_not_answered_not_declined() {
    let (hub, _dir, a, b, dm) = crate::hub::audio::tests::two_people();
    let master = hub.resolve_authority(Some("audio-unit-root"), None);
    hub.create_loca("desk", &master, Some(vec!["meeting".into()]))
        .unwrap();
    seat_in_loca(&hub, "desk", &a);
    let (sa, mut ra) = socket(&hub, &a);
    let (sb, mut rb) = socket(&hub, &b);
    let mut media = media_up(&hub, Vec::new());
    hub.audio_frame(sb, AudioClientFrame::Invite { room: dm.clone() });
    drain(&mut ra);
    hub.audio_frame(sa, join("desk"));
    media.pump(&hub);
    let told = drain(&mut rb);
    assert!(told.iter().any(|f| matches!(
        f,
        AudioServerFrame::Ended {
            reason: "declined",
            ..
        }
    )));
    let line = hub.rooms.lock_or_recover()[&dm]
        .history
        .last()
        .cloned()
        .unwrap();
    assert_eq!(line.text, protocol::audio::UNANSWERED_CALL_TEXT);
}

/// A Birebir call between a member (who has the loca open, watching its
/// meeting) and the Master, seated in the meeting, each socket's queue
/// `capacity` frames deep and never read. Returns (hub, dir, the
/// watcher's socket, the seated socket, their receivers).
fn call_beside_a_meeting(
    capacity: usize,
) -> (
    Hub,
    tempfile::TempDir,
    u64,
    u64,
    (
        mpsc::Receiver<AudioServerFrame>,
        mpsc::Receiver<AudioServerFrame>,
    ),
) {
    let (hub, dir, a, b, dm) = crate::hub::audio::tests::two_people();
    let master = hub.resolve_authority(Some("audio-unit-root"), None);
    hub.create_loca("desk", &master, Some(vec!["meeting".into()]))
        .unwrap();
    seat_in_loca(&hub, "desk", &b);
    let (tx_a, ra) = mpsc::channel(capacity);
    let (tx_b, rb) = mpsc::channel(capacity);
    let a_session = hub.session_identity(Some(&a)).unwrap();
    let a_token = a.clone();
    let (sa, a_id) = hub.audio_register(a, tx_a).unwrap();
    let (sb, _) = hub.audio_register(b, tx_b).unwrap();
    hub.audio_frame(sa, AudioClientFrame::Invite { room: dm });
    let id = hub
        .audio
        .lock_or_recover()
        .calls
        .keys()
        .next()
        .unwrap()
        .clone();
    hub.audio_frame(sb, AudioClientFrame::Accept { call_id: id });
    {
        let mut audio = hub.audio.lock_or_recover();
        let now = audio.meeting.now(hub.now());
        audio
            .meeting
            .book
            .join(now, &super::request("desk", &a_id, "page-a", sa))
            .unwrap();
        audio.meeting.access.insert(
            a_id.clone(),
            super::super::SeatAccess {
                room: "desk".into(),
                conn: "page-a".into(),
                token: a_token,
                expires_at: a_session.expires_at,
            },
        );
    }
    sweep(&hub);
    assert!(hub.audio.lock_or_recover().meeting.view.watches("desk", sb));
    (hub, dir, sb, sa, (rb, ra))
}

fn toggle(hub: &Hub, socket: u64, times: usize, step_ms: u64) {
    for i in 0..times {
        hub.audio.lock_or_recover().meeting.skew += step_ms;
        hub.audio_frame(
            socket,
            AudioClientFrame::MeetingMute {
                room: "desk".into(),
                muted: i % 2 == 0,
            },
        );
    }
}

/// Rosters of a storm of changes go out at most every 250 ms: a seated
/// person toggling their mute fills nobody's queue (review S5).
#[test]
fn a_storm_of_roster_changes_is_coalesced() {
    let (hub, _dir, _sa, sb, (mut ra, _rb)) = call_beside_a_meeting(512);
    while ra.try_recv().is_ok() {}
    toggle(&hub, sb, 100, 1);
    let mut rosters = 0;
    while let Ok(frame) = ra.try_recv() {
        rosters += usize::from(matches!(frame, AudioServerFrame::MeetingRoster { .. }));
    }
    assert!(rosters <= 1, "{rosters} rosters in 100 ms");
    hub.audio.lock_or_recover().meeting.skew += 300;
    hub.meeting_flush_rosters();
    assert!(
        matches!(ra.try_recv(), Ok(AudioServerFrame::MeetingRoster { .. })),
        "the newest is sent at the flush"
    );
}

/// A roster that finds a full queue is dropped: the socket and its Birebir
/// call stay (review S5).
#[test]
fn a_birebir_call_survives_a_roster_storm() {
    let (hub, _dir, sa, sb, _receivers) = call_beside_a_meeting(4);
    toggle(&hub, sb, 40, 300);
    assert!(
        hub.audio_connected(sa) && hub.audio_connected(sb),
        "no socket closed"
    );
    assert_eq!(
        hub.audio.lock_or_recover().calls.len(),
        1,
        "the Birebir call goes on"
    );
}

/// Review 2, S4; contract item 12. A socket that stops reading misses the
/// last roster and the summary of a burst; once it reads again, the next
/// flush sends it the current ones: nothing stays stale.
#[test]
fn a_roster_or_summary_dropped_on_a_full_queue_is_repaired_at_the_flush() {
    let (hub, _dir, _watcher, seated, (mut rw, _rs)) = call_beside_a_meeting(4);
    // The fixture's sweep found the watcher's queue full (ringing, accepted
    // and two rosters): its summary was dropped, and comes at the flush.
    let first = drain(&mut rw);
    assert!(!first
        .iter()
        .any(|f| matches!(f, AudioServerFrame::Meetings { .. })));
    hub.meeting_flush_rosters();
    let repaired = drain(&mut rw);
    assert!(
        repaired
            .iter()
            .any(|f| matches!(f, AudioServerFrame::Meetings { .. })),
        "the summary, at the flush"
    );
    hub.meeting_flush_rosters();
    assert!(drain(&mut rw).is_empty(), "sent once");

    // Seven changes 300 ms apart: four rosters fill the queue, the last
    // three (the newest says muted) are dropped.
    toggle(&hub, seated, 7, 300);
    let read = drain(&mut rw);
    assert_eq!(read.len(), 4);
    let muted = |frame: &AudioServerFrame| match frame {
        AudioServerFrame::MeetingRoster { people, .. } => Some(people[0].muted),
        _ => None,
    };
    assert_eq!(read.iter().filter_map(muted).next_back(), Some(false));
    hub.audio.lock_or_recover().meeting.skew += 300;
    hub.meeting_flush_rosters();
    let repaired = drain(&mut rw);
    assert_eq!(
        repaired.iter().filter_map(muted).collect::<Vec<_>>(),
        vec![true],
        "the current roster, once"
    );
    hub.audio.lock_or_recover().meeting.skew += 300;
    hub.meeting_flush_rosters();
    assert!(drain(&mut rw).is_empty(), "repaired once");
}

/// Every table's row count.
fn table_rows(path: &std::path::Path) -> std::collections::BTreeMap<String, i64> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    tables
        .into_iter()
        .map(|table| {
            let count = conn
                .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (table, count)
        })
        .collect()
}

/// MEET-2: a meeting writes one row per eviction while it runs, deletes
/// them when it ends, and leaves its line; no other row of any table.
#[test]
fn a_meeting_stores_its_evictions_while_it_runs_and_its_line_after() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let path = dir.path().join("crowded.db");
    let before = table_rows(&path);
    let (_, victim) = {
        let audio = hub.audio.lock_or_recover();
        let seat = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .nth(3)
            .unwrap();
        (seat.room, seat.principal)
    };
    {
        let mut audio = hub.audio.lock_or_recover();
        let now = audio.meeting.now(hub.now());
        let out = hub
            .meeting_evict(&mut audio, now, "hall-0", &victim, "boss")
            .unwrap();
        hub.meeting_deliver(&mut audio, out);
    }
    let running = table_rows(&path);
    let changed: Vec<(&String, i64)> = running
        .iter()
        .filter(|(table, count)| before.get(*table) != Some(count))
        .map(|(table, count)| (table, *count))
        .collect();
    assert_eq!(changed, vec![(&"meeting_evictions".to_string(), 1)]);
    {
        let mut audio = hub.audio.lock_or_recover();
        audio.meeting.skew += 60_000;
        let now = audio.meeting.now(hub.now() + 60_000);
        let out = audio.meeting.book.end(now, "hall-0", Some("boss")).unwrap();
        hub.meeting_deliver(&mut audio, out);
    }
    let after = table_rows(&path);
    let changed: Vec<(&String, i64)> = after
        .iter()
        .filter(|(table, count)| before.get(*table) != Some(count))
        .map(|(table, count)| (table, *count))
        .collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0].0, "messages", "the end line, and nothing else");
    assert_eq!(after["meeting_evictions"], 0);
}

/// An eviction holds across a room-server restart: the person cannot take
/// back a seat nor join afresh until the meeting ends.
#[test]
fn an_eviction_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crowded.db");
    let (call, victim, key) = {
        let hub = crowded(&dir, 1);
        let mut audio = hub.audio.lock_or_recover();
        let seat = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .nth(2)
            .unwrap();
        let call = audio.meeting.book.meetings["hall-0"].call.clone();
        let key = audio
            .meeting
            .book
            .key
            .seat_key(&call, seat.seat, &seat.principal, &seat.conn);
        let now = audio.meeting.now(hub.now());
        let out = hub
            .meeting_evict(&mut audio, now, "hall-0", &seat.principal, "boss")
            .unwrap();
        hub.meeting_deliver(&mut audio, out);
        (call, seat.principal, key)
    };
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let hub = Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        store,
        protocol::RoomSettings::default(),
        2,
    );
    hub.audio.lock_or_recover().meeting.book.key = super::super::callid::CallKey::from_root(ROOT);
    let seats = vec![SeatSummary {
        seat: 1,
        connected: true,
        muted: false,
    }];
    let _media = media_up(
        &hub,
        vec![CallSeats {
            call: call.clone(),
            seats,
        }],
    );
    let mut audio = hub.audio.lock_or_recover();
    assert!(audio.meeting.book.meetings["hall-0"]
        .evicted
        .contains(&victim));
    let now = audio.meeting.now(hub.now());
    let mut join = super::request("hall-0", &victim, "page", 77);
    join.claim = Some(super::super::types::Claim {
        seat: 3,
        key,
        muted: false,
        hand: false,
    });
    assert_eq!(
        audio.meeting.book.join(now, &join).err(),
        Some(super::super::types::Refusal::Forbidden)
    );
}

thread_local! {
    static CLOCK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn clock() -> u64 {
    CLOCK.with(std::cell::Cell::get)
}

/// Review M1: twelve people across a room-server restart. Media keeps the
/// twelve seats talking; each page comes back with its seat and key and
/// takes its own seat again (no `full`, no new connection, no early end),
/// and the meeting leaves one line at its real end, timed from its start
/// before the restart. The clock is the test's.
#[test]
fn twelve_people_take_their_own_seats_back_after_a_restart_and_one_line_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crowded.db");
    let (call, started, people) = {
        let hub = crowded(&dir, 1);
        let mut audio = hub.audio.lock_or_recover();
        let call = audio.meeting.book.meetings["hall-0"].call.clone();
        let started = audio.meeting.book.meetings["hall-0"].started_at;
        let now = audio.meeting.now(hub.now());
        let people: Vec<(String, u8, String)> = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .map(|seat| {
                let key =
                    audio
                        .meeting
                        .book
                        .key
                        .seat_key(&call, seat.seat, &seat.principal, &seat.conn);
                (seat.principal, seat.seat, key)
            })
            .collect();
        for (_, seat, _) in &people {
            audio
                .meeting
                .book
                .seat_state(now, &call, *seat, SeatLink::Connected);
        }
        (call, started, people)
    };
    assert_eq!(people.len(), 12);
    CLOCK.with(|c| c.set(started + 20_000));
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    let mut hub = Hub::build(
        HubConfig {
            admin_token: ROOT.into(),
            room_token: String::new(),
            require_sessions: true,
            require_invite: false,
            home_room: "iye".into(),
            reserved_room: "iye".into(),
            caretakers: HashSet::new(),
        },
        store,
        protocol::RoomSettings::default(),
        2,
    );
    hub.now_ms = clock;
    hub.audio.lock_or_recover().meeting.book.key = super::super::callid::CallKey::from_root(ROOT);
    let held: Vec<SeatSummary> = (1..=12)
        .map(|seat| SeatSummary {
            seat,
            connected: true,
            muted: false,
        })
        .collect();
    let mut media = media_up(
        &hub,
        vec![CallSeats {
            call: call.clone(),
            seats: held,
        }],
    );
    media.pump(&hub);
    let admits_before = media
        .seen
        .iter()
        .filter(|m| matches!(m, ToMedia::Admit { .. }))
        .count();
    for (i, (principal, seat, key)) in people.iter().enumerate() {
        let mut audio = hub.audio.lock_or_recover();
        let now = audio.meeting.now(hub.now());
        let mut join = super::request("hall-0", principal, "page", 500 + i as u64);
        join.claim = Some(super::super::types::Claim {
            seat: *seat,
            key: key.clone(),
            muted: false,
            hand: false,
        });
        let out = audio
            .meeting
            .book
            .join(now, &join)
            .unwrap_or_else(|refused| panic!("{principal}: {refused:?}"));
        assert!(!out
            .effects
            .iter()
            .any(|e| matches!(e, super::super::types::Effect::Media(ToMedia::Admit { .. }))));
        hub.meeting_deliver(&mut audio, out);
    }
    media.pump(&hub);
    assert_eq!(
        media
            .seen
            .iter()
            .filter(|m| matches!(m, ToMedia::Admit { .. }))
            .count(),
        admits_before,
        "no new connection"
    );
    {
        let audio = hub.audio.lock_or_recover();
        let seats: Vec<(String, u8)> = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .map(|s| (s.principal, s.seat))
            .collect();
        let want: Vec<(String, u8)> = people.iter().map(|(p, s, _)| (p.clone(), *s)).collect();
        assert_eq!(seats.len(), 12);
        for seat in &want {
            assert!(seats.contains(seat), "{seat:?} is back in its own seat");
        }
    }
    // The hold of the seats held for nobody has passed: nothing ends early.
    hub.audio.lock_or_recover().meeting.skew += 60_000;
    CLOCK.with(|c| c.set(started + 125_000));
    {
        let mut audio = hub.audio.lock_or_recover();
        let now = audio.meeting.now(hub.now());
        let out = audio.meeting.book.tick(now);
        assert!(out.ended.is_empty());
        hub.meeting_deliver(&mut audio, out);
    }
    assert_eq!(seated_count(&hub), 12);
    for i in 0..12u64 {
        let mut audio = hub.audio.lock_or_recover();
        let now = audio.meeting.now(hub.now());
        let out = audio
            .meeting
            .book
            .leave(now, 500 + i, "hall-0", false)
            .unwrap();
        hub.meeting_deliver(&mut audio, out);
    }
    let lines: Vec<String> = hub.rooms.lock_or_recover()["hall-0"]
        .history
        .iter()
        .filter(|m| m.kind == protocol::MessageKind::Call)
        .map(|m| m.text.clone())
        .collect();
    assert_eq!(lines, vec!["Meeting · 12 people · 2 min".to_string()]);
}

/// Review 2, S2: at the first `hello`, empty or not, only the evictions of
/// the calls taken back are kept; a call media no longer holds, or one this
/// server does not take back, leaves no row behind (MEET-2).
#[test]
fn the_first_hello_keeps_only_the_evictions_of_the_calls_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let first = hub(&dir);
    first
        .store
        .add_meeting_eviction("m1-gone", "p-gone")
        .unwrap();
    assert!(first.adoptable(&[]).is_empty());
    assert!(
        first.store.meeting_evictions("m1-gone").unwrap().is_empty(),
        "an empty hello cleans too"
    );

    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let key = hub.audio.lock_or_recover().meeting.book.key.clone();
    let kept = key.seal("desk", hub.now() - 1_000, 1);
    let unread = key.seal("nowhere", hub.now() - 1_000, 1);
    let held = |call: &protocol::media::CallId| CallSeats {
        call: call.clone(),
        seats: vec![SeatSummary {
            seat: 1,
            connected: true,
            muted: false,
        }],
    };
    hub.store.add_meeting_eviction(&kept.0, "p-kept").unwrap();
    hub.store
        .add_meeting_eviction(&unread.0, "p-unread")
        .unwrap();
    hub.store.add_meeting_eviction("m1-gone", "p-gone").unwrap();
    let adopt = hub.adoptable(&[held(&kept), held(&unread)]);
    assert_eq!(adopt.keys().collect::<Vec<_>>(), vec![&kept]);
    assert_eq!(
        hub.store.meeting_evictions(&kept.0).unwrap(),
        vec!["p-kept".to_string()]
    );
    assert!(
        hub.store.meeting_evictions(&unread.0).unwrap().is_empty(),
        "a call not taken back"
    );
    assert!(hub.store.meeting_evictions("m1-gone").unwrap().is_empty());
}

/// Review 2, S5: while one sweep judges (a slow store), the next sweep
/// does not start another judge; once it is applied, judging goes on.
#[test]
fn one_sweep_judges_at_a_time() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let (entered, judging) = std::sync::mpsc::channel::<()>();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let gates = std::sync::Mutex::new((entered, released));
    let judges = Arc::new(AtomicUsize::new(0));
    let counted = judges.clone();
    hub.audio.lock_or_recover().meeting.judge_hook = Some(Arc::new(move || {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            let gates = gates.lock().unwrap();
            gates.0.send(()).unwrap();
            gates.1.recv().unwrap();
        }
    }));
    let first = {
        let hub = hub.clone();
        std::thread::spawn(move || hub.audio_sweep())
    };
    judging
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    hub.audio.lock_or_recover().last_sweep = None;
    hub.audio_sweep();
    assert_eq!(
        judges.load(Ordering::SeqCst),
        1,
        "no second judge meanwhile"
    );
    release.send(()).unwrap();
    first.join().unwrap();
    hub.audio.lock_or_recover().last_sweep = None;
    hub.audio_sweep();
    assert_eq!(judges.load(Ordering::SeqCst), 2, "the next sweep judges");
}

/// Review 2, S6: a seat whose session ended early (a logout) while another
/// session of the person stands is judged with the person read once, by
/// the three-state read: no second read whose error would read as "no
/// person" and take the seat.
#[test]
fn a_seat_whose_session_ended_early_reads_the_person_once() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 0);
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.create_loca("hall-0", &master, Some(vec!["meeting".into()]))
        .unwrap();
    let (_, key) = hub.admit_member_once("p-solo", "user", "master").unwrap();
    let session = || {
        hub.create_session_scoped(
            protocol::CreateSession {
                name: "p-solo".into(),
                kind: Some(SenderType::User),
                runtime: None,
                capabilities: vec![],
            },
            None,
            hub.admin_session_grant(key.as_deref(), Hub::ADMIN_SESSION_TTL_MS),
            false,
            None,
        )
        .unwrap()
        .unwrap()
        .session_token
    };
    let (gone, _stays) = (session(), session());
    let principal = hub
        .session_identity(Some(&gone))
        .unwrap()
        .principal_id
        .unwrap();
    let hash = crate::store::secret_hash(&gone);
    hub.sessions.lock_or_recover().remove(&hash);
    let late = hub.now() + 3_600_000;
    crate::sync::work::take();
    let verdict = hub.judge_meeting_seat("hall-0", &principal, "p-solo", &gone, late);
    let (_, reads) = crate::sync::work::take();
    assert!(matches!(verdict, super::super::eligibility::Verdict::Wait));
    assert_eq!(
        reads, 2,
        "the person and the other session; the loca's rules read no store (its door asks the \
         own-loca registry only for a conversation's id): nothing read twice"
    );
}

/// Review 2, nit 1: a page that joins while a roster waits for the flush
/// gets the list at once; the flush then sends it the current list with a
/// newer `rev`, never the older one that waited.
#[test]
fn rev_rises_across_every_roster_a_socket_gets() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let (principal, token) = {
        let audio = hub.audio.lock_or_recover();
        let (principal, access) = audio
            .meeting
            .access
            .iter()
            .find(|(_, access)| access.room == "hall-0")
            .unwrap();
        (principal.clone(), access.token.clone())
    };
    let (tx, mut rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    drain(&mut rx);
    {
        let mut audio = hub.audio.lock_or_recover();
        let other = audio
            .meeting
            .book
            .here_sockets("hall-0")
            .into_iter()
            .find(|s| *s != socket)
            .unwrap();
        let out = audio.meeting.book.mute(other, "hall-0", true).unwrap();
        hub.meeting_deliver(&mut audio, out);
        let now = audio.meeting.now(hub.now());
        let mut join = super::request("hall-0", &principal, "page", socket);
        join.replace = true;
        let out = audio.meeting.book.join(now, &join).unwrap();
        hub.meeting_deliver(&mut audio, out);
    }
    hub.audio.lock_or_recover().meeting.skew += 300;
    hub.meeting_flush_rosters();
    let revs: Vec<u64> = drain(&mut rx)
        .iter()
        .filter_map(|f| match f {
            AudioServerFrame::MeetingRoster { rev, .. } => Some(*rev),
            _ => None,
        })
        .collect();
    assert!(revs.len() >= 2, "{revs:?}");
    assert!(revs.windows(2).all(|w| w[0] < w[1]), "{revs:?}");
}

/// Review 2, nit 2: what the door said about a socket that closed while
/// the sweep judged without the lock is not kept: `seen` holds no entry
/// for a socket gone or a meeting ended.
#[test]
fn the_sweep_keeps_nothing_seen_for_a_socket_that_closed_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let token = hub
        .audio
        .lock_or_recover()
        .meeting
        .access
        .values()
        .next()
        .unwrap()
        .token
        .clone();
    let (tx, _rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    let closing = hub.clone();
    hub.audio.lock_or_recover().meeting.judge_hook =
        Some(Arc::new(move || closing.audio_disconnect(socket)));
    hub.audio.lock_or_recover().last_sweep = None;
    hub.audio_sweep();
    let mut audio = hub.audio.lock_or_recover();
    audio.meeting.judge_hook = None;
    assert!(!audio.sockets.contains_key(&socket));
    assert!(!audio.meeting.view.knows(socket), "nothing kept for it");
}

/// Review 2, nit 3: a seat media reports lost again before its next
/// re-admit is due is admitted again by the sweep once it falls due, not
/// left waiting for its page's `meeting_resync`.
#[test]
fn a_lost_seat_not_yet_due_is_admitted_again_when_due() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    seat_in_loca(&hub, "desk", &session);
    let (id, mut rx) = socket(&hub, &session);
    let mut media = media_up(&hub, Vec::new());
    hub.audio_frame(id, join("desk"));
    media.pump(&hub);
    drain(&mut rx);
    let call = media
        .seen
        .iter()
        .find_map(|m| match m {
            ToMedia::Open { call, .. } => Some(call.clone()),
            _ => None,
        })
        .unwrap();
    let state = |state| FromMedia::SeatState {
        call: call.clone(),
        seat: 1,
        state,
    };
    let admits = |media: &Media| {
        media
            .seen
            .iter()
            .filter(|m| matches!(m, ToMedia::Admit { .. }))
            .count()
    };
    hub.media_message(state(SeatLink::Connected)).unwrap();
    hub.media_message(state(SeatLink::Lost)).unwrap();
    media.pump(&hub);
    assert_eq!(admits(&media), 2, "admitted again at once");
    hub.audio.lock_or_recover().meeting.skew += 1_000;
    hub.media_message(state(SeatLink::Lost)).unwrap();
    media.pump(&hub);
    assert_eq!(admits(&media), 2, "not due yet");
    hub.audio.lock_or_recover().meeting.skew += super::super::book::media::READMIT_EVERY_MS;
    sweep(&hub);
    media.pump(&hub);
    assert_eq!(admits(&media), 3, "the sweep admits it once due");
}

/// `crowded`'s room-server as if restarted (its book, seat sessions and
/// link forgotten; the store and sessions kept), media holding the call of
/// `hall-0` with seat 3 (`connected` as given) for nobody known. Returns
/// the hub, the media end, and the seat-3 person's token and kept key.
fn restarted_with_seat_three(connected: bool) -> (Hub, tempfile::TempDir, Media, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let (call, token, key) = {
        let mut audio = hub.audio.lock_or_recover();
        let seat = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .find(|seat| seat.seat == 3)
            .unwrap();
        let call = audio.meeting.book.meetings["hall-0"].call.clone();
        let book_key = audio.meeting.book.key.clone();
        let key = book_key.seat_key(&call, 3, &seat.principal, &seat.conn);
        let token = audio.meeting.access[&seat.principal].token.clone();
        audio.meeting.book = super::super::book::Book::default();
        audio.meeting.book.key = book_key;
        audio.meeting.access.clear();
        audio.meeting.link.reconciled = false;
        (call, token, key)
    };
    let seats = (1..=3)
        .map(|seat| SeatSummary {
            seat,
            connected: seat != 3 || connected,
            muted: false,
        })
        .collect();
    let media = media_up(&hub, vec![CallSeats { call, seats }]);
    (hub, dir, media, token, key)
}

fn claim_seat_three(key: &str) -> AudioClientFrame {
    AudioClientFrame::MeetingJoin {
        room: "hall-0".into(),
        conn: "page".into(),
        replace: false,
        seat: Some(3),
        key: Some(key.into()),
        muted: false,
        hand: false,
        rejoin: false,
        screen: false,
    }
}

/// Review 2, nit 5: a proven claim refused for the person's rights (banned
/// in the loca while the server restarted) drops the held seat at media at
/// once, instead of letting it forward their audio until its hold runs out.
#[test]
fn a_take_back_refused_for_rights_drops_the_held_seat_at_once() {
    let (hub, _dir, mut media, token, key) = restarted_with_seat_three(true);
    let name = hub.session_identity(Some(&token)).unwrap().name;
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.moderate("hall-0", protocol::ModAction::Ban, &name, &master)
        .unwrap();
    let (tx, mut rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    drain(&mut rx);
    media.pump(&hub);
    media.seen.clear();
    hub.audio_frame(socket, claim_seat_three(&key));
    assert_eq!(error_code(&drain(&mut rx)), Some("forbidden"));
    media.pump(&hub);
    assert!(
        media
            .seen
            .iter()
            .any(|m| matches!(m, ToMedia::Drop { seat: 3, .. })),
        "the held seat is dropped at media"
    );
    assert!(!hub.audio.lock_or_recover().meeting.book.meetings["hall-0"]
        .ghosts
        .contains_key(&3));
}

/// Review 3, S2 (the lead's decision): a proven held seat is a return also
/// when media lost its connection meanwhile (a reload after a restart). It
/// asks no seat in the loca (the loca socket may not have come back yet),
/// passes the extension switched off, takes its own seat number back with
/// a fresh connection (the join rate: `tests/media.rs`).
#[test]
fn a_proven_held_seat_media_lost_is_a_return_with_a_fresh_offer() {
    let (hub, _dir, mut media, token, key) = restarted_with_seat_three(false);
    hub.set_extensions("hall-0", &[], "master", SenderType::User)
        .unwrap();
    let (tx, mut rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    drain(&mut rx);
    media.pump(&hub);
    media.seen.clear();
    hub.audio_frame(socket, claim_seat_three(&key));
    media.pump(&hub);
    let told = drain(&mut rx);
    assert_eq!(error_code(&told), None, "a return");
    assert!(told
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingJoined { seat: 3, .. })));
    assert!(media
        .seen
        .iter()
        .any(|m| matches!(m, ToMedia::Admit { seat: 3, .. })));
    assert!(
        !media.seen.iter().any(|m| matches!(m, ToMedia::Drop { .. })),
        "its own seat, not a new one"
    );
}

/// Review 3, S2: a return still makes every rights check: a person banned
/// while the server restarted is refused, and their held seat goes.
#[test]
fn a_proven_held_seat_media_lost_is_refused_to_someone_banned() {
    let (hub, _dir, mut media, token, key) = restarted_with_seat_three(false);
    let name = hub.session_identity(Some(&token)).unwrap().name;
    let master = hub.resolve_authority(Some(ROOT), None);
    hub.moderate("hall-0", protocol::ModAction::Ban, &name, &master)
        .unwrap();
    let (tx, mut rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    drain(&mut rx);
    media.pump(&hub);
    media.seen.clear();
    hub.audio_frame(socket, claim_seat_three(&key));
    media.pump(&hub);
    assert_eq!(error_code(&drain(&mut rx)), Some("forbidden"));
    assert!(media
        .seen
        .iter()
        .any(|m| matches!(m, ToMedia::Drop { seat: 3, .. })));
}

/// Review 2, nit 9: a call id this server cannot read is logged by its
/// nonce only, never whole (the rest is the sealed loca, start and rank).
#[test]
fn an_unreadable_call_is_logged_by_its_nonce_only() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let key = hub.audio.lock_or_recover().meeting.book.key.clone();
    let unread = key.seal("nowhere", hub.now() - 1_000, 1);
    let held = CallSeats {
        call: unread.clone(),
        seats: vec![SeatSummary {
            seat: 1,
            connected: true,
            muted: false,
        }],
    };
    let log = super::Log::default();
    tracing::dispatcher::with_default(&log.dispatch(), || {
        assert!(hub.adoptable(&[held]).is_empty());
    });
    let text = log.text();
    assert!(text.contains(&unread.0[..15]), "{text}");
    assert!(!text.contains(&unread.0), "{text}");
}

/// Review 2, nit 9: while the store cannot answer, the seats that wait are
/// reported once per meeting every 10 s, not one line per seat a second.
#[test]
fn a_store_outage_is_logged_once_per_meeting_every_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 2);
    let side = rusqlite::Connection::open(dir.path().join("crowded.db")).unwrap();
    side.execute_batch("ALTER TABLE principals RENAME TO principals_away")
        .unwrap();
    let log = super::Log::default();
    tracing::dispatcher::with_default(&log.dispatch(), || {
        for _ in 0..5 {
            sweep(&hub);
            hub.audio.lock_or_recover().meeting.skew += 1_000;
        }
    });
    let lines = |log: &super::Log| {
        log.text()
            .lines()
            .filter(|l| l.contains("could not read"))
            .count()
    };
    assert_eq!(lines(&log), 2, "{}", log.text());
    hub.audio.lock_or_recover().meeting.skew += 10_000;
    tracing::dispatcher::with_default(&log.dispatch(), || sweep(&hub));
    assert_eq!(lines(&log), 4, "{}", log.text());
    assert_eq!(seated_count(&hub), 24, "nobody is taken out meanwhile");
}

/// Review 2, nit 10: the channel's take-back, not only the book's. A page
/// proving a seat media holds connected takes it back without a seat in
/// the loca and with the extension switched off since: a return, no new
/// connection.
#[test]
fn a_take_back_through_the_channel_needs_no_loca_seat_and_survives_the_extension_off() {
    let (hub, _dir, mut media, token, key) = restarted_with_seat_three(true);
    hub.set_extensions("hall-0", &[], "master", SenderType::User)
        .unwrap();
    assert_eq!(hub.meeting_place("hall-0"), Place::Off);
    let (tx, mut rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    drain(&mut rx);
    media.pump(&hub);
    media.seen.clear();
    hub.audio_frame(socket, claim_seat_three(&key));
    media.pump(&hub);
    let told = drain(&mut rx);
    assert_eq!(error_code(&told), None);
    assert!(told
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingJoined { seat: 3, .. })));
    assert!(
        !media
            .seen
            .iter()
            .any(|m| matches!(m, ToMedia::Admit { .. } | ToMedia::Drop { .. })),
        "no new connection"
    );
}

/// The store stops answering reads of people (the principals table goes
/// away, as in `a_failing_store_read_takes_nobody_out`), until the guard
/// drops.
struct PeopleUnread(rusqlite::Connection);

impl PeopleUnread {
    fn new(db: &std::path::Path) -> Self {
        let side = rusqlite::Connection::open(db).unwrap();
        side.execute_batch("ALTER TABLE principals RENAME TO principals_away")
            .unwrap();
        Self(side)
    }
}

impl Drop for PeopleUnread {
    fn drop(&mut self) {
        self.0
            .execute_batch("ALTER TABLE principals_away RENAME TO principals")
            .unwrap();
    }
}

/// Review 3, M1: a proven take-back whose person the store cannot read
/// now is answered `unavailable` (try again); the seat media holds for
/// them is not released, and the next good read takes it back.
#[test]
fn a_take_back_the_store_cannot_read_releases_nothing_and_succeeds_next_time() {
    let (hub, dir, mut media, token, key) = restarted_with_seat_three(true);
    let (tx, mut rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    drain(&mut rx);
    media.pump(&hub);
    media.seen.clear();
    {
        let _unread = PeopleUnread::new(&dir.path().join("crowded.db"));
        hub.audio_frame(socket, claim_seat_three(&key));
        assert_eq!(error_code(&drain(&mut rx)), Some("unavailable"));
        media.pump(&hub);
        assert!(media.seen.is_empty(), "nothing told to media");
        assert!(hub.audio.lock_or_recover().meeting.book.meetings["hall-0"]
            .ghosts
            .contains_key(&3));
    }
    hub.audio_frame(socket, claim_seat_three(&key));
    let told = drain(&mut rx);
    assert_eq!(error_code(&told), None);
    assert!(told
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingJoined { seat: 3, .. })));
}

/// Review 3, M1: a join, and each act on others, whose person the store
/// cannot read now is `unavailable`, not `forbidden`; nobody is muted,
/// evicted or ended, and the next good read acts.
#[test]
fn a_join_or_an_act_the_store_cannot_read_is_unavailable_and_puts_nobody_out() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let master = master_session(&hub);
    seat_in_loca(&hub, "hall-0", &master);
    let (socket, mut rx) = socket(&hub, &master);
    drain(&mut rx);
    let target = hub
        .audio
        .lock_or_recover()
        .meeting
        .book
        .participants()
        .into_iter()
        .next()
        .unwrap()
        .principal;
    let acts = [
        AudioClientFrame::MeetingJoin {
            room: "hall-0".into(),
            conn: "page-boss".into(),
            replace: false,
            seat: None,
            key: None,
            muted: false,
            hand: false,
            rejoin: false,
            screen: false,
        },
        AudioClientFrame::MeetingMutePerson {
            room: "hall-0".into(),
            principal: target.clone(),
        },
        AudioClientFrame::MeetingScreenStop {
            room: "hall-0".into(),
            principal: target.clone(),
        },
        AudioClientFrame::MeetingEvict {
            room: "hall-0".into(),
            principal: target.clone(),
        },
        AudioClientFrame::MeetingMuteAll {
            room: "hall-0".into(),
        },
        AudioClientFrame::MeetingEnd {
            room: "hall-0".into(),
        },
    ];
    {
        let _unread = PeopleUnread::new(&dir.path().join("crowded.db"));
        for act in acts {
            hub.audio_frame(socket, act);
            assert_eq!(error_code(&drain(&mut rx)), Some("unavailable"));
        }
        assert_eq!(muted(&hub), Vec::<String>::new(), "nobody muted");
        let audio = hub.audio.lock_or_recover();
        assert_eq!(audio.meeting.book.summaries()[0].count, 12, "nobody out");
    }
    hub.audio_frame(
        socket,
        AudioClientFrame::MeetingMutePerson {
            room: "hall-0".into(),
            principal: target.clone(),
        },
    );
    assert_eq!(error_code(&drain(&mut rx)), None, "the next good read acts");
    assert_eq!(muted(&hub), vec![target]);
}

/// The people muted in `hall-0`'s meeting, as its roster says.
fn muted(hub: &Hub) -> Vec<String> {
    match hub
        .audio
        .lock_or_recover()
        .meeting
        .book
        .roster_frame("hall-0")
    {
        Some(AudioServerFrame::MeetingRoster { people, .. }) => people
            .into_iter()
            .filter(|p| p.muted)
            .map(|p| p.principal_id)
            .collect(),
        _ => Vec::new(),
    }
}

/// Review 3, S3: one store error in the 5 s socket sweep closed every
/// audio socket checked and ended every Birebir call. An unread now keeps
/// them: nobody is put out, no call ends, and the next good read goes on
/// as before.
#[test]
fn the_socket_sweep_keeps_sockets_and_calls_the_store_cannot_read() {
    let (hub, dir, sb, sa, _receivers) = call_beside_a_meeting(64);
    let sweep_sockets = |hub: &Hub| {
        {
            let mut audio = hub.audio.lock_or_recover();
            audio.last_sweep = None;
            audio.last_socket_sweep = None;
        }
        hub.audio_sweep();
    };
    {
        let _unread = PeopleUnread::new(&dir.path().join("audio-unit.db"));
        sweep_sockets(&hub);
        assert!(hub.audio_connected(sa) && hub.audio_connected(sb));
        assert_eq!(
            hub.audio.lock_or_recover().calls.len(),
            1,
            "the call goes on"
        );
    }
    sweep_sockets(&hub);
    assert!(hub.audio_connected(sa) && hub.audio_connected(sb));
    assert_eq!(hub.audio.lock_or_recover().calls.len(), 1);
}

/// Review 3, S4 (MEET-5 for every path): a join, a take-back and each act
/// on others read people and rights before the `audio` lock; under it
/// nothing is read from the store (an eviction writes its row).
#[test]
fn no_frame_reads_the_store_under_the_audio_lock() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let mut media = media_up(&hub, Vec::new());
    let master = master_session(&hub);
    seat_in_loca(&hub, "hall-0", &master);
    let (socket, mut rx) = socket(&hub, &master);
    let people: Vec<String> = hub
        .audio
        .lock_or_recover()
        .meeting
        .book
        .participants()
        .into_iter()
        .map(|seat| seat.principal)
        .collect();
    let room = || "hall-0".to_string();
    // The join comes after the eviction: the meeting is full until then.
    let frames = vec![
        AudioClientFrame::MeetingHandLower {
            room: room(),
            principal: people[0].clone(),
        },
        AudioClientFrame::MeetingMutePerson {
            room: room(),
            principal: people[1].clone(),
        },
        AudioClientFrame::MeetingScreenStop {
            room: room(),
            principal: people[1].clone(),
        },
        AudioClientFrame::MeetingEvict {
            room: room(),
            principal: people[2].clone(),
        },
        AudioClientFrame::MeetingJoin {
            room: room(),
            conn: "page-boss".into(),
            replace: false,
            seat: None,
            key: None,
            muted: false,
            hand: false,
            rejoin: false,
            screen: false,
        },
        AudioClientFrame::MeetingMuteAll { room: room() },
        AudioClientFrame::MeetingEnd { room: room() },
    ];
    for frame in frames {
        let frame_name = match &frame {
            AudioClientFrame::MeetingEvict { .. } => "meeting_evict",
            AudioClientFrame::MeetingEnd { .. } => "meeting_end",
            AudioClientFrame::MeetingJoin { .. } => "meeting_join",
            AudioClientFrame::MeetingMuteAll { .. } => "meeting_mute_all",
            AudioClientFrame::MeetingMutePerson { .. } => "meeting_mute_person",
            AudioClientFrame::MeetingScreenStop { .. } => "meeting_screen_stop",
            _ => "meeting_hand_lower",
        };
        let what = frame_name.to_string();
        let asked = hub.meeting_ask(socket, &frame).unwrap();
        crate::sync::work::take();
        hub.meeting_frame(&mut hub.audio.lock_or_recover(), socket, frame, asked);
        let (_, taken) = crate::sync::work::take();
        media.pump(&hub);
        // Under the lock only the writes DATA-10 allows: an eviction's row,
        // and at the end the deletion of the meeting's evictions (a meeting
        // under 30 s leaves no line).
        let writes = match frame_name {
            "meeting_evict" | "meeting_end" => 1,
            _ => 0,
        };
        assert_eq!(taken, writes, "{what}: no read under the lock");
        assert_eq!(error_code(&drain(&mut rx)), None, "{what} was done");
    }

    let (hub, _dir, _media, token, key) = restarted_with_seat_three(true);
    let (tx, _rx) = mpsc::channel(64);
    let (socket, _) = hub.audio_register(token, tx).unwrap();
    let frame = claim_seat_three(&key);
    let asked = hub.meeting_ask(socket, &frame).unwrap();
    crate::sync::work::take();
    hub.meeting_frame(&mut hub.audio.lock_or_recover(), socket, frame, asked);
    let (_, reads) = crate::sync::work::take();
    assert_eq!(reads, 0, "a take-back: no read under the lock");
}

/// Review 3, S4: a meeting that ended with no eviction asks the store for
/// nothing (no DELETE of rows it never wrote).
#[test]
fn a_meeting_with_no_evictions_ends_without_touching_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let mut audio = hub.audio.lock_or_recover();
    let now = audio.meeting.now(hub.now());
    let out = audio.meeting.book.end(now, "hall-0", Some("boss")).unwrap();
    crate::sync::work::take();
    hub.meeting_deliver(&mut audio, out);
    let (_, taken) = crate::sync::work::take();
    assert_eq!(taken, 0);
}

/// Review 3, nit 2: of two calls taken back for one loca, the older is
/// closed at adoption, and its eviction rows go then, not at the next start.
#[test]
fn the_evictions_of_a_call_closed_at_adoption_go_then() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let key = hub.audio.lock_or_recover().meeting.book.key.clone();
    let newer = key.seal("desk", hub.now() - 1_000, 1);
    let older = key.seal("desk", hub.now() - 60_000, 1);
    hub.store.add_meeting_eviction(&older.0, "p-older").unwrap();
    hub.store.add_meeting_eviction(&newer.0, "p-newer").unwrap();
    let held = |call: &protocol::media::CallId| CallSeats {
        call: call.clone(),
        seats: vec![SeatSummary {
            seat: 1,
            connected: true,
            muted: false,
        }],
    };
    let mut media = media_up(&hub, vec![held(&newer), held(&older)]);
    media.pump(&hub);
    assert!(media.seen.contains(&ToMedia::Close {
        call: older.clone()
    }));
    assert!(hub.store.meeting_evictions(&older.0).unwrap().is_empty());
    assert_eq!(
        hub.store.meeting_evictions(&newer.0).unwrap(),
        vec!["p-newer".to_string()]
    );
}

/// The rule behind "within about two seconds" (MEET-5), on the test's
/// clock: a ban or a moderation mute takes the seat at the very
/// next sweep, and sweeps run once a second. The socket test
/// (`ws/meeting_rights`) only bounds it generously.
#[test]
fn a_ban_or_mute_takes_the_seat_at_the_next_sweep() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    sweep(&hub);
    assert_eq!(seated_count(&hub), 12);
    let master = hub.resolve_authority(Some(ROOT), None);
    // A kick ends the person's place in the loca (its invite): these
    // people sit by the open house, so the kick is held by the socket test.
    for (action, name, left) in [
        (protocol::ModAction::Mute, "p-0-1", 11),
        (protocol::ModAction::Ban, "p-0-3", 10),
    ] {
        hub.moderate("hall-0", action, name, &master).unwrap();
        hub.audio.lock_or_recover().meeting.skew += 1_000;
        sweep(&hub);
        assert_eq!(seated_count(&hub), left, "{action:?} at the next sweep");
    }
}

/// Review 3, nit 1: a person seated in a meeting from another tab who
/// proves their own held seat there (tab A returning after tab B joined
/// afresh) is answered as before, and the held seat goes at once: one
/// person never keeps a second media seat forwarding for 45 s.
#[test]
fn proving_a_held_seat_while_seated_in_the_same_meeting_drops_it() {
    let (hub, _dir, mut media, token, key) = restarted_with_seat_three(true);
    seat_in_loca(&hub, "hall-0", &token);
    let (tab_b, mut rb) = socket(&hub, &token);
    hub.audio_frame(
        tab_b,
        AudioClientFrame::MeetingJoin {
            room: "hall-0".into(),
            conn: "page-b".into(),
            replace: false,
            seat: None,
            key: None,
            muted: false,
            hand: false,
            rejoin: false,
            screen: false,
        },
    );
    media.pump(&hub);
    assert_eq!(error_code(&drain(&mut rb)), None);
    media.seen.clear();
    let (tab_a, mut ra) = socket(&hub, &token);
    hub.audio_frame(tab_a, claim_seat_three(&key));
    media.pump(&hub);
    assert_eq!(error_code(&drain(&mut ra)), Some("elsewhere"));
    assert!(media
        .seen
        .iter()
        .any(|m| matches!(m, ToMedia::Drop { seat: 3, .. })));
    assert!(!hub.audio.lock_or_recover().meeting.book.meetings["hall-0"]
        .ghosts
        .contains_key(&3));
}

/// Review 3, nit: a summary dropped for one slow socket is made again for
/// that socket only at the flush, not for every socket every 250 ms.
#[test]
fn a_dropped_summary_is_made_again_for_its_socket_only() {
    let (hub, _dir, _watcher, seated, (mut rw, mut rs)) = call_beside_a_meeting(4);
    // The fixture filled the watcher's queue: its summary was dropped. The
    // seated socket's last summary is forgotten here, so a summary made
    // for every socket would reach it again.
    drain(&mut rw);
    drain(&mut rs);
    {
        let mut audio = hub.audio.lock_or_recover();
        audio.meeting.view.forget(seated);
        assert!(!audio.meeting.view.knows(seated));
    }
    hub.meeting_flush_rosters();
    assert!(drain(&mut rw)
        .iter()
        .any(|f| matches!(f, AudioServerFrame::Meetings { .. })));
    assert!(
        !drain(&mut rs)
            .iter()
            .any(|f| matches!(f, AudioServerFrame::Meetings { .. })),
        "the other socket's summary is not made again"
    );
}

/// Review 3, nit (§4.1): a judge that panics leaves no sweep waiting for it
/// for good: `judging` is cleared as it unwinds, and the next sweep judges.
#[test]
fn a_judge_that_panics_does_not_stop_the_next_sweep() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let judges = Arc::new(AtomicUsize::new(0));
    let counted = judges.clone();
    hub.audio.lock_or_recover().meeting.judge_hook = Some(Arc::new(move || {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("a judge that fails");
        }
    }));
    let sweeping = hub.clone();
    assert!(std::thread::spawn(move || sweeping.audio_sweep())
        .join()
        .is_err());
    assert!(!hub.audio.lock_or_recover().meeting.judging);
    hub.audio.lock_or_recover().last_sweep = None;
    hub.audio_sweep();
    assert_eq!(judges.load(Ordering::SeqCst), 2, "the next sweep judged");
}

/// Contract item 15: `meeting_error` names the frame it answers (`for`),
/// and the offer number when it answers a `meeting_answer`.
#[test]
fn a_meeting_error_names_the_frame_it_answers() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    let (id, mut rx) = socket(&hub, &session);
    let wire = |frames: Vec<AudioServerFrame>| {
        frames
            .into_iter()
            .find(|f| matches!(f, AudioServerFrame::MeetingError { .. }))
            .map(|f| serde_json::to_value(&f).unwrap())
            .unwrap()
    };
    hub.audio_frame(id, join("desk"));
    let error = wire(drain(&mut rx));
    assert_eq!(error["for"], "meeting_join");
    assert!(error.get("n").is_none());
    hub.audio_frame(
        id,
        AudioClientFrame::MeetingAnswer {
            room: "desk".into(),
            n: 7,
            sdp: "not a session description".into(),
        },
    );
    let error = wire(drain(&mut rx));
    assert_eq!(error["for"], "meeting_answer");
    assert_eq!(error["n"], 7);
}

/// Contract item 16: `started_at` in every Meeting frame is Unix time in
/// milliseconds: the roster's and the summary's lie between the server's
/// clock (ms) before and after the start.
#[test]
fn started_at_is_unix_milliseconds_in_every_meeting_frame() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    seat_in_loca(&hub, "desk", &session);
    let (id, mut rx) = socket(&hub, &session);
    let mut media = media_up(&hub, Vec::new());
    let before = hub.now();
    hub.audio_frame(id, join("desk"));
    media.pump(&hub);
    sweep(&hub);
    let after = hub.now();
    assert!(before > 1_000_000_000_000, "the server's clock is in ms");
    let frames = drain(&mut rx);
    let mut seen = 0;
    for frame in &frames {
        let at = match frame {
            AudioServerFrame::MeetingRoster { started_at, .. } => *started_at,
            AudioServerFrame::Meetings { rooms } if !rooms.is_empty() => rooms[0].started_at,
            _ => continue,
        };
        assert!(
            (before..=after).contains(&at),
            "{at} not in {before}..={after}"
        );
        seen += 1;
    }
    assert!(seen >= 2, "a roster and a summary");
}

/// Contract item 14: each person on the roster carries their moderation
/// rank in that loca (0 none, 1 Operator, 2 Smaster, 3 Master), with the
/// numbers `started_by_rank` uses; a rank that changes during the meeting
/// sends a new roster at the next sweep.
#[test]
fn the_roster_carries_each_persons_rank_and_follows_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let mut media = media_up(&hub, Vec::new());
    let master = master_session(&hub);
    seat_in_loca(&hub, "hall-0", &master);
    let (boss, _rb) = socket(&hub, &master);
    // Room for the Master: one seat leaves.
    let first = hub.audio.lock_or_recover().meeting.book.participants()[0].clone();
    {
        let mut audio = hub.audio.lock_or_recover();
        let now = audio.meeting.now(hub.now());
        let out = audio
            .meeting
            .book
            .evict(now, "hall-0", &first.principal, "boss")
            .unwrap();
        hub.meeting_deliver(&mut audio, out);
    }
    hub.audio_frame(
        boss,
        AudioClientFrame::MeetingJoin {
            room: "hall-0".into(),
            conn: "page-boss".into(),
            replace: false,
            seat: None,
            key: None,
            muted: false,
            hand: false,
            rejoin: false,
            screen: false,
        },
    );
    media.pump(&hub);
    let roster = |hub: &Hub| {
        serde_json::to_value(
            hub.audio
                .lock_or_recover()
                .meeting
                .book
                .roster_frame("hall-0")
                .unwrap(),
        )
        .unwrap()
    };
    let rank_of = |roster: &serde_json::Value, name: &str| {
        roster["people"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .map(|p| p["rank"].clone())
            .unwrap()
    };
    let now = roster(&hub);
    assert_eq!(rank_of(&now, "p-0-5"), 0, "{now}");
    assert_eq!(
        now["people"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["rank"] == 3)
            .count(),
        1,
        "the Master: {now}"
    );
    let operator = hub
        .audio
        .lock_or_recover()
        .meeting
        .book
        .participants()
        .into_iter()
        .find(|seat| seat.name == "p-0-5")
        .unwrap()
        .principal;
    let root = hub.resolve_authority(Some(ROOT), None);
    hub.appoint_loca_operator("hall-0", &operator, &root)
        .unwrap();
    hub.audio.lock_or_recover().meeting.skew += 1_000;
    sweep(&hub);
    assert_eq!(rank_of(&roster(&hub), "p-0-5"), 1, "an Operator now");
}

/// What each socket may see is asked again every 3 s; a session the store
/// cannot read then keeps what the socket was shown, instead of hiding
/// every running meeting from it until the next good read.
#[test]
fn a_session_the_store_cannot_read_keeps_what_its_socket_is_shown() {
    let (hub, dir, _watcher, seated, (_rw, mut rw)) = call_beside_a_meeting(64);
    hub.meeting_flush_rosters();
    let shows = |frames: Vec<AudioServerFrame>| {
        frames.into_iter().rev().find_map(|f| match f {
            AudioServerFrame::Meetings { rooms } => Some(rooms.len()),
            _ => None,
        })
    };
    sweep(&hub);
    assert_eq!(shows(drain(&mut rw)), Some(1), "shown before");
    let side = rusqlite::Connection::open(dir.path().join("audio-unit.db")).unwrap();
    side.execute_batch("ALTER TABLE principal_sessions RENAME TO sessions_away")
        .unwrap();
    hub.audio.lock_or_recover().meeting.skew += 3_000;
    sweep(&hub);
    let during = shows(drain(&mut rw));
    side.execute_batch("ALTER TABLE sessions_away RENAME TO principal_sessions")
        .unwrap();
    assert_ne!(during, Some(0), "the meeting stays shown");
    assert!(hub.audio_connected(seated));
}

/// Review 4, N9: a socket whose task panics still leaves (its guard lets
/// it go as the task unwinds), so nothing waits on a dead socket.
#[test]
fn a_socket_whose_task_panics_still_leaves() {
    let (hub, _dir, watcher, _seated, _receivers) = call_beside_a_meeting(64);
    let leaving = hub.clone();
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = leaving.audio_socket_guard(watcher);
        panic!("a socket task that fails");
    }));
    assert!(ran.is_err());
    assert!(!hub.audio_connected(watcher));
}

/// Review 4, S1: a meeting taken back while its eviction rows cannot be
/// read lets nobody not seated in: joins and take-backs answer
/// `unavailable` until the sweep has read the rows, then the evicted are
/// kept out as before.
#[test]
fn a_meeting_whose_evictions_cannot_be_read_lets_nobody_new_in() {
    let dir = tempfile::tempdir().unwrap();
    let hub = crowded(&dir, 1);
    let master = master_session(&hub);
    seat_in_loca(&hub, "hall-0", &master);
    let (victim, token) = {
        let mut audio = hub.audio.lock_or_recover();
        let seat = audio.meeting.book.participants()[2].clone();
        let token = audio.meeting.access[&seat.principal].token.clone();
        let now = audio.meeting.now(hub.now());
        let out = hub
            .meeting_evict(&mut audio, now, "hall-0", &seat.principal, "boss")
            .unwrap();
        hub.meeting_deliver(&mut audio, out);
        (seat.principal, token)
    };
    // room-server restarts; the eviction rows cannot be read at adoption.
    let calls = {
        let mut audio = hub.audio.lock_or_recover();
        let meeting = &audio.meeting.book.meetings["hall-0"];
        let call = meeting.call.clone();
        let seats = meeting
            .seats
            .iter()
            .map(|seat| SeatSummary {
                seat: seat.seat,
                connected: true,
                muted: false,
            })
            .collect();
        let key = audio.meeting.book.key.clone();
        audio.meeting.book = super::super::book::Book::default();
        audio.meeting.book.key = key;
        audio.meeting.access.clear();
        audio.meeting.link.reconciled = false;
        vec![CallSeats { call, seats }]
    };
    let side = rusqlite::Connection::open(dir.path().join("crowded.db")).unwrap();
    side.execute_batch("ALTER TABLE meeting_evictions RENAME TO evictions_away")
        .unwrap();
    let _media = media_up(&hub, calls);
    seat_in_loca(&hub, "hall-0", &token);
    let (boss, mut rb) = socket(&hub, &master);
    let (evicted, mut rx) = socket(&hub, &token);
    hub.audio_frame(evicted, join("hall-0"));
    assert_eq!(
        error_code(&drain(&mut rx)),
        Some("unavailable"),
        "the evicted"
    );
    hub.audio_frame(boss, join("hall-0"));
    assert_eq!(
        error_code(&drain(&mut rb)),
        Some("unavailable"),
        "anyone new"
    );
    side.execute_batch("ALTER TABLE evictions_away RENAME TO meeting_evictions")
        .unwrap();
    sweep(&hub);
    assert!(hub.audio.lock_or_recover().meeting.book.meetings["hall-0"]
        .evicted
        .contains(&victim));
    hub.audio_frame(evicted, join("hall-0"));
    assert_eq!(error_code(&drain(&mut rx)), Some("forbidden"), "kept out");
}

/// Contract item 18: a join the page sent on its own (`rejoin`) never
/// starts a meeting: with none running it is answered `meeting_left
/// {ended}` and nothing starts; with one running it joins as any join; a
/// pressed join (no `rejoin`) starts one as before.
#[test]
fn a_rejoin_never_starts_a_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let session = master_session(&hub);
    seat_in_loca(&hub, "desk", &session);
    let (id, mut rx) = socket(&hub, &session);
    let mut media = media_up(&hub, Vec::new());
    let rejoin = |seat: Option<u8>| AudioClientFrame::MeetingJoin {
        room: "desk".into(),
        conn: "page-1".into(),
        replace: false,
        seat,
        key: seat.map(|_| "a key it kept".to_string()),
        muted: false,
        hand: false,
        rejoin: true,
        screen: false,
    };
    for seat in [None, Some(1)] {
        hub.audio_frame(id, rejoin(seat));
        media.pump(&hub);
        let told = drain(&mut rx);
        assert!(
            told.iter().any(|f| matches!(
                f,
                AudioServerFrame::MeetingLeft {
                    reason: "ended",
                    ..
                }
            )),
            "with seat {seat:?}"
        );
        assert!(hub
            .audio
            .lock_or_recover()
            .meeting
            .book
            .summaries()
            .is_empty());
        assert!(!media.seen.iter().any(|m| matches!(m, ToMedia::Open { .. })));
    }
    hub.audio_frame(id, join("desk"));
    media.pump(&hub);
    assert_eq!(
        hub.audio.lock_or_recover().meeting.book.summaries().len(),
        1
    );
    hub.audio_frame(id, rejoin(None));
    assert_eq!(error_code(&drain(&mut rx)), None, "joins the running one");
}

/// Review 5, S3: the `audio` lock held over 250 ms is logged, so the bound
/// is measured rather than estimated; once in a while, not every time.
#[test]
fn an_audio_lock_held_long_is_logged() {
    let dir = tempfile::tempdir().unwrap();
    let hub = hub(&dir);
    let log = super::Log::default();
    tracing::dispatcher::with_default(&log.dispatch(), || {
        for _ in 0..2 {
            let held = hub.audio_lock();
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(held);
        }
        drop(hub.audio_lock());
    });
    let warned = log
        .text()
        .lines()
        .filter(|line| line.contains("the audio lock was held"))
        .count();
    assert_eq!(warned, 1, "{}", log.text());
}
