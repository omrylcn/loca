//! The line a call leaves in its Birebir: one per call, for the ends where
//! nobody answered and for a call that was connected (with its length), none
//! for a call accepted that never connected or where nothing was attempted
//! from the other person's side. Kinds and texts are compared as the wire
//! has them, so these tests read what a client would.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use protocol::audio::{AudioClientFrame, AudioServerFrame};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::hub::{Hub, HubConfig};
use crate::store::Store;
use crate::sync::RecoverMutex;
use protocol::SenderType;

const ROOT: &str = "missed-call-root";
const NOT_ANSWERED: &str = "Audio call · not answered";
const DECLINED: &str = "Audio call · declined";

fn session(hub: &Hub, key: &str) -> String {
    hub.create_session_scoped(
        protocol::CreateSession {
            name: "untrusted-test-name".into(),
            kind: Some(SenderType::User),
            runtime: None,
            capabilities: vec![],
        },
        None,
        hub.admin_session_grant(Some(key), Hub::ADMIN_SESSION_TTL_MS),
        false,
        None,
    )
    .unwrap()
    .unwrap()
    .session_token
}

struct Person {
    token: String,
    id: String,
    name: String,
}

struct Socket {
    id: u64,
    rx: mpsc::Receiver<AudioServerFrame>,
}

/// The Master and two members, with a Birebir between the Master and each.
struct Building {
    hub: Hub,
    _dir: tempfile::TempDir,
    master: Person,
    p: Person,
    q: Person,
    /// The Master and `p`.
    mp: String,
    /// The Master and `q`.
    mq: String,
}

fn building() -> Building {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missed-call.db");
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
        Arc::new(Store::open(Some(path.to_str().unwrap())).unwrap()),
        protocol::RoomSettings::default(),
        1,
    );
    let person = |token: String| {
        let crate::hub::audio::Read::Yes((_, principal)) = hub.audio_human(&token) else {
            panic!("a human session");
        };
        Person {
            token,
            id: principal.id,
            name: principal.display_name,
        }
    };
    let (_, p_key) = hub
        .admit_member_once("missed-call-p", "user", "master")
        .unwrap();
    let (_, q_key) = hub
        .admit_member_once("missed-call-q", "user", "master")
        .unwrap();
    let master = person(session(&hub, ROOT));
    let p = person(session(&hub, &p_key.unwrap()));
    let q = person(session(&hub, &q_key.unwrap()));
    let opener = hub.session_identity(Some(&master.token)).unwrap();
    let (mp, _) = hub.open_dm(&opener, &p.name).unwrap();
    let (mq, _) = hub.open_dm(&opener, &q.name).unwrap();
    Building {
        hub,
        _dir: dir,
        master,
        p,
        q,
        mp: mp.room,
        mq: mq.room,
    }
}

fn connect(hub: &Hub, who: &Person) -> Socket {
    let (tx, rx) = mpsc::channel(64);
    let (id, _) = hub.audio_register(who.token.clone(), tx).unwrap();
    Socket { id, rx }
}

fn drain(socket: &mut Socket) -> Vec<AudioServerFrame> {
    let mut frames = Vec::new();
    while let Ok(frame) = socket.rx.try_recv() {
        frames.push(frame);
    }
    frames
}

/// Place a call, past the two-second spacing between one person's invites
/// (these tests are not about it), and return the call id when it rang.
fn invite(hub: &Hub, caller: &mut Socket, room: &str) -> Option<String> {
    hub.audio.lock_or_recover().invites.clear();
    hub.audio_frame(
        caller.id,
        AudioClientFrame::Invite {
            room: room.to_string(),
        },
    );
    drain(caller).into_iter().find_map(|frame| match frame {
        AudioServerFrame::Ringing { call_id, .. } => Some(call_id),
        _ => None,
    })
}

