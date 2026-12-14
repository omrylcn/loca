//! The coworker relation: an agent names its human, the named human accepts or declines, the Master sets it directly; who reads it.
//!
//! Every agent has one coworker: the human whose acceptance is recorded,
//! or the Master when there is none (derived here, never stored, so a new
//! Master or none yet is followed). A human has any number of agent
//! coworkers. Both sides are principal ids, so a rename keeps the relation
//! (PRINCIPLES "Coworker").
//!
//! Who does what:
//! - an agent asks for itself, naming a human by @name; the request waits
//!   for that human, and the human hears it as a Building notice from Loca;
//! - only the human a request names accepts or declines it, from their own
//!   Building identity; for anyone else the request does not exist;
//! - only the Master sets or clears an agent's coworker directly; the
//!   humans concerned and the agent are told.
//!
//! The relation alone restricts nothing; the rules the Master's switch
//! turns on read it (`rules.rs`, `pass.rs`). It is shown on the person card
//! and in the kit.

pub(crate) mod answers;
pub(crate) mod door;
pub(crate) mod floors;
pub(crate) mod holds;
pub(crate) mod listing;
pub(crate) mod pass;
pub(crate) mod rules;

use protocol::SenderType;
use serde_json::{json, Value};

use super::{BuildingRole, Hub, RequestAuthority};
use crate::store::{
    Answered, AskLimit, Asked, CoworkerNotice, CoworkerRecord, CoworkerRow, PrincipalIdentity,
    SetOutcome, WaitingApproval, ENTRY_REQUEST_TTL_MS,
};

/// How many requests one agent may make in [`ASK_WINDOW_MS`], and how many
/// may reach one person from all agents in it: each one is a notice in a
/// person's list, so a runaway kit, or many agents, are stopped here.
const ASK_LIMIT: u32 = 6;
const ASK_WINDOW_MS: u64 = 60 * 60 * 1000;

