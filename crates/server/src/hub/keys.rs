//! The key ledger and what the Master does with it.

use super::{BuildingRole, Hub, LobbyEvent, ProfileRenameError, RequestAuthority};
use crate::store::{CodeExpiry, KeyRecord, PrincipalIdentity};
use crate::sync::RecoverMutex;
use protocol::SenderType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRevokeError {
    NotFound,
    /// Members leave through the Building directory (Suspend / Revoke), where
    /// the consequences are spelled out; admission rights simply expire.
    NotHere,
    Storage,
}

impl Hub {
    /// An unused Smaster code stops working after this long.
    pub const SMASTER_USE_MS: u64 = 7 * 24 * 60 * 60 * 1_000;

    /// The whole key ledger. A ledger that cannot be read is an error, never
    /// an empty one: "no keys were ever issued" and "the record could not be
    /// read" must not look the same to the Master deciding what to revoke.
    /// Free keys nobody has claimed are rows of their own (`free_smaster`,
    /// `free_member`); a claimed one is the key of the account it became.
    pub fn key_ledger(&self) -> rusqlite::Result<Vec<KeyRecord>> {
        let mut ledger = self
            .store
            .key_ledger(self.now(), Self::SMASTER_USE_MS)
            .and_then(|mut ledger| {
                ledger.extend(self.store.free_key_ledger(self.now())?);
                Ok(ledger)
            })
            .inspect_err(|error| tracing::error!(%error, "key ledger could not be read"))?;
        ledger.sort_by_key(|k| std::cmp::Reverse(k.issued_at));
        Ok(ledger)
    }

    /// Take back unused Smaster codes past their use-by. Called by the
    /// background sweep; a code that was used once is never touched here.
    /// A code nobody stands behind yet (no other key, never signed in) is
    /// not a person, and the rank it would open is removed with it. A code
    /// whose principal is already a person (it signed in with another key,
    /// or holds one: a new key from the Master) ends alone: the sweep closes
    /// a key, never a person.
    pub fn expire_unused_smasters(&self) {
        let cutoff = self.now().saturating_sub(Self::SMASTER_USE_MS);
        let unused = match self.store.unused_smaster_codes(cutoff) {
            Ok(unused) => unused,
            Err(error) => {
                tracing::error!(%error, "could not read unused Smaster codes; none expired");
                return;
            }
        };
        for code in unused {
            self.expire_unused_code(&code);
        }
    }

    /// End one unused code as the sweep does. What ends is decided in the
    /// store transaction that ends it (`Store::expire_unused_code`): the list
    /// the sweep read may be stale by then.
    pub(crate) fn expire_unused_code(&self, code: &crate::store::UnusedSmasterCode) {
        let agents = self.coworker_agents_of(Some(&code.principal_id));
        match self.store.expire_unused_code(code, self.now()) {
            Ok(CodeExpiry::Nothing) => {}
            Ok(CodeExpiry::CodeEnded { sessions }) => {
                self.sessions
                    .lock_or_recover()
                    .retain(|hash, _| !sessions.contains(hash));
                let _ = self.lobby_tx.send(LobbyEvent::CredentialRevoked {
                    credential_id: code.credential_id.clone(),
                });
                tracing::info!("an unused Smaster code expired; its holder keeps their other key");
            }
            Ok(CodeExpiry::RankRemoved(ended)) => {
                let name = self
                    .smasters
                    .lock_or_recover()
                    .get(&code.principal_id)
                    .map(|record| record.name.clone())
                    .unwrap_or_default();
                self.forget_removed_smaster(&code.principal_id, name, &ended);
                self.coworker_member_left(&agents);
                tracing::info!("an unused Smaster code expired");
            }
            Err(error) => tracing::error!(%error, "could not expire an unused Smaster code"),
        }
    }