fn error_code(socket: &mut Socket) -> Option<&'static str> {
    drain(socket).into_iter().find_map(|frame| match frame {
        AudioServerFrame::Error { code, .. } => Some(code),
        _ => None,
    })
}

/// The ring (or the negotiation after an accept) runs out now.
fn expire(hub: &Hub, id: &str) {
    let mut book = hub.audio.lock_or_recover();
    if let Some(call) = book.calls.get_mut(id) {
        call.deadline = Some(Instant::now() - Duration::from_secs(1));
    }
    book.last_sweep = None;
    drop(book);
    hub.audio_sweep();
}

/// Every message of `room`, from the durable store, as the wire has it.
fn messages(hub: &Hub, room: &str) -> Vec<Value> {
    hub.messages_after(room, 0, 1000)
        .unwrap()
        .into_iter()
        .map(|m| serde_json::to_value(m).unwrap())
        .collect()
}

fn call_lines(hub: &Hub, room: &str) -> Vec<Value> {
    messages(hub, room)
        .into_iter()
        .filter(|m| m["kind"] == "call")
        .collect()
}

/// Exactly one line, the caller's, with these words and nothing else on it.
fn assert_one_line(hub: &Hub, room: &str, caller: &Person, text: &str, case: &str) {
    let all = messages(hub, room);
    assert_eq!(all.len(), 1, "{case}: {all:?}");
    let line = &all[0];
    assert_eq!(line["kind"], "call", "{case}: {line}");
    assert_eq!(line["text"], text, "{case}: {line}");
    assert_eq!(line["sender"], caller.name.as_str(), "{case}: {line}");
    assert_eq!(line["sender_type"], "user", "{case}: {line}");
    assert_eq!(
        line["sender_principal"],
        caller.id.as_str(),
        "{case}: {line}"
    );
    assert!(line.get("target").is_none(), "{case}: {line}");
    assert!(line.get("reply_to").is_none(), "{case}: {line}");
    // The live copy is the same line, kept in the room's tail.
    let tail = hub.recent_messages(room);
    assert_eq!(tail.len(), 1, "{case}");
    assert_eq!(tail[0].id, line["id"].as_u64().unwrap(), "{case}");
}

#[test]
fn every_unanswered_end_leaves_one_line_in_words() {
    for case in [
        "timeout",
        "declined",
        "end_from_ringing_callee",
        "cancelled",
        "caller_disconnected",
        "callee_disconnected",
        "offline",
        "busy",
    ] {
        let b = building();
        let hub = &b.hub;
        let mut master = connect(hub, &b.master);
        let mut p = (case != "offline").then(|| connect(hub, &b.p));
        let (caller, text) = match case {
            "declined" => (&b.master, DECLINED),
            "busy" => (&b.p, NOT_ANSWERED),
            _ => (&b.master, NOT_ANSWERED),
        };
        match case {
            "offline" => {
                // p has no device connected for calls at all.
                hub.audio_frame(master.id, AudioClientFrame::Invite { room: b.mp.clone() });
                assert_eq!(error_code(&mut master), Some("offline"));
            }
            "busy" => {
                // The Master is being rung by q, so p's call cannot ring.
                let mut q = connect(hub, &b.q);
                invite(hub, &mut q, &b.mq).expect("q's call rings");
                let p = p.as_mut().unwrap();
                hub.audio.lock_or_recover().invites.clear();
                hub.audio_frame(p.id, AudioClientFrame::Invite { room: b.mp.clone() });
                assert_eq!(error_code(p), Some("busy"));
                assert!(call_lines(hub, &b.mq).is_empty(), "q's call still rings");
            }
            _ => {
                let id = invite(hub, &mut master, &b.mp).expect("it rings");
                let p = p.as_mut().unwrap();
                match case {
                    "timeout" => expire(hub, &id),
                    "declined" => hub.audio_frame(p.id, AudioClientFrame::Decline { call_id: id }),
                    // Not a refusal: the page closed, signed out, or its
                    // microphone could not open after Accept.
                    "end_from_ringing_callee" => hub.audio_frame(
                        p.id,
                        AudioClientFrame::End {
                            call_id: id,
                            resume: None,
                        },
                    ),
                    "cancelled" => hub.audio_frame(
                        master.id,
                        AudioClientFrame::End {
                            call_id: id,
                            resume: None,
                        },
                    ),
                    "caller_disconnected" => hub.audio_disconnect(master.id),
                    "callee_disconnected" => hub.audio_disconnect(p.id),
                    _ => unreachable!(),
                }
                assert!(hub.audio.lock_or_recover().calls.is_empty(), "{case}");
            }
        }
        assert_one_line(hub, &b.mp, caller, text, case);
    }
}