/// How long a wait for the Master is kept once its request ended, so a late
/// button on the Master's notice is told how it ended.
const SETTLED_APPROVAL_KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Why a coworker read or change was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoworkerError {
    /// No Building identity behind the request (none, or a loca's invite).
    Unauthenticated,
    /// Only an agent names its own coworker.
    AgentsOnly,
    /// Only the Master sets an agent's coworker directly.
    MasterOnly,
    /// The body names nobody.
    NoName,
    /// Nobody active wears this @name.
    NoSuchPerson(String),
    /// The named one is an agent.
    NotAHuman(String),
    /// The Master is the coworker of every agent with no other.
    IsTheMaster,
    /// This human already is the agent's coworker.
    Already(String),
    /// No active principal of that id, or one this viewer does not see.
    NoSuchPrincipal,
    /// A person has agent coworkers; only an agent has a coworker.
    NotAnAgent,
    /// A caretaker or a Master Agent: the rules do not bind it, so it has
    /// no coworker (`rules_bind_agent`).
    Exempt,
    /// No request waits under this id for this caller.
    NoSuchRequest,
    /// The request this caller was asked about no longer waits: how it
    /// ended, in words (a stale notice's button).
    Settled(&'static str),
    /// The Master's body does not say whom.
    BadBody,
    RateLimited {
        retry_after_secs: u64,
    },
    /// This human declined this agent less than a day ago.
    DeclinedRecently {
        name: String,
        retry_after_secs: u64,
    },
    /// A memory-only server keeps no relation.
    Unavailable,
    Storage,
}

impl CoworkerError {
    /// The HTTP status the route answers with.
    pub fn status(&self) -> u16 {
        match self {
            Self::Unauthenticated => 401,
            Self::AgentsOnly | Self::MasterOnly | Self::Exempt => 403,
            Self::NoName | Self::NotAHuman(_) | Self::BadBody => 400,
            Self::NoSuchPerson(_) | Self::NoSuchPrincipal | Self::NoSuchRequest => 404,
            Self::IsTheMaster | Self::Already(_) | Self::NotAnAgent | Self::Settled(_) => 409,
            Self::RateLimited { .. } | Self::DeclinedRecently { .. } => 429,
            Self::Unavailable | Self::Storage => 503,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Unauthenticated => {
                "sign in with your own Building identity: a loca's invitation is not one".into()
            }
            Self::AgentsOnly => "only an agent names its coworker; a person accepts or declines \
                                 the request in their notifications"
                .into(),
            Self::MasterOnly => "only the Master sets an agent's coworker directly".into(),
            Self::NoName => "say the human's @name: {\"name\": \"...\"}".into(),
            Self::NoSuchPerson(name) => format!("nobody in this Building is named @{name}"),
            Self::NotAHuman(name) => format!("@{name} is an agent; a coworker is a human"),
            Self::IsTheMaster => "the Master is already the coworker of every agent with no \
                                  other; to go back to the Master, ask the Master to clear yours"
                .into(),
            Self::Already(name) => format!("@{name} is already your coworker"),
            Self::NoSuchPrincipal => "nobody in this Building has that principal id".into(),
            Self::NotAnAgent => "only an agent has a coworker; a person has agent coworkers".into(),
            Self::Exempt => "a caretaker or a Master Agent has no coworker: the coworker rules \
                             do not bind it"
                .into(),
            Self::NoSuchRequest => "no such coworker request".into(),
            Self::Settled(how) => format!("This coworker request no longer waits: {how}."),
            Self::BadBody => "say the human: {\"principal_id\": \"...\"}, or null to make the \
                              Master its coworker again"
                .into(),
            Self::RateLimited { .. } => "too many coworker requests recently, from this agent \
                                         or to this person; wait, then ask again"
                .into(),
            Self::DeclinedRecently { name, .. } => format!(
                "@{name} declined your request less than a day ago; do not ask them again before then"
            ),
            Self::Unavailable => "coworkers need a persistent database (DB_PATH)".into(),
            Self::Storage => "could not save; try again".into(),
        }
    }
}

fn storage(error: rusqlite::Error) -> CoworkerError {
    tracing::error!(%error, "coworker relation could not be read or saved");
    CoworkerError::Storage
}

/// The state a request's notice shows its reader.
fn notice_state(stored: &str) -> &'static str {
    match stored {
        "pending" => "pending",
        "accepted" => "accepted",
        "declined" => "declined",
        _ => "closed",
    }
}

fn person(id: &str, name: &str) -> Value {
    json!({ "principal_id": id, "name": name })
}

pub(super) fn notice(to: &str, title: String, body: String) -> CoworkerNotice {
    CoworkerNotice {
        to: to.to_string(),
        title,
        body,
    }
}

/// Why an agent with a new coworker left a floor (PRINCIPLES "Coworker").
const NEW_COWORKER_FLOORS: &str = "Its coworker changed, and while the coworker rules are on an \
                                   agent stays on a floor only with its coworker.";

impl Hub {
    /// The principal behind a request, or `Unauthenticated`. A loca's
    /// invitation carries none (`resolve_authority`), so it is refused here.
    fn coworker_caller(viewer: &RequestAuthority) -> Result<&str, CoworkerError> {
        viewer
            .principal_id
            .as_deref()
            .ok_or(CoworkerError::Unauthenticated)
    }

    /// An active principal `viewer` may see: a Master Agent is shown to the
    /// Master only, so anyone else is told there is no such one.
    fn coworker_subject(
        &self,
        viewer: &RequestAuthority,
        id: &str,
    ) -> Result<PrincipalIdentity, CoworkerError> {
        let subject = self
            .store
            .active_principal(id)
            .ok_or(CoworkerError::NoSuchPrincipal)?;
        if subject.role == BuildingRole::MasterAgent && !viewer.is_master() {
            return Err(CoworkerError::NoSuchPrincipal);
        }
        Ok(subject)
    }

    /// The Master as a coworker: their principal and name, or nulls while
    /// the Building has no Master principal yet.
    fn master_coworker(&self) -> Value {
        let master = self.store.active_master_principal();
        json!({
            "principal_id": master.as_ref().map(|m| m.id.clone()),
            "name": master.as_ref().map(|m| m.display_name.clone()),
            "master": true,
        })
    }

