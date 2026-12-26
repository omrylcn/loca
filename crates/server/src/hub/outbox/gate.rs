//! The Outbox gate every agent message passes in `post_ranked`: deliver it, or hold it for the agent's approver and answer the receipt.

use protocol::{Attachment, HeldReceipt, OutboxLineState, PostMessage, SenderType};

use super::{Approver, OutboxError, OUTBOX_HOLD_MS, OUTBOX_PENDING_MAX, RELEASE_OP_PREFIX};
use crate::hub::attention::CARE_ANSWER_OP_PREFIX;
use crate::hub::{Hub, OperationScope, PostRank, PostReject};
use crate::store::outbox::{HoldRow, MadeHold, NewHold};
use crate::sync::RecoverMutex;

impl Hub {
    /// `Ok(())` delivers `body`; `Err(PostReject::Held)` held it now (or the
    /// same operation waits already). In order: a release by its approver
    /// passes; a client may not use a release's operation id; a name never
    /// speaks for a reviewed agent other than the proven writer; who writes
    /// is the proven writer's kind (the body's only when nothing is
    /// proven), and a person's words pass; a re-sent operation answers its
    /// hold; a message behind a waiting one of the same agent in the same
    /// loca waits too, whatever the policy is now; then the agent's Outbox
    /// in this loca decides (`outbox_level_here`), and what is to be held
    /// must first pass the loca's own refusals.
    /// Nothing the message says, answers or addresses is read.
    pub(in crate::hub) fn outbox_gate(
        &self,
        room: &str,
        body: &PostMessage,
        (rank, proven): (PostRank, Option<&str>),
        sender_principal: Option<&str>,
        scope: &OperationScope,
        attachments: &[Attachment],
    ) -> Result<(), PostReject> {
        if body.server.checked.is_some() {
            return Ok(());
        }
        let op_id = body.op_id.as_deref().filter(|id| !id.is_empty());
        let care = body.server.care_summons.as_deref();
        if op_id.is_some_and(|id| {
            id.starts_with(RELEASE_OP_PREFIX)
                || (care.is_none() && id.starts_with(CARE_ANSWER_OP_PREFIX))
        }) {
            return Err(PostReject::ReservedOperation);
        }
        let storage = |_: OutboxError| PostReject::Storage;
        let writer = sender_principal.or(scope.principal());
        let proven_writer = match writer {
            Some(id) => self
                .store
                .active_principal_read(id)
                .map_err(|_| PostReject::Storage)?,
            None => None,
        };
        // Unproven (no writer, or one no longer active) where any agent's
        // words are reviewed: a writer that left fails closed, and where the
        // Building cannot prove writers at all, nobody unproven speaks.
        let available = self.outbox_available();
        if proven_writer.is_none()
            && !self.outbox_switched_off()
            && (writer.is_some() || !available)
            && self
                .store
                .any_outbox_policy(available)
                .map_err(|_| PostReject::Storage)?
        {
            return Err(PostReject::SessionRequired);
        }
        if proven_writer.as_ref().map(|p| p.display_name.as_str()) != Some(body.sender.as_str()) {
            self.outbox_name_refusal(&body.sender, writer)?;
        }
        let kind = proven_writer.map_or(body.sender_type, |p| p.kind);
        let (Some(agent), SenderType::Agent) = (writer, kind) else {
            return Ok(());
        };
        if let Some(op_id) = op_id {
            let same = self
                .store
                .outbox_hold_by_op(room, &scope.key, op_id)
                .map_err(|_| PostReject::Storage)?;
            if let Some(row) = same {
                return Err(self.outbox_replay(&row, &body.sender)?);
            }
        }
        if !self.outbox_holds(agent, room).map_err(storage)? {
            return Ok(());
        }
        let approver = self.outbox_approver(agent).map_err(storage)?;
        // A loca that refuses the agent now refuses it as before: nothing
        // waits that could never be let out.
        if let Some(r) = self.rooms.lock_or_recover().get(room) {
            Self::room_refusal(r, &body.sender, proven, rank)?;
        }
        let new = OutboxDraft {
            room,
            agent,
            scope,
            op_id,
            body,
            attachments,
        };
        Err(self.outbox_hold_now(&new, approver.as_ref()))
    }

    /// Would what `agent` says in `room` now wait for its approver? Off with
    /// the coworker rules: nothing new waits, not even behind a message that
    /// waited before (its approver still decides that one).
    pub(in crate::hub) fn outbox_holds(
        &self,
        agent: &str,
        room: &str,
    ) -> Result<bool, OutboxError> {
        if self.outbox_switched_off() {
            return Ok(false);
        }
        let behind = self
            .store
            .outbox_head(agent, room)
            .map_err(|_| OutboxError::Storage)?
            .is_some();
        Ok(behind || self.outbox_level_here(agent, room)?.held)
    }