#[test]
fn answered_calls_and_refused_invites_leave_nothing() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    // Accepted, then hung up before the answer passed (never connected);
    // accepted, then the connection never came up.
    for end in ["ended", "negotiation_timeout"] {
        let id = invite(hub, &mut master, &b.mp).expect("it rings");
        hub.audio_frame(
            p.id,
            AudioClientFrame::Accept {
                call_id: id.clone(),
            },
        );
        if end == "ended" {
            hub.audio_frame(
                master.id,
                AudioClientFrame::End {
                    call_id: id,
                    resume: None,
                },
            );
        } else {
            expire(hub, &id);
        }
        drain(&mut master);
        drain(&mut p);
    }
    // Refused for the caller's own reasons: not a Birebir, a malformed
    // room, too many invites, the caller already in a call.
    for room in ["iye".to_string(), "x".repeat(129)] {
        assert_eq!(invite(hub, &mut master, &room), None);
    }
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    hub.audio_frame(
        p.id,
        AudioClientFrame::Accept {
            call_id: id.clone(),
        },
    );
    let mut q = connect(hub, &b.q);
    hub.audio.lock_or_recover().invites.clear();
    hub.audio_frame(master.id, AudioClientFrame::Invite { room: b.mq.clone() });
    assert_eq!(error_code(&mut master), Some("busy"));
    hub.audio_frame(
        master.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    hub.audio_frame(master.id, AudioClientFrame::Invite { room: b.mq.clone() });
    assert_eq!(error_code(&mut master), Some("rate_limited"));
    // The caller's right to the conversation ended while it rang.
    let id = invite(hub, &mut q, &b.mq).expect("q's call rings");
    hub.revoke_session(&b.q.token).unwrap();
    hub.audio.lock_or_recover().last_socket_sweep = None;
    expire_sweep_only(hub);
    assert!(!hub.audio.lock_or_recover().calls.contains_key(&id));
    // q's call rang master's device; clear that before the next invite.
    drain(&mut master);
    // A closed conversation: refused before anything rang.
    hub.rooms
        .lock_or_recover()
        .get_mut(&b.mp)
        .unwrap()
        .settings
        .archived = true;
    assert_eq!(invite(hub, &mut master, &b.mp), None);
    assert!(
        messages(hub, &b.mp).is_empty(),
        "{:?}",
        messages(hub, &b.mp)
    );
    assert!(
        messages(hub, &b.mq).is_empty(),
        "{:?}",
        messages(hub, &b.mq)
    );
    // Reopened, a call that rings out is the one line.
    hub.rooms
        .lock_or_recover()
        .get_mut(&b.mp)
        .unwrap()
        .settings
        .archived = false;
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    assert_one_line(hub, &b.mp, &b.master, NOT_ANSWERED, "after the refusals");
}

/// A sweep pass with no deadline moved: only eligibility is read again.
fn expire_sweep_only(hub: &Hub) {
    hub.audio.lock_or_recover().last_sweep = None;
    hub.audio_sweep();
}

