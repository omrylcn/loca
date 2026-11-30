//! A principal's keys: the person's own (Profile → Keys) and a new key the
//! Master gives a person who lost theirs. A key only proves who someone is:
//! giving or ending keys never makes a second identity and never changes the
//! person's name, rank, floors, seats or conversations.

use super::{BuildingRole, CredentialError, CredentialSummary, Hub, LobbyEvent, RequestAuthority};
use crate::store::{
    CredentialGrant, GivenKey, InviteRecord, IssuedCredential, PrincipalIdentity, Reseat,
};
use crate::sync::RecoverMutex;

/// At most this many keys the Master gives one person within
/// [`KEYS_GIVEN_WINDOW_MS`]. It guards against a runaway client, not against
/// the Master: a person who needs more than five new keys in ten minutes is
/// not being helped by a sixth. Counted from the stored keys, in the
/// transaction that would write the next.
pub const KEYS_GIVEN_PER_PERSON: u32 = 5;
pub const KEYS_GIVEN_WINDOW_MS: u64 = 10 * 60 * 1000;

/// Why the Master's new key for a person was not given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewKeyError {
    /// Only the Master gives someone else a key.
    MasterOnly,
    /// No Master principal behind the request (an open sandbox without a
    /// root key): nobody to record as the giver, and no Master to trust.
    NoMaster,
    /// No principal has that id.
    NoSuchPerson,
    /// The Master's own keys live under Profile → Keys (and root rotation).
    TheMaster,
    /// Suspended or removed: resume a suspended person first.
    NotLive,
    /// A memory-only Building keeps no keys of this kind.
    NeedsDatabase,
    RateLimited {
        retry_after_secs: u64,
    },
    Storage,
}

impl NewKeyError {
    pub fn message(self) -> &'static str {
        match self {
            Self::MasterOnly => "only the Master gives someone a new key",
            Self::NoMaster => {
                "sign in as the Master first: this request has no Master behind it"
            }
            Self::NoSuchPerson => "nobody in this Building has that id",
            Self::TheMaster => {
                "these are your own keys: make one under Profile → Keys instead"
            }
            Self::NotLive => {
                "this person is suspended or removed: resume a suspended person first, then give the key"
            }
            Self::NeedsDatabase => "new keys for a person need a persistent database (DB_PATH)",
            Self::RateLimited { .. } => {
                "this person was given five new keys in the last ten minutes — wait, then try again"
            }
            Self::Storage => "could not save — nothing changed; try again",
        }
    }
}

/// A key the Master gave a person, as the Master's answer shows it once.
#[derive(Debug, Clone)]
pub struct NewKey {
    pub person: PrincipalIdentity,
    /// The key itself, shown to the Master once and never again.
    pub secret: String,
    pub credential: CredentialSummary,
    pub keys_ended: usize,
    pub sessions_ended: usize,
    /// Seat invitations replaced by fresh ones (the old ones open nothing).
    pub invites_replaced: usize,
}

/// The person who already wears a name, as the Master's key generator is
/// told when the name typed is theirs: the same person gets a new key
/// (`give_new_key`), never a second identity. Only the Master reads it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SamePerson {
    pub principal_id: String,
    pub name: String,
    pub full_name: Option<String>,
    /// `human` or `agent`.
    pub kind: &'static str,
    pub role: BuildingRole,
    /// A suspended member: resumed first, then given a key.
    pub suspended: bool,
}

