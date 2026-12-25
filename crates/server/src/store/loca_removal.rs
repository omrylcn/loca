//! Deleting a loca's records, and the archive of them the Master may take
//! first.
//!
//! Sealing keeps every record (`seal_room`). Deleting is the Master's other
//! choice for a closed loca: every row the loca owns, in every table of
//! `ROOM_KEYED_TABLES`, is removed, and an attachment file no other loca
//! cites goes with it. The `rooms` row stays, emptied and sealed, so the name
//! is never quietly re-created by a late join or post (as after a seal).

use super::notifications::NotificationRow;
use super::rooms::ROOM_KEYED_TABLES;
use super::{params, Store};

pub(crate) mod copies;
use super::notifications::MasterNotice;
use copies::DeletedLocaCopy;

/// Loca tables an archive leaves out: credentials and secrets (invites, the
/// vault and the lessons proposed for it), runtime bookkeeping that means nothing outside the server, and
/// what is kept only for a retention period (a Meeting's transcript).
/// Everything else in `ROOM_KEYED_TABLES` is archived as it is stored.
pub(crate) const NOT_ARCHIVED: &[&str] = &[
    "invites",
    "loca_vault",
    "loca_lessons",
    "attentions",
    // Each person's own seat (table or door): their setting, not the loca's.
    "principal_seats",
    "care_marks",
    "attachment_pending",
    "loca_wiki_batches",
    "loca_wiki_receipts",
    "wiki_native_runtime",
    "wiki_context_selection",
    "wiki_context_receipts",
    // Held messages are their approver's to read, never an archive's: the
    // words while waiting, the record after (`store/outbox.rs`).
    "outbox_holds",
    "outbox_pins",
    // An approver's level for an agent there, or the default they keep, is
    // their setting, not the loca's (`store/outbox/locas.rs`).
    "outbox_loca_levels",
    "outbox_loca_kept",
    // A Meeting's transcript is kept only for its retention period (30
    // days, `store/meeting_text.rs`); an archive would keep it past that.
    "meeting_lines",
    // Who voted for what: an anonymous poll tells nobody, an archive
    // included (`store/polls.rs`); a closed poll's result is its line.
    "poll_ballots",
    // Who added which option: an anonymous poll names nobody there either;
    // the options themselves are the poll's (`polls`).
    "poll_added_options",
];

/// One cited attachment: its file id and the name it was sent under.
pub(crate) struct ArchivedAttachment {
    pub sha: String,
    pub name: String,
}

