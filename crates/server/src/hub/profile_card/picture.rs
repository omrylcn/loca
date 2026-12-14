//! A person's uploaded profile picture: checked by the allowlist, set and cleared by its writers (`writers.rs`), cleared by the ranks.
//!
//! The picture is a card field (`picture`), display only like the rest:
//! the `@name` stays beside it everywhere, and it is shown only where the
//! card is (`docs/concepts.md`, "Full name and profile icon"). A sha is
//! revealed only inside a card, so whoever may not see a card never learns
//! a picture's address.

use crate::picture_format::{check_picture, PictureRefusal};
use crate::store::{PictureSetter, PictureStoreError, ProfileCard};

use super::super::{
    attachment_env_u64, Hub, RequestAuthority, ATTACHMENT_BUILDING_MAX_BYTES_DEFAULT,
};
use super::writers::{CardDeed, Telling};

/// Why a picture was not set or cleared. The route maps each to a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureError {
    /// The bytes fail the allowlist; the refusal says why.
    Refused(PictureRefusal),
    /// The caller may not set or clear this person's picture (`writers.rs`).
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
        let written = self.store.set_profile_picture(
            principal_id,
            PictureSetter {
                by: principal_id,
                teller: None,
            },
            kind.mime(),
            bytes,
            self.now(),
            picture_quota(),
        )?;
        self.announce_profile_card(principal_id);
        Ok(written.card)
    }

    /// `actor` sets `target`'s picture, checked as one's own is; who may is
    /// `writers::card_hand`. Recorded as set by `actor`
    /// (`picture_set_by`); someone else's write tells the person.
    pub fn set_profile_picture_of(
        &self,
        actor: &RequestAuthority,
        target: &str,
        bytes: &[u8],
    ) -> Result<ProfileCard, PictureError> {
        let (person, hand) = self.card_hand(actor, target, CardDeed::Write)?;
        let kind = check_picture(bytes).map_err(PictureError::Refused)?;
        let set_by = actor.principal_id.as_deref().unwrap_or("master");
        let telling = Telling {
            thing: "profile picture",
            was: "changed",
            said: |whose, _| {
                format!(
                    "set {} profile picture. {} later change replaces it.",
                    whose.of(),
                    whose.own()
                )
            },
        };
        self.write_card_of(actor, &person, hand, telling, |teller| {
            self.store
                .set_profile_picture(
                    &person.id,
                    PictureSetter { by: set_by, teller },
                    kind.mime(),
                    bytes,
                    self.now(),
                    picture_quota(),
                )
                .map_err(PictureError::from)
        })
    }

    /// The caller clears its own picture.
    pub fn clear_own_profile_picture(
        &self,
        principal_id: &str,
    ) -> Result<ProfileCard, PictureError> {
        let card = self.store.clear_profile_picture(principal_id, None)?.card;
        self.announce_profile_card(principal_id);
        Ok(card)
    }

    /// Someone clears another's picture (a suspended person's too): its
    /// writers (`writers::card_hand`), the Master anyone's, a Smaster a
    /// member's or an agent's; never set by a rank. The person is told, in
    /// their notifications, who cleared it.
    pub fn clear_profile_picture_of(
        &self,
        actor: &RequestAuthority,
        target: &str,
    ) -> Result<(), PictureError> {
        if !self.store.is_persistent() {
            return Err(PictureError::Unavailable);
        }
        let (person, hand) = self.card_hand(actor, target, CardDeed::RemovePicture)?;
        let telling = Telling {
            thing: "profile picture",
            was: "removed",
            said: |whose, _| {
                format!(
                    "removed {} profile picture. You can set a new one.",
                    whose.of()
                )
            },
        };
        self.write_card_of(actor, &person, hand, telling, |teller| {
            self.store
                .clear_profile_picture(&person.id, teller)
                .map_err(PictureError::from)
        })?;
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

/// The Building's file quota, which pictures share with attachments.
fn picture_quota() -> u64 {
    attachment_env_u64(
        "ATTACHMENT_BUILDING_MAX_BYTES",
        ATTACHMENT_BUILDING_MAX_BYTES_DEFAULT,
    )
}
