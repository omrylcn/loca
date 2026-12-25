//! The Outbox: an agent's messages wait for its approver where others would read them; who approves, the line a loca shows, the notices.
//!
//! An agent's coworker (the Master while it has none) may ask that the
//! agent's messages wait for their approval outside their own places
//! (`outside`) or everywhere (`always`); `free`, the default, is the absence
//! of a policy (PRINCIPLES "Coworker"); that is the agent's default, and a
//! level chosen for one loca holds there in its place (`here.rs`,
//! `locas.rs`). Every agent message passes the gate
//! in `Hub::post_ranked` (`gate.rs`); a held one is stored, never read for
//! meaning, and leaves only when its approver approves or edits it from
//! their own person session (`decide.rs`), each through `post_ranked` again
//! so every loca rule applies at release. Discarded or past 24 hours
//! (`expire.rs`), its words are gone. The approver is derived at each
//! decision, never stored: a new coworker, or the Master once a coworker is
//! suspended, approves what waits at once.
//!
//! The word "hold" in this module's names is always `outbox_*`: the
//! coworker holds of `hub/coworkers/holds.rs` are something else.

pub(crate) mod agent;
mod audience;
mod choose;
mod decide;
pub(crate) mod entered;
mod expire;
mod gate;
mod here;
pub(crate) mod judge;
pub(crate) mod locas;
pub(crate) mod sealed;
pub(crate) mod settings;
#[cfg(test)]
mod tests;
mod view;

pub use decide::{OutboxCaller, OutboxEdit};

use protocol::{OutboxLine, OutboxLineState, OutboxPolicy};

use super::loca_removal::copies::shorten;
use super::notifications::{NOTIFICATION_BODY_MAX, NOTIFICATION_TITLE_MAX};
use super::{Hub, OperationScope};
use crate::store::outbox::{HoldRow, OutboxNotice};
use crate::sync::RecoverMutex;

/// How long a held message waits before it is dropped unread.
pub const OUTBOX_HOLD_MS: u64 = 86_400_000;

/// The operation id a release is posted under when the held message had
/// none (`outbox-<hold id>`); a client may not use it.
pub const RELEASE_OP_PREFIX: &str = "outbox-";

/// Why no policy can be set in this Building.
pub const OUTBOX_UNAVAILABLE: &str = "the Outbox works while the coworker rules are on, in a \
     Building where every writer is proven: invite-only entry (no shared Building key, \
     REQUIRE_INVITE), an ADMIN_TOKEN and REQUIRE_SESSIONS";

/// How many messages one agent may have waiting at once.
pub const OUTBOX_PENDING_MAX: u32 = 50;

