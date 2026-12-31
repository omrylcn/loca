//! Conformance: `docs/protocol-frames.json` names every WebSocket frame the
//! server can send, with its fields, and every frame a client may send
//! (docs/protocol.md). The Python kit and the web client test their handler
//! tables against the same file.
//!
//! How far this goes:
//! * `ServerFrame` / `ClientFrame` — by exhaustiveness. A new variant does not
//!   compile here until it has a sample below, and the sample's serialized tag
//!   and fields must match the list.
//! * Hand-built frames (`serde_json::json!({"t": …})` in the server) — by a
//!   source scan of `crates/server/src`: the tag, and the keys the object
//!   names. It sees only that idiom: a frame built with a non-literal tag,
//!   `format!`, or another serializer, or given a key after it is built, is
//!   invisible to it. Fields are also checked on the wire, by `wait_for` in
//!   `ws_roundtrip.rs`, for every frame a round trip observes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use protocol::{ChatMode, ClientFrame, MessageReactionEvent, ModState, RoomSettings, ServerFrame};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_763_100_000_000;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn frame_list() -> Value {
    let text = std::fs::read_to_string(repo_root().join("docs/protocol-frames.json"))
        .expect("docs/protocol-frames.json");
    serde_json::from_str(&text).expect("docs/protocol-frames.json is JSON")
}

fn de<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("sample deserializes")
}

fn message() -> Value {
    json!({
        "id": 7, "room": "proto-room", "sender": "proto-ayse", "sender_type": "user",
        "target": "proto-bot", "text": "hello", "kind": "announce", "reply_to": 6,
        "reply_to_sender": "proto-bot", "ts": NOW_MS,
        "attachments": [{"id": "a", "sha256": "a", "name": "n.txt", "mime": "text/plain", "size": 1}],
        "voice": true, "more": true, "meeting": NOW_MS, "summarize": true, "parts": true, "checked_by": "proto-ayse", "checked_edited": true,
        "checked_model": "proto/model", "checked_advised": true
    })
}

/// A named poll, closed, with every optional field filled.
fn poll() -> Value {
    json!({
        "id": 7, "room": "proto-room", "question": "Which day?",
        "options": [{"text": "Monday", "count": 1, "voters": ["proto-ayse"], "added_by": "proto-ayse"},
                    {"text": "Tuesday", "count": 0, "voters": []}],
        "multiple": false, "anonymous": false, "opened_by": "proto-bot", "opened_at": NOW_MS,
        "closes_at": NOW_MS + 1, "closed_at": NOW_MS + 1, "closed_by": "proto-ayse", "voters": 1
    })
}

fn routine() -> Value {
    json!({
        "id": 3, "room": "proto-room", "title": "Weekly report", "owner": "pr_owner",
        "cadence": "weekly", "day": 1, "due_minute": 540, "utc_offset_min": 180,
        "watchers": ["pr_watcher"], "created_by": "proto-ayse", "paused": true,
        "paused_reason": "owner_left", "created_at": NOW_MS, "rev": 4,
        "next_due_at": NOW_MS + 1, "period": routine_period(),
        "history": [routine_period()], "can_finish": true
    })
}

fn routine_period() -> Value {
    json!({
        "key": "2026-W52", "due_at": NOW_MS, "state": "done", "done_by": "pr_owner",
        "done_at": NOW_MS, "note": "sent to everyone"
    })
}

/// A leaderboard with every optional field filled.
fn leaderboard() -> Value {
    json!({
        "id": 2, "room": "proto-room", "title": "Fund returns", "description": "Against the reference set.",
        "metrics": [leaderboard_metric(), {"name": "runtime", "better": "lower"}],
        "takers": "named", "named": ["pr_taker"], "attempt_limit": 3, "open": true,
        "created_by": "proto-ayse", "created_at": NOW_MS, "rev": 5,
        "standings": [{"rank": 1, "best": leaderboard_attempt(), "attempts": 2}],
        "can_take": true, "you": "pr_taker", "attempts": [leaderboard_attempt()]
    })
}

fn leaderboard_metric() -> Value {
    json!({"name": "accuracy", "unit": "%", "better": "higher"})
}

fn leaderboard_attempt() -> Value {
    json!({
        "id": 9, "board": 2, "by": "pr_taker", "name": "proto-bot", "kind": "agent",
        "values": [97.5, 120.0], "note": "cargo test -q", "at": NOW_MS
    })
}

fn settings() -> RoomSettings {
    RoomSettings {
        lead: Some("proto-bot".into()),
        lead_principal: Some("pr_proto".into()),
        extensions: Some(vec!["notes".into()]),
        title: Some("Proto loca".into()),
        description: Some("What this loca is for.".into()),
        seats: Some(5),
        icon: Some("rocket".into()),
        color: Some("sky".into()),
        labels: vec!["backend".into()],
        vault_rev: Some(2),
        mentat: Some("proto-bot".into()),
        mentat_room: true,
        board_since: Some(NOW_MS),
        ..RoomSettings::default()
    }
}

/// One table drives both the exhaustive match and the samples, so a new
/// variant cannot be matched without also being sampled.
macro_rules! server_frames {
    ($($variant:ident => $sample:expr,)*) => {
        fn variant_of(frame: &ServerFrame) -> &'static str {
            match frame {
                $(ServerFrame::$variant { .. } => stringify!($variant),)*
            }
        }
        fn samples() -> Vec<(&'static str, ServerFrame)> {
            vec![$((stringify!($variant), $sample),)*]
        }
    };
}

