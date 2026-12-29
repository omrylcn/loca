//! A message asked in a Meeting keeps its mark on disk (`messages.meeting`, PROTO-12); any other reads back without one.
use protocol::{Message, MessageKind, SenderType};
use rusqlite::params;

use super::super::messages::{message_from_row, MESSAGE_COLUMNS};
use super::super::Store;

fn said(id: u64, meeting: Option<u64>) -> Message {
    Message {
        id,
        room: "desk".into(),
        sender: "meet-ayse".into(),
        sender_type: SenderType::User,
        target: Some("desk-bot".into()),
        text: "@desk-bot is 412 merged?".into(),
        kind: MessageKind::Say,
        reply_to: None,
        reply_to_sender: None,
        ts: 1_800_000_000_000 + id,
        attachments: Vec::new(),
        sender_principal: Some("pr_ayse".into()),
        voice: false,
        more: false,
        meeting,
        checked: Default::default(),
        summarize: false,
        parts: false,
    }
}

#[test]
fn the_meeting_mark_is_stored_with_its_message_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mark.db");
    {
        let store = Store::open(path.to_str()).unwrap();
        store
            .insert_message(&said(1, Some(1_799_999_000_000)), None)
            .unwrap();
        store.insert_message(&said(2, None), None).unwrap();
        let summarize = Message {
            summarize: true,
            ..said(3, Some(1_799_999_000_000))
        };
        store.insert_message(&summarize, None).unwrap();
        let end_line = Message {
            kind: MessageKind::Call,
            ..said(4, Some(1_799_999_000_000))
        };
        store.insert_message(&end_line, None).unwrap();
    }
    // Opened again, as after a restart: the column is there once.
    let store = Store::open(path.to_str()).unwrap();
    let c = store.conn().unwrap();
    let read: Vec<Message> = c
        .prepare(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages WHERE room = ?1 ORDER BY id"
        ))
        .unwrap()
        .query_map(params!["desk"], message_from_row)
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        read.iter().map(|m| m.meeting).collect::<Vec<_>>(),
        vec![
            Some(1_799_999_000_000),
            None,
            Some(1_799_999_000_000),
            Some(1_799_999_000_000)
        ]
    );
    // Only the question asked in the meeting may be answered in parts: not a
    // Summarize, nor the line the meeting left.
    assert_eq!(
        read.iter().map(|m| m.parts).collect::<Vec<_>>(),
        vec![true, false, false, false]
    );
}
