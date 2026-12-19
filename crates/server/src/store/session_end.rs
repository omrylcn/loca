//! The reason a stored principal session has ended, in words for the server's log.

use rusqlite::{params, OptionalExtension};

use super::Store;

impl Store {
    /// Which condition of `principal_session_active_by_hash` the session whose
    /// token hashes to `hash` fails at `now`, with its time. Read only to name
    /// an ending in the log, never to decide one; it names no secret.
    pub fn why_session_ended(&self, hash: &str, now: u64) -> String {
        let Some(c) = self.conn() else {
            return "no storage".into();
        };
        let row = c
            .query_row(
                "SELECT s.created_at, s.expires_at, s.revoked_at,
                        c.id IS NOT NULL, c.revoked_at, c.principal_id = s.principal_id,
                        p.id IS NOT NULL, p.disabled_at
                 FROM principal_sessions s
                 LEFT JOIN credentials c ON c.id = s.credential_id
                 LEFT JOIN principals p ON p.id = s.principal_id
                 WHERE s.id = ?1",
                params![hash],
                |r| {
                    Ok(Ended {
                        created_at: r.get(0)?,
                        expires_at: r.get(1)?,
                        revoked_at: r.get(2)?,
                        key_found: r.get(3)?,
                        key_revoked_at: r.get(4)?,
                        key_is_the_persons: r.get::<_, Option<bool>>(5)?.unwrap_or(false),
                        person_found: r.get(6)?,
                        person_disabled_at: r.get(7)?,
                    })
                },
            )
            .optional();
        match row {
            Err(error) => format!("its row could not be read: {error}"),
            Ok(None) => "storage holds no row for it".into(),
            Ok(Some(ended)) => ended.reasons(now),
        }
    }
}

/// One stored session's row, as `why_session_ended` reads it.
struct Ended {
    created_at: u64,
    expires_at: u64,
    revoked_at: Option<u64>,
    key_found: bool,
    key_revoked_at: Option<u64>,
    key_is_the_persons: bool,
    person_found: bool,
    person_disabled_at: Option<u64>,
}

impl Ended {
    /// Every failed condition, times in milliseconds since the session was
    /// taken, so the line can be read against the requests around it.
    fn reasons(&self, now: u64) -> String {
        let since = |at: u64| at as i64 - self.created_at as i64;
        let mut reasons = Vec::new();
        if let Some(at) = self.revoked_at {
            reasons.push(format!(
                "revoked in storage {} ms after it was taken",
                since(at)
            ));
        }
        if self.expires_at <= now {
            reasons.push(format!(
                "expired {} ms after it was taken",
                since(self.expires_at)
            ));
        }
        match (self.key_found, self.key_revoked_at) {
            (false, _) => reasons.push("its key is not in storage".into()),
            (true, Some(at)) => reasons.push(format!("its key was revoked at {} ms", since(at))),
            (true, None) if !self.key_is_the_persons => {
                reasons.push("its key belongs to another person".into())
            }
            _ => {}
        }
        match (self.person_found, self.person_disabled_at) {
            (false, _) => reasons.push("its person is not in storage".into()),
            (true, Some(at)) => {
                reasons.push(format!("its person was disabled at {} ms", since(at)))
            }
            _ => {}
        }
        if reasons.is_empty() {
            return "storage said it ended; its row now stands".into();
        }
        reasons.join("; ")
    }
}