// Every optional field is populated so its key is serialized.
server_frames! {
    History => ServerFrame::History { messages: vec![de(message())] },
    Memory => ServerFrame::memory("proto-room", None),
    MemoryVersion => ServerFrame::MemoryVersion { room: "proto-room".into(), version: 3 },
    Msg => ServerFrame::Msg { message: de(message()) },
    Reaction => ServerFrame::Reaction {
        reaction: MessageReactionEvent {
            message_id: 7,
            emoji: "+1".into(),
            actors: vec!["proto-bot".into()],
            owner: "proto-ayse".into(),
            reactor: "proto-bot".into(),
            active: true,
            ts: NOW_MS,
        },
    },
    Poll => ServerFrame::Poll { poll: de(poll()) },
    Caretaker => ServerFrame::Caretaker { message: de(message()) },
    Turn => ServerFrame::Turn { messages: vec![de(message())] },
    Members => ServerFrame::Members {
        members: vec![de(json!({"name": "proto-bot", "type": "agent", "role": "lead"}))],
    },
    Renamed => ServerFrame::Renamed { from: "old".into(), to: "new".into() },
    Relabelled => ServerFrame::Relabelled { to: "new".into(), ids: vec![7], reply_ids: vec![8] },
    Control => ServerFrame::Control { cmd: "stop".into() },
    Note => ServerFrame::Note {
        note: de(json!({"id": "00ff00ff00ff00ff", "key": "k", "title": "t", "body": "b", "can_write": [],
            "updated_by": "proto-ayse", "updated_at": NOW_MS, "rev": 1})),
    },
    NoteWarn => ServerFrame::NoteWarn { key: "k".into(), by: "x".into(), can_write: vec![], deleted: true },
    Mode => ServerFrame::Mode { mode: ChatMode::Free },
    Settings => ServerFrame::Settings { settings: settings() },
    Typing => ServerFrame::Typing { name: "proto-ayse".into(), on: true },
    Kicked => ServerFrame::Kicked { name: "proto-bot".into(), banned: false },
    Evicted => ServerFrame::Evicted { name: "proto-bot".into(), identity: "mb:x".into(), session: 2 },
    Mod => ServerFrame::Mod { state: ModState::default() },
    Journal => ServerFrame::Journal {
        entry: de(json!({"id": 1, "room": "proto-room", "by": "proto-bot",
            "by_type": "agent", "text": "done", "at": NOW_MS})),
    },
    Vault => ServerFrame::Vault {
        room: "proto-room".into(), rev: 2, updated_by: "proto-ayse".into(), updated_at: NOW_MS,
    },
    Lesson => ServerFrame::Lesson {
        lesson: de(json!({"id": 1, "room": "proto-room", "text": "run the tests",
            "source": "nogo", "task": 3, "proposed_by": "proto-ayse", "proposed_at": NOW_MS,
            "status": "proposed"})),
    },
    Mentat => ServerFrame::Mentat {
        state: de(json!({"mentat": {"room": "proto-room", "topic": "what proto-bot knows",
            "mentat": "proto-bot",
            "limits": {"session_secs": 600, "questions": 5, "idle_secs": 120, "call_secs": 120,
                "wait_secs": 3600, "close_secs": 120},
            "set_by": "proto-ayse", "set_at": NOW_MS},
            "paused": false, "waiting": []})),
    },
    Task => ServerFrame::Task {
        task: de(json!({"id": 1, "room": "proto-room", "title": "t", "created_by": "proto-ayse",
            "status": "open", "created_at": NOW_MS})),
    },
    Routine => ServerFrame::Routine { routine: de(routine()) },
    RoutineRemoved => ServerFrame::RoutineRemoved { id: 3 },
    Leaderboard => ServerFrame::Leaderboard { leaderboard: de(leaderboard()) },
    LeaderboardRemoved => ServerFrame::LeaderboardRemoved { id: 2 },
    Pin => ServerFrame::Pin { pin: Some(de(loca_pin())) },
    Goal => ServerFrame::Goal {
        goal: de(json!({"id": 1, "room": "proto-room", "outcome": "o", "created_by": "proto-ayse",
            "completion": "manual", "status": "active", "created_at": NOW_MS})),
    },
    Care => ServerFrame::Care {
        signal: de(json!({"id": "c1", "room": "proto-room", "reason": "manual",
            "subject": "s", "attempt": 1, "at": NOW_MS})),
    },
    Attention => ServerFrame::Attention {
        attention: de(json!({"id": "a1", "room": "proto-room", "reason": "manual", "subject": "s",
            "audience": {"kind": "lead"}, "created_by": "proto-ayse", "created_at": NOW_MS,
            "attempt": 1, "status": "open"})),
    },
    Wait => ServerFrame::Wait {
        waiter: "proto-bot".into(),
        wait: Some(de(json!({"room": "proto-room", "waiter": "proto-bot",
            "waiting_for": "proto-ayse", "reason": "r", "since": NOW_MS}))),
    },
    Outbox => ServerFrame::Outbox {
        line: de(json!({"id": 1, "agent": "proto-bot", "approver": "proto-ayse",
            "approver_is_master": false, "since": NOW_MS, "state": "waiting", "reply_to": 9})),
    },
    MeetingNamed => ServerFrame::MeetingNamed {
        room: "proto-room".into(),
        started_at: NOW_MS,
        agent: "pr_bot".into(),
        line: meeting_line(),
        before: vec![meeting_line()],
        parts: true,
    },
    MeetingStageGiven => ServerFrame::MeetingStageGiven {
        room: "proto-room".into(),
        started_at: NOW_MS,
        agent: "pr_bot".into(),
        by: "ayse".into(),
        by_principal: "pr_ayse".into(),
    },
}

/// A transcript line with every optional field filled.
fn meeting_line() -> protocol::audio::MeetingLine {
    de(
        json!({"id": 7, "started_at": NOW_MS, "kind": "said", "principal_id": "pr_ayse",
        "name": "ayse", "from": NOW_MS + 1, "to": NOW_MS + 2, "text": "proto-bot bakar mısın",
        "named": ["proto-bot"], "struck": true}),
    )
}

/// `OutboxLine` and the transcript's types (`MeetingLine`,
/// `MeetingTranscript`) carry exactly the fields `types` lists, the
/// optional ones absent when empty.
#[test]
fn outbox_and_transcript_types_match_the_list() {
    let list = frame_list();
    let types = &list["types"];
    let full_outbox: protocol::OutboxLine = de(json!({"id": 1, "agent": "a", "approver": "b",
        "approver_is_master": true, "since": 1, "state": "sent", "reply_to": 3}));
    let least_outbox: protocol::OutboxLine = de(json!({"id": 1, "agent": "a", "approver": "b",
        "approver_is_master": false, "since": 1, "state": "dropped"}));
    let least_line: protocol::audio::MeetingLine = de(json!({"id": 1, "started_at": 2,
        "kind": "gap", "from": 3, "to": 4, "text": "busy"}));
    let transcript = protocol::audio::MeetingTranscript {
        state: protocol::audio::transcript::TranscriptState::On,
        by: Some("ayse".into()),
        left_out: vec!["pr_can".into()],
        leaving_out: vec!["pr_ece".into()],
        pausing: true,
        transcriber: protocol::audio::transcript::TranscriberState::Busy,
    };
    let least_transcript = protocol::audio::MeetingTranscript {
        by: None,
        leaving_out: Vec::new(),
        pausing: false,
        ..transcript.clone()
    };
    for (name, full, least) in [
        (
            "OutboxLine",
            serde_json::to_value(&full_outbox).unwrap(),
            serde_json::to_value(&least_outbox).unwrap(),
        ),
        (
            "MeetingLine",
            serde_json::to_value(meeting_line()).unwrap(),
            serde_json::to_value(&least_line).unwrap(),
        ),
        (
            "MeetingTranscript",
            serde_json::to_value(&transcript).unwrap(),
            serde_json::to_value(&least_transcript).unwrap(),
        ),
    ] {
        let listed = listed_fields(&types[name]);
        assert_eq!(names(&full), listed, "fields of {name}");
        let optional: BTreeSet<String> = types[name]["optional"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| field.as_str().map(str::to_string))
            .collect();
        let left_out: BTreeSet<String> = listed.difference(&names(&least)).cloned().collect();
        assert_eq!(left_out, optional, "fields of {name} that may be absent");
    }
    assert_eq!(
        list["server_frames"]["outbox"]["fields"]["line"], "OutboxLine",
        "the outbox frame names its type"
    );
}

/// `Poll` and `PollOption` carry exactly the fields `types` lists, the
/// optional ones absent when empty: an anonymous, open poll names nobody.
#[test]
fn poll_types_match_the_list() {
    let list = frame_list();
    let types = &list["types"];
    let full: protocol::Poll = de(poll());
    let least: protocol::Poll = de(json!({
        "id": 7, "room": "proto-room", "question": "Which day?",
        "options": [{"text": "Monday", "count": 1}, {"text": "Tuesday", "count": 0}],
        "multiple": true, "anonymous": true, "opened_by": "proto-bot", "opened_at": NOW_MS,
        "voters": 1
    }));
    let full = serde_json::to_value(&full).unwrap();
    let least = serde_json::to_value(&least).unwrap();
    for (name, full, least) in [
        ("Poll", full.clone(), least.clone()),
        (
            "PollOption",
            full["options"][0].clone(),
            least["options"][0].clone(),
        ),
    ] {
        let listed = listed_fields(&types[name]);
        assert_eq!(names(&full), listed, "fields of {name}");
        let optional: BTreeSet<String> = types[name]["optional"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| field.as_str().map(str::to_string))
            .collect();
        let left_out: BTreeSet<String> = listed.difference(&names(&least)).cloned().collect();
        assert_eq!(left_out, optional, "fields of {name} that may be absent");
    }
    assert_eq!(list["server_frames"]["poll"]["fields"]["poll"], "Poll");
    assert_eq!(
        list["types"]["Message"]["fields"]["kind"], "say | announce | call | poll",
        "a poll is a message of its own kind"
    );
}