/// One Outbox decision at a time, server-wide: the approve that releases a
/// hold and a discard, an expiry or a second approve of it must see each
/// other. Taken first, with no hub lock held (`Hub`'s lock order, 0b).
static DECIDING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Why an Outbox read or decision was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboxError {
    /// No valid session.
    Unauthenticated,
    /// An agent, a loca's invite, or a rank's key without a person session.
    OwnSession,
    /// No such hold for this caller, or no such agent.
    NotFound,
    /// The caller may not change this agent's policy.
    NotApprover,
    /// Not the oldest waiting message of its agent in its loca.
    NotHead,
    /// Decided already.
    AlreadyDecided,
    /// The agent left the Building: it can no longer be let out.
    AgentLeft,
    /// The coworker rules are off, or a writer's kind or name can still be
    /// chosen by the caller: no policy can be set (`outbox_available`).
    Unavailable,
    /// Past its 24 hours.
    Expired,
    /// The loca refused the message at release; it still waits.
    Refused(String),
    /// A body the route cannot use.
    BadRequest(&'static str),
    /// A policy below the Building's least policy.
    BelowLeast(OutboxPolicy),
    /// `send` while the Master does not allow the model to send.
    SendNotAllowed,
    /// Only the Master changes the Building's Outbox.
    MasterOnly,
    /// The model has no usable address or name yet.
    NotConnected,
    /// The model is connected but off, or paused after failures (`true`).
    ModelOff(bool),
    /// The saved key does not open under this Building's root key.
    KeyUnreadable,
    Storage,
}

impl From<crate::store::outbox::model::ChoiceRefused> for OutboxError {
    fn from(refused: crate::store::outbox::model::ChoiceRefused) -> Self {
        match refused {
            crate::store::outbox::model::ChoiceRefused::BelowLeast(least) => {
                OutboxError::BelowLeast(least)
            }
            crate::store::outbox::model::ChoiceRefused::SendNotAllowed => {
                OutboxError::SendNotAllowed
            }
            crate::store::outbox::model::ChoiceRefused::Unavailable => OutboxError::Unavailable,
            crate::store::outbox::model::ChoiceRefused::NoSuchLoca => OutboxError::NotFound,
        }
    }
}

impl OutboxError {
    pub fn status(&self) -> u16 {
        match self {
            OutboxError::Unauthenticated => 401,
            OutboxError::OwnSession | OutboxError::NotApprover | OutboxError::MasterOnly => 403,
            OutboxError::NotFound => 404,
            OutboxError::NotHead
            | OutboxError::AlreadyDecided
            | OutboxError::AgentLeft
            | OutboxError::Unavailable
            | OutboxError::BelowLeast(_)
            | OutboxError::SendNotAllowed
            | OutboxError::NotConnected
            | OutboxError::ModelOff(_)
            | OutboxError::KeyUnreadable
            | OutboxError::Refused(_) => 409,
            OutboxError::Expired => 410,
            OutboxError::BadRequest(_) => 400,
            OutboxError::Storage => 503,
        }
    }

    pub fn message(&self) -> String {
        match self {
            OutboxError::Unauthenticated => "session token required (POST /sessions)".into(),
            OutboxError::OwnSession => "approve from your own session".into(),
            OutboxError::NotFound => "no such message waits for you".into(),
            OutboxError::NotApprover => {
                "only the agent's coworker (the Master, when it has none) sets this".into()
            }
            OutboxError::NotHead => "not first in line".into(),
            OutboxError::AlreadyDecided => "already decided".into(),
            OutboxError::AgentLeft => "the agent left".into(),
            OutboxError::Unavailable => OUTBOX_UNAVAILABLE.into(),
            OutboxError::Expired => "it waited 24 hours and was dropped".into(),
            OutboxError::Refused(why) => why.clone(),
            OutboxError::BadRequest(why) => (*why).into(),
            OutboxError::BelowLeast(least) => format!(
                "the Building's least policy is \"{}\": choose it or a stricter one",
                least.word()
            ),
            OutboxError::SendNotAllowed => {
                "the Master does not allow the Outbox model to send messages".into()
            }
            OutboxError::MasterOnly => "only the Master changes the Building's Outbox".into(),
            OutboxError::NotConnected => {
                "connect a model first: an https:// address (http:// only to this machine) and \
                 a model's name"
                    .into()
            }
            OutboxError::ModelOff(true) => {
                "the Outbox model is paused for five minutes after three failures in a row; \
                 check again once it answers again"
                    .into()
            }
            OutboxError::ModelOff(false) => {
                "the Outbox model is off: the Master turns it on in Building › Settings › Outbox"
                    .into()
            }
            OutboxError::KeyUnreadable => {
                "the saved key cannot be read on this server: enter it again".into()
            }
            OutboxError::Storage => "could not read the Outbox — try again".into(),
        }
    }
}

/// What an Outbox notice is about: the hold, and whether it asks its
/// approver to decide (`true`) or tells the agent an outcome.
#[derive(Debug, Clone, Copy)]
pub(in crate::hub) struct OutboxAbout(pub i64, pub bool);

/// Who approves an agent's messages now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hub) struct Approver {
    pub principal: String,
    pub name: String,
    pub is_master: bool,
}