#[test]
fn a_decline_racing_the_ring_timeout_leaves_one_line() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    const ROUNDS: usize = 24;
    for round in 0..ROUNDS {
        let id = invite(hub, &mut master, &b.mp).expect("it rings");
        drain(&mut p);
        {
            let mut book = hub.audio.lock_or_recover();
            book.calls.get_mut(&id).unwrap().deadline =
                Some(Instant::now() - Duration::from_secs(1));
            book.last_sweep = None;
            // Each round is a call more than a minute after the last.
            book.call_lines.clear();
        }
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                start.wait();
                hub.audio_frame(
                    p.id,
                    AudioClientFrame::Decline {
                        call_id: id.clone(),
                    },
                );
            });
            s.spawn(|| {
                start.wait();
                hub.audio_sweep();
            });
        });
        drain(&mut master);
        drain(&mut p);
        let lines = call_lines(hub, &b.mp);
        assert_eq!(lines.len(), round + 1, "round {round}: {lines:?}");
        let last = &lines[round]["text"];
        assert!(last == DECLINED || last == NOT_ANSWERED, "{last}");
    }
}

#[test]
fn the_line_is_a_record_not_speech() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let _p = connect(hub, &b.p);
    let (mut live, _) = hub.subscribe(&b.mp);
    // Two posts in the window, and the Master posting as a member.
    {
        let mut rooms = hub.rooms.lock_or_recover();
        let room = rooms.get_mut(&b.mp).unwrap();
        room.settings.rate_limit = 2;
        room.settings.rate_window_secs = 600;
    }
    let say = |text: &str| {
        hub.post(
            &b.mp,
            protocol::PostMessage {
                kind: Default::default(),
                sender: b.master.name.clone(),
                sender_type: SenderType::User,
                target: None,
                text: text.into(),
                reply_to: None,
                op_id: None,
                attachments: Vec::new(),
                voice: false,
                more: false,
                meeting: protocol::MeetingClaim::None,
                server: Default::default(),
            },
            false,
            &b.master.id.as_str().into(),
            Some(&b.master.id),
        )
    };
    say("first").expect("first post");
    let spoken_at = hub.rooms.lock_or_recover()[&b.mp].last_msg_ms;
    let read_up_to = hub.messages_after(&b.mp, 0, 10).unwrap()[0].id;
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    // The other person's unread tail: the room's last id moved to the line,
    // which the caller wrote.
    let summary = hub
        .room_summaries_for(|room| room == b.mp)
        .into_iter()
        .next()
        .unwrap();
    let tail: Vec<Value> = hub
        .messages_after(&b.mp, read_up_to, 10)
        .unwrap()
        .into_iter()
        .map(|m| serde_json::to_value(m).unwrap())
        .collect();
    assert_eq!(tail.len(), 1, "{tail:?}");
    assert_eq!(tail[0]["kind"], "call");
    assert_eq!(tail[0]["sender"], b.master.name.as_str());
    assert_eq!(summary.last_id, tail[0]["id"].as_u64().unwrap());
    // Sent live, like any message.
    let mut sent = Vec::new();
    while let Ok(frame) = live.try_recv() {
        if let protocol::ServerFrame::Msg { message } = frame {
            sent.push(serde_json::to_value(message).unwrap());
        }
    }
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1]["kind"], "call");
    // Not the time of the last word, and not a post against the limit: the
    // second post still fits.
    assert_eq!(hub.rooms.lock_or_recover()[&b.mp].last_msg_ms, spoken_at);
    say("second").expect("the call line did not count against the caller");
    assert!(say("third").is_err(), "the limit itself still holds");
    // A caller at the limit still leaves the line: it is never refused.
    hub.audio.lock_or_recover().call_lines.clear();
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    assert_eq!(call_lines(hub, &b.mp).len(), 2);
}

