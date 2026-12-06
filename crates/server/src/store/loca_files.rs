//! A loca's files: the attachments its messages carry, for the Files tab.
//!
//! This is a read of `attachment_refs`, the reference index the message's own
//! insert transaction writes (one row per message and file, `ON DELETE
//! CASCADE` from `messages`, renamed and removed with the loca). It is not a
//! second store: a file is listed exactly as long as a message in this loca
//! cites it, under the name, type and size that message carries.
//!
//! Order and pages. Newest message first; the files of one message in the
//! order they were attached (the rows' insertion order, which a rename keeps:
//! it updates them in place). A page holds whole messages, so its cursor is a
//! message id and a page may run up to three files over its limit.
//!
//! Cost. The table's primary key is `(room, message_id, sha)`, so a page is
//! one backwards range scan of that index below the cursor and one
//! primary-key lookup in `messages` per row read: no sort, no scan of the
//! loca's messages (`store/tests/loca_files.rs` pins the plan). A name
//! filter is matched as the rows are read, and one request reads at most
//! [`LOCA_FILES_SCAN_ROWS`] of them: a filter that matches little answers a
//! short page with `next` where the reading stopped, and the caller asks on.

use super::{params, parse_sender_type, search_fold, Store};
use protocol::{Attachment, SenderType};
use serde::Serialize;

/// The most rows one page may ask for.
pub(crate) const LOCA_FILES_MAX_PAGE: usize = 200;
/// The most attachment rows one filtered request reads (plus the rest of the
/// message it stops in). Measured: 5,000 rows read and matched in about
/// 7.5 ms through Python's sqlite3 and 18 ms in a debug build of the server
/// under a loaded test run (`store/tests/loca_files.rs` prints it), so a
/// release build stays under 20 ms.
pub(crate) const LOCA_FILES_SCAN_ROWS: usize = 5_000;
/// Rows read past the budget so the last message is seen whole; a message
/// carries at most four files (`MAX_ATTACHMENTS_PER_MESSAGE`).
const WHOLE_MESSAGE_SLACK: usize = 16;

/// One file shared in a loca: the attachment as its message carries it, the
/// message it belongs to, who sent that message and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocaFile {
    #[serde(flatten)]
    pub attachment: Attachment,
    pub message_id: u64,
    pub sender: String,
    pub sender_type: SenderType,
    pub ts: u64,
}

/// Where a page starts: the files of messages older than this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilesCursor {
    pub message_id: u64,
}

impl FilesCursor {
    /// `None` unless the text is a message id (digits only).
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let message_id = text.parse::<u64>().ok()?;
        (message_id <= i64::MAX as u64).then_some(FilesCursor { message_id })
    }

    pub fn to_wire(self) -> String {
        self.message_id.to_string()
    }
}

/// One page of a loca's files, newest message first, and where the next page
/// starts (`None` when nothing older is left).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesPage {
    pub files: Vec<LocaFile>,
    pub next: Option<FilesCursor>,
}

/// One row read: its insertion order and the file.
type Read = (i64, LocaFile);

impl Store {
    /// A page of the files shared in `room` in messages older than `before`,
    /// whose name contains `name` (case-insensitive, as message search
    /// matches). Memory-only stores hold no attachments: an empty page.
    pub(crate) fn loca_files(
        &self,
        room: &str,
        before: Option<FilesCursor>,
        name: &str,
        limit: usize,
    ) -> rusqlite::Result<FilesPage> {
        let Some(c) = self.conn() else {
            return Ok(FilesPage {
                files: Vec::new(),
                next: None,
            });
        };
        let limit = limit.clamp(1, LOCA_FILES_MAX_PAGE);
        let needle = search_fold(name.trim());
        // Without a filter every row read is shown, so a page reads a page.
        let budget = if needle.is_empty() {
            limit
        } else {
            LOCA_FILES_SCAN_ROWS
        };
        let fetch = budget + WHOLE_MESSAGE_SLACK + 1;
        let before_id = before.map_or(i64::MAX, |cursor| cursor.message_id as i64);
        // CROSS JOIN keeps `attachment_refs` the outer loop, so the rows are
        // read from its primary key in order and `messages` is only looked up.
        let mut stmt = c.prepare_cached(LOCA_FILES_SQL)?;
        let rows = stmt
            .query_map(params![room, before_id, fetch as i64], read_row)?
            .collect::<rusqlite::Result<Vec<Read>>>()?;
        Ok(page_of(rows, fetch, budget, limit, &needle))
    }
}

/// Walk the rows a message at a time: stop before a message once the page is
/// full or the budget is read, and before one the read may have cut short.
fn page_of(rows: Vec<Read>, fetch: usize, budget: usize, limit: usize, needle: &str) -> FilesPage {
    let cut_short = rows.len() == fetch;
    let mut groups: Vec<Vec<Read>> = Vec::new();
    for row in rows {
        match groups.last_mut() {
            Some(group) if group[0].1.message_id == row.1.message_id => group.push(row),
            _ => groups.push(vec![row]),
        }
    }
    let count = groups.len();
    let (mut files, mut read, mut next) = (Vec::new(), 0, None);
    let mut previous: Option<u64> = None;
    for (index, mut group) in groups.into_iter().enumerate() {
        let id = group[0].1.message_id;
        let partial = cut_short && index + 1 == count;
        if let Some(previous) = previous {
            if files.len() >= limit || read >= budget || partial {
                next = Some(FilesCursor {
                    message_id: previous,
                });
                break;
            }
        }
        group.sort_by_key(|(order, _)| *order);
        read += group.len();
        files.extend(group.into_iter().map(|(_, file)| file).filter(|file| {
            needle.is_empty() || search_fold(&file.attachment.name).contains(needle)
        }));
        previous = Some(id);
        // Only a first message longer than the slack can be cut short here.
        if partial {
            next = Some(FilesCursor { message_id: id });
        }
    }
    FilesPage { files, next }
}

fn read_row(r: &rusqlite::Row) -> rusqlite::Result<Read> {
    Ok((
        r.get(0)?,
        LocaFile {
            attachment: Attachment {
                id: r.get(1)?,
                sha256: r.get(1)?,
                name: r.get(2)?,
                mime: r.get(3)?,
                size: r.get::<_, i64>(4)?.max(0) as u64,
            },
            message_id: r.get::<_, i64>(5)? as u64,
            sender: r.get(6)?,
            sender_type: parse_sender_type(&r.get::<_, String>(7)?),
            ts: r.get::<_, i64>(8)?.max(0) as u64,
        },
    ))
}

/// The read: tests (`store/tests/loca_files.rs`) pin its query plan.
pub(super) const LOCA_FILES_SQL: &str =
    "SELECT r.rowid, r.sha, r.name, r.mime, r.size, r.message_id,
        m.sender, m.sender_type, m.ts
   FROM attachment_refs r CROSS JOIN messages m ON m.id = r.message_id
  WHERE r.room = ?1 AND r.message_id < ?2
  ORDER BY r.message_id DESC
  LIMIT ?3";
