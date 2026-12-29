//! Attachment lifecycle over SQLite: quotas, the pending→referenced flip, the
//! two refcount levels, and the orphan/GC sweep. The physical bytes live in the
//! content-addressed [`BlobStore`](super::attachments::BlobStore); this file is
//! the metadata + reference index that decides what may be served and when a
//! file may be deleted.
//!
//! Design note — NO stored refcount. Both levels the reviewer requires are derived
//! straight from `attachment_refs`, so nothing can drift out of sync:
//!   * per-room LOGICAL size / GET-auth = rows `WHERE room = ?`;
//!   * GLOBAL PHYSICAL liveness         = `COUNT(*) WHERE sha = ?` across ALL
//!     rooms — the file is deleted only when that reaches 0, so deleting one
//!     room can never corrupt a blob another room still shares.
use super::attachments::Turn;
use super::{params, Connection, Message, OptionalExtension, Store};
use sha2::{Digest, Sha256};

/// Why an attachment upload was refused. The route maps each to an HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachError {
    /// Memory-only mode has no durable blob dir — attachments are off (503).
    Disabled,
    /// Adding this file would exceed the per-room logical quota (413).
    QuotaRoom,
    /// Adding this file would exceed the building physical quota (413).
    QuotaBuilding,
    /// A storage (io/db) failure — not the caller's fault (503).
    Storage,
}

/// Serve-time metadata for one blob.
pub(crate) struct BlobServe {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub name: String,
}

pub(super) fn sha_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

impl Store {
    /// Attachments require a durable blob dir AND a database. Memory-only
    /// stores have neither, so the endpoints answer 503 there.
    pub(crate) fn attachments_enabled(&self) -> bool {
        self.blobs.is_some() && self.conn.is_some()
    }

