//! The Files tab's read of a loca's attachment rows (`store/loca_files.rs`):
//! order, pages of whole messages, the name filter, its scan budget, and the
//! query plan the cost rests on.
use super::super::loca_files::{LOCA_FILES_MAX_PAGE, LOCA_FILES_SCAN_ROWS, LOCA_FILES_SQL};
use super::super::{params, FilesCursor, FilesPage};
use super::Store;
use protocol::{Attachment, Message, MessageKind, SenderType};

const BIG: u64 = 1 << 30;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("files.sqlite3");
    let store = Store::open(Some(path.to_str().unwrap())).unwrap();
    (dir, store)
}

fn upload(store: &Store, room: &str, name: &str, bytes: &[u8]) -> Attachment {
    store
        .put_pending_attachment(room, "u", name, "text/plain", bytes, 1000, BIG, BIG)
        .unwrap()
}

fn say(store: &Store, id: u64, room: &str, sender: &str, files: &[Attachment]) {
    let message = Message {
        id,
        room: room.to_string(),
        sender: sender.to_string(),
        sender_type: SenderType::Agent,
        target: None,
        text: "here".into(),
        reply_to: None,
        reply_to_sender: None,
        sender_principal: None,
        voice: false,
        more: false,
        meeting: None,
        checked: Default::default(),
        summarize: false,
        parts: false,
        ts: 1_000 + id,
        kind: MessageKind::Say,
        attachments: files.to_vec(),
    };
    store.insert_message(&message, None).unwrap();
}

fn names(page: &FilesPage) -> Vec<&str> {
    page.files
        .iter()
        .map(|f| f.attachment.name.as_str())
        .collect()
}

/// Every file of `room`, page after page of `limit`, filtered by `name`, and
/// how many requests that took.
fn walk(store: &Store, room: &str, name: &str, limit: usize) -> (Vec<String>, usize) {
    let (mut seen, mut cursor, mut asked) = (Vec::new(), None, 0);
    loop {
        let page = store.loca_files(room, cursor, name, limit).unwrap();
        asked += 1;
        seen.extend(page.files.iter().map(|f| f.attachment.name.clone()));
        match page.next {
            Some(next) => cursor = Some(next),
            None => return (seen, asked),
        }
    }
}

/// `count` messages in `room`, each citing the same four files again, as a
/// loca can: re-citing a file costs no quota. Raw rows, for speed.
fn many(store: &Store, room: &str, first_id: u64, count: u64) {
    let c = store.conn().unwrap();
    c.execute_batch("BEGIN").unwrap();
    for id in first_id..first_id + count {
        c.execute(
            "INSERT INTO messages (id, room, sender, sender_type, text, ts, kind)
             VALUES (?1, ?2, 'bulk', 'user', 'x', ?1, 'say')",
            params![id as i64, room],
        )
        .unwrap();
        for k in 0..4 {
            c.execute(
                "INSERT INTO attachment_refs (room, message_id, sha, name, mime, size, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'text/plain', 1, ?2)",
                params![
                    room,
                    id as i64,
                    format!("{k:064x}"),
                    format!("bulk-{k}.txt")
                ],
            )
            .unwrap();
        }
    }
    c.execute_batch("COMMIT").unwrap();
}

#[test]
fn newest_message_first_and_its_files_in_the_order_attached() {
    let (_dir, store) = store();
    let a = upload(&store, "alpha", "a.txt", b"a");
    say(&store, 1, "alpha", "ada", std::slice::from_ref(&a));
    // Attached in ascending id order, the reverse of the index's order.
    let mut three: Vec<Attachment> = [b"b" as &[u8], b"c", b"d"]
        .iter()
        .zip(["zeta.txt", "alpha.txt", "mid.txt"])
        .map(|(bytes, name)| upload(&store, "alpha", name, bytes))
        .collect();
    three.sort_by(|x, y| x.id.cmp(&y.id));
    let attached: Vec<String> = three.iter().map(|f| f.name.clone()).collect();
    say(&store, 2, "alpha", "bo", &three);
    say(&store, 3, "alpha", "cy", &[]);
    // Another loca's file never shows here.
    let other = upload(&store, "beta", "secret.txt", b"s");
    say(&store, 4, "beta", "dee", &[other]);

    let all = store.loca_files("alpha", None, "", 50).unwrap();
    assert!(all.next.is_none());
    let mut want = attached.clone();
    want.push("a.txt".into());
    assert_eq!(names(&all), want);
    assert_eq!(all.files[0].message_id, 2);
    let last = &all.files[3];
    assert_eq!(
        (last.sender.as_str(), last.sender_type),
        ("ada", SenderType::Agent)
    );
    assert_eq!((last.ts, last.attachment.size), (1_001, 1));
}

#[test]
fn a_page_holds_whole_messages_and_the_cursor_walks_every_file_once() {
    let (_dir, store) = store();
    let mut id = 0;
    for batch in 0..5 {
        id += 1;
        let files: Vec<Attachment> = (0..3)
            .map(|k| {
                let name = format!("f{batch}-{k}.txt");
                upload(&store, "alpha", &name, name.as_bytes())
            })
            .collect();
        say(&store, id, "alpha", "ada", &files);
    }
    let page = store.loca_files("alpha", None, "", 2).unwrap();
    assert_eq!(page.files.len(), 3, "a message is never split across pages");
    assert_eq!(page.next, Some(FilesCursor { message_id: 5 }));
    let (seen, asked) = walk(&store, "alpha", "", 2);
    assert_eq!(seen.len(), 15);
    assert_eq!(asked, 5);
    let unique: std::collections::BTreeSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), 15);
}

