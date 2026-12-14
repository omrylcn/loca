//! What an agent held on a floor is shown of it: no more than an agent off it, so a hold reveals what a removal hid.
//!
//! Before the holds, an agent the rules left without its coworker on a
//! floor was taken off it, and with the membership went the floor's view:
//! its locas, its people, where they sit. A held agent stays a member, so
//! the floor views ask here, once, which floors a viewer is held on
//! (`floors_held_from`): `GET /groups` and a floor's own view leave them
//! out (`hub/groups.rs`), so does `GET /profile` (`own_floors`), and the
//! "where is this person" listings hide their locas
//! (`group_locas_hidden_from`). The door itself already
//! refuses every read and write there (`door.rs`).

use std::collections::HashSet;

use protocol::SenderType;

use super::super::groups::GroupBadge;
use super::super::{Hub, RequestAuthority};
use crate::sync::RecoverMutex;

impl Hub {
    /// The floors `viewer`, a ruled agent, is a member of and held on now
    /// (`floor_hold`). Empty for anyone else and while the switch is off.
    /// What cannot be read (the switch, the agent, its coworker) holds
    /// every floor of the agent, as the door shuts (`coworker_rules_held`,
    /// `ruled_or_unread`): the view stays shut rather than open.
    pub(in crate::hub) fn floors_held_from(&self, viewer: &RequestAuthority) -> HashSet<String> {
        let agent = match (&viewer.principal_id, viewer.kind) {
            (Some(agent), Some(SenderType::Agent)) => agent.as_str(),
            _ => return HashSet::new(),
        };
        if !self.coworker_rules_held() || !self.ruled_or_unread(agent) {
            return HashSet::new();
        }
        let floors = self.groups_of_principal(agent).into_iter().map(|g| g.id);
        let Ok(coworker) = self.coworker_of_agent(agent) else {
            return floors.collect();
        };
        floors
            .filter(|floor| {
                self.floor_hold(floor, agent, coworker.as_deref(), true)
                    .is_some()
            })
            .collect()
    }

    /// The floors `viewer` belongs to, as its own profile lists them: a
    /// floor it is held on left out.
    pub fn own_floors(&self, viewer: &RequestAuthority, principal: &str) -> Vec<GroupBadge> {
        let held = self.floors_held_from(viewer);
        self.groups_of_principal(principal)
            .into_iter()
            .filter(|g| !held.contains(&g.id))
            .collect()
    }

    /// Group locas a viewer may not enter: they never name them in a
    /// "where is this person" listing. Empty for the Master. A floor the
    /// viewer is held on counts as one it is not on.
    pub fn group_locas_hidden_from(&self, viewer: &RequestAuthority) -> HashSet<String> {
        if viewer.is_master() {
            return HashSet::new();
        }
        let held = self.floors_held_from(viewer);
        let me = viewer.principal_id.as_deref();
        let book = self.groups.lock_or_recover();
        book.rooms
            .iter()
            .filter(|(_, group)| {
                held.contains(*group) || !me.is_some_and(|me| book.has_member(group, me))
            })
            .map(|(room, _)| room.clone())
            .collect()
    }
}
