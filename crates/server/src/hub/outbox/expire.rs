//! A held message that is not sent: dropped by its approver, or past its 24 hours by the sweep; its words go, its line goes, the agent is told.

use protocol::OutboxLineState;

use super::{OutboxError, DECIDING, OUTBOX_HOLD_MS};
use crate::hub::Hub;
use crate::store::outbox::HoldRow;
use crate::sync::RecoverMutex;

impl Hub {
    /// The sweep's step (`sweep_tick`): every message that waited 24 hours
    /// is dropped unread.
    pub(in crate::hub) fn expire_outbox(&self) {
        let cutoff = (self.now_ms)().saturating_sub(OUTBOX_HOLD_MS);
        let rows = match self.store.outbox_older_than(cutoff) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "outbox expiry not read");
                return;
            }
        };
        for row in rows {
            {
                let _one = DECIDING.lock_or_recover();
                if let Err(error) = self.outbox_drop(&row, "expired", "loca") {
                    tracing::warn!(?error, hold = row.id, "outbox hold not expired");
                    continue;
                }
            }
            // The passes the model judged behind it follow, as after a release.
            self.outbox_follow_line(&row.agent_principal, &row.room);
        }
        self.outbox_drop_unwriting();
        self.store.settle_outbox_checkpoint();
    }

    /// Discard what waits of an agent that left the Building or is
    /// suspended: it could never be let out. A sweep step, so a removal by
    /// any path is followed within one tick.
    fn outbox_drop_unwriting(&self) {
        let rows = match self.store.outbox_pending(None) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "outbox holds not read");
                return;
            }
        };
        let mut gone: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        for row in rows {
            let agent = row.agent_principal.clone();
            let unwriting = match gone.get(&agent) {
                Some(known) => *known,
                None => {
                    let left = self
                        .store
                        .active_principal_read(&agent)
                        .map(|p| p.is_none());
                    let known = match (left, self.outbox_agent_suspended(&agent)) {
                        (Ok(left), Ok(suspended)) => left || suspended,
                        (left, suspended) => {
                            tracing::warn!(?left, ?suspended, "outbox agent not read");
                            continue;
                        }
                    };
                    gone.insert(agent, known);
                    known
                }
            };
            if unwriting {
                let _one = DECIDING.lock_or_recover();
                if let Err(error) = self.outbox_drop(&row, "discarded", "loca") {
                    tracing::warn!(?error, hold = row.id, "outbox hold not dropped");
                }
            }
        }
    }

    /// Discard everything that waits in `room`: a loca being deleted, by
    /// `delete_loca` or `delete_room` (a closed loca, a sealed Birebir).
    pub(in crate::hub) fn outbox_drop_room(&self, room: &str) {
        let rows = match self.store.outbox_pending(Some(room)) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, %room, "outbox holds not read");
                return;
            }
        };
        for row in rows {
            let _one = DECIDING.lock_or_recover();
            if let Err(error) = self.outbox_drop(&row, "discarded", "loca") {
                tracing::warn!(?error, hold = row.id, "outbox hold not dropped");
            }
        }
        self.store.settle_outbox_checkpoint();
    }

    /// Close `row` unsent as `state` (`discarded`, `expired`), decided by
    /// `by` (a principal, or `loca`): its words and pins go in the same
    /// write, its line leaves the loca and its agent is told, without the
    /// words. `false` when it was decided already. Called under `DECIDING`.
    pub(in crate::hub) fn outbox_drop(
        &self,
        row: &HoldRow,
        state: &str,
        by: &str,
    ) -> Result<bool, OutboxError> {
        let at = (self.now_ms)();
        let closed = self
            .store
            .close_outbox_hold(row.id, state, by, at, None)
            .map_err(|_| OutboxError::Storage)?;
        if !closed {
            return Ok(false);
        }
        let approver = self
            .outbox_approver(&row.agent_principal)
            .inspect_err(|error| tracing::warn!(?error, "outbox approver not read"))
            .ok()
            .flatten();
        self.outbox_broadcast(
            &row.room,
            self.outbox_line(row, approver.as_ref(), OutboxLineState::Dropped),
        );
        self.outbox_tell(
            &row.agent_principal,
            super::OutboxAbout(row.id, false),
            &format!("Outbox: {state}"),
            &format!(
                "Your message (hold {}) in {} was not sent.",
                row.id,
                self.loca_label(&row.room)
            ),
        );
        Ok(true)
    }
}
