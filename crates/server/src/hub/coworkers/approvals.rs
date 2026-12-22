//! The Master's approval of a new coworker while the rules are on: the accepts that wait for it, their 72 hours, the switch off.
//!
//! PRINCIPLES "Coworker" (review 3, decision 2): while the switch is on, a
//! human's accept of an agent's request takes effect only once the Master
//! approves it (`coworker_change_approvals`). Unanswered for 72 hours it
//! ends, read so at every answer and never recorded; turning the switch off
//! records each waiting accept, since nothing then needs approval (D14). An
//! accept that changes no coworker (the human the Master already recorded)
//! waits for nobody, and an accept for an agent the rules do not bind is
//! refused. The relation itself: `coworkers.rs`.

use serde_json::{json, Value};

use super::super::Hub;
use super::{notice, storage, Answerer, CoworkerError};
use crate::store::{Answered, WaitingApproval, ENTRY_REQUEST_TTL_MS};

/// How long a wait for the Master is kept once its request ended, so a late
/// button on the Master's notice is told how it ended.
const SETTLED_APPROVAL_KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

impl Hub {
    /// The accepts that wait for the Master (`coworker_change_approvals`),
    /// called when the switch turns off, before any answer, and by the
    /// sweep (D14). One past its 72 hours ends, its human and agent told,
    /// and is never recorded. Off, nothing waits for approval: each other
    /// one is recorded as accepted and its human told. A switch that cannot
    /// be read leaves them. A wait whose request ended is forgotten after
    /// 30 days.
    pub(in crate::hub) fn settle_coworker_approvals(&self) {
        let now = self.now();
        // A settled wait is kept 30 days for a late button, then forgotten.
        if let Err(error) = self
            .store
            .forget_settled_approvals(now.saturating_sub(SETTLED_APPROVAL_KEPT_MS))
        {
            tracing::warn!(%error, "settled coworker approvals stayed");
        }
        let Ok(waiting) = self.store.coworker_approvals() else {
            return;
        };
        if waiting.is_empty() {
            return;
        }
        let Ok(on) = self.store.coworker_rules_on() else {
            return;
        };
        for approval in waiting {
            // Past its 72 hours an accept ends, and is never recorded.
            if now >= approval.at.saturating_add(ENTRY_REQUEST_TTL_MS) {
                self.expire_approval(&approval);
            } else if !on {
                self.approve_after_switch_off(&approval);
            }
        }
    }