/// One of the callee's devices ends the ring (its tab closed while it rang):
/// every device stops ringing, and nobody declined.
#[test]
fn an_end_from_one_ringing_device_is_not_a_decline() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut phone = connect(hub, &b.p);
    let mut laptop = connect(hub, &b.p);
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    drain(&mut phone);
    drain(&mut laptop);
    hub.audio_frame(
        phone.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    assert!(hub.audio.lock_or_recover().calls.is_empty());
    assert!(drain(&mut laptop)
        .iter()
        .any(|f| matches!(f, AudioServerFrame::Ended { .. })));
    assert_one_line(hub, &b.mp, &b.master, NOT_ANSWERED, "one device ended");
}

/// Back-date every remembered line by `secs`, as if that much time passed.
fn age_lines(hub: &Hub, secs: u64) {
    let mut book = hub.audio.lock_or_recover();
    for at in book.call_lines.values_mut() {
        *at = at.checked_sub(Duration::from_secs(secs)).unwrap_or(*at);
    }
}

/// Redialling someone who is in another call, or away, writes one line a
/// minute in that Birebir, not one per attempt.
#[test]
fn redials_within_a_minute_leave_one_line() {
    // Busy: q rings the Master while p calls the Master again and again.
    let b = building();
    let hub = &b.hub;
    let _master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    let mut q = connect(hub, &b.q);
    invite(hub, &mut q, &b.mq).expect("q's call rings");
    let redial = |p: &mut Socket| {
        hub.audio.lock_or_recover().invites.clear();
        hub.audio_frame(p.id, AudioClientFrame::Invite { room: b.mp.clone() });
        assert_eq!(error_code(p), Some("busy"));
    };
    for _ in 0..3 {
        redial(&mut p);
    }
    assert_one_line(hub, &b.mp, &b.p, NOT_ANSWERED, "three busy redials");
    age_lines(hub, 61);
    redial(&mut p);
    assert_eq!(call_lines(hub, &b.mp).len(), 2, "a redial a minute later");

    // Offline: q has no device for calls; the Master calls three times.
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    for _ in 0..3 {
        hub.audio.lock_or_recover().invites.clear();
        hub.audio_frame(master.id, AudioClientFrame::Invite { room: b.mq.clone() });
        assert_eq!(error_code(&mut master), Some("offline"));
    }
    assert_one_line(hub, &b.mq, &b.master, NOT_ANSWERED, "three offline redials");
    // Another Birebir of the same caller is its own minute.
    let _p = connect(hub, &b.p);
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    assert_one_line(hub, &b.mp, &b.master, NOT_ANSWERED, "another Birebir");
    // The memory is pruned once its minute is over.
    age_lines(hub, 61);
    hub.audio.lock_or_recover().last_sweep = None;
    hub.audio_sweep();
    assert!(hub.audio.lock_or_recover().call_lines.is_empty());
}

/// The line is a note, not a message: nobody reacts to it or replies to it.
#[test]
fn a_call_line_takes_no_reaction_and_no_reply() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let _p = connect(hub, &b.p);
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    let line = call_lines(hub, &b.mp)[0]["id"].as_u64().unwrap();
    assert_eq!(
        hub.set_reaction(&b.mp, line, &b.p.id, &b.p.name, "♥", true)
            .err(),
        Some(crate::hub::ReactionReject::CallLine)
    );
    let reply = |reply_to| {
        hub.post(
            &b.mp,
            protocol::PostMessage {
                kind: Default::default(),
                sender: b.p.name.clone(),
                sender_type: SenderType::User,
                target: None,
                text: "calling back".into(),
                reply_to: Some(reply_to),
                op_id: None,
                attachments: Vec::new(),
                voice: false,
                more: false,
                meeting: protocol::MeetingClaim::None,
                server: Default::default(),
            },
            false,
            &b.p.id.as_str().into(),
            Some(&b.p.id),
        )
    };
    // From the room's tail, and from the store once the tail forgot it.
    assert_eq!(
        reply(line).err(),
        Some(crate::hub::PostReject::ReplyToCallLine)
    );
    hub.rooms
        .lock_or_recover()
        .get_mut(&b.mp)
        .unwrap()
        .history
        .clear();
    assert_eq!(
        reply(line).err(),
        Some(crate::hub::PostReject::ReplyToCallLine)
    );
    assert_eq!(call_lines(hub, &b.mp).len(), 1);
    assert_eq!(messages(hub, &b.mp).len(), 1, "nothing was posted");
}