/// `T` carries exactly the fields `types` lists for `name`, and leaves out
/// exactly the optional ones.
fn check_type<T>(name: &str, full: Value)
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let listed = &frame_list()["types"][name];
    let optional: BTreeSet<String> = listed["optional"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| field.as_str().map(str::to_string))
        .collect();
    let mut least = full.clone();
    for field in &optional {
        least.as_object_mut().unwrap().remove(field);
    }
    let full = serde_json::to_value(de::<T>(full)).unwrap();
    let least = serde_json::to_value(de::<T>(least)).unwrap();
    let fields = listed_fields(listed);
    assert_eq!(names(&full), fields, "fields of {name}");
    let left_out: BTreeSet<String> = fields.difference(&names(&least)).cloned().collect();
    assert_eq!(left_out, optional, "fields of {name} that may be absent");
}

/// `Routine` and its periods carry exactly the fields `types` lists, and
/// leave out exactly the optional ones.
#[test]
fn routine_types_match_the_list() {
    check_type::<protocol::Routine>("Routine", routine());
    check_type::<protocol::RoutinePeriod>("RoutinePeriod", routine_period());
    assert_eq!(
        frame_list()["server_frames"]["routine"]["fields"]["routine"],
        "Routine"
    );
}

/// `Leaderboard`, its metrics, standings and attempts carry exactly the
/// fields `types` lists, and leave out exactly the optional ones.
#[test]
fn leaderboard_types_match_the_list() {
    check_type::<protocol::Leaderboard>("Leaderboard", leaderboard());
    check_type::<protocol::LeaderboardMetric>("LeaderboardMetric", leaderboard_metric());
    check_type::<protocol::LeaderboardAttempt>("LeaderboardAttempt", leaderboard_attempt());
    check_type::<protocol::LeaderboardStanding>(
        "LeaderboardStanding",
        leaderboard()["standings"][0].clone(),
    );
    assert_eq!(
        frame_list()["server_frames"]["leaderboard"]["fields"]["leaderboard"],
        "Leaderboard"
    );
}

/// A loca's pin: the message it names, who pinned it and when.
fn loca_pin() -> Value {
    json!({"message": message(), "by": "proto-ayse", "at": NOW_MS})
}

/// `LocaPin` carries exactly the fields `types` lists; the frame carries one
/// or `null`.
#[test]
fn loca_pin_types_match_the_list() {
    check_type::<protocol::LocaPin>("LocaPin", loca_pin());
    assert_eq!(
        frame_list()["server_frames"]["pin"]["fields"]["pin"],
        "LocaPin | null"
    );
    let unpinned = serde_json::to_value(ServerFrame::Pin { pin: None }).unwrap();
    assert_eq!(unpinned, json!({"t": "pin", "pin": null}));
}

fn names(object: &Value) -> BTreeSet<String> {
    object
        .as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn listed_fields(entry: &Value) -> BTreeSet<String> {
    names(&entry["fields"])
}

#[test]
fn every_server_frame_variant_is_listed_with_its_fields() {
    let list = frame_list();
    let frames = &list["server_frames"];
    let mut sampled = BTreeSet::new();
    for (declared, frame) in samples() {
        assert_eq!(
            variant_of(&frame),
            declared,
            "sample for {declared} builds another variant"
        );
        let wire = serde_json::to_value(&frame).unwrap();
        let tag = wire["t"].as_str().expect("tagged by t").to_string();
        let entry = &frames[&tag];
        assert!(
            entry.is_object(),
            "ServerFrame::{declared} serializes as t={tag:?}, which docs/protocol-frames.json does not list"
        );
        assert_eq!(
            entry["source"],
            format!("ServerFrame::{declared}"),
            "t={tag}"
        );
        let mut keys = names(&wire);
        keys.remove("t");
        assert_eq!(keys, listed_fields(entry), "fields of t={tag}");
        sampled.insert(format!("ServerFrame::{declared}"));
    }
    let listed: BTreeSet<String> = frames
        .as_object()
        .unwrap()
        .values()
        .filter_map(|entry| entry["source"].as_str())
        .filter(|source| source.starts_with("ServerFrame::"))
        .map(str::to_string)
        .collect();
    assert_eq!(listed, sampled, "listed ServerFrame variants vs the enum");
}

/// One hand-built frame: its tag, the keys its `json!` object names at the
/// top level, and where it is built.
struct HandBuilt {
    tag: String,
    keys: BTreeSet<String>,
    place: String,
}

/// Every `json!({"t": "<literal>", …})` in the non-comment lines of server
/// source files that are not test modules, with the keys of that object.
/// `"t"` is the object's first key, as every frame writes it.
fn hand_built_frames() -> Vec<HandBuilt> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "tests") {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && path.file_name().is_some_and(|name| name != "tests.rs")
            {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&repo_root().join("crates/server/src"), &mut files);
    let mut frames = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file)
            .unwrap()
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut from = 0;
        while let Some(found) = source[from..].find("\"t\"") {
            let at = from + found;
            from = at + 3;
            let Some(tag) = source[from..]
                .trim_start()
                .strip_prefix(':')
                .and_then(|after| after.trim_start().strip_prefix('"'))
                .and_then(|value| value.split('"').next())
            else {
                continue;
            };
            let place = format!(
                "{}: t={tag}",
                file.strip_prefix(repo_root()).unwrap_or(&file).display()
            );
            let open = source[..at].trim_end();
            assert!(
                open.ends_with('{'),
                "{place}: a hand-built frame names \"t\" first"
            );
            frames.push(HandBuilt {
                tag: tag.to_string(),
                keys: top_level_keys(&source[open.len() - 1..]),
                place,
            });
        }
    }
    frames
}

/// The keys of the object `text` starts with (at its `{`): each string at
/// depth one that a `:` follows, `"t"` left out. A string is skipped whole,
/// so a bracket inside one does not count.
fn top_level_keys(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut keys = BTreeSet::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            b'"' => {
                let start = i + 1;
                i = start;
                while bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                let rest = text[i + 1..].trim_start();
                if depth == 1 && rest.starts_with(':') && !rest.starts_with("::") {
                    keys.insert(text[start..i].to_string());
                }
            }
            _ => {}
        }
        i += 1;
    }
    keys.remove("t");
    keys
}

fn hand_built_frame_tags() -> BTreeSet<String> {
    hand_built_frames()
        .into_iter()
        .map(|frame| frame.tag)
        .collect()
}

/// Every hand-built frame is listed, and names exactly the listed fields;
/// one listed `optional` may be left out.
#[test]
fn every_hand_built_server_frame_is_listed_with_its_fields() {
    let list = frame_list();
    let frames = &list["server_frames"];
    let listed: BTreeSet<String> = frames
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, entry)| entry["source"] == "json")
        .map(|(tag, _)| tag.clone())
        .collect();
    assert_eq!(
        hand_built_frame_tags(),
        listed,
        "json!({{\"t\": …}}) frames in crates/server/src vs docs/protocol-frames.json"
    );
    for frame in hand_built_frames() {
        let entry = &frames[&frame.tag];
        let fields = listed_fields(entry);
        let optional: BTreeSet<String> = entry["optional"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect();
        let required: BTreeSet<String> = fields.difference(&optional).cloned().collect();
        assert!(
            frame.keys.is_subset(&fields) && required.is_subset(&frame.keys),
            "{} names {:?}; docs/protocol-frames.json lists {:?}, optional {:?}",
            frame.place,
            frame.keys,
            fields,
            optional
        );
    }
}

