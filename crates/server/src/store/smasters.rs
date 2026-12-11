//! The Smaster registry: who holds the second rank, bound to the person.
//!
//! A Smaster is a principal whose `building_role` is `smaster`; the registry
//! row (`smasters`) records the code it was first given (its hash, its
//! management id `smid_`, its fingerprint) and whether the rank is live. The
//! rank belongs to the principal, as a Master Agent's does: revoking one of
//! its keys (Profile → Keys, a new key from the Master) never closes the
//! row, and closing the row (`remove_smaster`) ends every key, every session
//! and the principal together.

use rusqlite::{params, Connection, OptionalExtension};

use super::identity::{insert_principal_credential, NewPrincipal};
use super::{hashed_id, new_principal_id, secret_hash, Store};

/// What removing a Smaster ended: the ids of the keys (`cr_`) that were
/// live and the sessions (their `principal_sessions.id`, the hash the Hub
/// keys its sessions by) that were live.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RankEnded {
    pub credential_ids: Vec<String>,
    pub session_ids: Vec<String>,
}

/// What the sweep did with one unused code (`Store::expire_unused_code`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeExpiry {
    /// It was used, revoked or removed meanwhile: nothing to do.
    Nothing,
    /// Its holder is a person: the code ended, with these sessions.
    CodeEnded { sessions: Vec<String> },
    /// Nobody stood behind it: the rank ended with it.
    RankRemoved(RankEnded),
}

/// A live Smaster code past its use-by that nobody ever signed in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedSmasterCode {
    pub principal_id: String,
    /// The code's own credential.
    pub credential_id: String,
    /// The principal is a person already: it has another live key, or it
    /// has signed in with some key. Only the code ends then, never the rank.
    pub is_a_person: bool,
}

