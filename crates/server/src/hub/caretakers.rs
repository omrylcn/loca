//! Who the Building's caretaker is: an identity, never a name (AUTH-26).
//!
//! `LOCA_CARETAKERS` names the caretakers. A name is bound once, to the
//! first active agent member that wears it (`store/caretakers.rs`), and from
//! then on only that membership is the caretaker: a rename, a revoke and a
//! newcomer under the same name change nothing. A revoked or suspended
//! caretaker is no caretaker at all. Every "is this the caretaker" in the
//! server asks [`Hub::caretaker`]; the names stay only where a name is the
//! subject: which names nobody else may take, and which `@name` summons.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::{Hub, MemberRecord, RequestAuthority, SessionIdentity};
use crate::sync::RecoverMutex;

/// The configured names and what each is bound to. Its lock is a leaf held
/// only inside these methods: no guard leaves the book, and nothing else is
/// taken while it is held, so it has no place in the Hub's lock order.
#[derive(Debug, Default)]
pub(crate) struct CaretakerBook {
    /// `LOCA_CARETAKERS`, as configured.
    names: HashSet<String>,
    /// Every configured name bound so far, to the membership (`mbid_`) it
    /// was bound to; `None` when that principal has no membership any more.
    bound: Mutex<HashMap<String, Option<String>>>,
}

impl CaretakerBook {
    pub(crate) fn new(names: HashSet<String>) -> Self {
        Self {
            names,
            bound: Mutex::new(HashMap::new()),
        }
    }

    fn is_bound_member(&self, member_id: &str) -> bool {
        let bound = self.bound.lock_or_recover();
        bound
            .values()
            .any(|member| member.as_deref() == Some(member_id))
    }

    fn bound_members(&self) -> Vec<String> {
        let bound = self.bound.lock_or_recover();
        bound.values().flatten().cloned().collect()
    }

    /// Configured names never bound, sorted.
    fn unbound_names(&self) -> Vec<String> {
        let bound = self.bound.lock_or_recover();
        let mut names: Vec<String> = self
            .names
            .iter()
            .filter(|name| !bound.contains_key(*name))
            .cloned()
            .collect();
        names.sort();
        names
    }

    fn record(&self, name: String, member: Option<String>) {
        self.bound.lock_or_recover().insert(name, member);
    }
}

impl Hub {
    /// The caretaker membership `member_id`, if it is one: bound to a
    /// configured name, live and not suspended. The one answer to "is this
    /// the caretaker"; every other question below comes down to it.
    pub fn caretaker(&self, member_id: &str) -> Option<MemberRecord> {
        if !self.caretakers.is_bound_member(member_id) {
            return None;
        }
        self.member_by_id(member_id)
            .filter(|member| member.kind == "agent")
    }

    /// Does this socket's session or credential prove the caretaker?
    pub fn is_caretaker(
        &self,
        session: Option<&SessionIdentity>,
        credential: Option<&str>,
    ) -> bool {
        self.caretaker_at(session, credential).is_some()
    }

    /// Is `member_id` an agent membership bound to a configured caretaker
    /// name, suspended or not? What keeps its Care seat; never authority,
    /// which is [`Hub::caretaker`]'s.
    fn holds_caretaker_binding(&self, member_id: &str) -> bool {
        self.caretakers.is_bound_member(member_id)
            && self
                .members
                .lock_or_recover()
                .get(member_id)
                .is_some_and(|member| member.kind == "agent")
    }

    /// The caretaker whose principal is `principal_id`.
    pub fn caretaker_by_principal(&self, principal_id: &str) -> Option<MemberRecord> {
        self.caretaker(&self.member_id_of_principal(principal_id)?)
    }

    /// The caretaker a verified authority is, if any.
    pub fn caretaker_for_authority(&self, viewer: &RequestAuthority) -> Option<MemberRecord> {
        self.caretaker_by_principal(viewer.principal_id.as_deref()?)
    }

    /// The caretaker a request or a socket proves: its session's membership
    /// or principal when it has a session, else the membership its key or
    /// invite belongs to. A name a session or a query merely says is a label
    /// and proves nothing.
    pub fn caretaker_at(
        &self,
        session: Option<&SessionIdentity>,
        credential: Option<&str>,
    ) -> Option<MemberRecord> {
        if let Some(session) = session {
            let member = session
                .member
                .clone()
                .or_else(|| self.member_id_of_principal(session.principal_id.as_deref()?))?;
            return self.caretaker(&member);
        }
        let credential = credential.filter(|token| !token.is_empty())?;
        let member = self
            .member_for_credential(Some(credential))
            .map(|member| member.id)
            .or_else(|| {
                self.invite_by_token(credential)
                    .map(|invite| invite.member_id)
            })?;
        self.caretaker(&member)
    }

