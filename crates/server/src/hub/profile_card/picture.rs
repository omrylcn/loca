//! A person's uploaded profile picture: checked by the allowlist, set and cleared by its owner, cleared by the ranks.
//!
//! The picture is a card field (`picture`), display only like the rest:
//! the `@name` stays beside it everywhere, and it is shown only where the
//! card is (`docs/concepts.md`, "Full name and profile icon"). A sha is
//! revealed only inside a card, so whoever may not see a card never learns
//! a picture's address.

use crate::picture_format::{check_picture, PictureRefusal};
use crate::store::{PictureNotice, PictureStoreError, PrincipalIdentity, ProfileCard};

use super::super::{
    attachment_env_u64, BuildingRole, Hub, RequestAuthority, ATTACHMENT_BUILDING_MAX_BYTES_DEFAULT,
};

/// Why a picture was not set or cleared. The route maps each to a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureError {
    /// The bytes fail the allowlist; the refusal says why.
    Refused(PictureRefusal),
    /// The caller may not clear this person's picture.
    Forbidden,
    /// No active person is the one named.
    NoProfile,
    /// A server without durable storage keeps no pictures.
    Unavailable,
    /// The Building's file storage is full.
    StorageFull,
    /// The write failed; nothing changed.
    Storage,
}

impl From<PictureStoreError> for PictureError {
    fn from(error: PictureStoreError) -> Self {
        match error {
            PictureStoreError::Disabled => Self::Unavailable,
            PictureStoreError::NoProfile => Self::NoProfile,
            PictureStoreError::QuotaBuilding => Self::StorageFull,
            PictureStoreError::Storage => Self::Storage,
        }
    }
}

/// Whether `actor` may clear `target`'s picture: the Master anyone's, a
/// Smaster a member's or an agent's (never the Master's or another
/// Smaster's: a Smaster cannot override a higher or equal rank, PRINCIPLES
/// "Authority and departure matrix"). Nobody sets another's picture.
fn may_clear_picture_of(actor: &RequestAuthority, target: &PrincipalIdentity) -> bool {
    match actor.building_role {
        Some(BuildingRole::Master) => true,
        Some(BuildingRole::Smaster) => {
            !matches!(target.role, BuildingRole::Master | BuildingRole::Smaster)
        }
        _ => false,
    }
}

impl Hub {
    /// Whether this server keeps pictures: a memory-only one has no files.
    pub fn pictures_enabled(&self) -> bool {
        self.store.attachments_enabled()
    }

    /// The caller sets its own picture from the uploaded bytes, which must
    /// pass the allowlist (`picture_format`) as they are: nothing is
    /// stripped or re-encoded. Open rosters are sent the new card.
    pub fn set_profile_picture(
        &self,
        principal_id: &str,
        bytes: &[u8],
    ) -> Result<ProfileCard, PictureError> {
        let kind = check_picture(bytes).map_err(PictureError::Refused)?;
        let card = self.store.set_profile_picture(
            principal_id,
            principal_id,
            kind.mime(),
            bytes,
            self.now(),
            attachment_env_u64(
                "ATTACHMENT_BUILDING_MAX_BYTES",
                ATTACHMENT_BUILDING_MAX_BYTES_DEFAULT,
            ),
        )?;
        self.announce_profile_card(principal_id);
        Ok(card)
    }

    /// The caller clears its own picture.
    pub fn clear_own_profile_picture(
        &self,
        principal_id: &str,
    ) -> Result<ProfileCard, PictureError> {
        let (card, _) = self.store.clear_profile_picture(principal_id, None)?;
        self.announce_profile_card(principal_id);
        Ok(card)
    }

    /// The Master or a Smaster clears someone else's picture (never sets
    /// one), a suspended person's too. The person is told, in their
    /// notifications, who cleared it.
    pub fn clear_profile_picture_of(
        &self,
        actor: &RequestAuthority,
        target: &str,
    ) -> Result<(), PictureError> {
        if !actor.is_building_admin() {
            return Err(PictureError::Forbidden);
        }
        if !self.store.is_persistent() {
            return Err(PictureError::Unavailable);
        }
        let Some(person) = self.store.picture_holder(target) else {
            return Err(PictureError::NoProfile);
        };
        if !may_clear_picture_of(actor, &person) {
            return Err(PictureError::Forbidden);
        }
        // The Master clearing its own picture here is told nothing.
        if actor.principal_id.as_deref() == Some(person.id.as_str()) {
            self.store.clear_profile_picture(target, None)?;
            self.announce_profile_card(target);
            return Ok(());
        }
        let by_principal = actor.principal_id.as_deref().unwrap_or("master");
        let by_name = actor.display_name.as_deref().unwrap_or("Master");
        let rank = if actor.is_master() {
            "the Master"
        } else {
            "a Smaster"
        };
        let audience = serde_json::json!({ "person": person.display_name }).to_string();
        let body =
            format!("{by_name} ({rank}) removed your profile picture. You can set a new one.");
        let notice = PictureNotice {
            by_principal,
            by_name,
            audience: &audience,
            title: "Your profile picture was removed",
            body: &body,
            at: self.now(),
        };
        let (_, told) = self.store.clear_profile_picture(target, Some(&notice))?;
        self.announce_profile_card(target);
        if let Some(row) = told {
            self.announce_notification(std::slice::from_ref(&person.id), &row);
        }
        Ok(())
    }

    /// The stored type of picture `id`, when an active person's card shows
    /// it; read without the file.
    pub fn profile_picture_type(&self, id: &str) -> Option<String> {
        self.store.profile_picture_type(id)
    }

    /// The bytes of picture `id`, when an active person's card shows it.
    pub fn profile_picture(&self, id: &str) -> Option<Vec<u8>> {
        self.store.read_profile_picture(id)
    }
}