impl Store {
    /// Record a newly minted Smaster code. The code is in hand only here,
    /// in the request that mints it: its hash, management id and credential
    /// id are derived from it now and the principal is a new random one
    /// (`SmasterIds::minted`); the code itself is not stored.
    pub fn add_smaster(&self, code: &str, name: &str, at: u64) -> rusqlite::Result<SmasterRecord> {
        let ids = SmasterIds::minted(code);
        let Some(mut c) = self.conn() else {
            return Ok(ids.record(name));
        };
        let tx = c.transaction()?;
        let record = insert_smaster(&tx, &ids, name, at)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "add_smaster failed"))?;
        Ok(record)
    }
    /// Live Smasters. Revoked rows stay for the record. A storage error is an
    /// error, never an empty registry.
    pub fn load_smasters(&self) -> rusqlite::Result<Vec<SmasterRecord>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare(
            "SELECT secret_hash, principal_id, management_id, name
             FROM smasters WHERE revoked_at IS NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SmasterRecord {
                secret_hash: r.get(0)?,
                principal_id: r.get(1)?,
                management_id: r.get(2)?,
                name: r.get(3)?,
            })
        })?;
        rows.collect()
    }
    /// Remove the Smaster `principal_id`: its registry row, every live key,
    /// every live session and the principal end in one transaction, whichever
    /// key it was first given and whichever keys it holds now. `None` when no
    /// live registry row names that principal.
    pub fn remove_smaster(
        &self,
        principal_id: &str,
        at: u64,
    ) -> rusqlite::Result<Option<RankEnded>> {
        let Some(mut c) = self.conn() else {
            // A memory-only Building holds its Smasters in the Hub alone.
            return Ok(Some(RankEnded::default()));
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let ended = remove_rank(&tx, principal_id, at)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "remove_smaster failed"))?;
        Ok(ended)
    }

    /// The seven-day sweep's act on one unused code, decided and done in one
    /// transaction, so nothing given in between is ended by a stale reading.
    /// Still live, never used and still a live rank's code, it ends alone
    /// when its holder is a person (another live key, or a sign-in with any
    /// key), and takes the rank with it when nobody stands behind it.
    pub fn expire_unused_code(
        &self,
        code: &UnusedSmasterCode,
        at: u64,
    ) -> rusqlite::Result<CodeExpiry> {
        let Some(mut c) = self.conn() else {
            return Ok(CodeExpiry::Nothing);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let due: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM smasters s JOIN credentials c ON c.id = s.credential_id
                WHERE s.principal_id = ?1 AND s.credential_id = ?2 AND s.revoked_at IS NULL
                  AND c.revoked_at IS NULL AND c.last_used_at IS NULL)",
            params![code.principal_id, code.credential_id],
            |r| r.get(0),
        )?;
        if !due {
            return Ok(CodeExpiry::Nothing);
        }
        let expiry = if holder_is_a_person(&tx, &code.principal_id, &code.credential_id)? {
            let sessions: Vec<String> = tx
                .prepare(
                    "SELECT id FROM principal_sessions WHERE credential_id = ?1 AND revoked_at IS NULL",
                )?
                .query_map(params![code.credential_id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            tx.execute(
                "UPDATE credentials SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![code.credential_id, at],
            )?;
            tx.execute(
                "UPDATE principal_sessions SET revoked_at = ?2 WHERE credential_id = ?1 AND revoked_at IS NULL",
                params![code.credential_id, at],
            )?;
            CodeExpiry::CodeEnded { sessions }
        } else {
            match remove_rank(&tx, &code.principal_id, at)? {
                Some(ended) => CodeExpiry::RankRemoved(ended),
                None => CodeExpiry::Nothing,
            }
        };
        tx.commit()?;
        Ok(expiry)
    }

    /// A live Smaster's first code, by the registry's `smid_`: its principal
    /// and its credential (live or not).
    pub fn smaster_code(&self, management_id: &str) -> rusqlite::Result<Option<(String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT principal_id, credential_id FROM smasters
             WHERE management_id = ?1 AND revoked_at IS NULL",
            params![management_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
    }

    /// Live Smaster codes issued before `cutoff` whose own credential is
    /// live and was never used. Whether the principal behind each is already
    /// a person decides what the sweep ends (`UnusedSmasterCode`).
    pub fn unused_smaster_codes(&self, cutoff: u64) -> rusqlite::Result<Vec<UnusedSmasterCode>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT s.principal_id, s.credential_id,
                    EXISTS(SELECT 1 FROM credentials o
                           WHERE o.principal_id = s.principal_id AND o.id <> s.credential_id
                             AND (o.revoked_at IS NULL OR o.last_used_at IS NOT NULL))
             FROM smasters s JOIN credentials c ON c.id = s.credential_id
             WHERE s.revoked_at IS NULL AND s.issued_at < ?1
               AND c.revoked_at IS NULL AND c.last_used_at IS NULL",
        )?;
        let rows = st.query_map(params![cutoff as i64], |r| {
            Ok(UnusedSmasterCode {
                principal_id: r.get(0)?,
                credential_id: r.get(1)?,
                is_a_person: r.get(2)?,
            })
        })?;
        rows.collect()
    }
}

/// Is the holder of `code` a person: another live key, or a sign-in with
/// any of their keys?
fn holder_is_a_person(
    tx: &rusqlite::Transaction<'_>,
    principal_id: &str,
    code: &str,
) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM credentials
            WHERE principal_id = ?1 AND (id <> ?2 AND revoked_at IS NULL OR last_used_at IS NOT NULL))",
        params![principal_id, code],
        |r| r.get(0),
    )
}