    /// Store freshly-uploaded bytes as a `pending` blob in `room`. `mime` is
    /// the server-SNIFFED type (never the client's claim); `name` is already
    /// sanitized display metadata. Idempotent by content: identical bytes
    /// dedupe to one physical file and never double-count a quota. Returns the
    /// ref object handed back to the uploader (`id == sha256`). The file is
    /// written with the turn alone, so nobody waits for this disk write but
    /// the next upload and the sweep.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn put_pending_attachment(
        &self,
        room: &str,
        uploader: &str,
        name: &str,
        mime: &str,
        bytes: &[u8],
        now: u64,
        room_max: u64,
        building_max: u64,
    ) -> Result<protocol::Attachment, AttachError> {
        let Some(blobs) = self.blobs.as_ref() else {
            return Err(AttachError::Disabled);
        };
        let sha = sha_hex(bytes);
        let size = bytes.len() as u64;
        let files = blobs.turn();
        let Some(c) = self.conn() else {
            return Err(AttachError::Disabled);
        };

        // Quota is checked against the *marginal* cost: a blob that already
        // exists physically adds nothing to the building total, and one already
        // present in this room (referenced or pending) adds nothing to the room
        // total. So re-uploading the same file is free — dedup, not double-count.
        let blob_is_new = !row_exists(&c, "SELECT 1 FROM attachment_blobs WHERE sha = ?1", &sha)
            .map_err(|_| AttachError::Storage)?;
        let new_to_room = !room_has_sha(&c, room, &sha).map_err(|_| AttachError::Storage)?;

        if blob_is_new
            && !building_has_room(&c, size, building_max).map_err(|_| AttachError::Storage)?
        {
            return Err(AttachError::QuotaBuilding);
        }
        if new_to_room {
            let room_used = sum_i64(
                &c,
                "SELECT COALESCE(SUM(size),0) FROM (
                    SELECT DISTINCT sha, size FROM attachment_refs WHERE room = ?1
                    UNION
                    SELECT sha, size FROM attachment_pending WHERE room = ?1
                 )",
                params![room],
            )
            .map_err(|_| AttachError::Storage)?;
            if room_used.saturating_add(size) > room_max {
                return Err(AttachError::QuotaRoom);
            }
        }

        drop(c);

        // Write the file first (atomic + dedup inside the BlobStore), then
        // record the metadata: a row never names a file that is not there.
        if files.put(bytes).is_err() {
            self.drop_unrecorded(&files, &sha);
            return Err(AttachError::Storage);
        }
        let pending = protocol::Attachment {
            id: sha.clone(),
            sha256: sha,
            name: name.to_string(),
            mime: mime.to_string(),
            size,
        };
        if !self.record_pending(room, uploader, &pending, now) {
            self.drop_unrecorded(&files, &pending.sha256);
            return Err(AttachError::Storage);
        }
        Ok(pending)
    }

    /// The rows of an upload whose file is written; whether they were kept.
    fn record_pending(
        &self,
        room: &str,
        uploader: &str,
        file: &protocol::Attachment,
        now: u64,
    ) -> bool {
        let Some(c) = self.conn() else {
            return false;
        };
        let (sha, mime, size) = (&file.sha256, &file.mime, file.size as i64);
        c.execute(
            "INSERT OR IGNORE INTO attachment_blobs (sha, mime, size, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![sha, mime, size, now as i64],
        )
        .is_ok()
            && c.execute(
                "INSERT OR REPLACE INTO attachment_pending
                 (sha, room, uploader, name, mime, size, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![sha, room, uploader, file.name, mime, size, now as i64],
            )
            .is_ok()
    }

    /// Delete the file `sha` this turn wrote and no row names: the sweep goes
    /// by rows and would never find it. One the database cannot answer for
    /// stays.
    pub(super) fn drop_unrecorded(&self, files: &Turn<'_>, sha: &str) {
        let named = self
            .conn()
            .map(|c| row_exists(&c, "SELECT 1 FROM attachment_blobs WHERE sha = ?1", sha));
        if matches!(named, Some(Ok(false))) {
            let _ = files.delete(sha);
        }
    }

    /// Resolve an attachment id the sender cited into its full ref object,
    /// using the metadata recorded at upload. Available means: pending in this
    /// room (the normal upload→send), or already referenced in this room (a
    /// re-send of the same file). An id with no such record in this room is
    /// `None` — the caller rejects the post, so a message can never cite a blob
    /// it isn't allowed to, and no cross-room hash guessing works.
    pub(crate) fn resolve_room_attachment(
        &self,
        room: &str,
        id: &str,
    ) -> Option<protocol::Attachment> {
        let c = self.conn()?;
        // Prefer the pending upload; fall back to an existing room reference.
        let row = c
            .query_row(
                "SELECT name, mime, size FROM attachment_pending WHERE sha = ?1 AND room = ?2",
                params![id, room],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()
            .ok()?
            .or_else(|| {
                c.query_row(
                    "SELECT name, mime, size FROM attachment_refs
                     WHERE sha = ?1 AND room = ?2 LIMIT 1",
                    params![id, room],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    },
                )
                .optional()
                .ok()
                .flatten()
            })?;
        Some(protocol::Attachment {
            id: id.to_string(),
            sha256: id.to_string(),
            name: row.0,
            mime: row.1,
            size: row.2 as u64,
        })
    }

    /// Flip a message's cited blobs `pending → referenced` INSIDE the caller's
    /// message-insert transaction. This is the AUTHORITATIVE claim: the caller's
    /// earlier `resolve_room_attachment` is only a pre-check/UX gate, because a
    /// sweep could collect the pending blob between that read and this write.
    ///
    /// For each attachment the ref is inserted ONLY IF the blob is still
    /// claimable in this room right now — a live pending upload OR an existing
    /// room reference — via a conditional `INSERT ... SELECT ... WHERE EXISTS`.
    /// If nothing was inserted the blob vanished (a concurrent sweep collected
    /// it), so the whole transaction is aborted: the message is rejected rather
    /// than committed citing a file that is gone. The sweep deletes the file of
    /// a blob nothing claims, and only an upload, which waits for the sweep's
    /// turn, can make one claimable again; combined
    /// with sharing the message's transaction, a message and its live references
    /// commit together or not at all — no successful message with a lost
    /// attachment, and no reference to a rolled-back message.
    ///
    /// `attachments` is deduped by the caller, so each `(message, sha)` is
    /// unique and a real claim never inserts zero rows for a benign reason.
    pub(super) fn write_attachment_refs(
        tx: &rusqlite::Transaction,
        m: &Message,
    ) -> rusqlite::Result<()> {
        for a in &m.attachments {
            let inserted = tx.execute(
                "INSERT INTO attachment_refs
                 (room, message_id, sha, name, mime, size, created_at)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
                 WHERE EXISTS (SELECT 1 FROM attachment_pending WHERE sha = ?3 AND room = ?1)
                    OR EXISTS (SELECT 1 FROM attachment_refs WHERE room = ?1 AND sha = ?3)",
                params![
                    m.room,
                    m.id as i64,
                    a.sha256,
                    a.name,
                    a.mime,
                    a.size as i64,
                    m.ts as i64
                ],
            )?;
            if inserted == 0 {
                // Not claimable now (swept, or never uploaded to this room) —
                // abort the message transaction. StatementChangedRows(0) is the
                // "required a row, got none" signal; the caller maps it to a
                // clean rejection by re-resolving.
                return Err(rusqlite::Error::StatementChangedRows(0));
            }
            tx.execute(
                "DELETE FROM attachment_pending WHERE sha = ?1 AND room = ?2",
                params![a.sha256, m.room],
            )?;
        }
        Ok(())
    }

    /// Read a blob for serving IF it is referenced by a message in THIS room.
    /// The room gate is the whole authorization: an id not cited in `room` is
    /// `None` (404) even when the bytes exist for another room — no cross-room
    /// read with a guessed hash. Verifies the file still hashes to its id
    /// (BlobStore::read), so a corrupted file is a 404, never wrong bytes.
    pub(crate) fn read_room_attachment(&self, room: &str, id: &str) -> Option<BlobServe> {
        let blobs = self.blobs.as_ref()?;
        let c = self.conn()?;
        let (name, mime) = c
            .query_row(
                "SELECT name, mime FROM attachment_refs WHERE room = ?1 AND sha = ?2 LIMIT 1",
                params![room, id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .ok()??;
        drop(c);
        let bytes = blobs.read(id).ok()?;
        Some(BlobServe { bytes, mime, name })
    }

    /// Collect orphans and GC'd blobs. Two waves, idempotent. First, drop
    /// `pending` uploads older than `ttl_ms` (never sent). Then delete the file
    /// and blob row for any blob nothing cites (`UNCITED`) — an upload swept
    /// in the first wave, a blob whose last referencing message was deleted
    /// (CASCADE dropped its refs), or a profile picture cleared with its
    /// principal. Returns how many physical files
    /// were deleted (for telemetry/tests).
    pub(crate) fn sweep_attachments(&self, now: u64, ttl_ms: u64) -> usize {
        if self.blobs.is_none() {
            return 0;
        }
        if let Some(c) = self.conn() {
            // A TTL past `i64::MAX` means "never expire", not a negative age.
            let ttl = i64::try_from(ttl_ms).unwrap_or(i64::MAX);
            let cutoff = i64::try_from(now).unwrap_or(i64::MAX).saturating_sub(ttl);
            // A file a held message cites waits with it (`store/outbox.rs`).
            let _ = c.execute(
                "DELETE FROM attachment_pending WHERE created_at < ?1
                   AND NOT EXISTS (SELECT 1 FROM outbox_pins p
                                    WHERE p.room = attachment_pending.room
                                      AND p.attachment = attachment_pending.sha)",
                params![cutoff],
            );
        }
        self.sweep_uncited_blobs()
    }

    /// The second wave alone: delete the file and blob row of every blob
    /// nothing cites, and no pending upload. Returns how many files went.
    pub(crate) fn sweep_uncited_blobs(&self) -> usize {
        let Some(blobs) = self.blobs.as_ref() else {
            return 0;
        };
        let files = blobs.turn();
        let orphans: Vec<String> = {
            let Some(c) = self.conn() else {
                return 0;
            };
            let mut stmt = match c.prepare(&format!(
                "SELECT sha FROM attachment_blobs b WHERE {UNCITED}"
            )) {
                Ok(s) => s,
                Err(_) => return 0,
            };
            let rows = match stmt.query_map([], |r| r.get::<_, String>(0)) {
                Ok(rows) => rows,
                Err(_) => return 0,
            };
            rows.filter_map(|r| r.ok()).collect()
        };
        self.delete_files(&files, orphans)
    }

    /// Delete the blob `sha` when nothing cites it any more; one something
    /// cites stays.
    pub(super) fn release_if_uncited(&self, files: &Turn<'_>, sha: &str) -> rusqlite::Result<()> {
        let uncited = match self.conn() {
            Some(c) => c
                .query_row(
                    &format!("SELECT 1 FROM attachment_blobs b WHERE b.sha = ?1 AND {UNCITED}"),
                    params![sha],
                    |_| Ok(()),
                )
                .optional()?
                .is_some(),
            None => false,
        };
        if uncited {
            self.delete_files(files, vec![sha.to_string()]);
        }
        Ok(())
    }

    /// Delete these uncited blobs, each file without the connection and its
    /// row right after it: a backup taken meanwhile must not find many rows
    /// whose file is gone. A file that cannot be deleted keeps its row for the
    /// next sweep. Returns how many files went.
    fn delete_files(&self, files: &Turn<'_>, uncited: Vec<String>) -> usize {
        let mut gone = 0;
        for sha in uncited {
            if files.delete(&sha).is_err() {
                continue;
            }
            gone += 1;
            if let Some(c) = self.conn() {
                let _ = c.execute("DELETE FROM attachment_blobs WHERE sha = ?1", params![sha]);
            }
        }
        gone
    }
}

/// A blob row `b` nothing cites: no message reference, no pending upload and
/// no principal's profile picture (a suspended one's included, since resume
/// brings it back). The one definition the sweep and a replaced picture use.
pub(super) const UNCITED: &str = "NOT EXISTS (SELECT 1 FROM attachment_refs r WHERE r.sha = b.sha)
     AND NOT EXISTS (SELECT 1 FROM attachment_pending p WHERE p.sha = b.sha)
     AND NOT EXISTS (SELECT 1 FROM principals c WHERE c.picture = b.sha)";

/// Whether the Building's blob storage takes `size` more bytes under
/// `building_max` (a blob already stored adds nothing: the caller asks only
/// for a new one).
pub(super) fn building_has_room(
    c: &Connection,
    size: u64,
    building_max: u64,
) -> rusqlite::Result<bool> {
    let used = sum_i64(c, "SELECT COALESCE(SUM(size),0) FROM attachment_blobs", [])?;
    Ok(used.saturating_add(size) <= building_max)
}

pub(super) fn row_exists(c: &Connection, sql: &str, param: &str) -> rusqlite::Result<bool> {
    Ok(c.query_row(sql, params![param], |_| Ok(()))
        .optional()?
        .is_some())
}

fn room_has_sha(c: &Connection, room: &str, sha: &str) -> rusqlite::Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM attachment_refs WHERE room = ?1 AND sha = ?2
         UNION SELECT 1 FROM attachment_pending WHERE room = ?1 AND sha = ?2 LIMIT 1",
        params![room, sha],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

fn sum_i64<P: rusqlite::Params>(c: &Connection, sql: &str, params: P) -> rusqlite::Result<u64> {
    let v: i64 = c.query_row(sql, params, |r| r.get(0))?;
    Ok(v.max(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{Message, MessageKind, SenderType};

    const BIG: u64 = 1 << 30;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("att.sqlite3");
        let store = Store::open(Some(p.to_str().unwrap())).unwrap();
        (dir, store)
    }

    fn msg(id: u64, room: &str, atts: &[protocol::Attachment]) -> Message {
        Message {
            id,
            room: room.to_string(),
            sender: "t".into(),
            sender_type: SenderType::Agent,
            target: None,
            text: "hi".into(),
            reply_to: None,
            reply_to_sender: None,
            sender_principal: None,
            voice: false,
            more: false,
            meeting: None,
            summarize: false,
            parts: false,
            checked: Default::default(),
            ts: 1000,
            kind: MessageKind::Say,
            attachments: atts.to_vec(),
        }
    }

    fn put(store: &Store, room: &str, bytes: &[u8]) -> protocol::Attachment {
        store
            .put_pending_attachment(room, "u", "f.png", "image/png", bytes, 1000, BIG, BIG)
            .unwrap()
    }

    /// The race the reviewer named: a sweep collects the pending blob AFTER the
    /// caller's pre-check but the authoritative in-tx claim rejects the message,
    /// so there is no successful message with a lost attachment.
    #[test]
    fn cite_of_a_swept_pending_is_rejected_with_no_half_state() {
        let (_d, store) = store();
        let att = put(&store, "A", b"\x89PNG\r\n\x1a\n vanishing");
        // Pre-check (UX gate) succeeds.
        assert!(store.resolve_room_attachment("A", &att.id).is_some());
        // A real sweep runs before the message write and collects the unsent
        // pending upload (created_at 1000 < cutoff), and its now-orphan blob.
        assert_eq!(
            store.sweep_attachments(9_000_000, 1),
            1,
            "pending collected"
        );
        assert!(store.resolve_room_attachment("A", &att.id).is_none());
        // The authoritative claim must reject: insert_message fails and nothing
        // is persisted.
        assert!(
            store
                .insert_message(&msg(10, "A", std::slice::from_ref(&att)), None)
                .is_err(),
            "citing a swept blob must abort the whole message"
        );
        let count: i64 = store
            .conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM messages WHERE id = 10", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 0, "the message was rolled back — no half-state");
        assert!(store.read_room_attachment("A", &att.id).is_none());
    }

    /// The normal path still works: a pending upload cited by a message becomes
    /// referenced and fetchable, and a later message may re-cite it.
    #[test]
    fn normal_cite_flips_pending_to_referenced_and_re_cite_works() {
        let (_d, store) = store();
        let att = put(&store, "A", b"\x89PNG\r\n\x1a\n kept");
        store
            .insert_message(&msg(11, "A", std::slice::from_ref(&att)), None)
            .unwrap();
        assert!(store.read_room_attachment("A", &att.id).is_some());
        // Pending is gone after the flip; a re-cite claims it from the ref.
        store
            .insert_message(&msg(12, "A", std::slice::from_ref(&att)), None)
            .unwrap();
    }

    /// V1 reclamation: an unsent pending upload is protected while fresh and
    /// collected once past its TTL; a referenced blob is never swept.
    #[test]
    fn pending_swept_after_ttl_but_referenced_blob_protected() {
        let (_d, store) = store();
        let a = put(&store, "A", b"\x89PNG\r\n\x1a\n orphan");
        assert_eq!(
            store.sweep_attachments(1000, 1_000_000),
            0,
            "fresh pending protected"
        );
        assert_eq!(
            store.sweep_attachments(9_000_000, 1),
            1,
            "expired pending collected"
        );
        assert!(store.resolve_room_attachment("A", &a.id).is_none());

        let b = put(&store, "A", b"\x89PNG\r\n\x1a\n kept2");
        store
            .insert_message(&msg(20, "A", std::slice::from_ref(&b)), None)
            .unwrap();
        assert_eq!(
            store.sweep_attachments(9_000_000_000, 1),
            0,
            "a referenced blob is never swept"
        );
        assert!(store.read_room_attachment("A", &b.id).is_some());
    }

    /// Deleting one loca touches only its own attachments. A pending
    /// upload in another loca, however fresh, is still there afterwards; the
    /// deleted loca's own pending upload and its now-uncited file go.
    #[test]
    fn deleting_a_loca_keeps_another_locas_pending_upload() {
        let (_d, store) = store();
        let kept = put(&store, "X", b"\x89PNG\r\n\x1a\n draft in X");
        let gone = put(&store, "Y", b"\x89PNG\r\n\x1a\n draft in Y");
        assert!(matches!(
            store.delete_loca_records("Y", 2000, None).unwrap(),
            crate::store::loca_removal::DeleteOutcome::Deleted { .. }
        ));
        assert!(
            store.resolve_room_attachment("X", &kept.id).is_some(),
            "another loca's pending upload survives"
        );
        assert!(store.resolve_room_attachment("Y", &gone.id).is_none());
        assert_eq!(
            store.sweep_attachments(2000, 1_000_000),
            0,
            "the deleted loca's uncited file went with it"
        );
    }
}
