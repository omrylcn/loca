//! Free keys: a key the Master generates for nobody, how its holder claims it at the door with their e-mail, and the Master's answer.
//!
//! A free key never makes a person by itself. At the door its holder types
//! their e-mail: an address no account holds makes a new account with the
//! rank the key was generated for, once they choose a username nobody
//! wears; an address an account holds, or a taken username they say is
//! theirs, makes a request that only the Master answers (`answer.rs`), and
//! a free key never changes the rank of the account it is matched to. The
//! visitor is told only "waiting", never whose account it is.

use super::email::normalize_email;
use super::{admission_name_refusal, validate_display_name, BuildingRole, Hub, RequestAuthority};
use crate::store::{
    AccountState, Claimed, Created, EmailHolder, Filed, FreeKey, NewAccount, NewRequest, Notice,
};
use crate::sync::RecoverMutex;

mod answer;
pub use answer::KeyClaimError;

/// A request to be matched lives this long; then the holder asks again.
pub const KEY_REQUEST_MS: u64 = 72 * 60 * 60 * 1_000;

/// What the door answers a free key with, instead of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoorAnswer {
    pub status: u16,
    /// `email_needed`, `email_invalid`, `choose_username`, `waiting`,
    /// `refused` or `expired`.
    pub door: &'static str,
    pub message: String,
    /// With `choose_username` for a username someone wears: that username,
    /// as typed, which the holder may say is theirs (`match`).
    pub taken: Option<String>,
}

impl DoorAnswer {
    fn new(status: u16, door: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            door,
            message: message.into(),
            taken: None,
        }
    }

    fn waiting() -> Self {
        Self::new(
            202,
            "waiting",
            "This key has not been used yet and asks to be matched to an account here, so the Master is asked whether that account is yours.",
        )
    }

    fn choose_username(why: &str) -> Self {
        Self::new(409, "choose_username", why)
    }
}

/// What a key presented at the door is, as far as free keys go.
#[derive(Debug, Clone)]
pub enum DoorKey {
    /// Not a free key waiting for its holder (a credential, a claimed or
    /// revoked or expired free key, or nothing): the door goes on as for
    /// any key.
    NotFree,
    /// The key just became a new account's: the door goes on and signs
    /// them in with it.
    Claimed,
    Answer(DoorAnswer),
}

/// `smaster` → "a Smaster", `member` → "a member".
pub(in crate::hub) fn rank_words(role: &str) -> &'static str {
    if role == "smaster" {
        "a Smaster"
    } else {
        "a member"
    }
}

pub(in crate::hub) fn role_words(role: BuildingRole) -> &'static str {
    match role {
        BuildingRole::Master => "the Master",
        BuildingRole::Smaster => "a Smaster",
        BuildingRole::MasterAgent => "a Master Agent",
        BuildingRole::Member => "a member",
    }
}

/// A moment as the notifications say it: `2026-12-04 14:05 UTC`.
pub(in crate::hub) fn utc_minute(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}