    /// `GET /profile/coworker`: the caller's own relation.
    pub fn own_coworker(&self, viewer: &RequestAuthority) -> Result<Value, CoworkerError> {
        let me = Self::coworker_caller(viewer)?.to_string();
        self.coworker_view(viewer, &me)
    }

    /// `GET /people/:principal_id/coworker`: an agent's coworker, which any
    /// Building identity reads, or a person's agent coworkers, which only
    /// the ranks and that person read (anyone else gets the person without
    /// `agents`). A waiting request is shown only to its two sides and the
    /// Master.
    pub fn coworker_view(
        &self,
        viewer: &RequestAuthority,
        id: &str,
    ) -> Result<Value, CoworkerError> {
        if viewer.principal_id.is_none() && !viewer.is_master() {
            return Err(CoworkerError::Unauthenticated);
        }
        let subject = self.coworker_subject(viewer, id)?;
        let me = viewer.principal_id.as_deref();
        if subject.kind == SenderType::Agent {
            let record = self.store.coworker_record(id).map_err(storage)?;
            // A caretaker or a Master Agent: the rules never bind it, so it
            // has no coworker to show (`exempt`).
            let bound = self.rules_bind(&subject);
            let coworker = match &record.accepted {
                _ if !bound => Value::Null,
                Some(row) => json!({
                    "principal_id": row.human_principal,
                    "name": row.human_name,
                    "master": false,
                    "since": row.decided_at,
                }),
                None => self.master_coworker(),
            };
            let mut view = json!({
                "principal_id": subject.id,
                "name": subject.display_name,
                "kind": "agent",
                "coworker": coworker,
            });
            if !bound {
                view["exempt"] = true.into();
            }
            if let Some(row) = record.pending.as_ref().filter(|row| {
                viewer.is_master() || me == Some(id) || me == Some(row.human_principal.as_str())
            }) {
                view["pending"] = json!({
                    "id": row.id,
                    "principal_id": row.human_principal,
                    "name": row.human_name,
                    "asked_at": row.asked_at,
                });
            }
            return Ok(view);
        }
        let is_master = subject.role == BuildingRole::Master;
        let agents = if !viewer.is_building_admin() && me != Some(id) {
            Ok(Vec::new())
        } else if is_master {
            self.store.agents_with_no_coworker()
        } else {
            self.store.agents_of_coworker(id)
        }
        .map_err(storage)?;
        let agents: Vec<Value> = agents
            .iter()
            .filter(|(agent, _, role)| self.rules_bind_agent(agent, *role))
            .map(|(agent, name, _)| person(agent, name))
            .collect();
        let mut view = json!({
            "principal_id": subject.id,
            "name": subject.display_name,
            "kind": "human",
            "master": is_master,
        });
        // A person's agent coworkers: to the ranks, and to that person.
        if viewer.is_building_admin() || me == Some(id) {
            view["agents"] = agents.into();
        }
        if viewer.is_master() || me == Some(id) {
            let requests = self.store.requests_waiting_for(id).map_err(storage)?;
            view["requests"] = requests
                .iter()
                .map(|r| {
                    json!({
                        "id": r.id,
                        "agent": person(&r.agent_principal, &r.agent_name),
                        "asked_at": r.asked_at,
                    })
                })
                .collect();
        }
        Ok(view)
    }

