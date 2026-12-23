//! Building memberships on disk: admitting, suspending, resuming and revoking a member.
use super::identity::{insert_member_record, MemberIds};
use super::{params, MemberRecord, OptionalExtension, Store};

impl Store {
    /// Record a newly admitted membership. The key is in hand only here, in
    /// the request that mints it: its hash, management id and credential id
    /// are derived from it now and the principal is a new random one
    /// (`MemberIds::minted`), both bound in the same transaction; the key
    /// itself is not stored.
    pub fn add_member(
        &self,
        key: &str,
        name: &str,
        kind: &str,
        joined_at: u64,
        admitted_by: &str,
    ) -> rusqlite::Result<MemberRecord> {
        self.add_member_with(
            key,
            (name, kind),
            (joined_at, admitted_by),
            Default::default(),
        )
        .map(|(record, _)| record)
    }

    /// `add_member`, and what `with` names beside it in the same
    /// transaction (`admitted_with_in`: the new agent's coworker, its
    /// Outbox): a human no longer active, or an Outbox that cannot be
    /// written, writes nothing at all (an error). The notices the relation
    /// gave.
    #[allow(clippy::type_complexity)]
    pub fn add_member_with(
        &self,
        key: &str,
        (name, kind): (&str, &str),
        (joined_at, admitted_by): (u64, &str),
        with: super::coworkers::manage::AdmittedWith<'_>,
    ) -> rusqlite::Result<(MemberRecord, Vec<(String, super::NotificationRow)>)> {
        let ids = MemberIds::minted(key);
        let mut record = MemberRecord {
            id: ids.id.clone(),
            secret_hash: ids.secret_hash.clone(),
            principal_id: None,
            name: name.to_string(),
            kind: kind.to_string(),
            joined_at,
            admitted_by: admitted_by.to_string(),
        };
        let Some(mut c) = self.conn() else {
            return Ok((record, Vec::new()));
        };
        let tx = c.transaction()?;
        let principal_id =
            insert_member_record(&tx, "members", &ids, &record, None, "Member access")?;
        record.principal_id = Some(principal_id);
        let told = super::admission::admitted_with_in(&tx, &record, with, joined_at)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "add_member failed"))?;
        Ok((record, told))
    }
    /// Revoke a building identity, every invite derived from it, every
    /// Operator seat its principal holds, its picture, the seats it kept at
    /// loca tables and every coworker relation it is a side of, atomically.
    pub fn revoke_member_cascade(&self, member_id: &str, at: u64) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        end_membership(&tx, member_id, at)?;
        tx.execute(
            "UPDATE principals SET disabled_at = ?2
             WHERE disabled_at IS NULL AND id IN
                 (SELECT principal_id FROM members WHERE id = ?1)",
            params![member_id, at],
        )?;
        let principal: Option<String> = tx
            .query_row(
                "SELECT principal_id FROM members WHERE id = ?1",
                params![member_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if let Some(principal) = principal {
            super::profile_picture::clear_picture_in(&tx, &principal)?;
            super::coworkers::forget_coworkers_in(&tx, &principal, at)?;
            super::rank_seats::forget_seats_in(&tx, &principal)?;
        }
        tx.commit()
            .inspect_err(|e| tracing::error!(error = %e, "revoke_member_cascade failed"))
    }
    /// Persist the access cutoff before the Hub disconnects live sockets.
    /// Credentials and principal IDs survive; existing sessions, invites and
    /// Operator seats do not, and resuming revives none of them. `member_id`
    /// is the membership's id (`mbid_`).
    pub fn suspend_member(&self, member_id: &str, reason: &str, at: u64) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let principal: Option<String> = tx
            .query_row(
                "SELECT p.id FROM members m JOIN principals p ON p.id = m.principal_id
             WHERE m.id = ?1 AND m.revoked_at IS NULL AND p.building_role = 'member'",
                params![member_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(principal) = principal else {
            return Ok(false);
        };
        tx.execute("INSERT OR IGNORE INTO member_suspensions(member_id, suspended_at, reason) VALUES (?1, ?2, ?3)", params![member_id, at, reason])?;
        tx.execute(
            "UPDATE principals SET disabled_at = ?2 WHERE id = ?1 AND disabled_at IS NULL",
            params![principal, at],
        )?;
        tx.execute("UPDATE principal_sessions SET revoked_at = ?2 WHERE principal_id = ?1 AND revoked_at IS NULL", params![principal, at])?;
        tx.execute(
            "UPDATE invites SET revoked_at = ?2 WHERE member_id = ?1 AND revoked_at IS NULL",
            params![member_id, at],
        )?;
        super::operators::end_seats_of(&tx, &principal, at)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn resume_member(&self, member_id: &str) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "DELETE FROM member_suspensions WHERE member_id = ?1
             AND EXISTS(SELECT 1 FROM members WHERE id = ?1 AND revoked_at IS NULL)",
            params![member_id],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE principals SET disabled_at = NULL WHERE id IN
            (SELECT principal_id FROM members WHERE id = ?1) AND building_role = 'member'",
            params![member_id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn member_suspended(&self, member_id: &str) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let suspended = c
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM member_suspensions WHERE member_id = ?1)")?
            .query_row(params![member_id], |row| row.get(0));
        suspended
    }
}

/// End membership `member_id` inside the caller's transaction: the
/// membership, its invites, every credential and session of its principal,
/// and its Operator seats. The principal itself is left as it is: a revoked
/// member's is disabled next (`revoke_member_cascade`), an agent made the
/// Master Agent keeps it (`promote_member_to_master_agent`).
pub(super) fn end_membership(
    tx: &rusqlite::Transaction<'_>,
    member_id: &str,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE members SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
        params![member_id, at],
    )?;
    tx.execute(
        "UPDATE invites SET revoked_at = ?2 WHERE member_id = ?1 AND revoked_at IS NULL",
        params![member_id, at],
    )?;
    // Every credential of the member's principal: its original key, the
    // keys its invites claimed and any added on the Profile. Revoking them
    // says so in every list and keeps them dead whatever later happens to
    // the principal.
    tx.execute(
        "UPDATE credentials SET revoked_at = ?2
         WHERE revoked_at IS NULL AND principal_id IN
             (SELECT principal_id FROM members WHERE id = ?1)",
        params![member_id, at],
    )?;
    tx.execute(
        "UPDATE principal_sessions SET revoked_at = ?2
         WHERE revoked_at IS NULL AND principal_id IN
             (SELECT principal_id FROM members WHERE id = ?1)",
        params![member_id, at],
    )?;
    let principal: Option<String> = tx
        .query_row(
            "SELECT principal_id FROM members WHERE id = ?1",
            params![member_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(principal) = principal {
        super::operators::end_seats_of(tx, &principal, at)?;
    }
    Ok(())
}
