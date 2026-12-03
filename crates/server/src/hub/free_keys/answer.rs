//! The Master's answer to a free key asking for an account: the requests listed beside the join requests, and approving or refusing one.
//!
//! Only the Master answers. Approval binds the key to the account the
//! request names (by its e-mail, or by the username its holder said was
//! theirs), never changes that account's rank, and tells the account; a
//! removed account's address makes a new account instead, and the address
//! moves to it. Refusal makes nothing and leaves the key free.

use super::super::{Hub, RequestAuthority};
use super::utc_minute;
use crate::store::{AccountState, BuildingRole, Decided, Decision, Notice};
use crate::sync::RecoverMutex;

/// Why the Master's answer to a request did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyClaimError {
    MasterOnly,
    NoSuchRequest,
    /// The request was decided already: `approved`, `refused` or `expired`.
    Already(&'static str),
    TheMaster,
    /// The account is an agent's.
    NotAPerson,
    Suspended,
    /// The account was removed, or the address moved, since the request.
    AccountGone,
    /// The username the visitor chose is someone's now.
    NameTaken,
    KeyGone,
    Storage,
}

impl KeyClaimError {
    pub fn message(self) -> &'static str {
        match self {
            Self::MasterOnly => "Only the Master answers a free key.",
            Self::NoSuchRequest => "There is no such request.",
            Self::Already("approved") => "Already approved: the key is theirs.",
            Self::Already("refused") => "Already refused.",
            Self::Already("withdrawn") => "Its holder cancelled this request.",
            Self::Already(_) => {
                "This request expired: the holder asks again when they sign in with their e-mail."
            }
            Self::TheMaster => "A free key never opens the Master's account. Refuse it.",
            Self::NotAPerson => "That name is an agent's: a free key is a person's. Refuse it.",
            Self::Suspended => "That account is suspended. Resume it first, or refuse.",
            Self::AccountGone => "The e-mail is no longer on that account. Refuse this request.",
            Self::NameTaken => {
                "The username they chose is someone's now. Refuse, and they choose another."
            }
            Self::KeyGone => "This key was revoked or used meanwhile.",
            Self::Storage => "Could not save. Try again.",
        }
    }
}

/// One open request, as the Master's Join requests list shows it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct KeyClaimView {
    pub id: String,
    pub email: String,
    pub created_at: u64,
    pub expires_at: u64,
    /// The rank the key was generated for: `smaster` or `member`.
    pub key_role: String,
    pub key_issued_at: u64,
    /// Who generated the key, by name.
    pub key_issued_by: String,
    /// The account the address is on: its @name, full name, rank and
    /// state (`active`, `suspended`, `removed`), or `None` when the address
    /// has left it since.
    pub account: Option<KeyClaimAccount>,
    /// The username the visitor chose (a removed account's address).
    pub username: Option<String>,
    /// `email`: the typed address is the account's; `username`: the visitor
    /// says the account wearing that username is theirs, and `email` is the
    /// address they typed.
    pub matched_by: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct KeyClaimAccount {
    pub principal_id: String,
    pub name: String,
    pub full_name: Option<String>,
    pub role: BuildingRole,
    pub state: &'static str,
    /// `human` or `agent`.
    pub kind: &'static str,
    /// The account's own address, when the request was made by username
    /// (the Master compares it with the one typed).
    pub email: Option<String>,
}

fn state_words(state: AccountState) -> &'static str {
    match state {
        AccountState::Active => "active",
        AccountState::Suspended => "suspended",
        AccountState::Removed => "removed",
    }
}

impl Hub {
    /// The open requests, for the Master's Join requests list; nobody else
    /// sees them.
    pub fn key_claims(&self, actor: &RequestAuthority) -> Vec<KeyClaimView> {
        if !actor.is_master() || actor.principal_id.is_none() {
            return Vec::new();
        }
        let open = match self.store.open_key_requests(self.now()) {
            Ok(open) => open,
            Err(error) => {
                tracing::error!(%error, "free key requests could not be read");
                return Vec::new();
            }
        };
        open.into_iter()
            .map(|(request, holder)| KeyClaimView {
                account: holder.map(|holder| KeyClaimAccount {
                    full_name: self.profile_card(&holder.principal_id).full_name,
                    principal_id: holder.principal_id,
                    name: holder.display_name,
                    role: holder.role,
                    state: state_words(holder.state),
                    kind: if holder.human { "human" } else { "agent" },
                    email: holder.email.filter(|_| request.matched_by == "username"),
                }),
                matched_by: request.matched_by,
                id: request.id,
                email: request.email,
                created_at: request.created_at,
                expires_at: request.expires_at,
                key_role: request.key_role,
                key_issued_at: request.key_issued_at,
                key_issued_by: self.issuer_name(request.key_issued_by.as_deref()),
                username: request.username,
            })
            .collect()
    }