/// End the rank of `principal_id` inside the caller's transaction: its
/// registry row, every live key and session, the principal, its picture,
/// every Operator seat it holds, the seats it kept at loca tables and every
/// coworker relation it is a side of. `None` when
/// no live registry row names it.
fn remove_rank(
    tx: &rusqlite::Transaction<'_>,
    principal_id: &str,
    at: u64,
) -> rusqlite::Result<Option<RankEnded>> {
    let closed = tx.execute(
        "UPDATE smasters SET revoked_at = ?2 WHERE principal_id = ?1 AND revoked_at IS NULL",
        params![principal_id, at],
    )?;
    if closed == 0 {
        return Ok(None);
    }
    let ended = RankEnded {
        credential_ids: tx
            .prepare("SELECT id FROM credentials WHERE principal_id = ?1 AND revoked_at IS NULL")?
            .query_map(params![principal_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
        session_ids: tx
            .prepare(
                "SELECT id FROM principal_sessions
                 WHERE principal_id = ?1 AND revoked_at IS NULL AND expires_at > ?2",
            )?
            .query_map(params![principal_id, at], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
    };
    tx.execute(
        "UPDATE credentials SET revoked_at = ?2 WHERE principal_id = ?1 AND revoked_at IS NULL",
        params![principal_id, at],
    )?;
    tx.execute(
        "UPDATE principal_sessions SET revoked_at = ?2 WHERE principal_id = ?1 AND revoked_at IS NULL",
        params![principal_id, at],
    )?;
    tx.execute(
        "UPDATE principals SET disabled_at = ?2 WHERE id = ?1 AND disabled_at IS NULL",
        params![principal_id, at],
    )?;
    super::profile_picture::clear_picture_in(tx, principal_id)?;
    super::coworkers::forget_coworkers_in(tx, principal_id, at)?;
    super::rank_seats::forget_seats_in(tx, principal_id)?;
    super::operators::end_seats_of(tx, principal_id, at)?;
    Ok(Some(ended))
}

/// Write a new Smaster inside `tx`: the principal, its first key (by the
/// hash in `ids`) and the registry row. A code minted now (`add_smaster`)
/// and a free key claimed as a Smaster (`free_keys.rs`) both come here.
pub(super) fn insert_smaster(
    tx: &rusqlite::Transaction<'_>,
    ids: &SmasterIds,
    name: &str,
    at: u64,
) -> rusqlite::Result<SmasterRecord> {
    insert_principal_credential(
        tx,
        &NewPrincipal {
            id: &ids.principal_id,
            credential_id: &ids.credential_id,
            role: "smaster",
            kind: "user",
            name,
            label: "Smaster access",
            at,
        },
        &ids.secret_hash,
    )?;
    tx.execute(
        "INSERT INTO smasters
         (management_id, secret_hash, principal_id, credential_id, fingerprint,
          name, issued_at, revoked_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
        params![
            ids.management_id,
            ids.secret_hash,
            ids.principal_id,
            ids.credential_id,
            ids.fingerprint,
            name,
            at
        ],
    )?;
    Ok(ids.record(name))
}

/// What a store opening does for the Smaster registry: it records once who
/// had already come in (`note_smasters_already_in`), then reopens stranded
/// ranks (`reopen_stranded_ranks`, whose count it returns).
pub(super) fn open_upkeep(conn: &Connection, now: u64) -> rusqlite::Result<usize> {
    note_smasters_already_in(conn, now)?;
    reopen_stranded_ranks(conn)
}

/// The `building_settings` row naming the Smasters who had come in before
/// Care announced arrivals.
const SMASTERS_ALREADY_IN: &str = "smasters_already_in";

/// Record, once, the live Smasters who had already come in: a key of theirs
/// was used (`principal_ever_used`). Care announces a Smaster's arrival once
/// (`hub/admission/arrivals.rs`), and the first opening of a store by this
/// code is the moment before which nobody was announced, so these are never
/// arrivals. Asked later, `last_used_at` could not tell them apart: their
/// next sign-in stamps it anew. Written by the first opening only (`INSERT OR
/// IGNORE`): a later opening keeps that list, and someone who first comes in
/// after it is not on it. A row of `building_settings`, not a column.
fn note_smasters_already_in(conn: &Connection, now: u64) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT OR IGNORE INTO building_settings (key, value, updated_by_principal, updated_at)
         SELECT ?1, json_group_array(p.id), NULL, ?2 FROM principals p
         WHERE p.building_role = 'smaster' AND p.disabled_at IS NULL
           AND EXISTS (SELECT 1 FROM credentials c
                       WHERE c.principal_id = p.id AND c.last_used_at IS NOT NULL)",
        params![SMASTERS_ALREADY_IN, now as i64],
    )
}

impl Store {
    /// Had this Smaster already come in before Care announced arrivals
    /// (`note_smasters_already_in`)? False with no database.
    pub fn smaster_was_already_in(&self, principal_id: &str) -> bool {
        let Some(c) = self.conn() else { return false };
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM building_settings s, json_each(s.value) j
                 WHERE s.key = ?1 AND j.value = ?2)",
            params![SMASTERS_ALREADY_IN, principal_id],
            |r| r.get(0),
        )
        .unwrap_or(false)
    }
}

