//! The approver's side of the Outbox: the list, approve, edit, discard, the lines a loca shows, and the policy an agent's coworker sets.

use std::collections::{HashMap, HashSet};

use protocol::{
    Checked, Hold, Message, OutboxCheck, OutboxLine, OutboxLineState, OutboxPolicyView, SenderType,
};

use super::view::{held_attachments, held_body};
use super::{Approver, OutboxError, DECIDING, OUTBOX_HOLD_MS, RELEASE_OP_PREFIX};
use crate::hub::attention::SummonsAnswerError;
use crate::hub::loca_removal::copies::shorten;
use crate::hub::notifications::NOTIFICATION_BODY_MAX;
use crate::hub::{Hub, OperationScope, PostRank, RequestAuthority};
use crate::store::outbox::HoldRow;
use crate::sync::RecoverMutex;

/// A person deciding, proven by their own session: never an agent, a loca's
/// invite or a rank's key alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxCaller {
    pub principal: String,
}

/// Who lets a held message out: its approver's person session, or the
/// Outbox model (its name) under the approver's `send` check step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hub) enum Decider {
    Person(String),
    Model(String),
}

impl Decider {
    /// What the hold records as `decided_by`: the person, or `model`.
    fn id(&self) -> &str {
        match self {
            Decider::Person(principal) => principal,
            Decider::Model(_) => "model",
        }
    }
}

/// What an approver changes before releasing a held message.
#[derive(Debug, Clone)]
pub struct OutboxEdit {
    pub text: String,
    /// Some of the held message's own attachments; `None` keeps them all.
    pub attachments: Option<Vec<String>>,
}

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

/// Why a held caretaker's answer cannot go out now.
fn summons_refusal(error: SummonsAnswerError) -> OutboxError {
    OutboxError::Refused(match error {
        SummonsAnswerError::NotFound => {
            "the summons is no longer this caretaker's to answer".into()
        }
        SummonsAnswerError::Expired => "the summons is older than a day".into(),
        SummonsAnswerError::Answered => "the caretaker answered this summons already".into(),
        SummonsAnswerError::Closed => "that loca is closed — read-only".into(),
        SummonsAnswerError::Storage => return OutboxError::Storage,
        SummonsAnswerError::Post(reject) => reject.message(),
    })
}

impl Hub {
    /// The person a request proves by its session. `other_credential`: the
    /// request carries a key, which proves no person session.
    pub fn outbox_caller(
        &self,
        session: Option<&str>,
        other_credential: bool,
    ) -> Result<OutboxCaller, OutboxError> {
        match self.session_identity(session) {
            Some(idy) if idy.loca.is_none() && idy.kind == SenderType::User => idy
                .principal_id
                .map(|principal| OutboxCaller { principal })
                .ok_or(OutboxError::OwnSession),
            Some(_) => Err(OutboxError::OwnSession),
            None if session.is_none() && other_credential => Err(OutboxError::OwnSession),
            None => Err(OutboxError::Unauthenticated),
        }
    }

    /// `GET /outbox`: the waiting messages `caller` approves, oldest first.
    pub fn outbox_list(&self, caller: &OutboxCaller) -> Result<Vec<Hold>, OutboxError> {
        let rows = self.store.outbox_pending(None).map_err(storage)?;
        let mut approvers: HashMap<String, Option<Approver>> = HashMap::new();
        let mut lines: HashSet<(String, String)> = HashSet::new();
        let mut holds = Vec::new();
        for row in rows {
            let head = lines.insert((row.agent_principal.clone(), row.room.clone()));
            if !approvers.contains_key(&row.agent_principal) {
                let approver = self.outbox_approver(&row.agent_principal)?;
                approvers.insert(row.agent_principal.clone(), approver);
            }
            let theirs = approvers[&row.agent_principal]
                .as_ref()
                .is_some_and(|a| a.principal == caller.principal);
            if theirs {
                holds.push(self.outbox_hold_view(&row, head));
            }
        }
        Ok(holds)
    }

    /// `GET /rooms/{id}/outbox`: the wordless lines of what waits in `room`.
    pub fn outbox_room_lines(&self, room: &str) -> Result<Vec<OutboxLine>, OutboxError> {
        let rows = self.store.outbox_pending(Some(room)).map_err(storage)?;
        let mut lines = Vec::with_capacity(rows.len());
        for row in rows {
            let approver = self.outbox_approver(&row.agent_principal)?;
            lines.push(self.outbox_line(&row, approver.as_ref(), OutboxLineState::Waiting));
        }
        Ok(lines)
    }