    /// The Master approves or refuses a request. Approval binds the key to
    /// the account the address is on, its rank unchanged (a removed
    /// account's address makes a new account and moves to it instead), and
    /// the account is told. Deciding twice does nothing the second time.
    pub fn decide_key_claim(
        &self,
        actor: &RequestAuthority,
        request_id: &str,
        approve: bool,
    ) -> Result<String, KeyClaimError> {
        let Some(by) = actor.principal_id.as_deref().filter(|_| actor.is_master()) else {
            return Err(KeyClaimError::MasterOnly);
        };
        let now = self.now();
        let request = self
            .store
            .key_request(request_id, now)
            .map_err(|_| KeyClaimError::Storage)?
            .ok_or(KeyClaimError::NoSuchRequest)?;
        let holder = if request.matched_by == "username" {
            self.store.account(&request.account_id).ok().flatten()
        } else {
            self.store
                .email_holder(&request.email)
                .ok()
                .flatten()
                .filter(|h| h.principal_id == request.account_id)
        };
        let name = holder
            .as_ref()
            .map(|h| h.display_name.clone())
            .unwrap_or_default();
        let audience = serde_json::json!({ "person": name }).to_string();
        let body = format!(
            "The Master matched a free key to your account on {}: whoever holds it signs in as you. If it was not you, tell the Master: they can end that key under Keys.",
            utc_minute(now)
        );
        let account = holder
            .as_ref()
            .map(|h| h.principal_id.clone())
            .unwrap_or_default();
        // A removed account's address makes a new account under the name the
        // visitor chose; the name is checked and written under the lock
        // every new name is.
        let _claim = self.name_claims.lock_or_recover();
        let new_name = match (&holder, &request.username) {
            (Some(h), Some(username)) if approve && h.state == AccountState::Removed => {
                if self.username_refusal(username, &request.key_role).is_some() {
                    return Err(KeyClaimError::NameTaken);
                }
                Some(username.clone())
            }
            _ => None,
        };
        let decided = self
            .store
            .decide_key_request(&Decision {
                request_id,
                by_principal: by,
                at: now,
                approve,
                new_account: new_name.as_deref().map(|name| (name, "master")),
                notice: Some(Notice {
                    to: &account,
                    audience: &audience,
                    title: "A key was matched to your account",
                    body: &body,
                }),
            })
            .map_err(|_| KeyClaimError::Storage)?;
        match decided {
            Decided::Bound {
                principal_id,
                email,
                recorded,
            } => {
                self.announce_notification(
                    std::slice::from_ref(&principal_id),
                    &serde_json::json!({
                        "t": "notification",
                        "title": "A key was matched to your account",
                        "body": body,
                        "from": "Loca",
                        "scope": "building",
                        "created_at": now,
                    }),
                );
                let address = match (request.matched_by.as_str(), recorded, email) {
                    ("username", true, Some(email)) => format!(" {email} is their e-mail now."),
                    ("username", false, Some(email)) => format!(" Their e-mail stays {email}."),
                    _ => String::new(),
                };
                Ok(format!("The key is now @{name}'s, with the rank they have. They are let in on the page that waits.{address} Their other keys keep working; end them in Keys if this key replaces a lost one."))
            }
            Decided::Created(created) => {
                let new = self.remember_created(&created);
                Ok(format!("@{new} is a new account with this key, and the e-mail moved to it from the removed one."))
            }
            Decided::Refused => Ok("Refused. The key stays free: its holder can still come in as a new person with their own e-mail. To end it, revoke it under Keys.".into()),
            Decided::Already(done) => Err(KeyClaimError::Already(match done.as_str() {
                "approved" => "approved",
                "refused" => "refused",
                "withdrawn" => "withdrawn",
                _ => "expired",
            })),
            Decided::NoSuchRequest => Err(KeyClaimError::NoSuchRequest),
            Decided::TheMaster => Err(KeyClaimError::TheMaster),
            Decided::NotAPerson => Err(KeyClaimError::NotAPerson),
            Decided::AccountNotLive(Some(AccountState::Suspended)) => Err(KeyClaimError::Suspended),
            Decided::AccountNotLive(_) => Err(KeyClaimError::AccountGone),
            Decided::KeyGone => Err(KeyClaimError::KeyGone),
        }
    }
}
