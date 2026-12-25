//! Who a call could bring into a loca: the call's own checks for each member, decided and nothing minted or filed.
//!
//! `Hub::plan_call` is the part of a call that only reads: the invite's door
//! and seat refusals, then the coworker rules' decision (`CallRule`).
//! `Hub::call_member_to_room` acts on the plan; `Hub::callable` reads it for
//! every member, for "+ call" (`GET /rooms/{id}/callable`), so the dialog
//! offers only whom the call would take.

use super::super::coworkers::rules::CallRule;
use super::super::{Hub, InviteError, MemberRecord, RecoverMutex, RequestAuthority};
use super::CallRefusal;

/// A call decided and not yet made: the member, whether it holds a seat
/// there already, and what the coworker rules say.
pub(in crate::hub) struct CallPlan {
    pub(in crate::hub) member: MemberRecord,
    pub(in crate::hub) seated: bool,
    pub(in crate::hub) rule: CallRule,
}

/// One member as "+ call" sees it in one loca.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Callable {
    pub name: String,
    pub kind: String,
    /// A call would seat it, or file an entry request for it (`asks`).
    pub callable: bool,
    /// The call would only file an entry request: `waits_for` answers it.
    pub asks: bool,
    /// Whom that request would wait for, as the call's own answer says it:
    /// the agent's coworker by @name, or the Master.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<String>,
    /// It holds a seat here already. Callable all the same when the coworker
    /// rules keep that seat's door shut: the call opens it, or asks to.
    pub seated: bool,
    /// Why a call would not take it: the call's own refusal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl InviteError {
    /// The status and sentence a call answers this refusal with.
    pub fn refusal(&self) -> (u16, &'static str) {
        match self {
            Self::AlreadyInvited => (409, "already holds a davet for this loca"),
            Self::MemberNotFound => (404, "not a building member — admit them first"),
            Self::Full => (409, "this loca is full — no free seat"),
            Self::Reserved => (403, "iye is reserved for master, smaster and loca-care"),
            Self::Storage => (503, "could not save davet — try again"),
            Self::MissingRoom => (404, "create the loca before issuing a davet"),
            Self::Sealed => (409, "this loca is permanently sealed"),
            Self::NotInGroup => (
                403,
                "not a member of this loca's group — add them to the group first",
            ),
            Self::PrivatePair => (403, "a birebir admits only its two people"),
            Self::Lobby => (
                409,
                "every member is already in the Lobby — it takes no davet",
            ),
        }
    }
}

impl Hub {
    /// The checks of calling member `member_id` into `room`, in the call's
    /// order: the invite's door, its seat (a seat held already is no
    /// refusal: the gate may still ask), then the coworker rules. Writes nothing.
    pub(in crate::hub) fn plan_call(
        &self,
        member_id: &str,
        room: &str,
        actor: &RequestAuthority,
    ) -> Result<CallPlan, CallRefusal> {
        let member = self
            .invite_door(member_id, room, false)
            .map_err(CallRefusal::Invite)?;
        let seated = match self.invite_seat(&member, room) {
            Ok(()) => false,
            Err(InviteError::AlreadyInvited) => true,
            Err(error) => return Err(CallRefusal::Invite(error)),
        };
        let rule = self
            .coworker_call_rule(member_id, room, actor)
            .map_err(CallRefusal::Rules)?;
        Ok(CallPlan {
            member,
            seated,
            rule,
        })
    }

    /// Every Building member, by name, as a call by `actor` into `room`
    /// would take it (`plan_call`): callable, asking its coworker or the
    /// Master, or not and why. Nobody is called and nothing is filed.
    pub fn callable(&self, room: &str, actor: &RequestAuthority) -> Vec<Callable> {
        let mut members: Vec<(String, String, String)> = self
            .members
            .lock_or_recover()
            .values()
            .map(|m| (m.id.clone(), m.name.clone(), m.kind.clone()))
            .collect();
        members.sort_by(|a, b| a.1.cmp(&b.1));
        members
            .into_iter()
            .map(|(id, name, kind)| {
                let mut row = Callable {
                    name,
                    kind,
                    callable: true,
                    asks: false,
                    waits_for: None,
                    seated: false,
                    why: None,
                };
                let refused = match self.plan_call(&id, room, actor) {
                    Ok(plan) => {
                        row.seated = plan.seated;
                        match plan.rule {
                            CallRule::Ask(ask) => {
                                row.asks = true;
                                row.waits_for = Some(self.ask_waits_for(&ask));
                                None
                            }
                            CallRule::Granted(_) => None,
                            // The door admits it: a seat held is no call.
                            CallRule::Open => {
                                plan.seated.then(|| "already has a seat here".to_string())
                            }
                        }
                    }
                    Err(CallRefusal::Invite(error)) => Some(error.refusal().1.to_string()),
                    Err(CallRefusal::Rules(error)) => Some(error.message()),
                };
                row.callable = refused.is_none();
                row.why = refused;
                row
            })
            .collect()
    }
}
