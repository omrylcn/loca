//! Who holds rank: the Master's key, sessions and pairing code, the Smasters, and
//! each person's preferences.

use super::{
    authority_from_principal, AdminSessionGrant, BuildingRole, Hub, LobbyEvent, PrincipalIdentity,
    RecoverMutex, RequestAuthority, SenderType, SessionIdentity,
};

impl Hub {
    /// True if `token` authorizes admin actions. When no token is configured,
    /// any request is treated as admin (dev mode).
    /// May this token act — issue invites, run a loca, change settings?
    /// True for the master and for every smaster: a smaster does everything a
    /// master does.
    pub fn is_admin(&self, token: Option<&str>) -> bool {
        self.is_master(token) || self.smaster_name(token).is_some()
    }

    /// True when no ADMIN_TOKEN is configured: a dev server with no host, where
    /// everyone present acts as the operator.
    pub fn admin_open(&self) -> bool {
        self.admin_token.is_empty()
    }

    /// Is this the master themselves? The master has the last word, so this is
    /// what guards the few things a smaster must not do: undoing the master's
    /// own decisions, and minting or revoking smasters.
    pub fn is_master(&self, token: Option<&str>) -> bool {
        self.admin_token.is_empty() || token == Some(self.admin_token.as_str())
    }

    /// The authority `resolve_authority` gives a session whose person was
    /// already read (`hub/audio/read.rs`): the same answer, no read.
    pub(crate) fn authority_of(
        session: &SessionIdentity,
        person: &PrincipalIdentity,
    ) -> RequestAuthority {
        // An invite proves identity only inside one room (as below).
        if session.loca.is_some() {
            return RequestAuthority {
                principal_id: None,
                display_name: Some(session.name.clone()),
                kind: Some(session.kind),
                building_role: Some(BuildingRole::Member),
            };
        }
        RequestAuthority {
            principal_id: Some(person.id.clone()),
            display_name: Some(person.display_name.clone()),
            kind: Some(person.kind),
            building_role: Some(person.role),
        }
    }

    /// Resolve authority from server-held credentials/session state. Client
    /// names and request payload roles are deliberately absent from this API.
    pub fn resolve_authority(
        &self,
        admin_token: Option<&str>,
        session_token: Option<&str>,
    ) -> RequestAuthority {
        if let Some(session) = self.session_identity(session_token) {
            // An invite proves identity only inside one room. Never turn that
            // proof into Building/profile authority (including key issuance).
            if session.loca.is_some() {
                return RequestAuthority {
                    principal_id: None,
                    display_name: Some(session.name),
                    kind: Some(session.kind),
                    building_role: Some(BuildingRole::Member),
                };
            }
            if let Some(principal_id) = session.principal_id.as_deref() {
                return authority_from_principal(self.store.active_principal(principal_id))
                    .unwrap_or(RequestAuthority {
                        principal_id: None,
                        display_name: None,
                        kind: None,
                        building_role: None,
                    });
            }
            return RequestAuthority {
                principal_id: session.principal_id,
                display_name: Some(session.name),
                kind: Some(session.kind),
                building_role: Some(session.building_role),
            };
        }
        let Some(token) = admin_token.filter(|token| !token.is_empty()) else {
            return if self.admin_token.is_empty() {
                RequestAuthority {
                    principal_id: None,
                    display_name: Some("operator".into()),
                    kind: Some(SenderType::User),
                    building_role: Some(BuildingRole::Master),
                }
            } else {
                RequestAuthority {
                    principal_id: None,
                    display_name: None,
                    kind: None,
                    building_role: None,
                }
            };
        };
        if let Some(authority) =
            authority_from_principal(self.store.principal_for_credential(token))
        {
            return authority;
        }
        if self.is_master(Some(token)) {
            return authority_from_principal(self.store.principal_for_credential(token)).unwrap_or(
                RequestAuthority {
                    principal_id: None,
                    display_name: Some("operator".into()),
                    kind: Some(SenderType::User),
                    building_role: Some(BuildingRole::Master),
                },
            );
        }
        if self.smaster_name(Some(token)).is_some() {
            return authority_from_principal(self.store.principal_for_credential(token)).unwrap_or(
                RequestAuthority {
                    principal_id: None,
                    display_name: self.smaster_name(Some(token)),
                    kind: Some(SenderType::User),
                    building_role: Some(BuildingRole::Smaster),
                },
            );
        }
        RequestAuthority {
            principal_id: None,
            display_name: None,
            kind: None,
            building_role: None,
        }
    }

