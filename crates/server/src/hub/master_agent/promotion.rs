//! The Master makes an agent member already in the Building its Master
//! Agent, under the agent's own name.
//!
//! `appoint_master_agent` mints a new principal, so an agent that joined
//! (a join request, an admission) could not be appointed: its name was
//! worn by itself. Here the principal is the member's own and takes the
//! Master Agent role. A Master Agent enters only the locas it opened
//! (`master_agent_door`), so the agent leaves everything the membership held
//! — every seat, invite, key, session, Operator seat and floor place — as a
//! revoked membership does, and its one key from now on is the new one.

use super::{Hub, MasterAgentError, RequestAuthority};
use crate::store::MasterAgentRecord;
use crate::sync::RecoverMutex;

impl Hub {
    /// Make the live agent member `name` a Master Agent. Master only, and
    /// only while the switch is on. The key is returned once, here.
    pub fn promote_to_master_agent(
        &self,
        name: &str,
        viewer: &RequestAuthority,
    ) -> Result<(String, MasterAgentRecord), MasterAgentError> {
        if !viewer.is_master() {
            return Err(MasterAgentError::MasterOnly);
        }
        if !self.store.is_persistent() {
            return Err(MasterAgentError::NotPersistent);
        }
        if !self.master_agent_on() {
            return Err(MasterAgentError::TurnedOff);
        }
        let folded = crate::store::search_fold(name.trim());
        if self.caretaker_name_folds_to(&folded) {
            return Err(MasterAgentError::NotAnAgent);
        }
        let _lifecycle = self.member_lifecycle.lock_or_recover();
        let member = self
            .members
            .lock_or_recover()
            .values()
            .find(|m| crate::store::search_fold(&m.name) == folded)
            .cloned()
            .ok_or(MasterAgentError::NotFound)?;
        // The caretaker by its identity; its reserved name is refused above.
        if member.kind != "agent" || self.caretaker(&member.id).is_some() {
            return Err(MasterAgentError::NotAnAgent);
        }
        let principal = member
            .principal_id
            .clone()
            .ok_or(MasterAgentError::NotFound)?;
        let code = self.new_invite_token().replacen("dv_", "ma_", 1);
        let appointed_by = viewer
            .principal_id
            .clone()
            .or_else(|| self.store.active_master_principal().map(|p| p.id))
            .unwrap_or_else(|| "master".into());
        let record = self
            .store
            .promote_member_to_master_agent(&member.id, &code, &appointed_by, self.now())
            .map_err(|_| MasterAgentError::Storage)?
            .ok_or(MasterAgentError::NotFound)?;
        self.forget_membership(&member.id);
        // Its floor places are gone from the store; take it off every floor here.
        for members in self.groups.lock_or_recover().members.values_mut() {
            members.remove(&principal);
        }
        self.forget_sessions_of(&principal);
        Ok((code, record))
    }
}