#[test]
fn the_name_filter_folds_case_and_turkish_dotted_i() {
    let (_dir, store) = store();
    let report = upload(&store, "alpha", "İzmir Raporu.pdf", b"r");
    let notes = upload(&store, "alpha", "notes.md", b"n");
    say(&store, 1, "alpha", "ada", &[report, notes]);
    let page = store.loca_files("alpha", None, "izmir rap", 50).unwrap();
    assert_eq!(names(&page), ["İzmir Raporu.pdf"]);
    assert!(store
        .loca_files("alpha", None, "nothing-like-it", 50)
        .unwrap()
        .files
        .is_empty());
    // A blank filter is no filter.
    assert_eq!(
        store
            .loca_files("alpha", None, "  ", 50)
            .unwrap()
            .files
            .len(),
        2
    );
}

/// A filter that matches nothing on a large loca reads at most the budget per
/// request and says where it stopped; walking on finds a match far below.
#[test]
fn a_filter_reads_at_most_its_budget_and_continues_where_it_stopped() {
    let (_dir, store) = store();
    let needle = upload(&store, "alpha", "the-needle.txt", b"needle");
    say(&store, 1, "alpha", "ada", &[needle]);
    let messages = (LOCA_FILES_SCAN_ROWS as u64 * 3) / 4 + 10;
    many(&store, "alpha", 2, messages);
    let rows = 1 + 4 * messages as usize;

    let started = std::time::Instant::now();
    let first = store.loca_files("alpha", None, "needle", 50).unwrap();
    let took = started.elapsed();
    eprintln!("one filtered request over {rows} rows: {took:?} (debug build)");
    assert!(first.files.is_empty());
    let stop = first.next.expect("the read stopped at its budget");
    let read = 4 * (messages + 2 - stop.message_id) as usize;
    assert!(
        (LOCA_FILES_SCAN_ROWS..LOCA_FILES_SCAN_ROWS + 4).contains(&read),
        "read {read} rows"
    );
    let (found, asked) = walk(&store, "alpha", "needle", 50);
    assert_eq!(found, ["the-needle.txt"]);
    assert_eq!(asked, rows.div_ceil(LOCA_FILES_SCAN_ROWS));
}

#[test]
fn a_loca_without_files_and_a_memory_store_answer_an_empty_page() {
    let (_dir, store) = store();
    say(&store, 1, "alpha", "ada", &[]);
    let page = store.loca_files("alpha", None, "", 50).unwrap();
    assert!(page.files.is_empty() && page.next.is_none());
    let memory = Store::open(None).unwrap();
    assert!(memory
        .loca_files("alpha", None, "", 50)
        .unwrap()
        .files
        .is_empty());
}

#[test]
fn a_page_is_never_larger_than_the_cap() {
    let (_dir, store) = store();
    many(&store, "alpha", 1, LOCA_FILES_MAX_PAGE as u64);
    let page = store.loca_files("alpha", None, "", 10_000).unwrap();
    assert_eq!(page.files.len(), LOCA_FILES_MAX_PAGE);
    assert!(page.next.is_some());
    let page = store.loca_files("alpha", None, "", 0).unwrap();
    assert_eq!(page.files.len(), 4, "a zero limit is one message, not none");
}

#[test]
fn the_cursor_reads_only_a_message_id() {
    assert_eq!(
        FilesCursor::parse("12"),
        Some(FilesCursor { message_id: 12 })
    );
    assert_eq!(FilesCursor::parse("12").unwrap().to_wire(), "12");
    for bad in [
        "",
        "-1",
        "+3",
        "1 2",
        "x",
        "12-aaaa",
        &u64::MAX.to_string(),
        "../../etc/passwd",
    ] {
        assert_eq!(FilesCursor::parse(bad), None, "{bad}");
    }
}

/// The read is one range of `attachment_refs`' primary key, backwards, with a
/// lookup of each message by its id: no temporary sort, no scan.
#[test]
fn loca_files_reads_one_index_range() {
    let (_dir, store) = store();
    let c = store.conn().unwrap();
    let mut stmt = c
        .prepare(&format!("EXPLAIN QUERY PLAN {LOCA_FILES_SQL}"))
        .unwrap();
    let plan: Vec<String> = stmt
        .query_map(params!["alpha", i64::MAX, 51], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let text = plan.join("\n");
    assert!(
        text.contains(
            "SEARCH r USING INDEX sqlite_autoindex_attachment_refs_1 (room=? AND message_id<?)"
        ),
        "{text}"
    );
    assert!(
        text.contains("SEARCH m USING INTEGER PRIMARY KEY (rowid=?)"),
        "{text}"
    );
    assert!(!text.contains("TEMP B-TREE"), "{text}");
    assert!(!text.contains("SCAN"), "{text}");
}