    pub fn admin_session_grant(
        &self,
        credential: Option<&str>,
        ttl_ms: u64,
    ) -> Option<AdminSessionGrant> {
        let authority = self.resolve_authority(credential, None);
        (authority.principal_id.is_some() || authority.is_building_admin()).then(|| {
            AdminSessionGrant {
                ttl_ms,
                credential_id: credential
                    .and_then(|token| self.store.credential_id_for_secret(token)),
                authority,
            }
        })
    }

    /// The Master as an actor: its principal, or the root key alone.
    pub fn master_authority(&self) -> RequestAuthority {
        authority_from_principal(self.store.active_master_principal()).unwrap_or(RequestAuthority {
            principal_id: None,
            display_name: Some("operator".into()),
            kind: Some(SenderType::User),
            building_role: Some(BuildingRole::Master),
        })
    }

    pub fn master_pairing_grant(&self, ttl_ms: u64) -> AdminSessionGrant {
        AdminSessionGrant {
            ttl_ms,
            credential_id: self.store.credential_id_for_secret(&self.admin_token),
            authority: self.master_authority(),
        }
    }

    /// The principal's own appearance preferences (defaults when unsaved).
    pub fn preferences_for(&self, principal_id: &str) -> crate::store::Preferences {
        self.store.principal_preferences(principal_id)
    }

    /// Validate and save a partial preference update for this principal.
    pub fn update_preferences(
        &self,
        principal_id: &str,
        patch: &serde_json::Value,
    ) -> Result<crate::store::Preferences, crate::store::PreferenceError> {
        self.store
            .merge_principal_preferences(principal_id, patch, self.now())
    }

    /// The live Smaster a presented key belongs to: any live key of that
    /// person, not only the code it was first given. A persistent Building
    /// finds the key's principal through `credentials`; a memory-only one
    /// knows only the first code, by its hash. Nothing else (a hash, a `pr_`
    /// or a `smid_`) is a key.
    pub fn smaster_for_code(&self, code: Option<&str>) -> Option<crate::store::SmasterRecord> {
        let code = code.filter(|code| !code.is_empty())?;
        if self.store.is_persistent() {
            let principal = self.store.principal_holding(code)?;
            return self.smasters.lock_or_recover().get(&principal.id).cloned();
        }
        let hash = crate::store::secret_hash(code);
        self.smasters
            .lock_or_recover()
            .values()
            .find(|record| record.secret_hash == hash)
            .cloned()
    }

    /// The smaster behind this token, if it is a live one.
    pub fn smaster_name(&self, token: Option<&str>) -> Option<String> {
        self.smaster_for_code(token).map(|record| record.name)
    }

    /// Mint a second master. Only the master may call this — the caller checks.
    /// The code is returned once, to the response that hands it over. A name
    /// someone already wears in any letter case (`rank_name_clashes`) is
    /// refused; the check and the write happen under `name_claims`.
    pub fn add_smaster(&self, name: &str) -> Result<String, NameClaimError> {
        let _claim = self.name_claims.lock_or_recover();
        if self.rank_name_clashes(name) {
            return Err(NameClaimError::Worn);
        }
        let code = self.new_invite_token().replacen("dv_", "sm_", 1);
        let now = (self.now_ms)();
        let record = self.store.add_smaster(&code, name, now)?;
        let principal = record.principal_id.clone();
        self.smasters
            .lock_or_recover()
            .insert(record.principal_id.clone(), record);
        self.check_accounts(Some(&principal));
        Ok(code)
    }

