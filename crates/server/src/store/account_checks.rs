//! Account checks: something an account is missing, found by a check and told to its person once, by Loca.
//!
//! A check has an id, a condition over a live account (`missing`, SQL over
//! `principals p`), a notice, and the page action that opens what to fix.
//! Each person is told at most once per check, ever: the once-key
//! `account-check:<id>:<principal>` is a row of `account_checks`, written in
//! the same transaction as the notice, as Care's arrival lines are one
//! stored row per person. Clearing and later fixing the thing again never
//! sends it twice. A second check is one more entry in `ACCOUNT_CHECKS`.

use rusqlite::{params, Connection};

use super::notifications::{insert_notification, NewNotification};
use super::Store;

/// New tables only: the once-keys of the notices sent.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS account_checks (
        once_key TEXT PRIMARY KEY,
        principal_id TEXT NOT NULL,
        notified_at INTEGER NOT NULL
    );
"#;

/// One thing an account may be missing.
pub struct AccountCheck {
    pub id: &'static str,
    /// True, as SQL over `principals p`, when the live account lacks it.
    pub missing: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    /// What the notice's button does in the page (`notifications.js`).
    pub action: &'static str,
}

/// The checks, run in this order. One today.
pub const ACCOUNT_CHECKS: &[AccountCheck] = &[AccountCheck {
    id: "email",
    // The Master is not asked: their account is recovered with the root key
    // and a pairing code, never with a free key.
    missing: "p.kind = 'human' AND p.building_role <> 'master'
              AND NOT EXISTS(SELECT 1 FROM principal_emails e WHERE e.principal_id = p.id)",
    title: "Your profile has no e-mail",
    body: "From Loca: your profile is missing your e-mail. Add it in Profile: it is how your account is found again if you sign out or lose your key. Only you, the Master and the Smasters see it; Loca sends no e-mail.",
    action: "profile-email",
}];

/// A notice a check sent: to whom, and which check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckNotice {
    pub principal_id: String,
    pub check: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub id: i64,
}

/// The page action of a notice whose stored audience names a check
/// (`{"person": …, "check": "<id>"}`), for the reader's list.
pub fn account_check_action(audience: &str) -> Option<&'static str> {
    let stored: serde_json::Value = serde_json::from_str(audience).ok()?;
    let id = stored.get("check")?.as_str()?;
    ACCOUNT_CHECKS
        .iter()
        .find(|check| check.id == id)
        .map(|check| check.action)
}

/// Run every check for one live account (`Some`) or for all of them, in
/// one transaction: each account that lacks something and was never told
/// about it gets the notice and its once-key. Returns who was told.
pub(super) fn run_account_checks(
    conn: &mut Connection,
    only: Option<&str>,
    now: u64,
) -> rusqlite::Result<Vec<CheckNotice>> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut told = Vec::new();
    for check in ACCOUNT_CHECKS {
        let prefix = format!("account-check:{}:", check.id);
        let people: Vec<(String, String)> = tx
            .prepare(&format!(
                "SELECT p.id, p.display_name FROM principals p
                 WHERE p.disabled_at IS NULL AND (?1 IS NULL OR p.id = ?1) AND ({})
                   AND NOT EXISTS(SELECT 1 FROM account_checks c WHERE c.once_key = ?2 || p.id)
                 ORDER BY p.id",
                check.missing
            ))?
            .query_map(params![only, prefix], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (principal_id, name) in people {
            let audience = serde_json::json!({ "person": name, "check": check.id }).to_string();
            let id = insert_notification(
                &tx,
                &NewNotification {
                    sender_principal: "loca",
                    sender_name: "Loca",
                    audience: &audience,
                    title: check.title,
                    body: check.body,
                    created_at: now,
                },
                std::slice::from_ref(&principal_id),
            )?;
            tx.execute(
                "INSERT INTO account_checks (once_key, principal_id, notified_at) VALUES (?1, ?2, ?3)",
                params![format!("{prefix}{principal_id}"), principal_id, now as i64],
            )?;
            told.push(CheckNotice {
                principal_id,
                check: check.id,
                title: check.title,
                body: check.body,
                id,
            });
        }
    }
    tx.commit()?;
    Ok(told)
}

impl Store {
    /// `run_account_checks` on this store; nothing without a database.
    pub fn check_accounts(
        &self,
        only: Option<&str>,
        now: u64,
    ) -> rusqlite::Result<Vec<CheckNotice>> {
        let Some(mut c) = self.conn() else {
            return Ok(Vec::new());
        };
        run_account_checks(&mut c, only, now)
    }
}