/// The wire names of every field of a struct: the pattern has no `..`, so a
/// new field does not compile here until it is named, and a sample that
/// leaves it out then fails (`core_types_match_the_list`).
macro_rules! every_field {
    ($value:expr, $type:ident { $($field:ident $(as $wire:literal)?),* $(,)? }) => {{
        let protocol::$type { $($field: _),* } = $value;
        BTreeSet::from([$(every_field!(@name $field $($wire)?).to_string()),*])
    }};
    (@name $field:ident) => { stringify!($field) };
    (@name $field:ident $wire:literal) => { $wire };
}

fn message_fields(message: &protocol::Message) -> BTreeSet<String> {
    let mut fields = every_field!(
        message,
        Message {
            id,
            room,
            sender,
            sender_type,
            target,
            text,
            kind,
            reply_to,
            reply_to_sender,
            ts,
            attachments,
            sender_principal,
            voice,
            more,
            meeting,
            summarize,
            parts,
            checked,
        }
    );
    // The Outbox marks are sent flat, each a field of the message.
    fields.remove("checked");
    fields.extend(protocol::CheckedMarks::FIELDS.iter().map(|f| f.to_string()));
    fields
}

fn member_fields(member: &protocol::Member) -> BTreeSet<String> {
    let mut fields = every_field!(member, Member {
        name, kind as "type", role, principal_id, card, kit_version, runtime_stale,
    });
    // The card is sent flat, each of its fields beside `name`.
    fields.remove("card");
    fields.extend(protocol::ProfileCard::FIELDS.iter().map(|f| f.to_string()));
    fields
}

fn settings_fields(settings: &RoomSettings) -> BTreeSet<String> {
    every_field!(
        settings,
        RoomSettings {
            lead,
            lead_principal,
            mentat,
            mentat_room,
            rate_limit,
            rate_window_secs,
            live,
            archived,
            live_timeout_secs,
            live_people_idle_secs,
            operators,
            turn_max_messages,
            turn_idle_ms,
            turn_max_wait_ms,
            care_wait_secs,
            care_cooldown_secs,
            care_max_attempts,
            care_context_messages,
            care_recipient,
            care_goal_secs,
            care_task_secs,
            care_silence_secs,
            extensions,
            title,
            description,
            seats,
            icon,
            color,
            labels,
            vault_rev,
            board_since,
        }
    )
}

#[test]
fn core_types_match_the_list() {
    let list = frame_list();
    let types = &list["types"];
    // The recorded writer is never read from the wire (a client cannot
    // claim it): set it as the server does, then serialise.
    let mut written = de::<protocol::Message>(message());
    assert_eq!(
        written.sender_principal, None,
        "sender_principal is never deserialised"
    );
    let claimed: protocol::Message = de(json!({
        "id": 8, "room": "proto-room", "sender": "proto-ayse", "sender_type": "user",
        "text": "claimed", "ts": NOW_MS, "sender_principal": "pr_claimed"
    }));
    assert_eq!(
        claimed.sender_principal, None,
        "a client cannot claim a writer"
    );
    written.sender_principal = Some("pr_proto".into());
    let member = de::<protocol::Member>(
        json!({"name": "proto-bot", "type": "agent", "role": "lead", "full_name": "Proto Bot", "about": "Keeps the protocol list true.", "icon": "leaf", "avatar_color": "orange", "avatar_shape": "hexagon", "picture": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "principal_id": "pr_proto", "kit_version": "0.15.0", "runtime_stale": true}),
    );
    let settings = settings();
    for (name, full, every, least) in [
        (
            "Message",
            serde_json::to_value(&written).unwrap(),
            message_fields(&written),
            serde_json::to_value(&claimed).unwrap(),
        ),
        (
            "Member",
            serde_json::to_value(&member).unwrap(),
            member_fields(&member),
            serde_json::to_value(de::<protocol::Member>(
                json!({"name": "proto-bot", "type": "agent"}),
            ))
            .unwrap(),
        ),
        (
            "RoomSettings",
            serde_json::to_value(&settings).unwrap(),
            settings_fields(&settings),
            serde_json::to_value(RoomSettings::default()).unwrap(),
        ),
    ] {
        let sent = names(&full);
        // A field serde leaves out of this sample (false, empty, none) would
        // be compared with nothing: the sample fills in every one.
        assert_eq!(
            sent, every,
            "the {name} sample leaves a field of the struct out"
        );
        let listed = listed_fields(&types[name]);
        assert_eq!(sent, listed, "fields of {name}");
        let left_out: BTreeSet<String> = listed.difference(&names(&least)).cloned().collect();
        let optional: BTreeSet<String> = types[name]["optional"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| field.as_str().map(str::to_string))
            .collect();
        assert_eq!(left_out, optional, "fields of {name} that may be absent");
    }
}

macro_rules! client_frames {
    ($($variant:ident => $sample:expr,)*) => {
        fn client_variant_of(frame: &ClientFrame) -> &'static str {
            match frame {
                $(ClientFrame::$variant { .. } => stringify!($variant),)*
            }
        }
        fn client_samples() -> Vec<(&'static str, Value)> {
            vec![$((stringify!($variant), $sample),)*]
        }
    };
}

client_frames! {
    Send => json!({"t": "send", "text": "hi", "target": "proto-bot", "reply_to": 1, "op_id": "op-1"}),
    Control => json!({"t": "control", "cmd": "stop"}),
    Typing => json!({"t": "typing", "on": true}),
}

#[test]
fn every_client_frame_variant_is_listed_with_its_fields() {
    let list = frame_list();
    let frames = &list["client_frames"];
    let mut sampled = BTreeSet::new();
    for (declared, sample) in client_samples() {
        let frame: ClientFrame = de(sample.clone());
        assert_eq!(client_variant_of(&frame), declared);
        // No `..`: a new field on a client frame must be added here, and every
        // listed field must reach the struct (serde ignores unknown keys, so a
        // misspelt one would arrive as None).
        let populated = match frame {
            ClientFrame::Send {
                target,
                text,
                reply_to,
                op_id,
            } => target.is_some() && !text.is_empty() && reply_to.is_some() && op_id.is_some(),
            ClientFrame::Control { cmd } => !cmd.is_empty(),
            ClientFrame::Typing { on } => on,
        };
        assert!(
            populated,
            "every sampled field of {declared} must reach the struct"
        );
        let tag = sample["t"].as_str().unwrap();
        let entry = &frames[tag];
        assert_eq!(
            entry["source"],
            format!("ClientFrame::{declared}"),
            "t={tag}"
        );
        let mut keys = names(&sample);
        keys.remove("t");
        assert_eq!(keys, listed_fields(entry), "fields of client t={tag}");
        sampled.insert(tag.to_string());
    }
    assert_eq!(names(frames), sampled, "listed client frames vs the enum");
}

/// A frame a client already handles but the server does not send yet is
/// listed under `not_sent_yet`. The day the server emits it, this fails: move
/// it to `server_frames`, where the tests above then hold it.
#[test]
fn not_sent_yet_frames_are_not_emitted() {
    let list = frame_list();
    let pending: BTreeSet<String> = names(&list["not_sent_yet"])
        .into_iter()
        .filter(|tag| !tag.starts_with('$'))
        .collect();
    let mut emitted = hand_built_frame_tags();
    for (_, frame) in samples() {
        let wire = serde_json::to_value(&frame).unwrap();
        emitted.insert(wire["t"].as_str().unwrap().to_string());
    }
    let server = names(&list["server_frames"]);
    for tag in &pending {
        assert!(
            !emitted.contains(tag),
            "the server now emits t={tag}: move it from not_sent_yet to server_frames"
        );
        assert!(!server.contains(tag), "t={tag} is listed twice");
    }
}

// ---- The call channel (GET /audio/ws) --------------------------------------
// Its frames are listed apart (audio_server_frames, audio_client_frames):
// they never travel on a loca's or the Lobby's socket.

