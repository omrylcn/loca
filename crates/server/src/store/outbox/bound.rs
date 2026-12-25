//! The Building's bound on an approver's choice: the Outbox settings as read, the policies and check steps they allow, the policy in force.
//!
//! `OutboxSettings` is the Building's model row as stored, with whether the
//! Outbox can work here (`available`, the hub's word). The least policy holds
//! only where the Outbox can work (`least`); where it cannot, no write lands
//! a policy but free and the least holds nobody. Every write that sets a
//! choice meets `allows` inside its own transaction, and every read of an
//! agent's policy goes through `in_force`, so no row below the least policy
//! lets a message out unheld. The store's SQL asks `least_holds` too. A
//! level for one loca meets `allows_level`, which the list of its choices
//! asks as well, so what is offered is what is written.

use protocol::{ModelEndpoint, ModelKind, OutboxCheck, OutboxDefault, OutboxLevel, OutboxPolicy};

/// The Building's Outbox model row as stored; the default while none is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutboxSettings {
    pub enabled: bool,
    pub kind: ModelKind,
    pub address: String,
    pub model: String,
    /// The path Test found answering; `None` until a Test answered.
    pub endpoint: Option<ModelEndpoint>,
    pub may_send: bool,
    pub new_agent_policy: OutboxPolicy,
    pub least_policy: OutboxPolicy,
    pub key_set: bool,
    pub key_saved_at: Option<u64>,
    pub key_saved_by: Option<String>,
    pub paused_until: Option<u64>,
    pub fail_streak: u32,
    pub tested_at: Option<u64>,
    pub tested_ms: Option<u64>,
    pub tested_ok: Option<bool>,
    /// Whether the Outbox works in this Building now (the coworker rules on,
    /// every writer proven):
    /// not stored, the hub's `outbox_available`, given with every read.
    pub available: bool,
}

/// Why the Building refuses an approver's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceRefused {
    /// Below the Building's least policy (it is named).
    BelowLeast(OutboxPolicy),
    /// `send` while the Master does not allow the model to send.
    SendNotAllowed,
    /// A policy that is not free where the Outbox cannot work.
    Unavailable,
    /// A level for a loca that was deleted (or sealed) meanwhile.
    NoSuchLoca,
}

impl OutboxSettings {
    /// The Building's bound on what an approver chooses: no policy but free
    /// where the Outbox cannot work; else a policy at or above the least
    /// policy; `send` only while the Master allows it.
    pub fn allows(
        &self,
        policy: Option<OutboxPolicy>,
        check: Option<OutboxCheck>,
    ) -> Result<(), ChoiceRefused> {
        if !self.available && policy.is_some_and(|p| p != OutboxPolicy::Free) {
            return Err(ChoiceRefused::Unavailable);
        }
        if policy.is_some_and(|p| p < self.least()) {
            return Err(ChoiceRefused::BelowLeast(self.least()));
        }
        if check == Some(OutboxCheck::Send) && !self.may_send {
            return Err(ChoiceRefused::SendNotAllowed);
        }
        Ok(())
    }

    /// The Building's bound on a level chosen for one loca: free only where
    /// the least does not hold there (`outside`: not one of the agent's and
    /// its approver's own places); one that holds is `always` there, with
    /// its check step.
    pub fn allows_level(&self, level: OutboxLevel, outside: bool) -> Result<(), ChoiceRefused> {
        match level.check() {
            None if self.least().holds(outside) => Err(ChoiceRefused::BelowLeast(self.least())),
            None => Ok(()),
            check => self.allows(Some(OutboxPolicy::Always), check),
        }
    }

    /// The levels an approver may choose for a loca now, least strict first.
    pub fn levels(&self, outside: bool) -> Vec<OutboxLevel> {
        OutboxLevel::ALL
            .into_iter()
            .filter(|level| self.allows_level(*level, outside).is_ok())
            .collect()
    }

    /// The policies an approver may choose now, least strict first.
    pub fn policies(&self) -> Vec<OutboxPolicy> {
        OutboxPolicy::ALL
            .into_iter()
            .filter(|p| self.allows(Some(*p), None).is_ok())
            .collect()
    }

    /// The least policies the Master may choose: any where the Outbox can
    /// work, else only free.
    pub fn least_choices(&self) -> Vec<OutboxPolicy> {
        OutboxPolicy::ALL
            .into_iter()
            .filter(|p| self.available || *p == OutboxPolicy::Free)
            .collect()
    }

    /// The least policy that holds now: the stored one where the Outbox can
    /// work, free where it cannot (the stored one comes back with it).
    pub fn least(&self) -> OutboxPolicy {
        if self.available {
            self.least_policy
        } else {
            OutboxPolicy::Free
        }
    }

    /// Does the least policy hold any agent's messages now?
    pub fn least_holds(&self) -> bool {
        self.least() != OutboxPolicy::Free
    }

    /// The policy in force for an agent whose stored policy is `stored`:
    /// never below the least policy that holds (`least`), whatever the row
    /// says (one written before a raise, or by an agent the raise did not
    /// reach).
    pub fn in_force(&self, stored: OutboxPolicy) -> OutboxPolicy {
        stored.max(self.least())
    }

    /// The check steps an approver may choose now.
    pub fn checks(&self) -> Vec<OutboxCheck> {
        OutboxCheck::ALL
            .into_iter()
            .filter(|c| self.allows(None, Some(*c)).is_ok())
            .collect()
    }

    /// A choice made before (a person's default, the choice at an Accept
    /// that waited for the Master) as it lands now: free where the Outbox
    /// cannot work, else at the least policy at least; `advise` for a `send`
    /// the Master no longer allows.
    pub fn bounded(&self, choice: OutboxDefault) -> OutboxDefault {
        OutboxDefault {
            policy: if self.available {
                self.in_force(choice.policy)
            } else {
                OutboxPolicy::Free
            },
            check: match self.allows(None, Some(choice.check)) {
                Ok(()) => choice.check,
                Err(_) => OutboxCheck::Advise,
            },
        }
    }
}

/// A stored choice of an agent's (its policy, its check step) and who set
/// it when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored<T> {
    pub value: T,
    pub set_by: String,
    pub set_at: u64,
}
