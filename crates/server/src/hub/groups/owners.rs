//! A group's owners and the rules of who may do what on a group: manage it, own it, change its owners, open a loca on it.
//!
//! A group has zero or more owners, each a Smaster who is on it; with none
//! it is the Master's (`owned_by_master`). Each rule below is one small
//! function, so changing who may do what is a change in one place. The
//! record of owners is `group_owners` (`store/groups/owners.rs`); the
//! in-memory mirror is `GroupBook::owners`, changed only under its lock
//! right after the store, like the rest of the book.

use protocol::SenderType;

use super::{GroupBook, GroupError, GroupView};
use crate::hub::coworkers::rules::FloorAdd;
use crate::hub::{BuildingRole, Hub, RequestAuthority};
use crate::store::PrincipalIdentity;
use crate::sync::RecoverMutex;

/// One owner as a viewer of the group reads it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GroupOwnerView {
    pub id: String,
    pub name: String,
}

/// Who manages a group (its people, name, archive, deletion, owners and
/// log): the Master, or one of its owners who is still a Smaster.
pub(super) fn manages(owners: &[String], viewer: &RequestAuthority) -> bool {
    viewer.is_master()
        || (viewer.building_role == Some(BuildingRole::Smaster)
            && viewer
                .principal_id
                .as_deref()
                .is_some_and(|me| owners.iter().any(|owner| owner == me)))
}

/// Who adds and removes a group's owners: whoever manages it. An owner may
/// so step down, the last one included (the group is then the Master's).
fn may_change_owners(owners: &[String], viewer: &RequestAuthority) -> bool {
    manages(owners, viewer)
}

/// Who may own a group: a Smaster, never an agent, a plain member or the
/// Master (who manages every group already).
fn may_own(person: &PrincipalIdentity) -> Result<(), GroupError> {
    match person.role {
        BuildingRole::Master => Err(GroupError::MasterNeverMember),
        BuildingRole::Smaster if person.kind != SenderType::Agent => Ok(()),
        _ => Err(GroupError::NotSmaster),
    }
}

/// Who opens a loca on a group: the Master, or a Smaster on it (an owner
/// or not). `on_group` answers for a principal id.
pub(super) fn may_open_loca(viewer: &RequestAuthority, on_group: impl Fn(&str) -> bool) -> bool {
    viewer.is_master()
        || (viewer.building_role == Some(BuildingRole::Smaster)
            && viewer.principal_id.as_deref().is_some_and(on_group))
}

impl GroupBook {
    pub(in crate::hub) fn owners_of(&self, group: &str) -> &[String] {
        self.owners.get(group).map(Vec::as_slice).unwrap_or(&[])
    }
    pub(super) fn is_owner(&self, group: &str, principal: &str) -> bool {
        self.owners_of(group).iter().any(|owner| owner == principal)
    }
    /// Is `group` live and seen by `viewer`, and may `viewer` change its owners?
    fn owner_change_allowed(
        &self,
        group: &str,
        viewer: &RequestAuthority,
    ) -> Result<(), GroupError> {
        if !self.live(group).is_some_and(|g| self.visible_to(g, viewer)) {
            return Err(GroupError::NotFound);
        }
        if !may_change_owners(self.owners_of(group), viewer) {
            return Err(GroupError::NotOwner);
        }
        Ok(())
    }
}

impl Hub {
    /// The owners still active, by id and current name, in their order.
    pub(super) fn owner_views(&self, owners: &[String]) -> Vec<GroupOwnerView> {
        owners
            .iter()
            .filter_map(|id| self.store.active_principal(id))
            .map(|p| GroupOwnerView {
                id: p.id,
                name: p.display_name,
            })
            .collect()
    }