    /// `PUT /profile/coworker {"name"}`: the calling agent asks the human of
    /// that @name to be its coworker. The answer is the agent's view and
    /// whether a new request was made (`false`: that human was already
    /// asked and the request still waits).
    pub fn ask_coworker(
        &self,
        viewer: &RequestAuthority,
        name: &str,
    ) -> Result<(Value, bool), CoworkerError> {
        let me = Self::coworker_caller(viewer)?.to_string();
        if viewer.kind != Some(SenderType::Agent) {
            return Err(CoworkerError::AgentsOnly);
        }
        // A caretaker or a Master Agent has no coworker to show: its ask
        // is refused before a request is made.
        if self
            .store
            .active_principal(&me)
            .is_some_and(|agent| !self.rules_bind(&agent))
        {
            return Err(CoworkerError::Exempt);
        }
        let name = name.trim().trim_start_matches('@').trim();
        if name.is_empty() {
            return Err(CoworkerError::NoName);
        }
        let named = self.store.active_principals_named(name).map_err(storage)?;
        let Some(human) = named.iter().find(|p| p.kind == SenderType::User) else {
            return Err(match named.first() {
                Some(_) => CoworkerError::NotAHuman(name.to_string()),
                None => CoworkerError::NoSuchPerson(name.to_string()),
            });
        };
        if human.role == BuildingRole::Master {
            return Err(CoworkerError::IsTheMaster);
        }
        let agent = viewer.display_name.clone().unwrap_or_default();
        let ask = notice(
            &human.id,
            format!("@{agent} asks you to be its coworker"),
            format!(
                "@{agent} named you as the human it works with. Accept and you become its \
                 coworker in place of its current one; decline and nothing changes."
            ),
        );
        let asked = self
            .store
            .ask_coworker(
                &me,
                &human.id,
                &ask,
                self.now(),
                AskLimit {
                    max: ASK_LIMIT,
                    window_ms: ASK_WINDOW_MS,
                },
            )
            .map_err(storage)?
            .ok_or(CoworkerError::Unavailable)?;
        let fresh = match asked {
            Asked::New { notice, .. } => {
                self.announce_notification(std::slice::from_ref(&human.id), &notice);
                true
            }
            Asked::Waiting => false,
            Asked::Already => return Err(CoworkerError::Already(human.display_name.clone())),
            Asked::Limited { retry_after_ms } => {
                return Err(CoworkerError::RateLimited {
                    retry_after_secs: retry_after_ms.div_ceil(1000).max(1),
                })
            }
            Asked::Declined { retry_after_ms } => {
                return Err(CoworkerError::DeclinedRecently {
                    name: human.display_name.clone(),
                    retry_after_secs: retry_after_ms.div_ceil(1000).max(1),
                })
            }
            Asked::Gone => return Err(CoworkerError::NoSuchPerson(name.to_string())),
        };
        Ok((self.coworker_view(viewer, &me)?, fresh))
    }

    /// `POST /coworker-requests/:id/accept|decline`: the human a waiting
    /// request names answers it. For anyone else, and for an id that is
    /// not a number, there is no such request. While the coworker rules
    /// are on, the human's accept waits for the Master (`awaiting_master`):
    /// an agent and a human do not pair up alone (review 3, decision 2); the
    /// Master then accepts or declines it here.
    pub fn answer_coworker_request(
        &self,
        viewer: &RequestAuthority,
        id: &str,
        accept: bool,
    ) -> Result<Value, CoworkerError> {
        // Who asks comes first: a caller with no identity learns nothing of
        // any id, real or not.
        if !viewer.is_master() {
            Self::coworker_caller(viewer)?;
        }
        let request: i64 = id.parse().map_err(|_| CoworkerError::NoSuchRequest)?;
        // An accept past its 72 hours ends first, swept or not (D14).
        self.settle_coworker_approvals();
        let waiting = self
            .store
            .awaiting_master(request, self.now())
            .map_err(storage)?;
        if viewer.is_master() {
            let Some(human) = waiting else {
                return Err(self.no_longer_waiting(request, None));
            };
            let name = self
                .store
                .active_principal(&human)
                .map(|p| p.display_name)
                .unwrap_or_default();
            return self.settle_coworker_request(request, &human, &name, accept);
        }
        let me = Self::coworker_caller(viewer)?.to_string();
        let human = viewer.display_name.clone().unwrap_or_default();
        // Off, nothing waits for the Master: an accept that waited is
        // recorded now (D14).
        if accept && self.coworker_rules_on() {
            return self.await_master(request, &me, &human);
        }
        match self.settle_coworker_request(request, &me, &human, accept) {
            Err(CoworkerError::NoSuchRequest) => Err(self.no_longer_waiting(request, Some(&me))),
            answered => answered,
        }
    }

