//! What an agent's Outbox is in one loca: its approver's level there, else the agent's default, never below the Building's least.
//!
//! The one answer the gate and the model's check read where a loca is
//! known. A level chosen for the loca holds there (any level but free holds
//! every message, checked by its step); where nobody chose, the agent's own
//! policy and check step are the default (`outside` read by `audience.rs`).
//! The least then raises it: `always` holds everywhere, `outside` everywhere
//! but the approver's own places. A message behind a waiting one of the same
//! agent in the same loca waits whatever this says (`gate.rs`). A check step
//! that names the model is what was chosen; the step that can happen
//! (`step_now`) is the one bound the judge reads before it queues, asks or
//! sends, and the list of levels before it says what is in force: no model
//! in a Birebir or while it is off, no send without the Master's word.

use protocol::{OutboxCheck, OutboxLevel, OutboxPolicy};

use super::audience::Audience;
use super::OutboxError;
use crate::hub::{Hub, LocaKind};
use crate::store::outbox::locas::OwnLevels;
use crate::store::outbox::model::OutboxSettings;

/// What the Building lets the Outbox model do now, whatever loca it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) struct ModelNow {
    /// It answers (`outbox_model_on`).
    pub on: bool,
    /// The Master allows it to send.
    pub may_send: bool,
}

/// Why the model does less than the check step chosen says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) enum StepBound {
    ModelOff,
    Birebir,
    SendNotAllowed,
}

impl StepBound {
    /// The reason, as the log says it.
    pub(in crate::hub) fn why(self) -> &'static str {
        match self {
            StepBound::ModelOff => "the Outbox model is off",
            StepBound::Birebir => "a Birebir",
            StepBound::SendNotAllowed => "the Master does not allow the model to send",
        }
    }
}

/// The step that can happen where `chosen` is the check step, and what
/// keeps it below that: `me` where the model reads nothing, `advise` where
/// it may not send.
pub(in crate::hub) fn step_now(
    chosen: OutboxCheck,
    birebir: bool,
    model: ModelNow,
) -> (OutboxCheck, Option<StepBound>) {
    match chosen {
        OutboxCheck::Me => (OutboxCheck::Me, None),
        _ if !model.on => (OutboxCheck::Me, Some(StepBound::ModelOff)),
        _ if birebir => (OutboxCheck::Me, Some(StepBound::Birebir)),
        OutboxCheck::Send if !model.may_send => {
            (OutboxCheck::Advise, Some(StepBound::SendNotAllowed))
        }
        step => (step, None),
    }
}

/// An agent's Outbox in one loca now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) struct OutboxHere {
    /// Its messages there wait for its approver.
    pub held: bool,
    /// The check step chosen for a waiting one there (`step_now` says which
    /// can happen).
    pub check: OutboxCheck,
}

/// The check step in a loca: the chosen level's, else the default's (a loca
/// chosen free that the least holds is checked as the default says).
pub(in crate::hub) fn check_here(chosen: Option<OutboxLevel>, default: OutboxCheck) -> OutboxCheck {
    chosen.and_then(OutboxLevel::check).unwrap_or(default)
}

/// The rule itself, read from nothing: the level `chosen` for the loca (or
/// `None`), the agent's `default` policy and check step, the `least` that
/// holds for it, and whether the loca is one of its approver's own places.
pub(in crate::hub) fn level_here(
    chosen: Option<OutboxLevel>,
    default: (OutboxPolicy, OutboxCheck),
    least: OutboxPolicy,
    audience: Audience,
) -> OutboxHere {
    let outside = audience == Audience::Outside;
    let by_choice = match chosen {
        Some(level) => level != OutboxLevel::Free,
        None => default.0.holds(outside),
    };
    OutboxHere {
        held: by_choice || least.holds(outside),
        check: check_here(chosen, default.1),
    }
}

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

impl Hub {
    /// `agent`'s Outbox in `room` now (`level_here`): held never while the
    /// coworker rules are off; the least only for an agent they bind (one
    /// that cannot be read counts as bound). What cannot be read is an error.
    pub(in crate::hub) fn outbox_level_here(
        &self,
        agent: &str,
        room: &str,
    ) -> Result<OutboxHere, OutboxError> {
        let chosen = self
            .store
            .outbox_loca_level(agent, room)
            .map_err(storage)?
            .map(|s| s.value);
        let policy = self
            .store
            .outbox_policy(agent)
            .map_err(storage)?
            .map_or(OutboxPolicy::Free, |s| s.value);
        let check = self.outbox_default_check(agent)?;
        let least = if self.ruled_or_unread(agent) {
            self.outbox_settings().map_err(storage)?.least()
        } else {
            OutboxPolicy::Free
        };
        // The audience is read only where `outside` asks it.
        let asks =
            (chosen.is_none() && policy == OutboxPolicy::Outside) || least == OutboxPolicy::Outside;
        let audience = if asks {
            let approver = self.outbox_approver(agent)?;
            self.outbox_audience(agent, room, approver.as_ref())
        } else {
            Audience::Outside
        };
        let mut here = level_here(chosen, (policy, check), least, audience);
        if self.outbox_switched_off() {
            here.held = false;
        }
        Ok(here)
    }

