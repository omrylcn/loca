//! A person's uploaded profile picture on disk: its bytes in the blob store, its sha and setter on the principal row.
//!
//! The bytes are content-addressed like a room attachment's
//! (`attachments::BlobStore`, `attachment_blobs`), so one quota counts both.
//! Every write here has the files' turn (`BlobStore::turn`) from the quota
//! check to the last row, so the sweep (`sweep_attachments`) can never delete
//! a deduplicated file between the file write and the row that cites it; the
//! store's connection is not held while a file is written or deleted. A
//! picture that is replaced or cleared is deleted at once when nothing else
//! cites it (`UNCITED`), so repeated uploads cannot fill the Building between
//! two sweeps.

use super::attachment_index::{building_has_room, row_exists, sha_hex};
use super::attachments::BlobStore;
use super::profile_card::{card_of, tell_in, CardTeller, CardWritten};
use super::{params, OptionalExtension, PrincipalIdentity, Store};

/// A principal `p` that still holds its card: active, or a member who is
/// suspended (resume brings the card back). Never a revoked or removed one.
const HOLDS_ITS_CARD: &str = "(p.disabled_at IS NULL OR EXISTS (
        SELECT 1 FROM members m JOIN member_suspensions s ON s.member_id = m.id
         WHERE m.principal_id = p.id AND m.revoked_at IS NULL))";

/// Why a picture write was refused. The route maps each to an HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureStoreError {
    /// A memory-only store keeps no files: pictures are off.
    Disabled,
    /// No active principal is the one named.
    NoProfile,
    /// The Building's blob storage is full.
    QuotaBuilding,
    /// The file or the database could not be written.
    Storage,
}

/// Clear `principal_id`'s picture inside the caller's transaction: a revoke,
/// a Leave and a Smaster's removal end it with the person. The file is left
/// for the sweep, which finds nothing citing it.
pub(super) fn clear_picture_in(
    tx: &rusqlite::Transaction<'_>,
    principal_id: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE principals SET picture = NULL, picture_set_by = NULL WHERE id = ?1",
        params![principal_id],
    )?;
    Ok(())
}

fn storage(error: rusqlite::Error) -> PictureStoreError {
    tracing::error!(%error, "profile picture could not be saved");
    PictureStoreError::Storage
}

/// Who sets a picture: recorded as its setter (`picture_set_by`), and,
/// when it is someone else's, what tells the person (`CardTeller`).
pub struct PictureSetter<'a> {
    pub by: &'a str,
    pub teller: CardTeller<'a>,
}

/// The picture a principal shows now, or `None` for a principal that is
/// not active (`suspended_too`: not one that holds its card).
fn picture_of(
    c: &rusqlite::Connection,
    principal_id: &str,
    suspended_too: bool,
) -> rusqlite::Result<Option<Option<String>>> {
    let reach = if suspended_too {
        HOLDS_ITS_CARD
    } else {
        "p.disabled_at IS NULL"
    };
    c.query_row(
        &format!("SELECT p.picture FROM principals p WHERE p.id = ?1 AND {reach}"),
        params![principal_id],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
}

/// Clear every picture whose blob row is gone, at start. An older server
/// (after a rollback) does not know pictures cite blobs, and its sweep
/// deletes their files and rows; a card left pointing at one would show a
/// picture that is never served.
pub(super) fn forget_lost_pictures(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let lost = conn.execute(
        "UPDATE principals SET picture = NULL, picture_set_by = NULL
          WHERE picture IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM attachment_blobs b WHERE b.sha = principals.picture)",
        [],
    )?;
    if lost > 0 {
        tracing::warn!(lost, "cleared profile pictures whose files are gone");
    }
    Ok(())
}

impl Store {
    /// Make `bytes` (already checked, `picture_format`) the active
    /// principal's picture, set by `setter` (someone else's tells the person
    /// in the same transaction). The picture shown already, sent again,
    /// changes nothing: not its recorded setter, and nobody is told. The file
    /// is written first, then its blob row and the principal's row in one
    /// transaction; the picture it replaces is deleted when nothing else
    /// cites it.
    pub(crate) fn set_profile_picture(
        &self,
        principal_id: &str,
        setter: PictureSetter<'_>,
        mime: &str,
        bytes: &[u8],
        now: u64,
        building_max: u64,
    ) -> Result<CardWritten, PictureStoreError> {
        let Some(blobs) = self.blobs.as_ref() else {
            return Err(PictureStoreError::Disabled);
        };
        let sha = sha_hex(bytes);
        let size = bytes.len() as u64;
        let files = blobs.turn();
        {
            let Some(c) = self.conn() else {
                return Err(PictureStoreError::Disabled);
            };
            if picture_of(&c, principal_id, false)
                .map_err(storage)?
                .is_none()
            {
                return Err(PictureStoreError::NoProfile);
            }
            let stored = row_exists(&c, "SELECT 1 FROM attachment_blobs WHERE sha = ?1", &sha)
                .map_err(storage)?;
            if !stored && !building_has_room(&c, size, building_max).map_err(storage)? {
                return Err(PictureStoreError::QuotaBuilding);
            }
        }
        // An identical blob already stored is verified and kept (`put` is
        // idempotent and heals a corrupt copy).
        files.put(bytes).map_err(|error| {
            tracing::error!(%error, "profile picture file could not be written");
            self.drop_unrecorded(&files, &sha);
            PictureStoreError::Storage
        })?;
        let (written, old) = self
            .record_picture(principal_id, setter, &sha, mime, size, now)
            .inspect_err(|_| self.drop_unrecorded(&files, &sha))?;
        if let Some(old) = old.filter(|old| *old != sha) {
            // Still this write's turn: nothing cites it since the commit.
            if let Err(error) = self.release_if_uncited(&files, &old) {
                tracing::warn!(%error, "a replaced profile picture is left for the sweep");
            }
        }
        Ok(written)
    }