/// A loca's records as the archive holds them.
pub(crate) struct LocaRecords {
    /// `(table, rows)`, each row an object of its stored columns.
    pub tables: Vec<(&'static str, Vec<serde_json::Value>)>,
    pub attachments: Vec<ArchivedAttachment>,
    /// What they are, as one hash (`read`): the delete's transaction reads
    /// the hash again and goes on only if it is the same.
    pub digest: [u8; 32],
}

fn cell(value: rusqlite::types::ValueRef<'_>) -> serde_json::Value {
    use rusqlite::types::ValueRef;
    match value {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(n) => n.into(),
        ValueRef::Real(x) => x.into(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
        // No loca table stores bytes in a row; say so rather than guess.
        ValueRef::Blob(b) => format!("<{} bytes>", b.len()).into(),
    }
}

/// One row's hash, from its stored values as they are (no JSON built).
fn row_digest(names: &[String], row: &rusqlite::Row<'_>) -> rusqlite::Result<[u8; 32]> {
    use rusqlite::types::ValueRef;
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for (i, name) in names.iter().enumerate() {
        h.update(name.as_bytes());
        h.update([0]);
        match row.get_ref(i)? {
            ValueRef::Null => h.update([0]),
            ValueRef::Integer(n) => {
                h.update([1]);
                h.update(n.to_le_bytes());
            }
            ValueRef::Real(x) => {
                h.update([2]);
                h.update(x.to_bits().to_le_bytes());
            }
            // A text and a blob of the same bytes are not the same value.
            value @ (ValueRef::Text(t) | ValueRef::Blob(t)) => {
                h.update([if matches!(value, ValueRef::Text(_)) {
                    3
                } else {
                    4
                }]);
                h.update((t.len() as u64).to_le_bytes());
                h.update(t);
            }
        }
    }
    Ok(h.finalize().into())
}

/// Every archived row the loca `room` owns and the attachments its messages
/// cite, read on `c` (the store's connection or a transaction), with their
/// hash: every row in any order, and every cited file. Two reads hash alike
/// only when no row changed. `keep` false hashes only, building no rows.
fn read(c: &rusqlite::Connection, room: &str, keep: bool) -> rusqlite::Result<LocaRecords> {
    use sha2::{Digest, Sha256};
    let mut all = Sha256::new();
    let mut tables = Vec::new();
    for table in ROOM_KEYED_TABLES.iter().copied() {
        if NOT_ARCHIVED.contains(&table) {
            continue;
        }
        let mut stmt = c.prepare(&format!("SELECT * FROM {table} WHERE room = ?1"))?;
        let names: Vec<String> = stmt.column_names().map(String::from).collect();
        let mut kept = Vec::new();
        let mut hashed: Vec<[u8; 32]> = Vec::new();
        let mut rows = stmt.query(params![room])?;
        while let Some(row) = rows.next()? {
            hashed.push(row_digest(&names, row)?);
            if keep {
                let mut object = serde_json::Map::new();
                for (i, name) in names.iter().enumerate() {
                    object.insert(name.clone(), cell(row.get_ref(i)?));
                }
                kept.push(serde_json::Value::Object(object));
            }
        }
        hashed.sort_unstable();
        all.update(table.as_bytes());
        all.update((hashed.len() as u64).to_le_bytes());
        for row in hashed {
            all.update(row);
        }
        tables.push((table, kept));
    }
    let attachments = {
        let mut stmt = c.prepare(
            "SELECT sha, MIN(name) FROM attachment_refs WHERE room = ?1 GROUP BY sha ORDER BY sha",
        )?;
        let rows = stmt.query_map(params![room], |row| {
            Ok(ArchivedAttachment {
                sha: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for file in &attachments {
        all.update(file.sha.as_bytes());
        all.update([0]);
        all.update(file.name.as_bytes());
        all.update([0]);
    }
    Ok(LocaRecords {
        tables,
        attachments,
        digest: all.finalize().into(),
    })
}

/// A delete leaves its loca sealed with `settings = '{}'` and no row in any
/// loca table but `rooms`. A seal of a loca that had no `rooms` row writes
/// that `settings` too, so the rows are counted as well.
fn already_deleted(c: &rusqlite::Connection, room: &str) -> rusqlite::Result<bool> {
    use rusqlite::OptionalExtension;
    let emptied = c
        .query_row(
            "SELECT 1 FROM rooms WHERE room = ?1 AND sealed_at IS NOT NULL AND settings = '{}'",
            params![room],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !emptied {
        return Ok(false);
    }
    for table in ROOM_KEYED_TABLES.iter().filter(|t| **t != "rooms") {
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room = ?1)");
        if c.query_row(&sql, params![room], |row| row.get::<_, bool>(0))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How a delete ended.
pub(crate) enum DeleteOutcome {
    Deleted {
        rows: usize,
        notice: Option<NotificationRow>,
    },
    /// The records changed after the copy was read: nothing was deleted.
    Changed,
    /// Another delete went first: nothing was done.
    AlreadyDeleted,
}

impl Store {
    /// Every archived row the loca `room` owns, and the attachments its
    /// messages cite. A loca with no rows answers empty tables.
    pub(crate) fn loca_records(&self, room: &str) -> rusqlite::Result<LocaRecords> {
        let Some(c) = self.conn() else {
            return Ok(LocaRecords {
                tables: Vec::new(),
                attachments: Vec::new(),
                digest: [0; 32],
            });
        };
        read(&c, room, true)
    }

    /// Has `room` been deleted already: sealed, with the emptied settings a
    /// delete leaves? A second delete has nothing to copy or remove.
    pub(crate) fn loca_already_deleted(&self, room: &str) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        already_deleted(&c, room)
    }

    /// The bytes of one attachment file, checked against its id; `None` when
    /// attachments are off or the file is gone.
    pub(crate) fn attachment_bytes(&self, sha: &str) -> Option<Vec<u8>> {
        self.blobs.as_ref()?.read(sha).ok()
    }

    /// Delete every record of the loca `room` in one transaction, leave its
    /// `rooms` row empty and sealed, then collect the attachment files no
    /// other loca cites. A kept `copy` is recorded, and the Master told, in
    /// that same transaction: the records never go without the row that
    /// names their copy. With a copy, the transaction first reads the
    /// records again and goes no further unless they hash to `digest`, what
    /// the copy was made of; a loca already deleted is left alone.
    pub(crate) fn delete_loca_records(
        &self,
        room: &str,
        at: u64,
        copy: Option<(&DeletedLocaCopy, &[u8; 32], Option<&MasterNotice>)>,
    ) -> rusqlite::Result<DeleteOutcome> {
        let (deleted, notice) = {
            let Some(mut c) = self.conn() else {
                return Ok(DeleteOutcome::Deleted {
                    rows: 0,
                    notice: None,
                });
            };
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if already_deleted(&tx, room)? {
                return Ok(DeleteOutcome::AlreadyDeleted);
            }
            if let Some((_, digest, _)) = copy {
                if read(&tx, room, false)?.digest != *digest {
                    return Ok(DeleteOutcome::Changed);
                }
            }
            // A care signal from this loca carries copies of its messages,
            // wherever it was delivered: the outbox rows and the attention
            // rows that came from it go first, while their ids still resolve.
            let origin = format!("attention:{room}:");
            let mut deleted = tx.execute(
                "DELETE FROM care_outbox WHERE delivery_room = ?1
                    OR attention_id IN (SELECT id FROM attentions WHERE room = ?1)
                    OR substr(attention_id, 1, length(?2)) = ?2",
                params![room, origin],
            )?;
            deleted += tx.execute(
                "DELETE FROM attentions WHERE substr(id, 1, length(?1)) = ?1",
                params![origin],
            )?;
            // Rows that cite a message first, the messages after them.
            for table in ROOM_KEYED_TABLES
                .iter()
                .filter(|t| !matches!(**t, "rooms" | "messages"))
                .chain(["messages"].iter())
            {
                deleted += tx.execute(
                    &format!("DELETE FROM {table} WHERE room = ?1"),
                    params![room],
                )?;
            }
            tx.execute(
                "INSERT OR IGNORE INTO rooms (room, mode, settings) VALUES (?1, '{\"mode\":\"free\"}', '{}')",
                params![room],
            )?;
            tx.execute(
                "UPDATE rooms SET mode = '{\"mode\":\"free\"}', settings = '{}', \
                 sealed_at = COALESCE(sealed_at, ?2) WHERE room = ?1",
                params![room, at as i64],
            )?;
            let notice = match copy {
                Some((copy, _, notice)) => copies::record_copy(&tx, copy, notice)?,
                None => None,
            };
            tx.commit().inspect_err(
                |e| tracing::error!(error = %e, %room, "delete_loca_records failed"),
            )?;
            (deleted, notice)
        };
        // This loca's pending uploads went with its rows above; another
        // loca's are not touched. Only files nothing cites any more go.
        self.sweep_uncited_blobs();
        Ok(DeleteOutcome::Deleted {
            rows: deleted,
            notice,
        })
    }
}