    /// The check step a waiting message of `agent` in `room` takes now.
    pub(in crate::hub) fn outbox_check_here(
        &self,
        agent: &str,
        room: &str,
    ) -> Result<OutboxCheck, OutboxError> {
        let chosen = self
            .store
            .outbox_loca_level(agent, room)
            .map_err(storage)?
            .map(|s| s.value);
        Ok(check_here(chosen, self.outbox_default_check(agent)?))
    }

    /// What the Building lets the model do now (`step_now`).
    pub(in crate::hub) fn outbox_model_now(&self, settings: &OutboxSettings) -> ModelNow {
        ModelNow {
            on: self.outbox_model_on(settings),
            may_send: settings.may_send,
        }
    }

    /// Is `room` a loca whose words never go to any model: a Birebir?
    pub(in crate::hub) fn outbox_never_judged(&self, room: &str) -> bool {
        self.loca_kind(room) == LocaKind::Birebir
    }

    /// The levels chosen per loca for `agent`, counted; none while the
    /// coworker rules are off (`store::outbox::locas::own_levels`).
    pub(in crate::hub) fn outbox_own_levels(&self, agent: &str) -> Result<OwnLevels, OutboxError> {
        self.store.outbox_own_levels(agent).map_err(storage)
    }

    /// The agent's own check step, its default: `me` without a row.
    pub(in crate::hub) fn outbox_default_check(
        &self,
        agent: &str,
    ) -> Result<OutboxCheck, OutboxError> {
        Ok(self
            .store
            .outbox_check(agent)
            .map_err(storage)?
            .map_or(OutboxCheck::Me, |c| c.value))
    }

    /// Are `agent`'s words reviewed anywhere now: its default policy in
    /// force (the least included), or a loca's level that is not free?
    /// Asked where no loca is known: a name another writer gives, and a
    /// change of approver.
    pub(in crate::hub) fn outbox_reviewed_anywhere(
        &self,
        agent: &str,
    ) -> Result<bool, OutboxError> {
        Ok(self.outbox_policy_of(agent)? != OutboxPolicy::Free
            || self.outbox_own_levels(agent)?.held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::OutboxCheck::{Advise, Me, Send};
    use protocol::OutboxPolicy::{Always, Free, Outside};
    use Audience::{Ours, Outside as Out};

    /// Every pair × default × least × audience the rule tells apart.
    #[test]
    fn a_loca_holds_by_its_level_else_the_default_never_below_the_least() {
        use OutboxLevel as L;
        /// The choice, the default, the least, the audience; then held and the check.
        type Case = (
            Option<OutboxLevel>,
            (OutboxPolicy, OutboxCheck),
            OutboxPolicy,
            Audience,
            bool,
            OutboxCheck,
        );
        let cases: &[Case] = &[
            // Nobody chose: the default, exactly as before.
            (None, (Free, Me), Free, Out, false, Me),
            (None, (Outside, Me), Free, Out, true, Me),
            (None, (Outside, Advise), Free, Ours, false, Advise),
            (None, (Always, Send), Free, Ours, true, Send),
            // A choice holds over the default, either way.
            (Some(L::Free), (Always, Advise), Free, Out, false, Advise),
            (Some(L::Me), (Free, Advise), Free, Ours, true, Me),
            (Some(L::Advise), (Always, Me), Free, Out, true, Advise),
            (Some(L::Send), (Outside, Me), Free, Ours, true, Send),
            // The least raises what is below it.
            (Some(L::Free), (Free, Me), Always, Ours, true, Me),
            (Some(L::Free), (Free, Advise), Outside, Out, true, Advise),
            (Some(L::Free), (Free, Me), Outside, Ours, false, Me),
            (None, (Free, Me), Outside, Out, true, Me),
            (None, (Free, Me), Outside, Ours, false, Me),
            (None, (Free, Send), Always, Ours, true, Send),
            // It never lowers.
            (Some(L::Me), (Free, Me), Outside, Ours, true, Me),
        ];
        for (chosen, default, least, audience, held, check) in cases.iter().copied() {
            let here = level_here(chosen, default, least, audience);
            assert_eq!(
                here,
                OutboxHere { held, check },
                "{chosen:?} {default:?} least {least:?} {audience:?}"
            );
        }
    }

    /// The step that can happen, for each chosen one: none by the model
    /// while it is off or in a Birebir, no send without the Master's word.
    #[test]
    fn no_step_names_a_model_that_does_not_act() {
        let now = |on, may_send| ModelNow { on, may_send };
        for (chosen, birebir, model, step, bound) in [
            (Me, false, now(true, true), Me, None),
            (Me, true, now(false, false), Me, None),
            (Advise, false, now(true, false), Advise, None),
            (Send, false, now(true, true), Send, None),
            (
                Send,
                false,
                now(true, false),
                Advise,
                Some(StepBound::SendNotAllowed),
            ),
            (Send, false, now(false, true), Me, Some(StepBound::ModelOff)),
            (
                Advise,
                false,
                now(false, false),
                Me,
                Some(StepBound::ModelOff),
            ),
            (Advise, true, now(true, true), Me, Some(StepBound::Birebir)),
            (Send, true, now(true, true), Me, Some(StepBound::Birebir)),
        ] {
            assert_eq!(
                step_now(chosen, birebir, model),
                (step, bound),
                "{chosen:?} birebir {birebir} {model:?}"
            );
        }
    }
}
