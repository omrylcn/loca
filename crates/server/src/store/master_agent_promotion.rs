//! Making an agent member the Building's Master Agent, in one transaction.
//!
//! The appointment usually mints a new principal (`add_master_agent`). Here
//! the principal is the member's own: it keeps its id and its name and takes
//! the `master_agent` role. A Master Agent enters only the locas it opened,
//! so everything the membership held ends with it, exactly as a revoked
//! membership's does (`revoke_member_cascade`), except that the principal is
//! not disabled: its membership, its invites, its keys, its sessions, its
//! Operator seats, its floor places and its coworker relation (a Master
//! Agent is the Master's appointment, so its coworker is the Master). Its
//! one key from now on is the Master Agent key minted for it.

use rusqlite::{params, OptionalExtension};

use super::master_agents::{register_master_agent, MasterAgentIds, MasterAgentRecord};
use super::Store;

impl Store {
    /// Make the live agent membership `member_id` a Master Agent with the key
    /// `code`. `None` when no live agent membership with that id is held by
    /// a live principal that is a plain member (a person, a rank, a Master
    /// Agent already, a revoked membership: nothing changes).
    pub fn promote_member_to_master_agent(
        &self,
        member_id: &str,
        code: &str,
        appointed_by: &str,
        at: u64,
    ) -> rusqlite::Result<Option<MasterAgentRecord>> {
        let Some(mut c) = self.conn() else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found: Option<(String, String)> = tx
            .query_row(
                "SELECT p.id, p.display_name FROM members m JOIN principals p ON p.id = m.principal_id
                 WHERE m.id = ?1 AND m.revoked_at IS NULL AND m.kind = 'agent'
                   AND p.kind = 'agent' AND p.building_role = 'member' AND p.disabled_at IS NULL",
                params![member_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((principal, name)) = found else {
            return Ok(None);
        };
        super::members::end_membership(&tx, member_id, at)?;
        super::coworkers::forget_coworkers_in(&tx, &principal, at)?;
        tx.execute(
            "DELETE FROM group_members WHERE principal_id = ?1",
            params![principal],
        )?;
        tx.execute(
            "UPDATE principals SET building_role = 'master_agent' WHERE id = ?1",
            params![principal],
        )?;
        let ids = MasterAgentIds::minted(code);
        super::credentials::insert_rank_credential(
            &tx,
            &super::identity::NewPrincipal {
                id: &principal,
                credential_id: &ids.credential_id,
                role: "master_agent",
                kind: "agent",
                name: &name,
                label: "Master Agent access",
                at,
            },
            &ids.secret_hash,
        )?;
        let record = register_master_agent(&tx, ids, &principal, &name, appointed_by, at)?;
        tx.commit()?;
        Ok(Some(record))
    }
}
