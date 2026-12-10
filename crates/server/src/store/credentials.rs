//! A principal's keys (credentials): listing them, issuing one, revoking
//! one. A key only proves who someone is; issuing or revoking keys never
//! changes the principal, its rank, its seats or its history.
//!
//! One path writes a key for an existing principal (`insert_credential`): a
//! person making their own under Profile → Keys, the Master giving someone
//! a new one (`issue_credential`), and an invite's set-up claiming one
//! (`claims.rs`). They differ only in who gives it, whether the person's
//! other keys end, and whether the person is told.

use rusqlite::{params, OptionalExtension};

use super::notifications::{insert_notification, NewNotification, NotificationRow};
use super::{hashed_id, secret_hash, CredentialError, CredentialSummary, Store};

/// A key to write for `principal_id`. `secret` is the key itself, in hand
/// only here; the store keeps its hash.
pub struct CredentialGrant<'a> {
    pub principal_id: &'a str,
    pub label: &'a str,
    pub secret: &'a str,
    pub at: u64,
    /// Someone other than the holder gives it (the Master); `None` when the
    /// person makes it for themself.
    pub given: Option<GivenKey<'a>>,
}

/// What a key given by someone else carries with it.
pub struct GivenKey<'a> {
    /// Who gave it, recorded on the key (`credentials.issued_by_principal`).
    pub by_principal: &'a str,
    /// Their name as the person's notification shows it.
    pub by_name: &'a str,
    /// End the person's other keys, and the sessions taken with them.
    pub end_others: bool,
    /// At most `max` keys given to one person within `window_ms`.
    pub max: u32,
    pub window_ms: u64,
    /// The stored audience of the notice to the person (JSON text).
    pub audience: &'a str,
    /// The notice's title and body, from how many keys and sessions ended.
    pub tell: &'a dyn Fn(usize, usize) -> (String, String),
    /// The person's seats, re-issued when `end_others` (see `Reseat`).
    pub reseat: &'a [Reseat],
}

/// A seat whose invites end when a key is given with `end_others`, and the
/// fresh invite (`token`, its record) that keeps the seat.
pub struct Reseat {
    /// The hashes of the seat's live invites.
    pub ended: Vec<String>,
    pub fresh: super::InviteRecord,
    pub token: String,
}

/// A live key and what its holder keeps if it ends (`Store::key_standing`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStanding {
    pub principal_id: String,
    pub given_by_master: bool,
    pub others_live: usize,
    pub ever_used: bool,
}

/// What issuing wrote and ended.
#[derive(Debug, Clone)]
pub struct IssuedCredential {
    pub credential: CredentialSummary,
    /// The person's other keys that were live and now are not.
    pub ended_credentials: Vec<String>,
    /// Their sessions (the hashes the Hub keys sessions by) that ended.
    pub ended_sessions: Vec<String>,
    /// The fresh invites written for the person's seats (their hashes).
    pub reseated: Vec<String>,
    /// The notice the person was given, when someone else gave the key.
    pub notification: Option<NotificationRow>,
}

impl Store {
    pub fn list_credentials(&self, principal_id: &str) -> Vec<CredentialSummary> {
        let Some(c) = self.conn() else {
            return Vec::new();
        };
        let mut output = Vec::new();
        if let Ok(mut stmt) = c.prepare(
            "SELECT id, label, created_at, last_used_at, revoked_at,
                    COALESCE(legacy_source LIKE 'admin:%', 0),
                    issued_by_principal IS NOT NULL
             FROM credentials WHERE principal_id = ?1
             ORDER BY created_at, id",
        ) {
            if let Ok(rows) = stmt.query_map(params![principal_id], |row| {
                Ok(CredentialSummary {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    created_at: row.get(2)?,
                    last_used_at: row.get(3)?,
                    revoked_at: row.get(4)?,
                    root_recovery: row.get::<_, i64>(5)? != 0,
                    issued_by_master: row.get::<_, i64>(6)? != 0,
                })
            }) {
                output.extend(rows.flatten());
            }
        }
        output
    }