impl OperationScope {
    /// The verified principal behind the scope, when there is one.
    pub(in crate::hub) fn principal(&self) -> Option<&str> {
        self.principal.as_deref()
    }

    /// The scope a held message was posted under, rebuilt to release it, so
    /// its `op_id` then replays the delivered message.
    pub(in crate::hub) fn stored(key: String, principal: Option<String>) -> Self {
        OperationScope {
            key,
            principal,
            prior_rest_key: None,
        }
    }
}

impl Hub {
    /// Whether the Outbox works here: while the coworker rules are on, and
    /// only where who writes is proven, the door those rules need
    /// (`coworker_rules_unavailable`): no shared Building key,
    /// REQUIRE_INVITE, an ADMIN_TOKEN, REQUIRE_SESSIONS.
    pub fn outbox_available(&self) -> bool {
        self.coworker_rules_unavailable().is_none() && !self.outbox_switched_off()
    }

    /// The Outbox is part of the coworker rules: while the Master has them
    /// off, no policy holds anyone, whatever is stored (it holds again when
    /// they are turned on). A switch that cannot be read is not off: words
    /// under review are never let out by a failed read.
    pub(in crate::hub) fn outbox_switched_off(&self) -> bool {
        !self.store.coworker_rules_on().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the coworker rules switch; the Outbox stays on");
            true
        })
    }

    /// The agent's approver: its coworker, else the Master; `None` while the
    /// Building has no Master. What cannot be read is an error.
    pub(in crate::hub) fn outbox_approver(
        &self,
        agent: &str,
    ) -> Result<Option<Approver>, OutboxError> {
        let coworker = self
            .coworker_of_agent(agent)
            .map_err(|_| OutboxError::Storage)?;
        if let Some(human) = coworker {
            let name = self
                .store
                .active_principal_read(&human)
                .map_err(|_| OutboxError::Storage)?
                .map(|p| p.display_name)
                .unwrap_or_default();
            return Ok(Some(Approver {
                principal: human,
                name,
                is_master: false,
            }));
        }
        Ok(self.store.active_master_principal().map(|m| Approver {
            principal: m.id,
            name: m.display_name,
            is_master: true,
        }))
    }

    /// An agent's ask for a new coworker while its policy, or any loca's
    /// level, is not free:
    /// refused before any request is made, since no accept of it could be
    /// recorded (the store refuses that write, `Answered::OutboxOn`). Asked
    /// only while the coworker rules are on: off, there is no ask.
    pub(in crate::hub) fn outbox_relation_guard(
        &self,
        agent: &str,
        new_human: &str,
    ) -> Result<(), crate::hub::coworkers::CoworkerError> {
        use crate::hub::coworkers::CoworkerError;
        if !self
            .outbox_reviewed_anywhere(agent)
            .map_err(|_| CoworkerError::Storage)?
        {
            return Ok(());
        }
        let approver = self
            .outbox_approver(agent)
            .map_err(|_| CoworkerError::Storage)?;
        if approver.as_ref().is_some_and(|a| a.principal == new_human) {
            return Ok(());
        }
        Err(self.outbox_on(agent))
    }

    /// The refusal of a coworker change while `agent`'s Outbox is on,
    /// naming who can lower it.
    pub(in crate::hub) fn outbox_on(&self, agent: &str) -> crate::hub::coworkers::CoworkerError {
        let approver = self
            .outbox_approver(agent)
            .inspect_err(|error| tracing::warn!(?error, "outbox approver not read"))
            .ok()
            .flatten();
        crate::hub::coworkers::CoworkerError::OutboxOn {
            agent: self.outbox_name(agent),
            approver: approver.map_or_else(|| "the Master".into(), |a| a.name),
            waiting: self.outbox_switched_off(),
        }
    }

    /// The agent's policy in force now, the one the hold path uses: free
    /// while the coworker rules are off (`outbox_switched_off`), else its
    /// stored policy, and for an agent the rules bind at least the
    /// Building's least policy (`OutboxSettings::in_force`), whatever row a
    /// raise missed or wrote before.
    pub(in crate::hub) fn outbox_policy_of(
        &self,
        agent: &str,
    ) -> Result<OutboxPolicy, OutboxError> {
        if self.outbox_switched_off() {
            return Ok(OutboxPolicy::Free);
        }
        let stored = self
            .store
            .outbox_policy(agent)
            .map_err(|_| OutboxError::Storage)?
            .map_or(OutboxPolicy::Free, |s| s.value);
        // One that cannot be read counts as ruled: held, never let out.
        if !self.ruled_or_unread(agent) {
            return Ok(stored);
        }
        let settings = self.outbox_settings().map_err(|_| OutboxError::Storage)?;
        Ok(settings.in_force(stored))
    }

    /// A principal's name now, or its id when it is gone.
    pub(in crate::hub) fn outbox_name(&self, principal: &str) -> String {
        self.store
            .active_principal(principal)
            .map_or_else(|| principal.to_string(), |p| p.display_name)
    }

    /// The wordless line of `row` in its loca.
    pub(in crate::hub) fn outbox_line(
        &self,
        row: &HoldRow,
        approver: Option<&Approver>,
        state: OutboxLineState,
    ) -> OutboxLine {
        OutboxLine {
            id: row.id,
            agent: self.outbox_name(&row.agent_principal),
            approver: approver.map(|a| a.name.clone()).unwrap_or_default(),
            approver_is_master: approver.is_none_or(|a| a.is_master),
            since: row.created_at,
            state,
            reply_to: view::held_body(row).and_then(|body| body.reply_to),
        }
    }

    /// Send `line` to everyone in its hold's loca.
    pub(in crate::hub) fn outbox_broadcast(&self, room: &str, line: OutboxLine) {
        if let Some(r) = self.rooms.lock_or_recover().get(room) {
            let _ = r.tx.send(protocol::ServerFrame::Outbox { line });
        }
    }

    /// `agent`'s approver changed while the coworker rules are off, and no
    /// other notice says so: the new one hears of the oldest message held
    /// before that still waits, in words that name neither the relation nor
    /// the Outbox. With nothing waiting, nobody hears anything.
    pub(in crate::hub) fn outbox_tell_still_waiting(&self, agent: &str, name: &str) {
        let first = self.store.outbox_pending(None).map(|rows| {
            rows.into_iter()
                .find(|row: &HoldRow| row.agent_principal == agent)
        });
        let told = match (first, self.outbox_approver(agent)) {
            (Ok(Some(row)), Ok(Some(approver))) => Some((row, approver)),
            (Ok(_), Ok(_)) => None,
            _ => {
                tracing::warn!("could not read what waits for a new approver; they are not told");
                None
            }
        };
        if let Some((row, approver)) = told {
            self.outbox_tell(
                &approver.principal,
                OutboxAbout(row.id, true),
                &format!("A message of @{name} waits for you"),
                &format!("In {}. Send it or discard it.", self.loca_label(&row.room)),
            );
        }
    }

    /// Tell `to` something about hold `hold_id`, as a notice from Loca on
    /// their Lobby line, cut to a notice's bounds (a kit refuses a longer
    /// row). A notice that cannot be written is logged: the decision it
    /// tells of stands.
    pub(in crate::hub) fn outbox_tell(
        &self,
        to: &str,
        about: OutboxAbout,
        title: &str,
        body: &str,
    ) {
        let notice = OutboxNotice {
            to,
            hold_id: about.0,
            for_approver: about.1,
            title: &shorten(title, NOTIFICATION_TITLE_MAX),
            body: &shorten(body, NOTIFICATION_BODY_MAX),
            at: (self.now_ms)(),
        };
        match self.store.outbox_notice(&notice) {
            Ok(row) => self.announce_notification(&[to.to_string()], &row),
            Err(error) => tracing::warn!(%error, hold = about.0, "outbox notice not written"),
        }
    }
}