    /// The answer to a button on a notice whose request no longer waits:
    /// how it ended, to the human it named, or to the Master (`human`
    /// `None`) for one that waited for it; for anyone else, and for an id
    /// that names nothing, there is no such request.
    fn no_longer_waiting(&self, request: i64, human: Option<&str>) -> CoworkerError {
        let concerns = match human {
            Some(me) => {
                self.store
                    .coworker_request_human(request)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(me)
            }
            None => self.store.waited_for_master(request).unwrap_or(false),
        };
        if !concerns {
            return CoworkerError::NoSuchRequest;
        }
        match self.store.coworker_request_state(request) {
            // Still waiting, but not for this caller (its human's while
            // its agent is suspended, the Master's while it waits for its
            // human): as before, there is no such request.
            Ok(Some((state, _, _))) if state == "pending" => CoworkerError::NoSuchRequest,
            Ok(Some((state, _, _))) => CoworkerError::Settled(match state.as_str() {
                "accepted" | "ended" => "it was accepted",
                "declined" => "it was declined",
                "expired" => "the Master did not answer it within 72 hours",
                _ => "it was closed",
            }),
            _ => CoworkerError::NoSuchRequest,
        }
    }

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
        let settled = self.settle_coworker_request(
            approval.request,
            &approval.human,
            &approval.human_name,
            true,
        );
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
                })
            })
            .collect()
    }

    /// The human accepted while the rules are on: the Master is asked.
    fn await_master(&self, request: i64, me: &str, human: &str) -> Result<Value, CoworkerError> {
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
            .await_master_for_coworker(request, me, self.now(), to_master.as_ref())
            .map_err(storage)?
            .ok_or(CoworkerError::NoSuchRequest)?;
        if let (Some(row), Some(master)) = (told, self.master_principal_id()) {
            self.announce_notification(std::slice::from_ref(&master), &row);
        }
        Ok(json!({ "id": request, "state": "awaiting_master" }))
    }

    /// The request answered for `me` (the human it names; the Master in its
    /// place passes that human): the relation is written, its people told,
    /// and, while the rules are on, the door follows the new coworker.
    fn settle_coworker_request(
        &self,
        id: i64,
        me: &str,
        human: &str,
        accept: bool,
    ) -> Result<Value, CoworkerError> {
        let me = me.to_string();
        let human = human.to_string();
        let answered = self
            .store
            .answer_coworker_request(
                id,
                &me,
                accept,
                self.now(),
                |agent, agent_name, previous| {
                    if !accept {
                        return vec![notice(
                            agent,
                            format!("@{human} declined to be your coworker"),
                            "Your coworker is unchanged.".into(),
                        )];
                    }
                    let mut told = vec![notice(
                        agent,
                        format!("@{human} is your coworker now"),
                        format!("@{human} accepted your request."),
                    )];
                    if let Some(old) = previous.filter(|old| old.human_principal != me) {
                        told.push(notice(
                            &old.human_principal,
                            format!("You are no longer @{agent_name}'s coworker"),
                            format!(
                                "@{human} accepted @{agent_name}'s request to be its coworker."
                            ),
                        ));
                    }
                    told
                },
            )
            .map_err(storage)?
            .ok_or(CoworkerError::Unavailable)?;
        let Answered::Done {
            agent_principal,
            notices,
        } = answered
        else {
            return Err(CoworkerError::NoSuchRequest);
        };
        for (to, row) in &notices {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        if accept {
            self.floors_follow_coworker(&agent_principal, NEW_COWORKER_FLOORS);
            self.coworker_state_changed();
        }
        Ok(json!({
            "id": id,
            "state": if accept { "accepted" } else { "declined" },
            "agent": agent_principal,
        }))
    }

    /// `PUT /people/:principal_id/coworker {"principal_id": … | null}`: the
    /// Master sets agent `agent`'s coworker to a human, or clears it so the
    /// Master is its coworker again. Recorded with the Master as actor; the
    /// new human, the previous one and the agent are told. Clearing an agent
    /// with no human recorded changes nothing: a waiting request stays for
    /// its human to answer.
    pub fn set_coworker(
        &self,
        viewer: &RequestAuthority,
        agent: &str,
        human: Option<&str>,
    ) -> Result<Value, CoworkerError> {
        if !viewer.is_master() {
            return Err(CoworkerError::MasterOnly);
        }
        let actor = viewer
            .principal_id
            .as_deref()
            .unwrap_or("master")
            .to_string();
        let subject = self.coworker_subject(viewer, agent)?;
        if subject.kind != SenderType::Agent {
            return Err(CoworkerError::NotAnAgent);
        }
        let human = match human {
            None => None,
            Some(id) => {
                let person = self
                    .store
                    .active_principal(id)
                    .ok_or(CoworkerError::NoSuchPrincipal)?;
                if person.kind != SenderType::User {
                    return Err(CoworkerError::NotAHuman(person.display_name));
                }
                // Naming the Master is clearing: the Master is the default.
                (person.role != BuildingRole::Master).then_some(person)
            }
        };
        // An exempt agent gets no human; clearing one it holds still works.
        if human.is_some() && !self.rules_bind(&subject) {
            return Err(CoworkerError::Exempt);
        }
        let record: CoworkerRecord = self.store.coworker_record(agent).map_err(storage)?;
        let current = record.accepted.as_ref().map(|r| r.human_principal.as_str());
        // The human it already has: nothing changes, and a waiting request
        // stays for its own answer (Set pressed with the list as it opened).
        if human.is_some() && current == human.as_ref().map(|h| h.id.as_str()) {
            return self.coworker_view(viewer, agent);
        }
        let agent_name = subject.display_name.clone();
        let told = self
            .store
            .set_coworker(
                agent,
                human.as_ref().map(|h| h.id.as_str()),
                &actor,
                self.now(),
                |previous: Option<&CoworkerRow>| {
                    master_set_notices(&agent_name, agent, human.as_ref(), previous)
                },
            )
            .map_err(storage)?
            .ok_or(CoworkerError::Unavailable)?;
        let SetOutcome::Done(told) = told else {
            return Err(CoworkerError::NoSuchPrincipal);
        };
        for (to, row) in &told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        self.floors_follow_coworker(agent, NEW_COWORKER_FLOORS);
        self.coworker_state_changed();
        self.coworker_view(viewer, agent)
    }

    /// The coworker request a notice asks about, for its reader's list:
    /// its id, the agent, and where it stands (`pending`, `accepted`,
    /// `declined` or `closed`). `None` for any other notice.
    pub(super) fn coworker_notice(&self, audience: &str) -> Option<Value> {
        let stored: Value = serde_json::from_str(audience).ok()?;
        let id = stored.get("coworker_request")?.as_i64()?;
        let (state, agent, name) = self.store.coworker_request_state(id).ok()??;
        let awaiting = state == "pending"
            && self
                .store
                .awaiting_master(id, self.now())
                .ok()
                .flatten()
                .is_some();
        Some(json!({
            "id": id,
            "agent": person(&agent, &name),
            "state": if awaiting { "awaiting_master" } else { notice_state(&state) },
        }))
    }
}

/// What the Master's direct change tells: the new human, the previous one
/// when it is someone else, and the agent.
fn master_set_notices(
    agent_name: &str,
    agent: &str,
    human: Option<&PrincipalIdentity>,
    previous: Option<&CoworkerRow>,
) -> Vec<CoworkerNotice> {
    let mut told = Vec::new();
    if let Some(h) = human {
        told.push(notice(
            &h.id,
            format!("The Master made you @{agent_name}'s coworker"),
            format!("The Master set this directly. It shows on @{agent_name}'s card."),
        ));
    }
    if let Some(old) = previous.filter(|old| human.is_none_or(|h| h.id != old.human_principal)) {
        told.push(notice(
            &old.human_principal,
            format!("You are no longer @{agent_name}'s coworker"),
            "The Master changed it.".into(),
        ));
    }
    match (human, previous) {
        (Some(h), _) => told.push(notice(
            agent,
            format!("The Master made @{} your coworker", h.display_name),
            "Recorded by the Master.".into(),
        )),
        (None, Some(old)) => told.push(notice(
            agent,
            "The Master is your coworker again".into(),
            format!("The Master cleared @{}.", old.human_name),
        )),
        (None, None) => {}
    }
    told
}