impl Hub {
    /// Mint a free key for `role` (`smaster` or `member`): the key, once,
    /// and its use-by. Only a Master who is someone, in a Building with a
    /// database: the key must outlive a restart, and its issuer is recorded.
    pub fn mint_free_key(
        &self,
        actor: &RequestAuthority,
        role: &str,
    ) -> Result<(String, u64), &'static str> {
        let by = actor
            .principal_id
            .as_deref()
            .filter(|_| actor.is_master())
            .ok_or("only the Master generates a free key")?;
        if !self.store.is_persistent() {
            return Err(
                "a key with no name needs a Building with a database: type the person's name",
            );
        }
        let prefix = if role == "smaster" { "sm_" } else { "mb_" };
        let key = self.new_invite_token().replacen("dv_", prefix, 1);
        let now = self.now();
        let use_by = now.saturating_add(Self::SMASTER_USE_MS);
        self.store
            .add_free_key(&key, role, Some(by), now, use_by)
            .map_err(|_| "could not save — try again")?;
        Ok((key, use_by))
    }

    /// The door's part for a free key (`POST /sessions`): with no address,
    /// the state of its request; with one, a new account, a request to the
    /// Master, or a sentence saying what is missing. Anything that is not a
    /// free key waiting for its holder is `NotFree`, and the door answers it
    /// as it answers any key: a revoked or expired free key exactly as one
    /// that never existed.
    pub fn free_key_at_door(
        &self,
        token: Option<&str>,
        email: Option<&str>,
        username: Option<&str>,
        ask_match: bool,
    ) -> DoorKey {
        let Some(key) = self.waiting_free_key(token) else {
            return DoorKey::NotFree;
        };
        let now = self.now();
        let latest = match self.store.latest_key_request(&key.id, now) {
            Ok(latest) => latest,
            Err(_) => {
                return DoorKey::Answer(DoorAnswer::new(
                    503,
                    "unavailable",
                    "Could not read this key. Try again.",
                ))
            }
        };
        if latest.as_ref().is_some_and(|r| r.decision.is_none()) {
            return DoorKey::Answer(DoorAnswer::waiting());
        }
        if !key.claimable(now) {
            return DoorKey::NotFree;
        }
        let Some(raw) = email.filter(|raw| !raw.trim().is_empty()) else {
            return DoorKey::Answer(match latest.and_then(|r| r.decision).as_deref() {
                Some("refused") => refused_answer(),
                Some("expired") => expired_answer(),
                _ => DoorAnswer::new(409, "email_needed", "This key is new here. Type your e-mail with it: it is how this Building knows you if you ever lose your key."),
            });
        };
        let Some(email) = normalize_email(raw) else {
            return DoorKey::Answer(DoorAnswer::new(
                400,
                "email_invalid",
                super::email::EmailError::NotAnAddress.message(),
            ));
        };
        match self.store.email_holder(&email) {
            Err(_) => DoorKey::Answer(DoorAnswer::new(
                503,
                "unavailable",
                "Could not read this key. Try again.",
            )),
            Ok(Some(holder)) => self.ask_the_master(&key, &email, holder, username, ask_match, now),
            Ok(None) => self.new_account_at_door(&key, &email, username, ask_match, now),
        }
    }

    /// `GET /door/claim`: the state of a free key's request, for the page
    /// that waits. `None` for anything that is not a free key, or one used
    /// up: the route answers it as an unknown key. An approved one says so,
    /// so the page signs in with the key, which is the account's now.
    pub fn free_key_status(&self, token: Option<&str>) -> Option<DoorAnswer> {
        let token = token.filter(|t| !t.is_empty())?;
        let key = self.store.free_key(token).ok().flatten()?;
        if key.revoked {
            return None;
        }
        let latest = self.store.latest_key_request(&key.id, self.now()).ok()?;
        if key.claimed_by.is_some() {
            return latest
                .filter(|r| r.decision.as_deref() == Some("approved"))
                .map(|_| {
                    DoorAnswer::new(
                        200,
                        "approved",
                        "The Master approved: you are being let in.",
                    )
                });
        }
        Some(match latest.as_ref().and_then(|r| r.decision.as_deref()) {
            _ if latest.as_ref().is_some_and(|r| r.decision.is_none()) => DoorAnswer::waiting(),
            Some("refused") => refused_answer(),
            Some("expired") => expired_answer(),
            _ if key.claimable(self.now()) => {
                DoorAnswer::new(409, "email_needed", "Type your e-mail with this key.")
            }
            _ => return None,
        })
    }

    /// `DELETE /door/claim`: the holder of a free key cancels the request
    /// it has open (they aimed at the wrong account). The request leaves the
    /// Master's list and the key is free again. `None` for anything that is
    /// not a free key with an open request, answered as an unknown key.
    pub fn withdraw_free_key_request(&self, token: Option<&str>) -> Option<DoorAnswer> {
        let key = self.waiting_free_key(token)?;
        match self.store.withdraw_key_request(&key.id, self.now()) {
            Ok(true) => Some(DoorAnswer::new(
                200,
                "withdrawn",
                "Request cancelled. This key is free again: sign in with your own e-mail, or choose another username.",
            )),
            _ => None,
        }
    }

    /// The ledger's Revoke on a free key: it ends, and a request open on it
    /// is closed.
    pub(in crate::hub) fn revoke_free_key(
        &self,
        id: &str,
    ) -> Result<String, super::KeyRevokeError> {
        let by = self.store.active_master_principal().map(|m| m.id);
        match self.store.revoke_free_key(id, by.as_deref(), self.now()) {
            Ok(true) => Ok("The free key stopped working. Nobody can sign in with it now.".into()),
            Ok(false) => Err(super::KeyRevokeError::NotFound),
            Err(_) => Err(super::KeyRevokeError::Storage),
        }
    }

    /// The free key `token` is, if it is one nobody has claimed or revoked.
    fn waiting_free_key(&self, token: Option<&str>) -> Option<FreeKey> {
        let token = token.filter(|t| !t.is_empty())?;
        self.store
            .free_key(token)
            .ok()
            .flatten()
            .filter(|key| key.claimed_by.is_none() && !key.revoked)
    }

    /// The address is an account's: ask the Master, unless they refused
    /// this key for this address already. A removed account's address needs
    /// the username the new account would take, asked as for a new person.
    fn ask_the_master(
        &self,
        key: &FreeKey,
        email: &str,
        holder: EmailHolder,
        username: Option<&str>,
        ask_match: bool,
        now: u64,
    ) -> DoorKey {
        if self
            .store
            .key_refused_for(&key.id, "email", email)
            .unwrap_or(false)
        {
            return DoorKey::Answer(refused_answer());
        }
        if holder.role == BuildingRole::Master {
            // The Master's account is recovered with the root key and a
            // pairing code, never at the door: nothing is filed.
            return DoorKey::Answer(DoorAnswer::new(
                409,
                "cannot_match",
                "This account cannot be matched to a key at the door. Sign in with your own e-mail, or ask the Master.",
            ));
        }
        let username = match holder.state {
            AccountState::Removed => match self.chosen_username(username, &key.role) {
                Ok(name) => Some(name),
                Err(answer) => return self.taken_or_said(key, email, answer, ask_match, now),
            },
            _ => None,
        };
        let body = self.request_notice(key, email, &holder, username.as_deref());
        self.file_request(
            key,
            email,
            &holder.principal_id,
            username.as_deref(),
            "email",
            &body,
            now,
        )
    }

    /// The door's answer for a username refused: when the holder said the
    /// account wearing it is theirs, a request to the Master; otherwise the
    /// sentence (which, for a username someone wears, offers that).
    fn taken_or_said(
        &self,
        key: &FreeKey,
        email: &str,
        answer: DoorAnswer,
        ask_match: bool,
        now: u64,
    ) -> DoorKey {
        match answer.taken.clone() {
            Some(taken) if ask_match => self.ask_by_username(key, email, &taken, now),
            _ => DoorKey::Answer(answer),
        }
    }

    /// The holder of a free key says the account wearing `username` is
    /// theirs (the owner's rule of 2026-11-30: an e-mail or a username that
    /// belongs to an account is never bound automatically). The request goes
    /// to the Master whoever wears it, so the holder learns nothing beyond
    /// "taken", which the door said already; a name only a configured
    /// caretaker reserves, with no account behind it, cannot be asked for.
    fn ask_by_username(&self, key: &FreeKey, email: &str, username: &str, now: u64) -> DoorKey {
        let Some(account) = self
            .person_wearing(username)
            .and_then(|same| self.store.account(&same.principal_id).ok().flatten())
            .filter(|account| account.human && account.role != BuildingRole::Master)
        else {
            // No account, an agent's or the Master's: nothing a key at the
            // door can be matched to, so nothing is filed.
            return DoorKey::Answer(DoorAnswer::choose_username(&format!(
                "@{username} cannot be matched to a key at the door. Choose another username."
            )));
        };
        if self
            .store
            .key_refused_for(&key.id, "username", &account.principal_id)
            .unwrap_or(false)
        {
            return DoorKey::Answer(refused_answer());
        }
        let body = self.username_notice(key, email, &account);
        self.file_request(
            key,
            email,
            &account.principal_id,
            None,
            "username",
            &body,
            now,
        )
    }

    /// File a request with the Master's notice, and say what the holder sees.
    #[allow(clippy::too_many_arguments)]
    fn file_request(
        &self,
        key: &FreeKey,
        email: &str,
        account_id: &str,
        username: Option<&str>,
        matched_by: &str,
        body: &str,
        now: u64,
    ) -> DoorKey {
        let master = self.store.active_master_principal();
        let master_id = master.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        let audience = serde_json::json!({
            "person": master.as_ref().map(|m| m.display_name.clone()).unwrap_or_default()
        })
        .to_string();
        let filed = self.store.file_key_request(&NewRequest {
            free_key_id: &key.id,
            email,
            account_id,
            username,
            matched_by,
            at: now,
            expires_at: now.saturating_add(KEY_REQUEST_MS),
            notice: master.as_ref().map(|_| Notice {
                to: &master_id,
                audience: &audience,
                title: "A free key asks for an account",
                body,
            }),
        });
        match filed {
            Ok(Filed::Asked) => {
                self.tell_the_master(&master_id, "A free key asks for an account", body, now);
                DoorKey::Answer(DoorAnswer::waiting())
            }
            Ok(Filed::Open) => DoorKey::Answer(DoorAnswer::waiting()),
            Ok(Filed::TooMany) => DoorKey::Answer(DoorAnswer::new(
                409,
                "refused",
                "This key has asked the Master too many times. Sign in with your own e-mail, or ask the Master for a new key.",
            )),
            Ok(Filed::KeyGone) => DoorKey::NotFree,
            Err(_) => DoorKey::Answer(DoorAnswer::new(
                503,
                "unavailable",
                "Could not reach the Master. Try again.",
            )),
        }
    }

    /// Who generated a free key, by name ("the Master" when unknown).
    pub(in crate::hub) fn issuer_name(&self, principal_id: Option<&str>) -> String {
        principal_id
            .and_then(|id| self.store.account(id).ok().flatten())
            .map(|issuer| format!("@{}", issuer.display_name))
            .unwrap_or_else(|| "the Master".into())
    }

    /// The account a request names, as the Master reads it first: its full
    /// name and @name.
    fn account_words(&self, account: &EmailHolder) -> String {
        match self.profile_card(&account.principal_id).full_name {
            Some(full) => format!("{full} (@{})", account.display_name),
            None => format!("@{}", account.display_name),
        }
    }

    /// How the key itself is known: when, by whom, for which rank.
    fn key_words(&self, key: &FreeKey) -> String {
        format!(
            "the key was generated {} by {}, for {}",
            utc_minute(key.issued_at),
            self.issuer_name(key.issued_by_principal.as_deref()),
            rank_words(&key.role)
        )
    }

    /// What the Master is told about a request by username, in two lines:
    /// the account and how the visitor is known, then what approving does.
    fn username_notice(&self, key: &FreeKey, email: &str, account: &EmailHolder) -> String {
        let at = account.display_name.as_str();
        let made = self.key_words(key);
        let recorded = match &account.email {
            Some(own) if own != email => format!("; their e-mail stays {own}"),
            Some(_) => String::new(),
            None => format!("; {email} is recorded as theirs"),
        };
        let suspended = if account.state == AccountState::Suspended {
            " Resume them first."
        } else {
            ""
        };
        format!(
            "{}: a free key asks to be this account, by the username @{at} and the e-mail {email}; {made}. The same person?\nApprove (People → Join requests) binds this key to @{at}; they stay {}{recorded}; their other keys keep working (end them in Keys if this key replaces a lost one).{suspended}",
            self.account_words(account),
            role_words(account.role)
        )
    }

    /// What the Master is told about a request by e-mail, in two lines.
    fn request_notice(
        &self,
        key: &FreeKey,
        email: &str,
        holder: &EmailHolder,
        username: Option<&str>,
    ) -> String {
        let made = self.key_words(key);
        let at = holder.display_name.as_str();
        match holder.state {
            AccountState::Removed => format!(
                "@{at} (removed): a free key comes with the e-mail {email}, which was theirs; {made}.\nApprove (People → Join requests) makes a new account, @{}, and moves the e-mail to it; @{at} is not restored.",
                username.unwrap_or_default()
            ),
            state => {
                let suspended = if state == AccountState::Suspended { " Resume them first." } else { "" };
                format!(
                    "{}: a free key asks to be this account, with their own e-mail {email}; {made}. The same person?\nApprove (People → Join requests) binds this key to @{at}; they stay {}; their other keys keep working (end them in Keys if this key replaces a lost one).{suspended}",
                    self.account_words(holder),
                    role_words(holder.role)
                )
            }
        }
    }

    /// An address nobody holds: a new account with the key's rank, once
    /// the person has chosen a username nobody wears.
    fn new_account_at_door(
        &self,
        key: &FreeKey,
        email: &str,
        username: Option<&str>,
        ask_match: bool,
        now: u64,
    ) -> DoorKey {
        let claim = self.name_claims.lock_or_recover();
        let name = match self.chosen_username(username, &key.role) {
            Ok(name) => name,
            Err(answer) => {
                drop(claim);
                return self.taken_or_said(key, email, answer, ask_match, now);
            }
        };
        let master = self.store.active_master_principal();
        let master_id = master.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        let audience = serde_json::json!({
            "person": master.as_ref().map(|m| m.display_name.clone()).unwrap_or_default()
        })
        .to_string();
        let title = "A new person came in with a free key";
        let body = format!(
            "@{name} came in with a free key you generated {}: a new account, {}, e-mail {email}.",
            utc_minute(key.issued_at),
            rank_words(&key.role)
        );
        let claimed = self.store.claim_free_key(&NewAccount {
            free_key_id: &key.id,
            name: &name,
            email,
            admitted_by: "master",
            at: now,
            notice: master.as_ref().map(|_| Notice {
                to: &master_id,
                audience: &audience,
                title,
                body: &body,
            }),
        });
        let created = match claimed {
            Ok(Claimed::Created(created)) => created,
            Ok(Claimed::KeyGone) => return DoorKey::NotFree,
            Ok(Claimed::EmailTaken) => {
                return DoorKey::Answer(DoorAnswer::new(
                    409,
                    "email_invalid",
                    "That e-mail was just taken. Sign in again.",
                ))
            }
            Err(error) => {
                tracing::error!(%error, "a free key could not become an account");
                return DoorKey::Answer(DoorAnswer::new(
                    503,
                    "unavailable",
                    "Could not save. Try again.",
                ));
            }
        };
        self.remember_created(&created);
        drop(claim);
        self.tell_the_master(&master_id, title, &body, now);
        DoorKey::Claimed
    }

    /// The username typed with a free key, if it may be a new account's
    /// name: the doors' rule for its rank, and nobody wearing it.
    fn chosen_username(&self, username: Option<&str>, role: &str) -> Result<String, DoorAnswer> {
        let Some(name) = username.map(str::trim).filter(|n| !n.is_empty()) else {
            return Err(DoorAnswer::choose_username(
                "This key has not been used yet. Choose your username: how people here address you, as @name. Letters, digits, '-', '_' or '.'.",
            ));
        };
        match self.username_refusal(name, role) {
            Some(why) => {
                let mut answer = DoorAnswer::choose_username(&why);
                if self.username_worn(name) {
                    answer.taken = Some(name.to_string());
                }
                Err(answer)
            }
            None => Ok(name.to_string()),
        }
    }

    /// Why `name` cannot be a new account's username, in words.
    fn username_refusal(&self, name: &str, role: &str) -> Option<String> {
        if validate_display_name(name).is_err() {
            return Some("A username is one word of letters, digits, '-', '_' or '.', starting with a letter or digit, and not a title like smaster.".into());
        }
        if role != "smaster" {
            if let Some(rule) = admission_name_refusal(name) {
                return Some(rule.to_string());
            }
        }
        if self.username_worn(name) {
            return Some(format!(
                "@{name} is taken. Is @{name} you? Ask the Master to match this key to your account. Someone else? Choose another username."
            ));
        }
        None
    }

    /// Does someone wear `name`, in any letter case: a live member, a rank,
    /// a suspended member, or a configured caretaker's name? Exactly what
    /// the door's "taken" has always said.
    fn username_worn(&self, name: &str) -> bool {
        self.rank_name_clashes(name) || self.person_wearing(name).is_some()
    }

    /// Put an account a free key became where the Building keeps its
    /// people in memory, and say it in Care as an admission is said. Its
    /// @name.
    fn remember_created(&self, created: &Created) -> String {
        match created {
            Created::Smaster(record) => {
                self.smasters
                    .lock_or_recover()
                    .insert(record.principal_id.clone(), record.clone());
                record.name.clone()
            }
            Created::Member(member) => {
                self.members
                    .lock_or_recover()
                    .insert(member.id.clone(), member.clone());
                self.announce_admitted(member);
                member.name.clone()
            }
        }
    }

    /// The Master's notification, already stored with what it tells about,
    /// on its way to an open page.
    fn tell_the_master(&self, master_id: &str, title: &str, body: &str, at: u64) {
        if master_id.is_empty() {
            return;
        }
        self.announce_notification(
            &[master_id.to_string()],
            &serde_json::json!({
                "t": "notification",
                "title": title,
                "body": body,
                "from": "Loca",
                "scope": "building",
                "created_at": at,
            }),
        );
    }
}

fn refused_answer() -> DoorAnswer {
    DoorAnswer::new(
        409,
        "refused",
        "The Master did not match this key to that account. Sign in with your own e-mail, or ask the Master.",
    )
}

fn expired_answer() -> DoorAnswer {
    DoorAnswer::new(
        409,
        "expired",
        "The Master did not answer in time. Sign in again with your e-mail to ask once more.",
    )
}

#[cfg(test)]
mod tests {
    use super::utc_minute;

    #[test]
    fn a_moment_reads_as_its_utc_minute() {
        assert_eq!(utc_minute(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_minute(1_764_864_300_000), "2025-12-04 16:05 UTC");
        assert_eq!(utc_minute(951_782_400_000), "2000-02-29 00:00 UTC");
    }
}