    /// Revoke one ledger entry by its id, and say what that did. A ledger row
    /// is one key: revoking a Smaster's code ends that code (a code nobody
    /// ever stood behind takes its rank with it, as the sweep does), and a key
    /// the Master gave ends alone. Removing the person is People's Remove.
    pub fn revoke_key(&self, id: &str) -> Result<String, KeyRevokeError> {
        if id.starts_with("pl_") {
            let mut current = self.admin_pairing.lock_or_recover();
            if current.log_id.as_deref() != Some(id) {
                return Err(KeyRevokeError::NotFound);
            }
            let now = self.now();
            let _ = self.store.mark_pairing_superseded(id, now);
            *current = super::AdminPairing {
                code: Self::secure_token("pair_", 16),
                session_ttl_ms: Self::ADMIN_SESSION_TTL_MS,
                expires_at_ms: now.saturating_add(Self::ADMIN_PAIRING_TTL_MS),
                log_id: None,
            };
            return Ok("The unused Master key stopped working.".into());
        }
        if id.starts_with("smid_") {
            return self.revoke_smaster_code(id);
        }
        if id.starts_with("cr_") {
            return self.revoke_given_key(id);
        }
        if id.starts_with("fk_") {
            return self.revoke_free_key(id);
        }
        if id.starts_with("ivid_") {
            return match self.revoke_invite_ref(id) {
                Ok(true) => Ok("The invite stopped working.".into()),
                Ok(false) => Err(KeyRevokeError::NotFound),
                Err(_) => Err(KeyRevokeError::Storage),
            };
        }
        if id.starts_with("mbid_") || id.starts_with("adid_") {
            return Err(KeyRevokeError::NotHere);
        }
        Err(KeyRevokeError::NotFound)
    }

    /// The ledger's Revoke on a Smaster code (see `revoke_key`).
    fn revoke_smaster_code(&self, smid: &str) -> Result<String, KeyRevokeError> {
        let (principal, code) = self
            .store
            .smaster_code(smid)
            .map_err(|_| KeyRevokeError::Storage)?
            .ok_or(KeyRevokeError::NotFound)?;
        let name = self
            .smasters
            .lock_or_recover()
            .get(&principal)
            .map(|record| record.name.clone())
            .unwrap_or_default();
        let standing = self
            .store
            .key_standing(&code)
            .map_err(|_| KeyRevokeError::Storage)?
            .ok_or(KeyRevokeError::NotFound)?;
        if standing.others_live == 0 && !standing.ever_used {
            return match self.remove_smaster(&principal) {
                Ok(Some(_)) => Ok(format!(
                    "The unused Smaster code for {name} ended. Nobody had signed in with it, so {name} is no longer a Smaster."
                )),
                Ok(None) => Err(KeyRevokeError::NotFound),
                Err(_) => Err(KeyRevokeError::Storage),
            };
        }
        self.end_one_key(&principal, &code)?;
        Ok(if standing.others_live > 0 {
            format!("{name}'s Smaster code ended. They stay a Smaster with their other keys.")
        } else {
            format!(
                "{name}'s Smaster code ended. It was their last key: they cannot sign in, and stay a Smaster until you remove them under Members or give them a new key."
            )
        })
    }

    /// The ledger's Revoke on a key the Master gave a person: that key alone.
    fn revoke_given_key(&self, credential_id: &str) -> Result<String, KeyRevokeError> {
        let standing = self
            .store
            .key_standing(credential_id)
            .map_err(|_| KeyRevokeError::Storage)?
            .filter(|standing| standing.given_by_master)
            .ok_or(KeyRevokeError::NotFound)?;
        let name = self
            .store
            .active_principal(&standing.principal_id)
            .map(|person| person.display_name)
            .unwrap_or_default();
        self.end_one_key(&standing.principal_id, credential_id)?;
        Ok(if standing.others_live > 0 {
            format!("{name}'s key ended. Their other keys still work.")
        } else {
            format!(
                "{name}'s key ended. It was their last key: they cannot sign in until you give them a new one."
            )
        })
    }

    fn end_one_key(&self, principal: &str, credential_id: &str) -> Result<(), KeyRevokeError> {
        self.revoke_profile_credential(principal, credential_id)
            .map_err(|error| match error {
                crate::store::CredentialError::NotFound => KeyRevokeError::NotFound,
                _ => KeyRevokeError::Storage,
            })
    }

    /// Has this rank ever signed in? An issued but never-used Smaster code is
    /// a code, not a person, and the Building says so.
    pub fn principal_ever_used(&self, principal_id: &str) -> bool {
        self.store.principal_ever_used(principal_id)
    }

    /// The Master names a Smaster (a placeholder name, or a correction). The
    /// same rename the Smaster could do itself: history follows, open feeds
    /// relabel, titles and taken names are refused.
    pub fn rename_smaster_by_master(
        &self,
        reference: &str,
        name: &str,
    ) -> Result<PrincipalIdentity, ProfileRenameError> {
        let record = self
            .smaster_by_reference(reference)
            .ok_or(ProfileRenameError::AuthorityRequired)?;
        let actor = RequestAuthority {
            principal_id: Some(record.principal_id),
            display_name: Some(record.name),
            kind: Some(SenderType::User),
            building_role: Some(BuildingRole::Smaster),
        };
        self.rename_profile(&actor, name)
    }
}