    /// Is this Care signal kept from a socket because it names a caretaker
    /// by label only, and the socket wears that label without being the
    /// caretaker? A summons to `loca-care` waiting from before a revoke is
    /// not for whoever is called `loca-care` next.
    pub fn care_withheld(
        &self,
        signal: &protocol::CareSignal,
        socket_name: &str,
        socket_is_caretaker: bool,
    ) -> bool {
        !socket_is_caretaker
            && signal.owner_principal_id.is_none()
            && signal.owner.as_deref() == Some(socket_name)
            && self.is_configured_caretaker_name(socket_name)
    }

    /// Is `name` worn now by a caretaker? For the records that name their
    /// owner by a label (a care signal's `owner`): a live caretaker's name is
    /// nobody else's, so the label points at that identity.
    pub(in crate::hub) fn is_caretaker_name(&self, name: &str) -> bool {
        self.live_caretaker_names().iter().any(|worn| worn == name)
    }

    /// The principal of the caretaker that wears `name` now: what a care
    /// record owned by that caretaker is keyed by (`owner_principal_id`).
    pub(in crate::hub) fn caretaker_principal_named(&self, name: &str) -> Option<String> {
        let member = self.member_by_name(name)?;
        self.caretaker(&member.id)?.principal_id
    }

    /// May `actor` (whose principal is `actor_principal`) act as `owner`, a
    /// care record's owner by name with no principal recorded? A caretaker
    /// name is answered only by the identity bound to it now, never by the
    /// name alone; any other name by the name, as before. A memory-only
    /// Building has no principals and keeps the name.
    pub(in crate::hub) fn acts_as_owner(
        &self,
        owner: Option<&str>,
        actor: &str,
        actor_principal: Option<&str>,
    ) -> bool {
        let Some(owner) = owner.filter(|owner| *owner == actor) else {
            return false;
        };
        if !self.store.is_persistent() || !self.is_configured_caretaker_name(owner) {
            return true;
        }
        actor_principal
            .and_then(|principal| self.caretaker_by_principal(principal))
            .is_some_and(|caretaker| caretaker.name == owner)
    }

    /// Is a care signal's `owner` label a caretaker now?
    pub(in crate::hub) fn caretaker_owns(&self, owner: Option<&str>) -> bool {
        owner.is_some_and(|owner| self.is_caretaker_name(owner))
    }

    /// The names caretakers wear now, sorted.
    pub(in crate::hub) fn live_caretaker_names(&self) -> Vec<String> {
        let bound = self.caretakers.bound_members();
        let members = self.members.lock_or_recover();
        let mut names: Vec<String> = bound
            .iter()
            .filter_map(|id| members.get(id))
            .filter(|member| member.kind == "agent")
            .map(|member| member.name.clone())
            .collect();
        names.sort();
        names
    }

    /// The configured names never bound that nobody wears yet: a call to
    /// one waits in Care for the first agent admitted under it. A name a
    /// person wears (from before the rule) is not one: it is that person's.
    fn unbound_caretaker_names(&self) -> Vec<String> {
        let mut names = self.caretakers.unbound_names();
        names.retain(|name| self.member_by_name(name).is_none());
        names
    }

    /// The caretakers as clients show and call them (`/health`
    /// `loca_agents`): those bound and live, and the configured names still
    /// waiting for their first agent. A name whose caretaker was revoked is
    /// not among them.
    pub fn caretaker_names(&self) -> Vec<String> {
        let mut names = self.live_caretaker_names();
        names.extend(self.unbound_caretaker_names());
        names.sort();
        names.dedup();
        names
    }

    /// The one caretaker name to show where one is shown (`/health`
    /// `loca_agent`): a bound, live caretaker when there is one.
    pub fn caretaker_name(&self) -> Option<String> {
        self.live_caretaker_names()
            .into_iter()
            .next()
            .or_else(|| self.caretaker_names().into_iter().next())
    }

    /// Does a message naming `name` summon a caretaker? Exactly the names
    /// of [`Hub::caretaker_names`].
    pub(in crate::hub) fn summons_caretaker(&self, name: &str) -> bool {
        self.caretaker_names()
            .iter()
            .any(|caretaker| caretaker == name)
    }