    /// Approve hold `id` as it is (`edit: None`) or with `caller`'s changes,
    /// and deliver it through every rule of its loca. A loca that refuses
    /// it now (closed, a ban, its mode) leaves it waiting. The passes the
    /// model judged behind it then follow, as after the model's release.
    pub fn outbox_release(
        &self,
        caller: &OutboxCaller,
        id: i64,
        edit: Option<OutboxEdit>,
    ) -> Result<(Hold, Message), OutboxError> {
        let (row, released) = {
            let _one = DECIDING.lock_or_recover();
            let (row, approver) = self.outbox_decidable(caller, id)?;
            let released = self.outbox_deliver(
                &row,
                &approver,
                edit,
                &Decider::Person(caller.principal.clone()),
            )?;
            (row, released)
        };
        self.outbox_follow_line(&row.agent_principal, &row.room);
        Ok(released)
    }

    /// Let `row` out as `decider` decided, under `DECIDING`: only the head
    /// of its line, only while its agent may still write there, through
    /// every rule of its loca (`post_ranked` at member rank). The one way a
    /// held message is sent, for a person and for the Outbox model alike.
    pub(in crate::hub) fn outbox_deliver(
        &self,
        row: &HoldRow,
        approver: &Approver,
        edit: Option<OutboxEdit>,
        decider: &Decider,
    ) -> Result<(Hold, Message), OutboxError> {
        let row = row.clone();
        let head = self
            .store
            .outbox_head(&row.agent_principal, &row.room)
            .map_err(storage)?;
        if head != Some(row.id) {
            return Err(OutboxError::NotHead);
        }
        self.outbox_agent_may_write(&row)?;
        let mut body = held_body(&row).ok_or(OutboxError::Storage)?;
        let edited = edit.is_some();
        if let Some(edit) = edit {
            if let Some(keep) = edit.attachments {
                let pinned = held_attachments(&row);
                if !keep.iter().all(|k| pinned.iter().any(|a| &a.id == k)) {
                    return Err(OutboxError::BadRequest(
                        "attachments: only the held message's own may be kept",
                    ));
                }
                body.attachments = keep;
            }
            if edit.text.trim().is_empty() && body.attachments.is_empty() {
                return Err(OutboxError::BadRequest("empty text"));
            }
            body.text = edit.text;
        }
        body.sender = self.outbox_name(&row.agent_principal);
        body.server.checked = Some(match decider {
            Decider::Person(principal) => Checked {
                by: self.outbox_name(principal),
                edited,
                model: None,
                advised: self.outbox_was_judged(row.id),
            },
            Decider::Model(model) => Checked {
                by: approver.name.clone(),
                edited: false,
                model: Some(model.clone()),
                advised: false,
            },
        });
        // A release is one operation: approving twice (a write lost below)
        // answers the message already sent instead of a second copy.
        if body.op_id.as_deref().is_none_or(str::is_empty) {
            body.op_id = Some(format!("{RELEASE_OP_PREFIX}{}", row.id));
        }
        let sent = body.text.clone();
        self.outbox_broadcast(
            &row.room,
            self.outbox_line(&row, Some(approver), OutboxLineState::Sent),
        );
        let scope =
            OperationScope::stored(row.scope_key.clone(), Some(row.agent_principal.clone()));
        let agent = Some(row.agent_principal.as_str());
        let message = match self.post_ranked(&row.room, body, PostRank::Member, &scope, agent, None)
        {
            Ok(message) => message,
            Err(reject) => {
                self.outbox_broadcast(
                    &row.room,
                    self.outbox_line(&row, Some(approver), OutboxLineState::Waiting),
                );
                return Err(OutboxError::Refused(reject.message()));
            }
        };
        let state = if edited { "edited" } else { "approved" };
        let at = (self.now_ms)();
        // Not marked: the approver is told so and tries again, which the
        // release's operation id answers with this same message.
        if let Err(error) =
            self.store
                .close_outbox_hold(row.id, state, decider.id(), at, Some(message.id))
        {
            tracing::error!(%error, hold = row.id, "outbox hold sent but not marked");
            return Err(OutboxError::Storage);
        }
        self.store.settle_outbox_checkpoint();
        let place = self.loca_label(&row.room);
        let told = if edited {
            let said = format!(
                "Your message (hold {}) in {place} was sent as edited by @{}: \"",
                row.id, approver.name
            );
            // The quote is cut, never the sentence: the notice stays within
            // a notice's bounds with its closing mark.
            let room = NOTIFICATION_BODY_MAX.saturating_sub(said.chars().count() + 1);
            format!("{said}{}\"", shorten(&sent, room))
        } else if let Decider::Model(_) = decider {
            format!(
                "Your message (hold {}) in {place} was sent, checked by the Outbox model.",
                row.id
            )
        } else {
            format!("Your message (hold {}) in {place} was sent.", row.id)
        };
        self.outbox_tell(
            &row.agent_principal,
            super::OutboxAbout(row.id, false),
            &format!("Outbox: {state}"),
            &told,
        );
        let decided = self.outbox_decided_view(&row, state, decider.id(), at, Some(message.id));
        Ok((decided, message))
    }