/// Search finds what people wrote, not the server's call lines.
#[test]
fn search_leaves_call_lines_out() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let _p = connect(hub, &b.p);
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    hub.post(
        &b.mp,
        protocol::PostMessage {
            kind: Default::default(),
            sender: b.p.name.clone(),
            sender_type: SenderType::User,
            target: None,
            text: "about the audio call we missed".into(),
            reply_to: None,
            op_id: None,
            attachments: Vec::new(),
            voice: false,
            more: false,
            meeting: protocol::MeetingClaim::None,
            server: Default::default(),
        },
        false,
        &b.p.id.as_str().into(),
        Some(&b.p.id),
    )
    .expect("posted");
    let (found, _) = hub.search(&b.mp, "audio call", 50).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].text, "about the audio call we missed");
    let hits = hub.search_building("audio call", 50, |_| true).unwrap();
    assert_eq!(hits.len(), 1);
    // The caller's name matches the line's sender too; still left out.
    let (by_name, _) = hub.search(&b.mp, &b.master.name, 50).unwrap();
    assert!(by_name.is_empty(), "{by_name:?}");
}

const SDP: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";

/// Ring, accept, offer and answer: negotiated, not yet connected.
fn answered_call(hub: &Hub, caller: &mut Socket, callee: &mut Socket, room: &str) -> String {
    let id = invite(hub, caller, room).expect("it rings");
    hub.audio_frame(
        callee.id,
        AudioClientFrame::Accept {
            call_id: id.clone(),
        },
    );
    hub.audio_frame(
        caller.id,
        AudioClientFrame::Offer {
            call_id: id.clone(),
            sdp: SDP.into(),
        },
    );
    hub.audio_frame(
        callee.id,
        AudioClientFrame::Answer {
            call_id: id.clone(),
            sdp: SDP.into(),
        },
    );
    drain(caller);
    drain(callee);
    assert!(
        hub.audio.lock_or_recover().calls[&id].answered,
        "the answer passed"
    );
    id
}