    /// The switch went off while `approval` waited: the relation is recorded
    /// as its human accepted it, and the human is told why.
    fn approve_after_switch_off(&self, approval: &WaitingApproval) {
        // A person's own ask waits for the Master whatever the switch says.
        if self.person_ask(approval.request)
            || self.exempt_request(approval.request, &approval.human)
        {
            return;
        }
        let settled = self.settle_coworker_request(
            approval.request,
            (&approval.human, &approval.human_name),
            Answerer::Human,
            (true, None),
        );
        if let Err(CoworkerError::OutboxOn { agent, approver }) = &settled {
            self.end_approval_outbox_on(approval, agent, approver);
            return;
        }
        if settled.is_err() {
            return;
        }
        let told = notice(
            &approval.human,
            format!("You are @{}'s coworker now", approval.agent_name),
            "The Master turned the coworker rules off, so your accept no longer waits for \
             approval."
                .into(),
        );
        match self.store.tell_from_loca(&[told], self.now()) {
            Ok(told) => {
                for (to, row) in &told {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
            }
            Err(error) => tracing::warn!(%error, "a settled approval's human was not told"),
        }
    }

    /// The switch went off while `approval` waited, but the agent's Outbox
    /// is on: the accept is not recorded, it ends, and both sides are told.
    fn end_approval_outbox_on(&self, approval: &WaitingApproval, agent: &str, approver: &str) {
        let body = format!(
            "@{agent}'s Outbox is on, so @{}'s accept was not recorded: @{approver} or the \
             Master must set it to Send freely first. @{agent}'s coworker is unchanged.",
            approval.human_name
        );
        let title = format!("The accept for @{agent} ended");
        let human = approval.human.clone();
        let ended = self.store.answer_coworker_request(
            approval.request,
            (&approval.human, "loca"),
            (false, None, self.outbox_available()),
            self.now(),
            |agent_principal, _, _| {
                vec![
                    notice(agent_principal, title.clone(), body.clone()),
                    notice(&human, title.clone(), body.clone()),
                ]
            },
        );
        match ended {
            Ok(Some(Answered::Done { notices, .. })) => {
                for (to, row) in &notices {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
            }
            other => tracing::warn!(?other, "an accept refused by the Outbox did not end"),
        }
    }

    /// `approval` waited 72 hours for the Master: it ends, nothing changes.
    fn expire_approval(&self, approval: &WaitingApproval) {
        let body = format!(
            "The Master did not answer within 72 hours. @{}'s coworker is unchanged.",
            approval.agent_name
        );
        let notices = [
            notice(
                &approval.human,
                format!("Your accept for @{} ended", approval.agent_name),
                body.clone(),
            ),
            notice(
                &approval.agent,
                format!("@{}'s accept of your request ended", approval.human_name),
                body,
            ),
        ];
        match self.store.expire_coworker_approval(
            approval.request,
            &approval.human,
            self.now(),
            &notices,
        ) {
            Ok(Some(told)) => {
                for (to, row) in &told {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
                let mut humans = vec![approval.human.clone()];
                humans.extend(self.master_principal_id());
                self.coworker_changed(&humans);
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "an expired coworker approval stayed"),
        }
    }

    /// Does waiting request `request`, which names `human`, ask for an agent
    /// the rules do not bind: a caretaker or a Master Agent that asked
    /// before such asks were refused (0.31.11)? It has no coworker, so its
    /// accept is refused. For anyone else the request is as before.
    pub(super) fn exempt_request(&self, request: i64, human: &str) -> bool {
        self.store
            .coworker_request_human(request)
            .ok()
            .flatten()
            .is_some_and(|named| named == human)
            && self
                .store
                .coworker_request_state(request)
                .ok()
                .flatten()
                .and_then(|(_, agent, _)| self.store.active_principal(&agent))
                .is_some_and(|agent| !self.rules_bind(&agent))
    }

    /// Does waiting request `request` name the human the Master already
    /// recorded as its agent's coworker? Its accept changes no coworker:
    /// the person now chose the relation too, which seats the agent in
    /// their own loca (`my_loca_seat`).
    pub(super) fn names_recorded_coworker(&self, request: i64, human: &str) -> bool {
        self.store
            .coworker_request_state(request)
            .ok()
            .flatten()
            .and_then(|(_, agent, _)| self.store.coworker_record(&agent).ok())
            .and_then(|record| record.accepted)
            .is_some_and(|row| row.human_principal == human)
    }

    /// The accepts that wait for the Master, as its Coworker tab lists them
    /// (one past its 72 hours is not, swept or not).
    pub(in crate::hub) fn coworker_approvals_view(&self) -> Vec<Value> {
        let now = self.now();
        self.store
            .coworker_approvals()
            .unwrap_or_default()
            .iter()
            .filter(|a| a.at.saturating_add(ENTRY_REQUEST_TTL_MS) > now)
            .map(|a| {
                json!({
                    "id": a.request.to_string(),
                    "agent": { "id": a.agent, "name": a.agent_name },
                    "human": { "id": a.human, "name": a.human_name },
                    "accepted_at": a.at,
                    "expires_at": a.at.saturating_add(ENTRY_REQUEST_TTL_MS),
                    // The person asked for the agent themselves (People ›
                    // Coworker's Ask), rather than accepting its request.
                    "asked": self.person_ask(a.request),
                })
            })
            .collect()
    }

    /// The human accepted while the rules are on: the Master is asked.
    pub(super) fn await_master(
        &self,
        request: i64,
        (me, human): (&str, &str),
        choice: Option<protocol::OutboxDefault>,
    ) -> Result<Value, CoworkerError> {
        let agent = self
            .store
            .coworker_request_state(request)
            .map_err(storage)?
            .map(|(_, _, name)| name)
            .unwrap_or_default();
        let to_master = self.master_principal_id().map(|master| {
            notice(
                &master,
                format!("@{human} and @{agent} ask to work together"),
                "The coworker rules are on: a new coworker takes effect when you accept it.".into(),
            )
        });
        let told = self
            .store
            .await_master_for_coworker((request, me), self.now(), to_master.as_ref(), choice)
            .map_err(storage)?
            .ok_or(CoworkerError::NoSuchRequest)?;
        if let (Some(row), Some(master)) = (told, self.master_principal_id()) {
            self.announce_notification(std::slice::from_ref(&master), &row);
        }
        Ok(json!({ "id": request, "state": "awaiting_master" }))
    }
}