    /// `GET /outbox/{id}/attachments/{file}`: a file of a waiting message,
    /// for its approver to look at before deciding. Anyone else, a decided
    /// hold, a file the hold does not cite: no such file.
    pub fn outbox_attachment(
        &self,
        caller: &OutboxCaller,
        id: i64,
        file: &str,
    ) -> Result<crate::store::BlobServe, OutboxError> {
        let row = self.outbox_waiting_for(caller, id)?;
        let cited = held_attachments(&row)
            .into_iter()
            .find(|a| a.id == file)
            .ok_or(OutboxError::NotFound)?;
        self.store.held_blob(&cited).ok_or(OutboxError::NotFound)
    }

    /// Hold `id` while it waits and `caller` approves it now; anyone else,
    /// or a decided hold: no such hold.
    pub(super) fn outbox_waiting_for(
        &self,
        caller: &OutboxCaller,
        id: i64,
    ) -> Result<HoldRow, OutboxError> {
        let row = self
            .store
            .outbox_hold(id)
            .map_err(storage)?
            .filter(|row| row.state == "pending")
            .ok_or(OutboxError::NotFound)?;
        self.outbox_approver(&row.agent_principal)?
            .filter(|a| a.principal == caller.principal)
            .ok_or(OutboxError::NotFound)?;
        Ok(row)
    }

    /// Discard hold `id`: it is never sent, and its words are gone. Any
    /// waiting hold may be discarded, first in line or not.
    pub fn outbox_discard(&self, caller: &OutboxCaller, id: i64) -> Result<Hold, OutboxError> {
        let row = {
            let _one = DECIDING.lock_or_recover();
            let (row, _) = self.outbox_decidable(caller, id)?;
            if !self.outbox_drop(&row, "discarded", &caller.principal)? {
                return Err(OutboxError::AlreadyDecided);
            }
            self.store.settle_outbox_checkpoint();
            row
        };
        // The passes the model judged behind it follow, as after a release.
        self.outbox_follow_line(&row.agent_principal, &row.room);
        let at = (self.now_ms)();
        Ok(self.outbox_decided_view(&row, "discarded", &caller.principal, at, None))
    }

    /// Whether the agent of `row` may still write in its loca now, as the
    /// door would let its own session in: active, not suspended, still
    /// admitted there. Otherwise the hold cannot be released; it can be
    /// discarded, and the sweep drops a gone or suspended agent's holds.
    fn outbox_agent_may_write(&self, row: &HoldRow) -> Result<(), OutboxError> {
        // Suspended first: a suspended principal reads as inactive too.
        if self.outbox_agent_suspended(&row.agent_principal)? {
            return Err(OutboxError::Refused(
                "the agent is suspended: it may not write now".into(),
            ));
        }
        if self
            .store
            .active_principal_read(&row.agent_principal)
            .map_err(storage)?
            .is_none()
        {
            return Err(OutboxError::AgentLeft);
        }
        // The rule of the path it came by: a caretaker's answer is written
        // into a loca it does not sit in, by its summons; a message, by the door.
        if let Some(signal) = row.summons.as_deref() {
            let caretaker = self.outbox_name(&row.agent_principal);
            return self
                .summons_answerable(&caretaker, Some(&row.agent_principal), signal)
                .map(|_| ())
                .map_err(summons_refusal);
        }
        if self.person_door(&row.room, &row.agent_principal) != crate::hub::EnterDecision::Allowed {
            return Err(OutboxError::Refused(
                "the agent may no longer enter this loca".into(),
            ));
        }
        Ok(())
    }

    /// Is the agent's membership suspended?
    pub(in crate::hub) fn outbox_agent_suspended(&self, agent: &str) -> Result<bool, OutboxError> {
        match self.member_id_of_principal(agent) {
            Some(member) => self.store.member_suspended(&member).map_err(storage),
            None => Ok(false),
        }
    }