    /// The rows of a picture whose file is written, in one transaction, and
    /// the picture they replace. The person is asked for again: a revoke may
    /// have come while the file was written.
    fn record_picture(
        &self,
        principal_id: &str,
        setter: PictureSetter<'_>,
        sha: &str,
        mime: &str,
        size: u64,
        now: u64,
    ) -> Result<(CardWritten, Option<String>), PictureStoreError> {
        let Some(mut c) = self.conn() else {
            return Err(PictureStoreError::Storage);
        };
        let tx = c.transaction().map_err(storage)?;
        let Some(old) = picture_of(&tx, principal_id, false).map_err(storage)? else {
            return Err(PictureStoreError::NoProfile);
        };
        tx.execute(
            "INSERT OR IGNORE INTO attachment_blobs (sha, mime, size, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![sha, mime, size as i64, now as i64],
        )
        .map_err(storage)?;
        // The picture shown already, sent again: nothing changes, its
        // setter included, and nobody is told.
        let changed: &[&'static str] = if old.as_deref() == Some(sha) {
            &[]
        } else {
            &["picture"]
        };
        if !changed.is_empty() {
            tx.execute(
                "UPDATE principals SET picture = ?2, picture_set_by = ?3 WHERE id = ?1",
                params![principal_id, sha, setter.by],
            )
            .map_err(storage)?;
        }
        let told = tell_in(&tx, setter.teller, changed).map_err(storage)?;
        let card = card_of(&tx, principal_id).map_err(storage)?;
        tx.commit().map_err(storage)?;
        let changed = !changed.is_empty();
        let written = CardWritten {
            card,
            changed,
            told,
        };
        Ok((written, old))
    }

    /// Clear the picture of a principal that holds its card (a suspended one
    /// included); with `teller` (someone else cleared it) the person is told
    /// in the same transaction. A principal with no picture is left as it is
    /// and told nothing.
    pub(crate) fn clear_profile_picture(
        &self,
        principal_id: &str,
        teller: CardTeller<'_>,
    ) -> Result<CardWritten, PictureStoreError> {
        let files = self.blobs.as_ref().map(BlobStore::turn);
        let Some(mut c) = self.conn() else {
            return Err(PictureStoreError::Disabled);
        };
        let tx = c.transaction().map_err(storage)?;
        let Some(old) = picture_of(&tx, principal_id, true).map_err(storage)? else {
            return Err(PictureStoreError::NoProfile);
        };
        let changed: &[&'static str] = if old.is_some() { &["picture"] } else { &[] };
        if old.is_some() {
            clear_picture_in(&tx, principal_id).map_err(storage)?;
        }
        let told = tell_in(&tx, teller, changed).map_err(storage)?;
        let card = card_of(&tx, principal_id).map_err(storage)?;
        tx.commit().map_err(storage)?;
        drop(c);
        if let (Some(old), Some(files)) = (old, files) {
            if let Err(error) = self.release_if_uncited(&files, &old) {
                tracing::warn!(%error, "a cleared profile picture is left for the sweep");
            }
        }
        Ok(CardWritten {
            card,
            changed: !changed.is_empty(),
            told,
        })
    }

    /// The person `principal_id` when they hold their card (a suspended
    /// member included), for a picture's removal
    /// (`hub::profile_card::writers`); `None` once revoked.
    pub(crate) fn picture_holder(&self, principal_id: &str) -> Option<PrincipalIdentity> {
        let c = self.conn()?;
        c.query_row(
            &format!(
                "SELECT p.id, p.display_name, p.kind, p.building_role FROM principals p
                  WHERE p.id = ?1 AND {HOLDS_ITS_CARD}"
            ),
            params![principal_id],
            |row| {
                Ok(PrincipalIdentity {
                    id: row.get(0)?,
                    display_name: row.get(1)?,
                    kind: super::parse_sender_type(&row.get::<_, String>(2)?),
                    role: super::identity::parse_building_role(&row.get::<_, String>(3)?),
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    /// The stored type of picture `id` when an active principal's card
    /// shows it, never otherwise: a blob stored only as a room attachment, a
    /// suspended person's picture and a cleared one are not served here.
    /// Read from the database alone, so a matching `If-None-Match` is
    /// answered without the file.
    pub(crate) fn profile_picture_type(&self, id: &str) -> Option<String> {
        let c = self.conn()?;
        c.query_row(
            "SELECT b.mime FROM principals p JOIN attachment_blobs b ON b.sha = p.picture
              WHERE p.picture = ?1 AND p.disabled_at IS NULL LIMIT 1",
            params![id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    /// The bytes of picture `id`, still hashing to it, when a card shows it
    /// (`profile_picture_type`).
    pub(crate) fn read_profile_picture(&self, id: &str) -> Option<Vec<u8>> {
        let blobs = self.blobs.as_ref()?;
        self.profile_picture_type(id)?;
        blobs.read(id).ok()
    }
}