fn audio_server_samples() -> Vec<(&'static str, protocol::audio::AudioServerFrame)> {
    use protocol::audio::{AudioIceServer, AudioPeer, AudioServerFrame as F, IceCandidate};
    let peer = |name: &str| AudioPeer {
        principal_id: format!("pr_{name}"),
        name: name.into(),
    };
    let relay = || {
        vec![AudioIceServer {
            urls: vec!["turn:turn.example.com:3478".into()],
            username: Some("1700000000:pr_ayse".into()),
            credential: Some("c2lnbmVk".into()),
        }]
    };
    let id = || "ac_0123".to_string();
    vec![
        (
            "Ready",
            F::Ready {
                principal_id: "pr_ayse".into(),
                ice_servers: Vec::new(),
                connectivity: "relay",
                ring_timeout_ms: 45_000,
                negotiation_timeout_ms: 30_000,
                rejoin_ms: 20_000,
                features: vec!["meeting", "meeting_screen"],
            },
        ),
        (
            "Ringing",
            F::Ringing {
                call_id: id(),
                room: "bb-proto".into(),
                caller: peer("ayse"),
                callee: peer("can"),
                incoming: true,
            },
        ),
        (
            "Accepted",
            F::Accepted {
                call_id: id(),
                room: "bb-proto".into(),
                initiator: true,
                ice_servers: relay(),
                resume: "0123abcd".into(),
                rejoined: Some(protocol::audio::Rejoined {
                    elapsed_ms: 61_000,
                    muted: false,
                    peer_muted: true,
                }),
            },
        ),
        (
            "Offer",
            F::Offer {
                call_id: id(),
                sdp: "v=0".into(),
            },
        ),
        (
            "Answer",
            F::Answer {
                call_id: id(),
                sdp: "v=0".into(),
            },
        ),
        (
            "Ice",
            F::Ice {
                call_id: id(),
                candidate: Some(IceCandidate {
                    candidate: "candidate:1".into(),
                    sdp_mid: Some("0".into()),
                    sdp_m_line_index: Some(0),
                    username_fragment: Some("frag".into()),
                }),
            },
        ),
        (
            "PeerMuted",
            F::PeerMuted {
                call_id: id(),
                muted: true,
            },
        ),
        (
            "PeerScreen",
            F::PeerScreen {
                call_id: id(),
                on: true,
            },
        ),
        (
            "Away",
            F::Away {
                call_id: id(),
                rejoin_ms: 20_000,
            },
        ),
        (
            "Ended",
            F::Ended {
                call_id: id(),
                reason: "ended",
            },
        ),
        ("Error", F::error("busy", Some(id()))),
    ]
}

/// Every code the Birebir `error` frame can carry is listed with it, each
/// with its own sentence (contract item 17 added `in_meeting`).
#[test]
fn every_birebir_error_code_is_listed() {
    let list = frame_list();
    let listed: BTreeSet<String> = list["audio_server_frames"]["error"]["codes"]
        .as_array()
        .expect("error lists its codes")
        .iter()
        .map(|code| code.as_str().unwrap().to_string())
        .collect();
    let known: BTreeSet<String> = protocol::audio::AUDIO_ERROR_CODES
        .iter()
        .map(|code| code.to_string())
        .collect();
    assert_eq!(listed, known);
    assert!(known.contains("in_meeting"));
    let fallback = protocol::audio::AudioServerFrame::error("no such code", None);
    for code in protocol::audio::AUDIO_ERROR_CODES {
        let frame = protocol::audio::AudioServerFrame::error(code, None);
        assert_ne!(
            serde_json::to_value(&frame).unwrap()["message"],
            serde_json::to_value(&fallback).unwrap()["message"],
            "{code} has its own sentence"
        );
    }
}

#[test]
fn every_audio_server_frame_is_listed_with_its_fields() {
    let list = frame_list();
    let frames = &list["audio_server_frames"];
    let types = &list["types"];
    let mut sampled = BTreeSet::new();
    for (declared, frame) in audio_server_samples() {
        let wire = serde_json::to_value(&frame).unwrap();
        let tag = wire["t"].as_str().expect("tagged by t").to_string();
        let entry = &frames[&tag];
        assert!(
            entry.is_object(),
            "AudioServerFrame::{declared} serializes as t={tag:?}, which docs/protocol-frames.json does not list"
        );
        assert_eq!(entry["socket"], "audio", "t={tag}");
        assert_eq!(
            entry["source"],
            format!("AudioServerFrame::{declared}"),
            "t={tag}"
        );
        let mut keys = names(&wire);
        keys.remove("t");
        assert_eq!(keys, listed_fields(entry), "fields of audio t={tag}");
        match tag.as_str() {
            "ringing" => assert_eq!(
                names(&wire["caller"]),
                listed_fields(&types["Peer"]),
                "fields of Peer"
            ),
            "accepted" => {
                assert_eq!(
                    names(&wire["ice_servers"][0]),
                    listed_fields(&types["IceServer"]),
                    "fields of IceServer"
                );
                assert_eq!(
                    names(&wire["rejoined"]),
                    listed_fields(&types["Rejoined"]),
                    "fields of Rejoined"
                );
            }
            "ice" => assert_eq!(
                names(&wire["candidate"]),
                listed_fields(&types["IceCandidate"]),
                "fields of IceCandidate"
            ),
            _ => {}
        }
        sampled.insert(tag);
    }
    let mut listed = names(frames);
    listed.remove("$comment");
    assert_eq!(listed, sampled, "listed audio server frames vs the enum");
    assert!(
        list["sockets"]["audio"].is_string(),
        "the audio socket is named under sockets"
    );
}

