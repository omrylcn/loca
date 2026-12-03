//! A person's e-mail on disk: the address a human account is found again by, one per account and one account per address.
//!
//! Removed accounts keep theirs. The address lives in its own table, never in `principals`, so no read of
//! a profile, a roster or `whoami` can carry it by accident
//! (`PrincipalIdentity` is serialised to many of them). Loca sends no mail
//! and verifies nothing: an address is what its account's owner, or the
//! Master, typed. Rows are never deleted when an account is removed, so an
//! address stays tied to the account that had it until the Master moves it.

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::identity::parse_building_role;
use super::{BuildingRole, Store};

/// New tables only: an older database opens with no address on anyone.
/// `email_changes` holds when a person's own change was tried (never the
/// address): the count their own changes are limited by.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS principal_emails (
        principal_id TEXT PRIMARY KEY REFERENCES principals(id),
        email TEXT NOT NULL UNIQUE,
        set_by_principal TEXT,
        set_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS email_changes (
        principal_id TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS email_changes_recent ON email_changes(principal_id, at);
"#;

/// Whether the account behind an address can sign in today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    Active,
    /// A member the Master suspended: it comes back with Resume.
    Suspended,
    /// Removed, revoked or left: it never comes back.
    Removed,
}

/// The account an address belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailHolder {
    pub principal_id: String,
    pub display_name: String,
    pub role: BuildingRole,
    pub state: AccountState,
    /// A person (an agent has no e-mail and is never matched).
    pub human: bool,
    /// The account's address, if it has one.
    pub email: Option<String>,
}

/// A change of one account's address.
pub struct EmailChange<'a> {
    pub principal_id: &'a str,
    /// The normalised address, or `None` to clear it.
    pub email: Option<&'a str>,
    /// Who typed it: the person, the Master; `None` at the door.
    pub by_principal: Option<&'a str>,
    pub at: u64,
    /// The person's own change: at most `max` tries within `window_ms`,
    /// refused ones counted too. `None` for the Master's.
    pub limit: Option<(u32, u64)>,
}

/// What a change did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailSet {
    Set,
    /// Another account holds the address; nothing changed.
    Taken,
    /// An agent, or no live account: agents have no e-mail.
    NotAPerson,
    /// Too many tries; the next fits in `retry_after_ms`.
    Limited {
        retry_after_ms: u64,
    },
}

/// The holder of `email`, read inside `tx`.
pub(super) fn holder_in(tx: &Connection, email: &str) -> rusqlite::Result<Option<EmailHolder>> {
    account_where(tx, "e.email = ?1", email)
}

/// The account `principal_id`, with or without an address, read inside
/// `tx`.
pub(super) fn account_in(
    tx: &Connection,
    principal_id: &str,
) -> rusqlite::Result<Option<EmailHolder>> {
    account_where(tx, "p.id = ?1", principal_id)
}

fn account_where(
    tx: &Connection,
    filter: &str,
    value: &str,
) -> rusqlite::Result<Option<EmailHolder>> {
    tx.query_row(
        &format!(
            "SELECT p.id, p.display_name, p.building_role,
                    CASE WHEN p.disabled_at IS NULL THEN 0
                         WHEN EXISTS(SELECT 1 FROM members m
                                     JOIN member_suspensions s ON s.member_id = m.id
                                     WHERE m.principal_id = p.id AND m.revoked_at IS NULL) THEN 1
                         ELSE 2 END,
                    p.kind = 'human', e.email
             FROM principals p LEFT JOIN principal_emails e ON e.principal_id = p.id
             WHERE {filter}"
        ),
        params![value],
        |row| {
            let role: String = row.get(2)?;
            let state: i64 = row.get(3)?;
            Ok(EmailHolder {
                principal_id: row.get(0)?,
                display_name: row.get(1)?,
                role: parse_building_role(&role),
                state: match state {
                    0 => AccountState::Active,
                    1 => AccountState::Suspended,
                    _ => AccountState::Removed,
                },
                human: row.get(4)?,
                email: row.get(5)?,
            })
        },
    )
    .optional()
}

/// Write `email` as `principal_id`'s inside `tx` (the door's new account, a
/// free key's approval). The caller has checked nobody else holds it; the
/// UNIQUE index refuses a race. The account check's notice that the e-mail
/// was missing (`account_checks.rs`) is read from then on: it is no longer
/// true, and the badge must not say otherwise.
pub(super) fn write_email(
    tx: &Transaction<'_>,
    principal_id: &str,
    email: &str,
    by_principal: Option<&str>,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO principal_emails (principal_id, email, set_by_principal, set_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(principal_id) DO UPDATE SET email = excluded.email,
             set_by_principal = excluded.set_by_principal, set_at = excluded.set_at",
        params![principal_id, email, by_principal, at as i64],
    )?;
    tx.execute(
        "UPDATE notification_receipts SET read_at = ?2
         WHERE principal_id = ?1 AND read_at IS NULL
           AND notification_id IN (SELECT id FROM notifications
                                   WHERE sender_principal = 'loca'
                                     AND json_extract(audience, '$.check') = 'email')",
        params![principal_id, at as i64],
    )
    .map(|_| ())
}