    /// A key the person makes for themself, for the store's own tests: the
    /// server makes one through `issue_credential` (`Hub::create_profile_credential`).
    #[cfg(test)]
    pub fn create_credential(
        &self,
        principal_id: &str,
        label: &str,
        secret: &str,
        at: u64,
    ) -> Result<CredentialSummary, CredentialError> {
        self.issue_credential(&CredentialGrant {
            principal_id,
            label,
            secret,
            at,
            given: None,
        })
        .map(|issued| issued.credential)
    }

    pub fn revoke_credential(
        &self,
        principal_id: &str,
        credential_id: &str,
        at: u64,
    ) -> Result<(), CredentialError> {
        let Some(mut c) = self.conn() else {
            return Err(CredentialError::Storage);
        };
        let tx = c.transaction().map_err(|_| CredentialError::Storage)?;
        let row: Option<(Option<String>, Option<u64>)> = tx
            .query_row(
                "SELECT legacy_source, revoked_at FROM credentials
                 WHERE id = ?1 AND principal_id = ?2",
                params![credential_id, principal_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| CredentialError::Storage)?;
        let Some((legacy_source, revoked_at)) = row else {
            return Err(CredentialError::NotFound);
        };
        if legacy_source
            .as_deref()
            .is_some_and(|source| source.starts_with("admin:"))
        {
            return Err(CredentialError::RootRecovery);
        }
        if revoked_at.is_some() {
            return Err(CredentialError::NotFound);
        }
        tx.execute(
            "UPDATE credentials SET revoked_at = ?3
             WHERE id = ?1 AND principal_id = ?2 AND revoked_at IS NULL",
            params![credential_id, principal_id, at],
        )
        .map_err(|_| CredentialError::Storage)?;
        tx.execute(
            "UPDATE principal_sessions SET revoked_at = ?2
             WHERE credential_id = ?1 AND revoked_at IS NULL",
            params![credential_id, at],
        )
        .map_err(|_| CredentialError::Storage)?;
        tx.commit().map_err(|_| CredentialError::Storage)
    }

    /// Write a key for a live principal, in one transaction: the key, who
    /// gave it, and, when someone else gave it, the notice that tells the
    /// person. With `end_others`, everything the person's other keys opened
    /// ends in the same transaction: those keys, every session taken with
    /// them, the clear-text copies of keys their invites claimed, and every
    /// invite of the person, each live seat getting a fresh invite instead
    /// (`GivenKey::reseat`). A key given by someone else counts against
    /// `GivenKey::max`; a principal that is disabled (suspended, removed) or
    /// unknown gets none (`NotLive`), and the Master's own keys are never
    /// ended here (`RootRecovery`).
    pub fn issue_credential(
        &self,
        grant: &CredentialGrant<'_>,
    ) -> Result<IssuedCredential, CredentialError> {
        let storage = |_| CredentialError::Storage;
        let Some(mut c) = self.conn() else {
            return Err(CredentialError::Storage);
        };
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage)?;
        if let Some(given) = &grant.given {
            if principal_role(&tx, grant.principal_id)
                .map_err(storage)?
                .as_deref()
                == Some("master")
            {
                return Err(CredentialError::RootRecovery);
            }
            check_given_limit(&tx, grant, given)?;
        }
        let credential = insert_credential(&tx, grant)?;
        let mut issued = IssuedCredential {
            credential,
            ended_credentials: Vec::new(),
            ended_sessions: Vec::new(),
            reseated: Vec::new(),
            notification: None,
        };
        let Some(given) = &grant.given else {
            tx.commit().map_err(storage)?;
            return Ok(issued);
        };
        if given.end_others {
            end_other_keys(&tx, grant, given, &mut issued).map_err(storage)?;
        }
        let (title, body) =
            (given.tell)(issued.ended_credentials.len(), issued.ended_sessions.len());
        issued.notification = Some(
            insert_notification(
                &tx,
                &NewNotification {
                    sender_principal: given.by_principal,
                    sender_name: given.by_name,
                    audience: given.audience,
                    title: &title,
                    body: &body,
                    created_at: grant.at,
                },
                &[grant.principal_id.to_string()],
            )
            .map_err(storage)?,
        );
        tx.commit().map_err(storage)?;
        Ok(issued)
    }