    /// Remove the Smaster `principal_id` from the Building: the rank, every
    /// key it holds (the code it was first given and any other), every
    /// session, and the person, together. Floors it founded pass to the
    /// Master. `None` when it is not a live Smaster. The row survives, so
    /// "who could act, and when" stays answerable.
    pub(in crate::hub) fn remove_smaster(
        &self,
        principal_id: &str,
    ) -> rusqlite::Result<Option<SmasterRemoval>> {
        let Some(record) = self.smasters.lock_or_recover().get(principal_id).cloned() else {
            return Ok(None);
        };
        let Some(ended) = self.store.remove_smaster(principal_id, (self.now_ms)())? else {
            return Ok(None);
        };
        let removal = self.forget_removed_smaster(principal_id, record.name, &ended);
        self.coworker_member_left();
        Ok(Some(removal))
    }

    /// What a removal the store committed ends in memory: the registry entry,
    /// the sessions, the Lobby sockets of every ended key, the Operator seats;
    /// the floors the Smaster owned (`pass_groups_to_master`).
    pub(in crate::hub) fn forget_removed_smaster(
        &self,
        principal_id: &str,
        name: String,
        ended: &crate::store::RankEnded,
    ) -> SmasterRemoval {
        self.smasters.lock_or_recover().remove(principal_id);
        self.end_sessions_where("its person's Smaster rank was removed", |_, session| {
            session.principal_id.as_deref() == Some(principal_id)
        });
        for credential_id in &ended.credential_ids {
            let _ = self.lobby_tx.send(LobbyEvent::CredentialRevoked {
                credential_id: credential_id.clone(),
            });
        }
        self.forget_operator_seats_of(principal_id);
        // It owns no floor now; one left with no owner is the Master's.
        self.pass_groups_to_master(principal_id);
        // An entry request this Smaster asked for no longer stands: it ends
        // now, both sides told (PRINCIPLES "Coworker").
        self.expire_coworker_entry_requests();
        SmasterRemoval {
            name,
            keys_ended: ended.credential_ids.len(),
            sessions_ended: ended.session_ids.len(),
        }
    }

    /// The live Smaster a management reference names: its `smid_`, or a key
    /// of its own presented by its holder. A hash or a `pr_` names nothing.
    pub(in crate::hub) fn smaster_by_reference(
        &self,
        reference: &str,
    ) -> Option<crate::store::SmasterRecord> {
        if reference.is_empty() {
            return None;
        }
        let listed = self
            .smasters
            .lock_or_recover()
            .values()
            .find(|record| record.management_id == reference)
            .cloned();
        listed.or_else(|| self.smaster_for_code(Some(reference)))
    }

    /// Remove the Smaster a management reference names (`smid_…`, or one of
    /// its keys), saying what ended.
    pub fn revoke_smaster_ref(&self, reference: &str) -> rusqlite::Result<Option<SmasterRemoval>> {
        match self.smaster_by_reference(reference) {
            Some(record) => self.remove_smaster(&record.principal_id),
            None => Ok(None),
        }
    }

    /// Live Smasters. Never a code: a record carries its hash and ids.
    pub fn smasters(&self) -> Vec<crate::store::SmasterRecord> {
        self.smasters.lock_or_recover().values().cloned().collect()
    }
}

/// What removing a Smaster did, for the Master who removed them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmasterRemoval {
    pub name: String,
    /// Keys that were live and now are not.
    pub keys_ended: usize,
    /// Sessions that were live and now are not.
    pub sessions_ended: usize,
}

/// Why `add_smaster` minted no code.
#[derive(Debug)]
pub enum NameClaimError {
    /// Someone already wears it in some letter case.
    Worn,
    /// The store refused the write; nothing was changed.
    Storage,
}

impl From<rusqlite::Error> for NameClaimError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}