#[test]
fn every_audio_client_frame_is_listed_with_its_fields() {
    use protocol::audio::AudioClientFrame as F;
    let list = frame_list();
    let frames = &list["audio_client_frames"];
    let candidate = json!({"candidate": "candidate:1", "sdpMid": "0", "sdpMLineIndex": 0, "usernameFragment": "frag"});
    let samples = [
        json!({"t": "invite", "room": "bb-proto"}),
        json!({"t": "accept", "call_id": "ac_0123"}),
        json!({"t": "decline", "call_id": "ac_0123"}),
        json!({"t": "end", "call_id": "ac_0123", "resume": "0123abcd"}),
        json!({"t": "offer", "call_id": "ac_0123", "sdp": "v=0"}),
        json!({"t": "answer", "call_id": "ac_0123", "sdp": "v=0"}),
        json!({"t": "ice", "call_id": "ac_0123", "candidate": candidate}),
        json!({"t": "connected", "call_id": "ac_0123"}),
        json!({"t": "mute", "call_id": "ac_0123", "muted": true}),
        json!({"t": "screen", "call_id": "ac_0123", "on": true}),
        json!({"t": "rejoin", "call_id": "ac_0123", "resume": "0123abcd"}),
    ];
    let mut sampled = BTreeSet::new();
    for sample in samples {
        let tag = sample["t"].as_str().unwrap().to_string();
        // No `..`: a new field on a frame must be added here and to the list.
        let (declared, populated) = match de::<F>(sample.clone()) {
            F::Invite { room } => ("Invite", !room.is_empty()),
            F::Accept { call_id } => ("Accept", !call_id.is_empty()),
            F::Decline { call_id } => ("Decline", !call_id.is_empty()),
            F::End { call_id, resume } => ("End", !call_id.is_empty() && resume.is_some()),
            F::Offer { call_id, sdp } => ("Offer", !call_id.is_empty() && !sdp.is_empty()),
            F::Answer { call_id, sdp } => ("Answer", !call_id.is_empty() && !sdp.is_empty()),
            F::Connected { call_id } => ("Connected", !call_id.is_empty()),
            F::Mute { call_id, muted } => ("Mute", !call_id.is_empty() && muted),
            F::Screen { call_id, on } => ("Screen", !call_id.is_empty() && on),
            F::Rejoin { call_id, resume } => ("Rejoin", !call_id.is_empty() && !resume.is_empty()),
            F::Ice { call_id, candidate } => (
                "Ice",
                !call_id.is_empty()
                    && candidate.is_some_and(|c| {
                        c.sdp_mid.is_some()
                            && c.sdp_m_line_index.is_some()
                            && c.username_fragment.is_some()
                    }),
            ),
            F::MeetingJoin { .. }
            | F::MeetingAnswer { .. }
            | F::MeetingMute { .. }
            | F::MeetingLeave { .. }
            | F::MeetingEnd { .. }
            | F::MeetingResync { .. }
            | F::MeetingHand { .. }
            | F::MeetingHandLower { .. }
            | F::MeetingMutePerson { .. }
            | F::MeetingMuteAll { .. }
            | F::MeetingScreen { .. }
            | F::MeetingScreenStop { .. }
            | F::MeetingEvict { .. }
            | F::MeetingAgent { .. }
            | F::MeetingStageGive { .. }
            | F::MeetingStageTake { .. }
            | F::MeetingVoiceHeard { .. }
            | F::MeetingVoiceTalk { .. }
            | F::MeetingVoiceStop { .. }
            | F::MeetingVoiceWord { .. }
            | F::MeetingTranscript { .. }
            | F::MeetingLeaveOut { .. }
            | F::MeetingCallable { .. }
            | F::MeetingCall { .. }
            | F::MeetingCallCancel { .. }
            | F::MeetingCallAccept { .. }
            | F::MeetingCallDecline { .. } => {
                unreachable!("a Meeting frame among the Birebir samples")
            }
        };
        assert!(
            populated,
            "every sampled field of {declared} must reach the struct"
        );
        let entry = &frames[&tag];
        assert_eq!(entry["socket"], "audio", "t={tag}");
        assert_eq!(
            entry["source"],
            format!("AudioClientFrame::{declared}"),
            "t={tag}"
        );
        let mut keys = names(&sample);
        keys.remove("t");
        assert_eq!(keys, listed_fields(entry), "fields of audio client t={tag}");
        sampled.insert(tag);
    }
    assert_eq!(
        names(frames),
        sampled,
        "listed audio client frames vs the enum"
    );
    // The channel refuses what it does not know, field by field.
    assert!(serde_json::from_value::<F>(json!({"t": "invite", "room": "bb", "extra": 1})).is_err());
}

/// The texts of a `call` line, listed once for the server and the web client.
#[test]
fn call_line_texts_match_the_list() {
    use protocol::audio::{
        is_talked_call_text, talked_call_text, DECLINED_CALL_TEXT, UNANSWERED_CALL_TEXT,
    };
    let list = frame_list();
    let texts = &list["call_line_texts"];
    let talked = texts["talked"].as_object().expect("talked");
    assert!(!talked.is_empty());
    for (seconds, text) in talked {
        let text = text.as_str().unwrap();
        assert_eq!(talked_call_text(seconds.parse().unwrap()), text);
        assert!(is_talked_call_text(text), "{text}");
    }
    let not_talked: Vec<&str> = texts["not_talked"]
        .as_array()
        .expect("not_talked")
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    for text in &not_talked {
        assert!(!is_talked_call_text(text), "{text}");
    }
    assert!(not_talked.contains(&UNANSWERED_CALL_TEXT) && not_talked.contains(&DECLINED_CALL_TEXT));
    assert_eq!(texts["missed"], UNANSWERED_CALL_TEXT);
}

// ---- Meetings on the call channel -----------------------------------------
// Listed apart (meeting_server_frames, meeting_client_frames): web/assets/
// meeting.js handles them, audiocall.js the Birebir frames.

/// Which list a server frame of the audio channel belongs to. Exhaustive: a
/// new variant does not compile here until it is placed.
fn audio_server_section(frame: &protocol::audio::AudioServerFrame) -> &'static str {
    use protocol::audio::AudioServerFrame as F;
    match frame {
        F::Ready { .. }
        | F::Ringing { .. }
        | F::Accepted { .. }
        | F::Away { .. }
        | F::Offer { .. }
        | F::Answer { .. }
        | F::Ice { .. }
        | F::PeerMuted { .. }
        | F::PeerScreen { .. }
        | F::Ended { .. }
        | F::Error { .. } => "audio_server_frames",
        F::Meetings { .. }
        | F::MeetingRoster { .. }
        | F::MeetingJoined { .. }
        | F::MeetingOffer { .. }
        | F::MeetingReset { .. }
        | F::MeetingMutedBy { .. }
        | F::MeetingScreenStopped { .. }
        | F::MeetingScreenPaused { .. }
        | F::MeetingLeft { .. }
        | F::MeetingAvailable { .. }
        | F::MeetingText { .. }
        | F::MeetingStage { .. }
        | F::MeetingVoice { .. }
        | F::MeetingCallable { .. }
        | F::MeetingCallState { .. }
        | F::MeetingRing { .. }
        | F::MeetingRingEnded { .. }
        | F::MeetingCallAccepted { .. }
        | F::MeetingError { .. } => "meeting_server_frames",
    }
}

fn voice_answer(text: Option<String>) -> protocol::audio::VoiceAnswer {
    protocol::audio::VoiceAnswer {
        agent: "pr_bot".into(),
        name: "proto-bot".into(),
        message: 7,
        limit_ms: text.is_some().then_some(15_000),
        text,
    }
}