    /// `PUT /groups/:id/owners/:principal_id`: make a Smaster one of the
    /// group's owners. One not yet on the group is added to it first, by
    /// the same add as any person (`add_group_member`, its refusals and
    /// gates included).
    pub fn add_group_owner(
        &self,
        id: &str,
        principal: &str,
        viewer: &RequestAuthority,
    ) -> Result<GroupView, GroupError> {
        // Who may change the owners is asked first: a caller who may not
        // learns nothing of the person named.
        self.groups
            .lock_or_recover()
            .owner_change_allowed(id, viewer)?;
        let person = self
            .store
            .active_principal(principal)
            .ok_or(GroupError::NoSuchPerson)?;
        may_own(&person)?;
        let on_group = self.groups.lock_or_recover().has_member(id, principal);
        if !on_group {
            if let FloorAdd::Pending(_) = self.add_group_member(id, principal, viewer)? {
                return Err(GroupError::CoworkerNotOnFloor);
            }
        }
        {
            // Takes turns with a removal from the group (`remove_group_member`).
            let _lifecycle = self.member_lifecycle.lock_or_recover();
            let mut book = self.groups.lock_or_recover();
            book.owner_change_allowed(id, viewer)?;
            if !book.has_member(id, principal) {
                return Err(GroupError::NoSuchPerson);
            }
            if !book.is_owner(id, principal) {
                self.store
                    .add_group_owner(id, principal, viewer.principal_id.as_deref(), self.now())
                    .map_err(|_| GroupError::Storage)?;
                book.owners
                    .entry(id.to_string())
                    .or_default()
                    .push(principal.to_string());
            }
        }
        self.group_view(id, viewer)
    }

    /// `DELETE /groups/:id/owners/:principal_id`: end one ownership. The
    /// person stays on the group as a member; with no owner left the group
    /// is the Master's.
    pub fn remove_group_owner(
        &self,
        id: &str,
        principal: &str,
        viewer: &RequestAuthority,
    ) -> Result<GroupView, GroupError> {
        {
            let _lifecycle = self.member_lifecycle.lock_or_recover();
            let mut book = self.groups.lock_or_recover();
            book.owner_change_allowed(id, viewer)?;
            if book.is_owner(id, principal) {
                self.store
                    .remove_group_owner(
                        id,
                        principal,
                        "owner_removed",
                        viewer.principal_id.as_deref(),
                        self.now(),
                    )
                    .map_err(|_| GroupError::Storage)?;
                if let Some(owners) = book.owners.get_mut(id) {
                    owners.retain(|owner| owner != principal);
                }
            }
        }
        self.group_view(id, viewer)
    }

    /// `principal` is no longer a Smaster (its rank was removed, or the load
    /// finds it so): it owns no group any more, each recorded as
    /// `owner_passed`, and leaves those groups. A group with another owner
    /// stays theirs; one with none left is the Master's.
    pub(in crate::hub) fn pass_groups_to_master(&self, principal: &str) {
        let owned: Vec<String> = {
            let mut book = self.groups.lock_or_recover();
            let ids: Vec<String> = book
                .owners
                .iter()
                .filter(|(_, owners)| owners.iter().any(|owner| owner == principal))
                .map(|(id, _)| id.clone())
                .collect();
            let now = self.now();
            let mut passed = Vec::new();
            for id in ids {
                if let Err(error) =
                    self.store
                        .remove_group_owner(&id, principal, "owner_passed", None, now)
                {
                    tracing::error!(group = %id, %error, "could not end a former Smaster's ownership");
                    continue;
                }
                if let Some(owners) = book.owners.get_mut(&id) {
                    owners.retain(|owner| owner != principal);
                }
                passed.push(id);
            }
            passed
        };
        for id in owned {
            let member = self.groups.lock_or_recover().has_member(&id, principal);
            if member {
                if let Err(error) = self
                    .store
                    .remove_group_member(&id, principal, None, self.now())
                {
                    tracing::error!(group = %id, %error, "could not drop a former owner");
                    continue;
                }
                if let Some(members) = self.groups.lock_or_recover().members.get_mut(&id) {
                    members.remove(principal);
                }
                self.cut_group_access(&id, principal);
            }
        }
    }
}