/// An answered call whose audio then connected: the caller's device says so.
fn connected_call(hub: &Hub, caller: &mut Socket, callee: &mut Socket, room: &str) -> String {
    let id = answered_call(hub, caller, callee, room);
    hub.audio_frame(
        caller.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    assert!(drain(caller).is_empty(), "connected is not answered");
    assert!(
        hub.audio.lock_or_recover().calls[&id]
            .connected_at
            .is_some(),
        "connected"
    );
    id
}

/// The call has been connected for `secs` already, by the server's clock.
fn talked_for(hub: &Hub, id: &str, secs: u64) {
    let mut book = hub.audio.lock_or_recover();
    let call = book.calls.get_mut(id).unwrap();
    call.connected_at = Some(Instant::now() - Duration::from_secs(secs));
}

/// A call that was connected leaves one line under the caller with its
/// length, however it ended and whoever ended it.
#[test]
fn a_connected_call_leaves_one_line_with_its_length() {
    for (case, secs, text) in [
        ("caller_ended", 192, "Audio call · 3:12"),
        ("callee_ended", 5, "Audio call · 0:05"),
        ("callee_disconnected", 59 * 60 + 59, "Audio call · 59:59"),
        ("caller_disconnected", 3725, "Audio call · 1:02:05"),
    ] {
        let b = building();
        let hub = &b.hub;
        let mut master = connect(hub, &b.master);
        let mut p = connect(hub, &b.p);
        let id = connected_call(hub, &mut master, &mut p, &b.mp);
        talked_for(hub, &id, secs);
        match case {
            "caller_ended" => hub.audio_frame(
                master.id,
                AudioClientFrame::End {
                    call_id: id.clone(),
                    resume: None,
                },
            ),
            "callee_ended" => hub.audio_frame(
                p.id,
                AudioClientFrame::End {
                    call_id: id.clone(),
                    resume: None,
                },
            ),
            "callee_disconnected" => hub.audio_disconnect(p.id),
            "caller_disconnected" => hub.audio_disconnect(master.id),
            _ => unreachable!(),
        }
        // A side whose page went away is waited for (resume.rs); nobody
        // came back, so the call ends with the wait, its line as long as
        // the talk before the side went.
        if case.ends_with("disconnected") {
            hub.audio
                .lock_or_recover()
                .calls
                .get_mut(&id)
                .unwrap()
                .run_out_hold();
            hub.audio.lock_or_recover().last_sweep = None;
            hub.audio_sweep();
        }
        assert!(hub.audio.lock_or_recover().calls.is_empty(), "{case}");
        assert_one_line(hub, &b.mp, &b.master, text, case);
        assert!(protocol::audio::is_talked_call_text(text), "{case}");
    }
}

/// The minute between unanswered lines is about redials; a conversation is
/// always written, and does not hold back the next missed call's line.
#[test]
fn the_minute_between_lines_is_for_unanswered_calls_only() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    // Not answered, then called again at once and connected.
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    expire(hub, &id);
    let id = connected_call(hub, &mut master, &mut p, &b.mp);
    talked_for(hub, &id, 70);
    hub.audio_frame(
        master.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    // Two short calls in a row are two lines.
    let id = connected_call(hub, &mut master, &mut p, &b.mp);
    hub.audio_frame(
        p.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    let texts: Vec<Value> = call_lines(hub, &b.mp)
        .into_iter()
        .map(|m| m["text"].clone())
        .collect();
    assert_eq!(
        texts,
        [NOT_ANSWERED, "Audio call · 1:10", "Audio call · 0:00"],
        "{texts:?}"
    );
    // A conversation does not start the minute: p calls back within it,
    // unanswered, and that line is written.
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    let id = connected_call(hub, &mut p, &mut master, &b.mp);
    hub.audio_frame(
        p.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    let id = invite(hub, &mut p, &b.mp).expect("it rings");
    expire(hub, &id);
    let lines = call_lines(hub, &b.mp);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["text"], "Audio call · 0:00");
    assert_eq!(lines[1]["text"], NOT_ANSWERED);
    assert!(lines.iter().all(|l| l["sender"] == b.p.name.as_str()));
}

/// One side lost the right to the conversation mid-call: the server writes
/// nothing for them, connected or not.
#[test]
fn a_connected_call_that_lost_its_eligibility_leaves_nothing() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    let id = connected_call(hub, &mut master, &mut p, &b.mp);
    talked_for(hub, &id, 30);
    hub.revoke_session(&b.p.token).unwrap();
    hub.audio.lock_or_recover().last_socket_sweep = None;
    expire_sweep_only(hub);
    assert!(!hub.audio.lock_or_recover().calls.contains_key(&id));
    assert!(
        messages(hub, &b.mp).is_empty(),
        "{:?}",
        messages(hub, &b.mp)
    );
}

/// A talked line is the server's record like the others: no reaction, no
/// reply, not found by search, not the time of the last word.
#[test]
fn a_talked_line_is_a_record_not_speech() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    let spoken_at = hub.rooms.lock_or_recover()[&b.mp].last_msg_ms;
    let id = connected_call(hub, &mut master, &mut p, &b.mp);
    hub.audio_frame(
        master.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    let line = call_lines(hub, &b.mp)[0]["id"].as_u64().unwrap();
    assert_eq!(
        hub.set_reaction(&b.mp, line, &b.p.id, &b.p.name, "♥", true)
            .err(),
        Some(crate::hub::ReactionReject::CallLine)
    );
    assert_eq!(hub.rooms.lock_or_recover()[&b.mp].last_msg_ms, spoken_at);
    let (found, _) = hub.search(&b.mp, "audio call", 50).unwrap();
    assert!(found.is_empty(), "{found:?}");
}

/// The answer passed but the audio never connected (no relay, a network that
/// needs one): the call leaves no line of any kind, however it ends.
#[test]
fn an_answered_call_that_never_connected_leaves_nothing() {
    for end in ["caller_ended", "callee_ended", "disconnected"] {
        let b = building();
        let hub = &b.hub;
        let mut master = connect(hub, &b.master);
        let mut p = connect(hub, &b.p);
        let id = answered_call(hub, &mut master, &mut p, &b.mp);
        assert!(
            hub.audio.lock_or_recover().calls[&id]
                .connected_at
                .is_none(),
            "{end}"
        );
        match end {
            "caller_ended" => hub.audio_frame(
                master.id,
                AudioClientFrame::End {
                    call_id: id.clone(),
                    resume: None,
                },
            ),
            "callee_ended" => hub.audio_frame(
                p.id,
                AudioClientFrame::End {
                    call_id: id.clone(),
                    resume: None,
                },
            ),
            _ => hub.audio_disconnect(p.id),
        }
        assert!(hub.audio.lock_or_recover().calls.is_empty(), "{end}");
        assert!(
            messages(hub, &b.mp).is_empty(),
            "{end}: {:?}",
            messages(hub, &b.mp)
        );
    }
}

/// Only the two devices in the call may say it connected, only after the
/// answer passed, and only the first one counts.
#[test]
fn connected_is_taken_once_from_the_call_and_only_after_the_answer() {
    let b = building();
    let hub = &b.hub;
    let mut master = connect(hub, &b.master);
    let mut p = connect(hub, &b.p);
    let mut laptop = connect(hub, &b.p);
    let mut q = connect(hub, &b.q);
    let id = invite(hub, &mut master, &b.mp).expect("it rings");
    drain(&mut laptop);
    hub.audio_frame(
        p.id,
        AudioClientFrame::Accept {
            call_id: id.clone(),
        },
    );
    drain(&mut master);
    drain(&mut p);
    drain(&mut laptop);
    // Before the offer and the answer: not yet.
    hub.audio_frame(
        master.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    assert_eq!(error_code(&mut master), Some("invalid_state"));
    let started = |hub: &Hub| hub.audio.lock_or_recover().calls[&id].connected_at;
    assert!(started(hub).is_none());
    hub.audio_frame(
        master.id,
        AudioClientFrame::Offer {
            call_id: id.clone(),
            sdp: SDP.into(),
        },
    );
    hub.audio_frame(
        p.id,
        AudioClientFrame::Answer {
            call_id: id.clone(),
            sdp: SDP.into(),
        },
    );
    drain(&mut master);
    drain(&mut p);
    // Another device of the person called, which did not take the call, and
    // someone else entirely: refused, nothing starts.
    hub.audio_frame(
        laptop.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    assert_eq!(error_code(&mut laptop), Some("forbidden_call"));
    hub.audio_frame(
        q.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    assert_eq!(error_code(&mut q), Some("forbidden_call"));
    assert!(started(hub).is_none());
    // The first from a side of the call starts it; the other side's, later,
    // does not move it.
    hub.audio_frame(
        p.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    assert!(drain(&mut p).is_empty());
    talked_for(hub, &id, 100);
    let first = started(hub);
    hub.audio_frame(
        master.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    hub.audio_frame(
        p.id,
        AudioClientFrame::Connected {
            call_id: id.clone(),
        },
    );
    assert!(drain(&mut master).is_empty() && drain(&mut p).is_empty());
    assert_eq!(started(hub), first);
    hub.audio_frame(
        master.id,
        AudioClientFrame::End {
            call_id: id,
            resume: None,
        },
    );
    assert_one_line(hub, &b.mp, &b.master, "Audio call · 1:40", "one start");
}
