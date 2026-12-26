//! A new invite's row, alone or with the loca's line about the seat it gives, in one transaction.
use protocol::Message;
use rusqlite::params;

use super::{InviteRecord, Store};

impl Store {
    /// Record an invite minted for delivery over the member's Lobby (a call, a
    /// direct message agent invite, `POST /rooms/:id/invites`). `invite` is the invite
    /// itself, in hand only here: the row keeps its hash, its id and its
    /// fingerprint, and the bounded delivery copy (`delivery_token`) until the
    /// invite's first use or its deadline (`INVITE_DELIVERY_WINDOW_MS`).
    pub fn issue_invite(&self, inv: &InviteRecord, invite: &str) -> rusqlite::Result<()> {
        self.issue_invite_with(inv, invite, |_| Ok(()))
    }

    /// `issue_invite`, and the loca's line about it, in one transaction.
    pub fn issue_invite_said(
        &self,
        inv: &InviteRecord,
        invite: &str,
        line: &Message,
    ) -> rusqlite::Result<()> {
        let written =
            self.issue_invite_with(inv, invite, |tx| Self::write_message_row(tx, line, None));
        #[cfg(test)]
        let written = crate::sync::fault::reported(written);
        written
    }

    fn issue_invite_with(
        &self,
        inv: &InviteRecord,
        invite: &str,
        beside: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        let suspended: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM member_suspensions WHERE member_id = ?1)",
            params![inv.member_id],
            |row| row.get(0),
        )?;
        if suspended {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Self::require_unsealed_room(&tx, &inv.room)?;
        super::identity::insert_issued_invite(&tx, inv, invite)
            .inspect_err(|e| tracing::error!(error = %e, "issue_invite failed"))?;
        beside(&tx)?;
        tx.commit()
    }

    /// Take out the invite and the line of an `issue_invite_said` that
    /// reported a failure, should they have landed.
    pub fn forget_seat_said(&self, inv: &InviteRecord, line: &Message) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        tx.execute("DELETE FROM invites WHERE id = ?1", params![inv.id])?;
        tx.execute(
            "DELETE FROM messages WHERE id = ?1 AND kind = 'call'",
            params![line.id as i64],
        )?;
        tx.commit()
    }
}