/// "1 key", "2 keys": a count with its noun, for what people are told.
pub fn counted(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// The notice a person gets when the Master gives them a new key. A person
/// signing in with it has every seat at once. An agent takes its seats back
/// only while the fresh invites are owed to its Lobby line (the invite
/// delivery window), so its notice says how long that is.
fn new_key_notice(end_others: bool, agent: bool, keys: usize, sessions: usize) -> (String, String) {
    let ended = if !end_others {
        "Your other keys still work.".to_string()
    } else {
        let back = if agent {
            format!(
                "once your owner puts the new key in your identity file and restarts you, within {} hours, you take your seats back by yourself; after that, each loca needs a fresh invite, and the Master calls you in again.",
                crate::store::INVITE_DELIVERY_WINDOW_MS / (60 * 60 * 1000)
            )
        } else {
            "sign in with the new key the Master hands you, and your seats come back to you."
                .to_string()
        };
        format!(
            "{} and {} ended with it, and your seat invitations were replaced: {back}",
            counted(keys, "older key"),
            counted(sessions, "session")
        )
    };
    (
        "Your key was renewed".to_string(),
        format!(
            "The Master gave you a new key. {ended} Your name, floors, seats and conversations are as they were."
        ),
    )
}

impl Hub {
    pub fn credentials_for(&self, principal_id: &str) -> Vec<CredentialSummary> {
        self.store.list_credentials(principal_id)
    }

    pub fn credential_id_for_request(
        &self,
        credential: Option<&str>,
        session: Option<&str>,
    ) -> Option<String> {
        session
            .and_then(|secret| self.store.credential_id_for_session(secret, self.now()))
            .or_else(|| credential.and_then(|secret| self.store.credential_id_for_secret(secret)))
    }

    pub fn credential_is_revoked(&self, credential: &str) -> bool {
        self.store.credential_is_revoked(credential)
    }

    /// The id (`cr_`) of the live credential this secret is, if any.
    pub fn credential_id_for_secret(&self, credential: &str) -> Option<String> {
        self.store.credential_id_for_secret(credential)
    }

    /// Who already wears `name` in any letter case: a live principal, or a
    /// suspended member (whose principal is disabled until Resume). `None`
    /// when nobody does, or only a configured caretaker's name it is.
    pub fn person_wearing(&self, name: &str) -> Option<SamePerson> {
        let folded = crate::store::search_fold(name.trim());
        let wears = |other: &str| crate::store::search_fold(other) == folded;
        let (person, suspended) = match self
            .store
            .active_principals()
            .into_iter()
            .find(|p| wears(&p.display_name))
        {
            Some(person) => (person, false),
            None => {
                let member = self
                    .memberships()
                    .into_iter()
                    .find(|m| wears(&m.name) && self.member_suspended(&m.id))?;
                let id = member.principal_id?;
                let person = PrincipalIdentity {
                    id,
                    display_name: member.name,
                    kind: if member.kind == "agent" {
                        protocol::SenderType::Agent
                    } else {
                        protocol::SenderType::User
                    },
                    role: BuildingRole::Member,
                };
                (person, true)
            }
        };
        Some(SamePerson {
            full_name: self.profile_card(&person.id).full_name,
            kind: if person.kind == protocol::SenderType::Agent {
                "agent"
            } else {
                "human"
            },
            role: person.role,
            principal_id: person.id,
            name: person.display_name,
            suspended,
        })
    }

    /// A key the person makes for themself under Profile → Keys.
    pub fn create_profile_credential(
        &self,
        principal_id: &str,
        label: &str,
    ) -> Result<(CredentialSummary, String), CredentialError> {
        let secret = Self::secure_token("ak_", 32);
        let issued = self.store.issue_credential(&CredentialGrant {
            principal_id,
            label,
            secret: &secret,
            at: self.now(),
            given: None,
        })?;
        Ok((issued.credential, secret))
    }

    /// The Master gives the person `principal_id` a new key: a member, an
    /// agent, a Smaster or a Master Agent, never the Master. With
    /// `end_others` every other key of that person, and every session taken
    /// with one, ends at once. The person is told with a notification, and
    /// the key ledger lists the key. Seats, floors, the name and every
    /// conversation stay as they are: the principal is the same.
    pub fn give_new_key(
        &self,
        actor: &RequestAuthority,
        principal_id: &str,
        end_others: bool,
    ) -> Result<NewKey, NewKeyError> {
        if !actor.is_master() {
            return Err(NewKeyError::MasterOnly);
        }
        if !self.store.is_persistent() {
            return Err(NewKeyError::NeedsDatabase);
        }
        let Some(by_principal) = actor.principal_id.clone() else {
            return Err(NewKeyError::NoMaster);
        };
        let Some(person) = self.store.active_principal(principal_id) else {
            return Err(match self.store.principal_exists(principal_id) {
                Ok(true) => NewKeyError::NotLive,
                Ok(false) => NewKeyError::NoSuchPerson,
                Err(_) => NewKeyError::Storage,
            });
        };
        if person.role == BuildingRole::Master {
            return Err(NewKeyError::TheMaster);
        }
        let by_name = self
            .store
            .active_master_principal()
            .map(|m| m.display_name)
            .unwrap_or_else(|| "Master".into());
        // A seat is opened by an invite, a bearer like a key: ending the other
        // keys ends every invite of the person too, and each seat they hold
        // gets a fresh invite. The invite lock is held from here until the
        // fresh invites are out, as a re-issue holds it.
        let lifecycle = self.member_lifecycle.lock_or_recover();
        let reseat = if end_others {
            self.fresh_seats_for(principal_id)
        } else {
            Vec::new()
        };
        let secret = Self::secure_token("ak_", 32);
        let label = crate::store::given_key_label(&secret);
        let audience = serde_json::json!({ "person": person.display_name }).to_string();
        let agent = person.kind == protocol::SenderType::Agent;
        let tell = |keys, sessions| new_key_notice(end_others, agent, keys, sessions);
        let at = self.now();
        let issued = self
            .store
            .issue_credential(&CredentialGrant {
                principal_id,
                label: &label,
                secret: &secret,
                at,
                given: Some(GivenKey {
                    by_principal: &by_principal,
                    by_name: &by_name,
                    end_others,
                    max: KEYS_GIVEN_PER_PERSON,
                    window_ms: KEYS_GIVEN_WINDOW_MS,
                    audience: &audience,
                    tell: &tell,
                    reseat: &reseat,
                }),
            })
            .map_err(|error| match error {
                CredentialError::NotLive => NewKeyError::NotLive,
                CredentialError::RootRecovery => NewKeyError::TheMaster,
                CredentialError::RateLimited { retry_after_ms } => NewKeyError::RateLimited {
                    retry_after_secs: retry_after_ms.div_ceil(1000).max(1),
                },
                CredentialError::NotFound | CredentialError::Storage => NewKeyError::Storage,
            })?;
        self.forget_ended_keys(&issued);
        let invites_replaced = self.swap_reseated(&reseat, &issued.reseated);
        drop(lifecycle);
        if let Some(id) = issued.notification {
            let (title, body) = tell(issued.ended_credentials.len(), issued.ended_sessions.len());
            self.announce_notification(
                std::slice::from_ref(&person.id),
                &serde_json::json!({
                    "t": "notification",
                    "id": id,
                    "title": title,
                    "body": body,
                    "from": by_name,
                    "scope": "building",
                    "created_at": at,
                }),
            );
        }
        Ok(NewKey {
            person,
            secret,
            keys_ended: issued.ended_credentials.len(),
            sessions_ended: issued.ended_sessions.len(),
            invites_replaced,
            credential: issued.credential,
        })
    }

    /// A fresh invite for every seat the person's live invites hold: the same
    /// loca, name, kind and issuer, so the seat and who may end it stay.
    fn fresh_seats_for(&self, principal_id: &str) -> Vec<Reseat> {
        let Some(member) = self
            .memberships()
            .into_iter()
            .find(|m| m.principal_id.as_deref() == Some(principal_id))
        else {
            return Vec::new();
        };
        let mut by_room: std::collections::BTreeMap<String, Vec<InviteRecord>> = Default::default();
        for invite in self.invites.lock_or_recover().values() {
            if invite.member_id == member.id {
                by_room
                    .entry(invite.room.clone())
                    .or_default()
                    .push(invite.clone());
            }
        }
        by_room
            .into_values()
            .filter_map(|held| {
                let first = held.first()?.clone();
                let token = self.new_invite_token();
                Some(Reseat {
                    ended: held.iter().map(|i| i.secret_hash.clone()).collect(),
                    fresh: InviteRecord::issued(
                        &token,
                        &first.room,
                        &member.id,
                        &first.name,
                        &first.kind,
                        self.now(),
                        &first.issued_by,
                    ),
                    token,
                })
            })
            .collect()
    }

    /// After the store swapped the person's invites: the mirror follows, what
    /// the old invites opened ends (their sessions, their sockets), and each
    /// fresh invite goes out over the person's Lobby line, held there for the
    /// new key's first connect as a call is. Returns how many were replaced.
    fn swap_reseated(&self, reseat: &[Reseat], written: &[String]) -> usize {
        let mut replaced = 0;
        for seat in reseat {
            let live = written.contains(&seat.fresh.secret_hash);
            {
                let mut invites = self.invites.lock_or_recover();
                for hash in &seat.ended {
                    invites.remove(hash);
                }
                if live {
                    invites.insert(seat.fresh.secret_hash.clone(), seat.fresh.clone());
                }
            }
            self.revoke_sessions_for_invite(&seat.fresh.room, &seat.fresh.member_id);
            self.recheck_connections(&seat.fresh.room);
            if live {
                replaced += 1;
                self.hold_delivery(&seat.token);
                let _ = self.lobby_tx.send(LobbyEvent::Called {
                    member: seat.fresh.member_id.clone(),
                    room: seat.fresh.room.clone(),
                    token: seat.token.clone(),
                });
            }
        }
        replaced
    }

    /// What ended in the store ends in memory too: the sessions are dropped,
    /// and the Lobby sockets opened with an ended key close (their reconnect
    /// is refused at the handshake: the key is revoked).
    fn forget_ended_keys(&self, issued: &IssuedCredential) {
        if !issued.ended_sessions.is_empty() {
            self.sessions
                .lock_or_recover()
                .retain(|hash, _| !issued.ended_sessions.contains(hash));
        }
        for credential_id in &issued.ended_credentials {
            let _ = self.lobby_tx.send(LobbyEvent::CredentialRevoked {
                credential_id: credential_id.clone(),
            });
        }
    }

    pub fn revoke_profile_credential(
        &self,
        principal_id: &str,
        credential_id: &str,
    ) -> Result<(), CredentialError> {
        self.store
            .revoke_credential(principal_id, credential_id, self.now())?;
        self.sessions.lock_or_recover().retain(|session_hash, _| {
            !self
                .store
                .session_uses_credential_by_hash(session_hash, credential_id)
        });
        // Door B: the Lobby sockets opened with this credential close. Its
        // reconnect is refused at the handshake (the credential is revoked).
        let _ = self.lobby_tx.send(LobbyEvent::CredentialRevoked {
            credential_id: credential_id.to_string(),
        });
        // A key is only access: ending one never ends the rank of the person
        // who held it (`remove_smaster` does that, for every key at once).
        Ok(())
    }
}