    /// A live key and what its holder keeps if it ends: the principal,
    /// whether the Master gave it, how many of their other keys are live,
    /// and whether any of their keys was ever used. `None` for a key that is
    /// not live.
    pub fn key_standing(&self, credential_id: &str) -> rusqlite::Result<Option<KeyStanding>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT c.principal_id, c.issued_by_principal IS NOT NULL,
                    (SELECT COUNT(*) FROM credentials o
                     WHERE o.principal_id = c.principal_id AND o.id <> c.id AND o.revoked_at IS NULL),
                    EXISTS(SELECT 1 FROM credentials u
                           WHERE u.principal_id = c.principal_id AND u.last_used_at IS NOT NULL)
             FROM credentials c WHERE c.id = ?1 AND c.revoked_at IS NULL",
            params![credential_id],
            |r| {
                Ok(KeyStanding {
                    principal_id: r.get(0)?,
                    given_by_master: r.get(1)?,
                    others_live: r.get::<_, i64>(2)?.max(0) as usize,
                    ever_used: r.get(3)?,
                })
            },
        )
        .optional()
    }

    /// Is there a principal with this id at all, live or not?
    pub fn principal_exists(&self, principal_id: &str) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM principals WHERE id = ?1)",
            params![principal_id],
            |row| row.get(0),
        )
    }
}

/// The building role of a live principal, `None` when it is disabled or
/// unknown.
fn principal_role(
    tx: &rusqlite::Transaction<'_>,
    principal_id: &str,
) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        "SELECT building_role FROM principals WHERE id = ?1 AND disabled_at IS NULL",
        params![principal_id],
        |row| row.get(0),
    )
    .optional()
}

/// The core every new key of an existing principal goes through, inside the
/// caller's transaction: the principal must be live, and the key is written
/// with who gave it. A person's own key (Profile → Keys), a key the Master
/// gives and a key an invite's set-up claims (`claims.rs`) all come here.
pub(super) fn insert_credential(
    tx: &rusqlite::Transaction<'_>,
    grant: &CredentialGrant<'_>,
) -> Result<CredentialSummary, CredentialError> {
    let storage = |_| CredentialError::Storage;
    if principal_role(tx, grant.principal_id)
        .map_err(storage)?
        .is_none()
    {
        return Err(CredentialError::NotLive);
    }
    let id = hashed_id("cr_", &format!("credential:{}", grant.secret));
    tx.execute(
        "INSERT INTO credentials
         (id, principal_id, label, secret_hash, created_at, last_used_at, revoked_at,
          legacy_source, issued_by_principal)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, ?6)",
        params![
            id,
            grant.principal_id,
            grant.label,
            secret_hash(grant.secret),
            grant.at,
            grant.given.as_ref().map(|given| given.by_principal)
        ],
    )
    .map_err(storage)?;
    Ok(CredentialSummary {
        id,
        label: grant.label.to_string(),
        created_at: grant.at,
        last_used_at: None,
        revoked_at: None,
        root_recovery: false,
        issued_by_master: grant.given.is_some(),
    })
}

/// Refuse a key given to a person who was given `max` within the window.
fn check_given_limit(
    tx: &rusqlite::Transaction<'_>,
    grant: &CredentialGrant<'_>,
    given: &GivenKey<'_>,
) -> Result<(), CredentialError> {
    let recent: Vec<u64> = tx
        .prepare(
            "SELECT created_at FROM credentials
             WHERE principal_id = ?1 AND issued_by_principal IS NOT NULL AND created_at > ?2
             ORDER BY created_at DESC LIMIT ?3",
        )
        .and_then(|mut st| {
            st.query_map(
                params![
                    grant.principal_id,
                    grant.at.saturating_sub(given.window_ms),
                    i64::from(given.max)
                ],
                |row| row.get(0),
            )?
            .collect()
        })
        .map_err(|_| CredentialError::Storage)?;
    if recent.len() as u64 >= u64::from(given.max) {
        let oldest = recent.last().copied().unwrap_or(grant.at);
        return Err(CredentialError::RateLimited {
            retry_after_ms: oldest
                .saturating_add(given.window_ms)
                .saturating_sub(grant.at)
                .max(1),
        });
    }
    Ok(())
}