    /// A body naming `name` while `writer` (or nobody) is proven: refused
    /// when any active agent of that name, other than the writer, has its
    /// words reviewed anywhere (`outbox_reviewed_anywhere`). Two principals
    /// sharing the name are each asked; a read that fails refuses.
    fn outbox_name_refusal(&self, name: &str, writer: Option<&str>) -> Result<(), PostReject> {
        let named = self
            .store
            .active_principals_named(name)
            .map_err(|_| PostReject::Storage)?;
        for agent in named
            .iter()
            .filter(|p| p.kind == SenderType::Agent && Some(p.id.as_str()) != writer)
        {
            if self
                .outbox_reviewed_anywhere(&agent.id)
                .map_err(|_| PostReject::Storage)?
            {
                return Err(PostReject::SessionRequired);
            }
        }
        Ok(())
    }

    /// What a re-sent operation that was held answers: its receipt while it
    /// waits, `OutboxDropped` once discarded or expired. One that was sent
    /// is answered before the gate, by the message it became; if that
    /// message is no longer found, `OutboxSent` names it, never a copy.
    fn outbox_replay(&self, row: &HoldRow, sender: &str) -> Result<PostReject, PostReject> {
        if row.state == "pending" {
            let approver = self
                .outbox_approver(&row.agent_principal)
                .map_err(|_| PostReject::Storage)?;
            return Ok(PostReject::Held(Box::new(Self::outbox_receipt(
                row,
                sender,
                approver.as_ref(),
            ))));
        }
        let outcome = match row.state.as_str() {
            "discarded" => "discarded",
            "expired" => "expired",
            _ => {
                return Ok(PostReject::OutboxSent {
                    hold_id: row.id,
                    message_id: row.message_id,
                })
            }
        };
        Ok(PostReject::OutboxDropped {
            hold_id: row.id,
            outcome,
        })
    }

    /// Store the hold, show its line in the loca, and tell the approver
    /// when it is the agent's first waiting message: the answer to give.
    fn outbox_hold_now(&self, new: &OutboxDraft<'_>, approver: Option<&Approver>) -> PostReject {
        let body = match serde_json::to_string(new.body) {
            Ok(body) => body,
            Err(_) => return PostReject::Storage,
        };
        let Ok(files) = serde_json::to_string(new.attachments) else {
            return PostReject::Storage;
        };
        let pins: Vec<String> = new.attachments.iter().map(|a| a.id.clone()).collect();
        let made = self.store.make_outbox_hold(
            &NewHold {
                agent_principal: new.agent,
                room: new.room,
                scope_key: &new.scope.key,
                op_id: new.op_id,
                body: &body,
                attachments: &files,
                pins: &pins,
                text_len: new.body.text.chars().count() as u64,
                created_at: (self.now_ms)(),
                summons: new.body.server.care_summons.as_deref(),
            },
            OUTBOX_PENDING_MAX,
        );
        let (row, first) = match made {
            Ok(MadeHold::New { row, first }) => (row, first),
            Ok(MadeHold::Existing(row)) => {
                return self
                    .outbox_replay(&row, &new.body.sender)
                    .unwrap_or_else(|reject| reject)
            }
            Ok(MadeHold::Full) => return PostReject::OutboxFull,
            Err(error) => {
                tracing::error!(%error, "outbox hold not written");
                return PostReject::Storage;
            }
        };
        self.outbox_broadcast(
            new.room,
            self.outbox_line(&row, approver, OutboxLineState::Waiting),
        );
        // Queued only: the model is asked after this answer, never before it.
        self.outbox_judge_soon(&row);
        if let (true, Some(approver)) = (first, approver) {
            self.outbox_tell(
                &approver.principal,
                super::OutboxAbout(row.id, true),
                &format!("Outbox: @{} waits", new.body.sender),
                &format!("In {}. Open your Outbox.", self.loca_label(new.room)),
            );
        }
        PostReject::Held(Box::new(Self::outbox_receipt(
            &row,
            &new.body.sender,
            approver,
        )))
    }

    fn outbox_receipt(row: &HoldRow, sender: &str, approver: Option<&Approver>) -> HeldReceipt {
        HeldReceipt {
            held: true,
            hold_id: row.id,
            room: row.room.clone(),
            sender: sender.to_string(),
            approver: approver.map(|a| a.name.clone()).unwrap_or_default(),
            approver_is_master: approver.is_none_or(|a| a.is_master),
            op_id: row.op_id.clone(),
            expires_at: row.created_at + OUTBOX_HOLD_MS,
        }
    }
}

/// A message the gate decided to hold, before it is stored.
struct OutboxDraft<'a> {
    room: &'a str,
    agent: &'a str,
    scope: &'a OperationScope,
    op_id: Option<&'a str>,
    body: &'a PostMessage,
    attachments: &'a [Attachment],
}