/// How long ago the oldest counted try was, when `max` tries fill the
/// window: the wait until the next fits.
fn over_limit(
    tx: &Transaction<'_>,
    principal_id: &str,
    (max, window_ms): (u32, u64),
    at: u64,
) -> rusqlite::Result<Option<u64>> {
    let since = at.saturating_sub(window_ms) as i64;
    let mut stmt = tx.prepare(
        "SELECT at FROM email_changes WHERE principal_id = ?1 AND at > ?2 ORDER BY at DESC",
    )?;
    let recent: Vec<i64> = stmt
        .query_map(params![principal_id, since], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(recent.get(max.saturating_sub(1) as usize).map(|oldest| {
        (*oldest as u64)
            .saturating_add(window_ms)
            .saturating_sub(at)
            .max(1)
    }))
}

impl Store {
    /// The address of `principal_id`, if it has one.
    pub fn email_of(&self, principal_id: &str) -> rusqlite::Result<Option<String>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "SELECT email FROM principal_emails WHERE principal_id = ?1",
            params![principal_id],
            |row| row.get(0),
        )
        .optional()
    }

    /// The account holding `email` (normalised), removed ones included.
    pub fn email_holder(&self, email: &str) -> rusqlite::Result<Option<EmailHolder>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        holder_in(&c, email)
    }

    /// The account `principal_id`, with its address if it has one.
    pub fn account(&self, principal_id: &str) -> rusqlite::Result<Option<EmailHolder>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        account_in(&c, principal_id)
    }

    /// Every live account's address, for People: `(principal_id, email)`.
    pub fn live_emails(&self) -> rusqlite::Result<Vec<(String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare(
            "SELECT e.principal_id, e.email FROM principal_emails e
             JOIN principals p ON p.id = e.principal_id
             WHERE p.disabled_at IS NULL OR EXISTS(
                 SELECT 1 FROM members m JOIN member_suspensions s ON s.member_id = m.id
                 WHERE m.principal_id = p.id AND m.revoked_at IS NULL)
             ORDER BY e.principal_id",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// Set, change or clear one human account's address, in one IMMEDIATE
    /// transaction: the holder is read and the row written under the same
    /// write lock. A person's own try counts against their limit whether it
    /// is refused or not, so the limit bounds how many addresses can be
    /// tested this way.
    pub fn set_email(&self, change: &EmailChange<'_>) -> rusqlite::Result<EmailSet> {
        let Some(mut c) = self.conn() else {
            return Ok(EmailSet::NotAPerson);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let human: bool = tx
            .query_row(
                "SELECT kind = 'human' FROM principals WHERE id = ?1",
                params![change.principal_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false);
        if !human {
            return Ok(EmailSet::NotAPerson);
        }
        if let Some(limit) = change.limit {
            if let Some(retry_after_ms) = over_limit(&tx, change.principal_id, limit, change.at)? {
                return Ok(EmailSet::Limited { retry_after_ms });
            }
            tx.execute(
                "INSERT INTO email_changes (principal_id, at) VALUES (?1, ?2)",
                params![change.principal_id, change.at as i64],
            )?;
        }
        let outcome = match change.email {
            Some(email) => match holder_in(&tx, email)? {
                Some(holder) if holder.principal_id != change.principal_id => EmailSet::Taken,
                _ => {
                    write_email(
                        &tx,
                        change.principal_id,
                        email,
                        change.by_principal,
                        change.at,
                    )?;
                    EmailSet::Set
                }
            },
            None => {
                tx.execute(
                    "DELETE FROM principal_emails WHERE principal_id = ?1",
                    params![change.principal_id],
                )?;
                EmailSet::Set
            }
        };
        tx.commit()?;
        Ok(outcome)
    }
}

/// What a store opening does for keys, once every account is written: it
/// logs the start-up check's counts (`free_keys::key_upkeep_counts`), and
/// never stops the opening. (Who lacks an e-mail is told by the account
/// checks the Hub runs when it starts, `account_checks.rs`.)
pub(super) fn open_upkeep(conn: &mut Connection, now: u64) {
    match super::free_keys::key_upkeep_counts(conn, now) {
        Ok((0, free)) => tracing::info!(free, "every key belongs to an account; free keys waiting"),
        Ok((orphans, free)) => tracing::warn!(
            orphans,
            free,
            "keys whose account is missing; they open nothing"
        ),
        Err(error) => tracing::warn!(%error, "could not count keys and accounts at start"),
    }
}