/// End everything the person's other keys opened (see `issue_credential`).
fn end_other_keys(
    tx: &rusqlite::Transaction<'_>,
    grant: &CredentialGrant<'_>,
    given: &GivenKey<'_>,
    issued: &mut IssuedCredential,
) -> rusqlite::Result<()> {
    let (principal, kept, at) = (grant.principal_id, issued.credential.id.as_str(), grant.at);
    issued.ended_credentials = tx
        .prepare(
            "SELECT id FROM credentials
             WHERE principal_id = ?1 AND id <> ?2 AND revoked_at IS NULL",
        )?
        .query_map(params![principal, kept], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    issued.ended_sessions = tx
        .prepare(
            "SELECT id FROM principal_sessions
             WHERE principal_id = ?1 AND credential_id <> ?2 AND revoked_at IS NULL
               AND expires_at > ?3",
        )?
        .query_map(params![principal, kept, at], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute(
        "UPDATE credentials SET revoked_at = ?3
         WHERE principal_id = ?1 AND id <> ?2 AND revoked_at IS NULL",
        params![principal, kept, at],
    )?;
    tx.execute(
        "UPDATE principal_sessions SET revoked_at = ?3
         WHERE principal_id = ?1 AND credential_id <> ?2 AND revoked_at IS NULL",
        params![principal, kept, at],
    )?;
    // The clear-text copies of keys the person's invites claimed: those keys
    // just ended, so their copies go now, not at their deadline.
    let cleared = tx.execute(
        "UPDATE membership_claims SET delivery_token = NULL, expired_at = COALESCE(expired_at, ?2)
         WHERE delivery_token IS NOT NULL
           AND credential_id IN (SELECT id FROM credentials WHERE principal_id = ?1)",
        params![principal, at],
    )?;
    if cleared > 0 {
        super::migrations::record_owed_checkpoint(tx)?;
    }
    // Every invite of the person ends: an invite is a bearer of the seat, and
    // whoever held the old keys may hold one too. A seat still live gets a
    // fresh invite in the same transaction (delivered to the new key over the
    // Lobby, as a call is); anything else of the person's simply ends.
    for seat in given.reseat {
        let ended = seat
            .ended
            .iter()
            .map(|hash| {
                tx.execute(
                    "UPDATE invites SET revoked_at = ?2 WHERE secret_hash = ?1 AND revoked_at IS NULL",
                    params![hash, at as i64],
                )
            })
            .sum::<rusqlite::Result<usize>>()?;
        if ended > 0 && Store::require_unsealed_room(tx, &seat.fresh.room).is_ok() {
            super::identity::insert_issued_invite(tx, &seat.fresh, &seat.token)?;
            issued.reseated.push(seat.fresh.secret_hash.clone());
        }
    }
    tx.execute(
        "UPDATE invites SET revoked_at = ?2
         WHERE revoked_at IS NULL
           AND member_id IN (SELECT id FROM members WHERE principal_id = ?1)
           AND secret_hash NOT IN (SELECT value FROM json_each(?3))",
        params![
            principal,
            at as i64,
            serde_json::to_string(&issued.reseated).unwrap_or_else(|_| "[]".into())
        ],
    )?;
    Ok(())
}

/// The rank key of `new`: the credential `new.credential_id` of principal
/// `new.id`, hashed to `key_hash` and marked with its role. A Master Agent
/// made from an agent already in the Building gets only this, under its own
/// principal (`master_agent_promotion.rs`).
pub(super) fn insert_rank_credential(
    tx: &rusqlite::Transaction<'_>,
    new: &super::identity::NewPrincipal<'_>,
    key_hash: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO credentials
         (id, principal_id, label, secret_hash, created_at, last_used_at, revoked_at, legacy_source)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, ?6)",
        params![
            new.credential_id,
            new.id,
            new.label,
            key_hash,
            new.at,
            format!("{}:{key_hash}", new.role)
        ],
    )?;
    Ok(())
}