fn meeting_server_samples() -> Vec<(&'static str, protocol::audio::AudioServerFrame)> {
    use protocol::audio::{
        AudioPeer, AudioServerFrame as F, MeetingAgent, MeetingCallee, MeetingPerson,
        MeetingSeatState, MeetingSummary,
    };
    let room = || "proto-room".to_string();
    vec![
        (
            "Meetings",
            F::Meetings {
                rooms: vec![MeetingSummary {
                    room: room(),
                    count: 3,
                    started_at: NOW_MS,
                    full: false,
                    agents: 1,
                    transcript: true,
                    calls: true,
                }],
            },
        ),
        (
            "MeetingRoster",
            F::MeetingRoster {
                room: room(),
                rev: 4,
                started_at: NOW_MS,
                started_by_rank: 2,
                people: vec![MeetingPerson {
                    rank: 2,
                    principal_id: "pr_ayse".into(),
                    name: "ayse".into(),
                    seat: 1,
                    state: MeetingSeatState::Connected,
                    muted: true,
                    muted_by: Some("can".into()),
                    hand_at: Some(NOW_MS),
                }],
                agents: vec![MeetingAgent {
                    principal_id: "pr_bot".into(),
                    name: "proto-bot".into(),
                    added_by: "ayse".into(),
                }],
                transcript: protocol::audio::MeetingTranscript {
                    state: protocol::audio::transcript::TranscriptState::On,
                    by: Some("ayse".into()),
                    left_out: vec!["pr_can".into()],
                    leaving_out: vec!["pr_ece".into()],
                    pausing: true,
                    transcriber: protocol::audio::transcript::TranscriberState::Up,
                },
                screen: Some("pr_ayse".into()),
            },
        ),
        (
            "MeetingText",
            F::MeetingText {
                room: room(),
                started_at: NOW_MS,
                lines: vec![meeting_line()],
            },
        ),
        (
            "MeetingStage",
            F::MeetingStage {
                room: room(),
                agent: Some("pr_bot".into()),
                name: Some("proto-bot".into()),
                by: Some("ayse".into()),
                view: Some(protocol::audio::MeetingView {
                    kind: protocol::audio::MeetingViewKind::Diff,
                    title: "Fix".into(),
                    body: "+one".into(),
                }),
            },
        ),
        (
            "MeetingVoice",
            F::MeetingVoice {
                room: room(),
                speaking: Some(voice_answer(Some("Green.".into()))),
                waiting: vec![voice_answer(None)],
                working: vec![voice_answer(None)],
                hands: vec![protocol::audio::VoiceHand {
                    agent: "pr_bot".into(),
                    name: "proto-bot".into(),
                    message: 5,
                    topic: "Green.".into(),
                }],
                ended: Some(protocol::audio::VoiceEnd {
                    agent: "pr_bot".into(),
                    name: "proto-bot".into(),
                    message: 6,
                    why: "stopped",
                    by: Some("ayse".into()),
                }),
            },
        ),
        (
            "MeetingJoined",
            F::MeetingJoined {
                room: room(),
                conn: "c-1".into(),
                seat: 1,
                key: "0123abcd".into(),
            },
        ),
        (
            "MeetingOffer",
            F::MeetingOffer {
                room: room(),
                n: 1,
                sdp: "v=0".into(),
            },
        ),
        ("MeetingReset", F::MeetingReset { room: room() }),
        (
            "MeetingScreenStopped",
            F::MeetingScreenStopped {
                room: room(),
                by: "can".into(),
            },
        ),
        (
            "MeetingScreenPaused",
            F::MeetingScreenPaused {
                room: room(),
                paused: true,
            },
        ),
        (
            "MeetingMutedBy",
            F::MeetingMutedBy {
                room: room(),
                by: "can".into(),
            },
        ),
        (
            "MeetingLeft",
            F::MeetingLeft {
                room: room(),
                reason: "evicted",
                by: Some("can".into()),
            },
        ),
        (
            "MeetingAvailable",
            F::MeetingAvailable {
                available: true,
                features: vec!["meeting"],
            },
        ),
        (
            "MeetingCallable",
            F::MeetingCallable {
                room: room(),
                people: vec![MeetingCallee {
                    principal_id: "pr_ada".into(),
                    name: "ada".into(),
                    seated: true,
                    calling: false,
                }],
                seats_full: false,
            },
        ),
        (
            "MeetingCallState",
            F::MeetingCallState {
                room: room(),
                principal: "pr_ada".into(),
                name: "ada".into(),
                state: "ringing",
            },
        ),
        (
            "MeetingRing",
            F::MeetingRing {
                ring: "mr_1".into(),
                caller: AudioPeer {
                    principal_id: "pr_can".into(),
                    name: "can".into(),
                },
                loca: "Proto".into(),
                left_ms: 45_000,
                refused: Some("unavailable"),
            },
        ),
        (
            "MeetingRingEnded",
            F::MeetingRingEnded {
                ring: "mr_1".into(),
                reason: "timeout",
            },
        ),
        (
            "MeetingCallAccepted",
            F::MeetingCallAccepted {
                ring: "mr_1".into(),
                room: room(),
            },
        ),
        (
            "MeetingError",
            F::MeetingError {
                room: room(),
                code: "bad_answer",
                answers: "meeting_answer",
                n: Some(2),
            },
        ),
    ]
}

#[test]
fn every_meeting_server_frame_is_listed_with_its_fields() {
    let list = frame_list();
    let frames = &list["meeting_server_frames"];
    let types = &list["types"];
    let mut sampled = BTreeSet::new();
    for (declared, frame) in meeting_server_samples() {
        assert_eq!(
            audio_server_section(&frame),
            "meeting_server_frames",
            "{declared}"
        );
        let wire = serde_json::to_value(&frame).unwrap();
        let tag = wire["t"].as_str().expect("tagged by t").to_string();
        assert!(
            tag.starts_with("meeting"),
            "t={tag}: a Meeting tag starts with meeting"
        );
        let entry = &frames[&tag];
        assert!(
            entry.is_object(),
            "AudioServerFrame::{declared} (t={tag}) is not listed"
        );
        assert_eq!(entry["socket"], "audio", "t={tag}");
        assert_eq!(
            entry["source"],
            format!("AudioServerFrame::{declared}"),
            "t={tag}"
        );
        let mut keys = names(&wire);
        keys.remove("t");
        assert_eq!(keys, listed_fields(entry), "fields of t={tag}");
        match tag.as_str() {
            "meetings" => assert_eq!(
                names(&wire["rooms"][0]),
                listed_fields(&types["MeetingSummary"]),
                "fields of MeetingSummary"
            ),
            "meeting_roster" => {
                assert_eq!(
                    names(&wire["people"][0]),
                    listed_fields(&types["MeetingPerson"]),
                    "fields of MeetingPerson"
                );
                assert_eq!(
                    names(&wire["agents"][0]),
                    listed_fields(&types["MeetingAgent"]),
                    "fields of MeetingAgent"
                );
                assert_eq!(
                    names(&wire["transcript"]),
                    listed_fields(&types["MeetingTranscript"]),
                    "fields of MeetingTranscript"
                );
            }
            "meeting_stage" => assert_eq!(
                names(&wire["view"]),
                listed_fields(&types["MeetingView"]),
                "fields of MeetingView"
            ),
            "meeting_voice" => {
                assert_eq!(
                    names(&wire["speaking"]),
                    listed_fields(&types["VoiceAnswer"]),
                    "fields of VoiceAnswer"
                );
                assert_eq!(
                    names(&wire["hands"][0]),
                    listed_fields(&types["VoiceHand"]),
                    "fields of VoiceHand"
                );
                assert_eq!(
                    names(&wire["ended"]),
                    listed_fields(&types["VoiceEnd"]),
                    "fields of VoiceEnd"
                );
            }
            "meeting_callable" => assert_eq!(
                names(&wire["people"][0]),
                listed_fields(&types["MeetingCallee"]),
                "fields of MeetingCallee"
            ),
            "meeting_text" => assert_eq!(
                names(&wire["lines"][0]),
                listed_fields(&types["MeetingLine"]),
                "fields of MeetingLine"
            ),
            _ => {}
        }
        sampled.insert(tag);
    }
    let mut listed = names(frames);
    listed.remove("$comment");
    assert_eq!(
        listed, sampled,
        "listed meeting server frames vs the samples"
    );
    // Every Birebir sample is in the other list: the two lists split the enum.
    for (declared, frame) in audio_server_samples() {
        assert_eq!(
            audio_server_section(&frame),
            "audio_server_frames",
            "{declared}"
        );
    }
    for tag in &listed {
        assert!(
            !list["audio_server_frames"][tag].is_object(),
            "t={tag} is listed twice"
        );
        assert!(
            !list["server_frames"][tag].is_object(),
            "t={tag} is a loca frame too"
        );
    }
}