/// Reopen the registry rows of Smasters that are still Smasters. Up to
/// 0.28, revoking a Smaster's first key under Profile → Keys also closed
/// its registry row, while the person went on as a Smaster with another
/// key: the Master could then neither see them in the registry nor remove
/// them. A row is reopened only when its principal is live and still holds
/// the `smaster` role; a Smaster the Master removed (or the sweep took) has
/// a disabled principal and stays removed. Idempotent: a second run finds
/// nothing. Returns how many rows it reopened. Runs while the store opens.
pub(super) fn reopen_stranded_ranks(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE smasters SET revoked_at = NULL
         WHERE revoked_at IS NOT NULL
           AND principal_id IN (SELECT id FROM principals
                                WHERE disabled_at IS NULL AND building_role = 'smaster')",
        [],
    )
}

/// A live Smaster as the registry and the Hub's in-memory map hold it. The
/// code is not part of it: `secret_hash` is what a presented code is hashed
/// to and looked up by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmasterRecord {
    pub secret_hash: String,
    pub principal_id: String,
    pub management_id: String,
    pub name: String,
}

/// What the Smaster registry keeps about one code, taken while the code is
/// in hand: when it is minted (`minted`: a random principal), or when a
/// v0.13.0 registry that still held it is migrated
/// (`rederived_for_migration`: v0.13.0's own derivations, so an existing
/// Smaster keeps the same principal, management id and credential).
pub(crate) struct SmasterIds {
    pub secret_hash: String,
    pub principal_id: String,
    pub management_id: String,
    pub credential_id: String,
    pub fingerprint: String,
}

impl SmasterIds {
    /// The ids of a Smaster code minted now: the management id, the
    /// credential and the hash come from the code; the principal is new and
    /// random (`new_principal_id`), so it cannot be computed from the code.
    pub(crate) fn minted(code: &str) -> Self {
        Self {
            principal_id: new_principal_id(),
            ..Self::rederived_for_migration(code)
        }
    }

    /// The ids of a free key claimed as a Smaster, from the key's hash (the
    /// key itself is not stored): a random principal, and management and
    /// credential ids no other key can share.
    pub(crate) fn for_free_key(key_hash: &str, fingerprint: &str) -> Self {
        let source = format!("free:{key_hash}");
        Self {
            secret_hash: key_hash.to_string(),
            principal_id: new_principal_id(),
            management_id: hashed_id("smid_", &source),
            credential_id: hashed_id("cr_", &source),
            fingerprint: fingerprint.to_string(),
        }
    }

    /// The registry's record of these ids for `name`.
    fn record(&self, name: &str) -> SmasterRecord {
        SmasterRecord {
            secret_hash: self.secret_hash.clone(),
            principal_id: self.principal_id.clone(),
            management_id: self.management_id.clone(),
            name: name.to_string(),
        }
    }

    /// FOR MIGRATIONS ONLY. Every id versions up to 0.28 derived from a
    /// code, the principal included, so a registry row written then is
    /// rebuilt naming the principal it always named. Never mint with it: a
    /// principal minted now is `minted`'s random one.
    pub(crate) fn rederived_for_migration(code: &str) -> Self {
        let source = format!("smaster:{code}");
        Self {
            secret_hash: secret_hash(code),
            principal_id: hashed_id("pr_", &source),
            management_id: hashed_id("smid_", &source),
            credential_id: hashed_id("cr_", &source),
            fingerprint: super::keys::fingerprint(code),
        }
    }
}