    /// `LOCA_CARETAKERS` as configured, sorted: what the Building settings
    /// show. Configuration, never authority.
    pub fn configured_caretaker_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.caretakers.names.iter().cloned().collect();
        names.sort();
        names
    }

    /// Is `name` exactly a configured caretaker name?
    pub(in crate::hub) fn is_configured_caretaker_name(&self, name: &str) -> bool {
        self.caretakers.names.contains(name)
    }

    /// Is a configured caretaker's name `folded` once folded? Such a name is
    /// reserved: nobody else is admitted or renamed into it in any spelling.
    pub(in crate::hub) fn caretaker_name_folds_to(&self, folded: &str) -> bool {
        self.caretakers
            .names
            .iter()
            .any(|caretaker| crate::store::search_fold(caretaker) == folded)
    }

    /// Is `name` a configured caretaker name in any spelling? Such a name is
    /// admitted only by a rank at `/members` (or the Master's desk): never
    /// by a join request or a Master Agent.
    pub(in crate::hub) fn is_caretaker_name_any_spelling(&self, name: &str) -> bool {
        self.caretaker_name_folds_to(&crate::store::search_fold(name))
    }

    /// Would `name` clash with a configured caretaker name for a new member
    /// of `kind`? Another spelling always does; the exact name only for a
    /// person, because the caretaker is an agent.
    pub(in crate::hub) fn caretaker_name_clashes(&self, name: &str, kind: &str) -> bool {
        let folded = crate::store::search_fold(name);
        self.caretakers.names.iter().any(|caretaker| {
            crate::store::search_fold(caretaker) == folded && (caretaker != name || kind != "agent")
        })
    }

    /// Does a member admitted as `name` become a caretaker (a configured
    /// caretaker name not bound yet), bound by `bind_first_caretaker`?
    pub(in crate::hub) fn becomes_caretaker(&self, name: &str) -> bool {
        self.caretakers.unbound_names().iter().any(|n| n == name)
    }

    /// Bind `member` if it is the first agent to wear a configured name that
    /// was never bound. Called where a membership is born and at start-up;
    /// any later wearer of the name is an ordinary member.
    pub(in crate::hub) fn bind_first_caretaker(&self, member: &MemberRecord, by: &str) {
        if member.kind != "agent" || !self.becomes_caretaker(&member.name) {
            return;
        }
        let written = match member.principal_id.as_deref() {
            Some(principal) => self
                .store
                .bind_caretaker(&member.name, principal, self.now(), by),
            None => Ok(!self.store.is_persistent()),
        };
        match written {
            Ok(true) => {
                tracing::info!(name = %member.name, member = %member.id, "caretaker bound");
                self.caretakers
                    .record(member.name.clone(), Some(member.id.clone()));
            }
            Ok(false) => {}
            Err(error) => {
                tracing::error!(%error, name = %member.name, "could not bind the caretaker")
            }
        }
    }

    /// At start-up, once every membership is known: settle the bindings
    /// (`load_caretakers`), then end every seat in the reserved loca that is
    /// not a caretaker's. The governance loca is not an ordinary project
    /// room: Master and Smaster enter by rank, only the caretakers hold
    /// invitations, and a rename into the reserved loca cannot carry
    /// ordinary members across with it.
    pub(in crate::hub) fn settle_caretakers_at_start(&self) {
        self.load_caretakers();
        if self.reserved_room.is_empty() {
            return;
        }
        let seats: Vec<(String, String)> = self
            .invites
            .lock_or_recover()
            .values()
            .filter(|invite| self.loca_policy(&invite.room).reserved)
            .map(|invite| (invite.secret_hash.clone(), invite.member_id.clone()))
            .collect();
        for (hash, member) in seats {
            // A suspended caretaker keeps its seat for the day it resumes.
            if self.holds_caretaker_binding(&member) {
                continue;
            }
            self.store
                .revoke_invite_by_hash(&hash, self.now())
                .expect("persist reserved-loca seat cleanup");
            self.invites.lock_or_recover().remove(&hash);
        }
    }

    /// Read the bindings of the names still configured (a name taken out of
    /// `LOCA_CARETAKERS` makes nobody the caretaker; its row stays on disk
    /// for the day it is configured again), then settle each configured name
    /// never bound: the upgrade of a database from before bindings. The
    /// agent that wears it is bound, suspended or not; a person wearing it
    /// is not; when no agent wears it, the agent principal that wore it
    /// last, revoked or not, is bound as its holder, so no newcomer takes it (only
    /// the operator step in docs/loca-care.md frees it). An unreadable table
    /// stops the start: it must not read as "nobody is bound", which would
    /// bind by name again.
    fn load_caretakers(&self) {
        let rows = self
            .store
            .caretaker_bindings()
            .expect("the caretaker bindings are unreadable; refusing to start");
        for (principal, name) in rows {
            if self.caretakers.names.contains(&name) {
                let member = self.member_id_of_principal(&principal);
                self.caretakers.record(name, member);
            }
        }
        for name in self.caretakers.unbound_names() {
            if let Some(member) = self.member_by_name(&name) {
                if member.kind == "agent" {
                    self.bind_first_caretaker(&member, "start-up");
                    continue;
                }
                // The person is not bound, and the agent that wore the name
                // before it still holds it.
                tracing::warn!(%name, "a person wears a caretaker name; it is not bound");
            }
            let holder = self
                .store
                .last_agent_named(&name)
                .expect("the caretaker's former holder is unreadable; refusing to start");
            let Some(holder) = holder else { continue };
            match self
                .store
                .bind_caretaker(&name, &holder, self.now(), "start-up:holder")
            {
                Ok(true) => {
                    tracing::warn!(%name, "a caretaker name is held by its former, inactive caretaker");
                    let member = self.member_id_of_principal(&holder);
                    self.caretakers.record(name, member);
                }
                Ok(false) => {}
                Err(error) => panic!("could not hold the caretaker name {name}: {error}"),
            }
        }
    }
}