    /// Hold `id` if `caller` may decide it now, with its approver.
    fn outbox_decidable(
        &self,
        caller: &OutboxCaller,
        id: i64,
    ) -> Result<(HoldRow, Approver), OutboxError> {
        let row = self
            .store
            .outbox_hold(id)
            .map_err(storage)?
            .ok_or(OutboxError::NotFound)?;
        let approver = self
            .outbox_approver(&row.agent_principal)?
            .filter(|a| a.principal == caller.principal)
            .ok_or(OutboxError::NotFound)?;
        match row.state.as_str() {
            "pending" if (self.now_ms)().saturating_sub(row.created_at) >= OUTBOX_HOLD_MS => {
                self.outbox_drop(&row, "expired", "loca")?;
                self.store.settle_outbox_checkpoint();
                Err(OutboxError::Expired)
            }
            "pending" => Ok((row, approver)),
            "expired" => Err(OutboxError::Expired),
            _ => Err(OutboxError::AlreadyDecided),
        }
    }

    /// The hold as it reads once decided: no words, no files.
    fn outbox_decided_view(
        &self,
        row: &HoldRow,
        state: &str,
        by: &str,
        at: u64,
        message_id: Option<u64>,
    ) -> Hold {
        let mut hold = self.outbox_hold_view(row, false);
        hold.state = state.to_string();
        hold.text = None;
        hold.attachments = Vec::new();
        hold.decided_by = Some(self.outbox_name(by));
        hold.decided_at = Some(at);
        hold.message_id = message_id;
        hold
    }

    /// `GET /people/{id}/outbox-policy`: the agent itself, its approver and
    /// the Master read its policy; only its approver reads its check step
    /// and rules (design §1).
    pub fn outbox_policy_view(
        &self,
        viewer: &RequestAuthority,
        session: Option<&OutboxCaller>,
        agent: &str,
    ) -> Result<OutboxPolicyView, OutboxError> {
        self.outbox_agent(agent)?;
        let approver = self.outbox_approver(agent)?;
        let reader = viewer.principal_id.as_deref();
        let allowed = viewer.is_master()
            || reader == Some(agent)
            || (reader.is_some() && reader == approver.as_ref().map(|a| a.principal.as_str()));
        if !allowed {
            return Err(if viewer.principal_id.is_none() {
                OutboxError::Unauthenticated
            } else {
                OutboxError::NotApprover
            });
        }
        let session = session.map(|c| c.principal.as_str());
        self.outbox_policy_answer(agent, approver.as_ref(), session)
    }

    /// The policy alone (`set_agent_outbox`), for the hub's tests.
    #[cfg(test)]
    pub fn set_outbox_policy(
        &self,
        caller: &OutboxCaller,
        agent: &str,
        policy: protocol::OutboxPolicy,
    ) -> Result<OutboxPolicyView, OutboxError> {
        let change = super::agent::OutboxChange {
            policy: Some(policy),
            ..Default::default()
        };
        self.set_agent_outbox(caller, agent, change)
    }

    /// An active agent principal, else `NotFound`.
    pub(super) fn outbox_agent(&self, agent: &str) -> Result<(), OutboxError> {
        match self.store.active_principal(agent) {
            Some(p) if p.kind == SenderType::Agent => Ok(()),
            _ => Err(OutboxError::NotFound),
        }
    }

    pub(super) fn outbox_policy_answer(
        &self,
        agent: &str,
        approver: Option<&Approver>,
        reader: Option<&str>,
    ) -> Result<OutboxPolicyView, OutboxError> {
        let stored = self.store.outbox_policy(agent).map_err(storage)?;
        let approves = reader.is_some() && reader == approver.map(|a| a.principal.as_str());
        let (check, rules) = if approves {
            let check = self
                .store
                .outbox_check(agent)
                .map_err(storage)?
                .map_or(OutboxCheck::Me, |c| c.value);
            (
                Some(check),
                Some(self.store.outbox_rules_of(agent).map_err(storage)?.0),
            )
        } else {
            (None, None)
        };
        let policy = self.outbox_policy_of(agent)?;
        Ok(OutboxPolicyView {
            policy,
            choice: policy.choice(),
            set_by: stored.as_ref().map(|p| self.outbox_name(&p.set_by)),
            set_at: stored.as_ref().map(|p| p.set_at),
            approver: approver.map(|a| a.name.clone()),
            approver_is_master: approver.is_none_or(|a| a.is_master),
            you_approve: approves,
            available: self.outbox_available(),
            check,
            rules,
        })
    }
}