#[test]
fn every_meeting_client_frame_is_listed_with_its_fields() {
    use protocol::audio::AudioClientFrame as F;
    let list = frame_list();
    let frames = &list["meeting_client_frames"];
    let samples = [
        json!({"t": "meeting_join", "room": "r", "conn": "c-1", "replace": true, "seat": 3, "key": "k", "muted": true, "hand": true, "rejoin": true, "screen": true}),
        json!({"t": "meeting_answer", "room": "r", "n": 2, "sdp": "v=0"}),
        json!({"t": "meeting_mute", "room": "r", "muted": true}),
        json!({"t": "meeting_leave", "room": "r", "unload": true}),
        json!({"t": "meeting_end", "room": "r"}),
        json!({"t": "meeting_resync", "room": "r"}),
        json!({"t": "meeting_hand", "room": "r", "raised": true}),
        json!({"t": "meeting_hand_lower", "room": "r", "principal": "pr_a"}),
        json!({"t": "meeting_mute_person", "room": "r", "principal": "pr_a"}),
        json!({"t": "meeting_mute_all", "room": "r"}),
        json!({"t": "meeting_screen", "room": "r", "on": true}),
        json!({"t": "meeting_screen_stop", "room": "r", "principal": "pr_a"}),
        json!({"t": "meeting_evict", "room": "r", "principal": "pr_a"}),
        json!({"t": "meeting_agent", "room": "r", "agent": "pr_bot", "seated": true}),
        json!({"t": "meeting_stage_give", "room": "r", "agent": "pr_bot"}),
        json!({"t": "meeting_stage_take", "room": "r"}),
        json!({"t": "meeting_voice_heard", "room": "r", "message": 7, "on": true}),
        json!({"t": "meeting_voice_talk", "room": "r", "on": true}),
        json!({"t": "meeting_voice_stop", "room": "r", "message": 7}),
        json!({"t": "meeting_voice_word", "room": "r", "message": 7}),
        json!({"t": "meeting_transcript", "room": "r", "on": true}),
        json!({"t": "meeting_leave_out", "room": "r", "out": true}),
        json!({"t": "meeting_callable", "room": "r"}),
        json!({"t": "meeting_call", "room": "r", "principal": "pr_a"}),
        json!({"t": "meeting_call_cancel", "room": "r", "principal": "pr_a"}),
        json!({"t": "meeting_call_accept", "ring": "mr_1"}),
        json!({"t": "meeting_call_decline", "ring": "mr_1"}),
    ];
    let mut sampled = BTreeSet::new();
    for sample in samples {
        let tag = sample["t"].as_str().unwrap().to_string();
        // What `meeting_error.for` names it by is its own `t`.
        assert_eq!(de::<F>(sample.clone()).meeting_t(), Some(tag.as_str()));
        // No `..` on a Meeting frame: a new field must be added here and to the list.
        let (declared, populated) = match de::<F>(sample.clone()) {
            F::MeetingJoin {
                room,
                conn,
                replace,
                seat,
                key,
                muted,
                hand,
                rejoin,
                screen,
            } => (
                "MeetingJoin",
                !room.is_empty()
                    && !conn.is_empty()
                    && replace
                    && seat == Some(3)
                    && key.is_some()
                    && muted
                    && hand
                    && rejoin
                    && screen,
            ),
            F::MeetingAnswer { room, n, sdp } => (
                "MeetingAnswer",
                !room.is_empty() && n == 2 && !sdp.is_empty(),
            ),
            F::MeetingMute { room, muted } => ("MeetingMute", !room.is_empty() && muted),
            F::MeetingLeave { room, unload } => ("MeetingLeave", !room.is_empty() && unload),
            F::MeetingEnd { room } => ("MeetingEnd", !room.is_empty()),
            F::MeetingResync { room } => ("MeetingResync", !room.is_empty()),
            F::MeetingHand { room, raised } => ("MeetingHand", !room.is_empty() && raised),
            F::MeetingHandLower { room, principal } => (
                "MeetingHandLower",
                !room.is_empty() && !principal.is_empty(),
            ),
            F::MeetingMutePerson { room, principal } => (
                "MeetingMutePerson",
                !room.is_empty() && !principal.is_empty(),
            ),
            F::MeetingMuteAll { room } => ("MeetingMuteAll", !room.is_empty()),
            F::MeetingScreen { room, on } => ("MeetingScreen", !room.is_empty() && on),
            F::MeetingScreenStop { room, principal } => (
                "MeetingScreenStop",
                !room.is_empty() && !principal.is_empty(),
            ),
            F::MeetingEvict { room, principal } => {
                ("MeetingEvict", !room.is_empty() && !principal.is_empty())
            }
            F::MeetingAgent {
                room,
                agent,
                seated,
            } => (
                "MeetingAgent",
                !room.is_empty() && !agent.is_empty() && seated,
            ),
            F::MeetingStageGive { room, agent } => {
                ("MeetingStageGive", !room.is_empty() && !agent.is_empty())
            }
            F::MeetingStageTake { room } => ("MeetingStageTake", !room.is_empty()),
            F::MeetingVoiceHeard { room, message, on } => {
                ("MeetingVoiceHeard", !room.is_empty() && message == 7 && on)
            }
            F::MeetingVoiceTalk { room, on } => ("MeetingVoiceTalk", !room.is_empty() && on),
            F::MeetingVoiceStop { room, message } => {
                ("MeetingVoiceStop", !room.is_empty() && message == 7)
            }
            F::MeetingVoiceWord { room, message } => {
                ("MeetingVoiceWord", !room.is_empty() && message == 7)
            }
            F::MeetingTranscript { room, on } => ("MeetingTranscript", !room.is_empty() && on),
            F::MeetingLeaveOut { room, out } => ("MeetingLeaveOut", !room.is_empty() && out),
            F::MeetingCallable { room } => ("MeetingCallable", !room.is_empty()),
            F::MeetingCall { room, principal } => {
                ("MeetingCall", !room.is_empty() && !principal.is_empty())
            }
            F::MeetingCallCancel { room, principal } => (
                "MeetingCallCancel",
                !room.is_empty() && !principal.is_empty(),
            ),
            F::MeetingCallAccept { ring } => ("MeetingCallAccept", !ring.is_empty()),
            F::MeetingCallDecline { ring } => ("MeetingCallDecline", !ring.is_empty()),
            F::Invite { .. }
            | F::Accept { .. }
            | F::Decline { .. }
            | F::End { .. }
            | F::Offer { .. }
            | F::Answer { .. }
            | F::Ice { .. }
            | F::Connected { .. }
            | F::Mute { .. }
            | F::Screen { .. }
            | F::Rejoin { .. } => unreachable!("a Birebir frame among the Meeting samples"),
        };
        assert!(
            populated,
            "every sampled field of {declared} must reach the struct"
        );
        let entry = &frames[&tag];
        assert_eq!(entry["socket"], "audio", "t={tag}");
        assert_eq!(
            entry["source"],
            format!("AudioClientFrame::{declared}"),
            "t={tag}"
        );
        let mut keys = names(&sample);
        keys.remove("t");
        assert_eq!(keys, listed_fields(entry), "fields of t={tag}");
        sampled.insert(tag);
    }
    let mut listed = names(frames);
    listed.remove("$comment");
    assert_eq!(listed, sampled, "listed meeting client frames vs the enum");
    // Optional fields default; unknown fields are refused.
    assert!(matches!(
        de::<F>(json!({"t": "meeting_join", "room": "r", "conn": "c"})),
        F::MeetingJoin { replace: false, .. }
    ));
    assert!(
        serde_json::from_value::<F>(json!({"t": "meeting_end", "room": "r", "extra": 1})).is_err()
    );
}

/// The end line's text, listed once for the server and the web client.
#[test]
fn meeting_line_texts_match_the_list() {
    use protocol::audio::meeting::{called_in_line_text, is_meeting_line_text, meeting_line_text};
    let list = frame_list();
    let texts = &list["meeting_line_texts"];
    let lines = texts["line"].as_object().expect("line");
    assert!(!lines.is_empty());
    for (key, text) in lines {
        let (people, minutes) = key.split_once(',').unwrap();
        let text = text.as_str().unwrap();
        assert_eq!(
            meeting_line_text(people.parse().unwrap(), minutes.parse().unwrap()),
            text
        );
        assert!(is_meeting_line_text(text), "{text}");
    }
    for (key, text) in texts["called_in"].as_object().expect("called_in") {
        let (name, by) = key.split_once(',').unwrap();
        assert_eq!(called_in_line_text(name, by), text.as_str().unwrap());
        assert!(!is_meeting_line_text(text.as_str().unwrap()), "{text}");
    }
    for text in texts["not_line"].as_array().expect("not_line") {
        assert!(!is_meeting_line_text(text.as_str().unwrap()), "{text}");
    }
}
