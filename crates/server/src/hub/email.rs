//! A person's e-mail: the anchor a human account is found again by, who reads and sets it, and what the door does with one typed beside a key.
//!
//! A key is only access; the account is the principal; a human account is
//! found again by its e-mail. Loca sends no mail and checks no address: it
//! keeps what the person (or the Master) typed, unique across every account
//! ever made. The address is shown to its owner, the Master and the
//! Smasters, and to nobody else: it is in no profile card, roster, frame,
//! `whoami`, kit or log.

use super::{BuildingRole, Hub, RequestAuthority};
use crate::store::{EmailChange, EmailSet, PrincipalIdentity};
use protocol::SenderType;

/// How many times one person may change (or try to change) their own
/// address in `OWN_CHANGE_WINDOW_MS`: enough for a typo, too few to test
/// many addresses.
const OWN_CHANGES: u32 = 10;
const OWN_CHANGE_WINDOW_MS: u64 = 60 * 60 * 1_000;

/// The words for an address another account holds.
pub const EMAIL_TAKEN: &str = "This e-mail belongs to another account. Ask the Master.";

/// Why an address was not read, shown or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailError {
    /// Not an e-mail address (`normalize_email`).
    NotAnAddress,
    /// Another account holds it.
    Taken,
    /// An agent, or a caller who is no one: agents have no e-mail.
    NotAPerson,
    /// The caller may not read or set this.
    NotAllowed,
    NoSuchPerson,
    RateLimited {
        retry_after_secs: u64,
    },
    Storage,
}

impl EmailError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NotAnAddress => "That is not an e-mail address: one @, no spaces, at most 254 characters, English letters only.",
            Self::Taken => EMAIL_TAKEN,
            Self::NotAPerson => "Only a person has an e-mail here; agents are known by their @name.",
            Self::NotAllowed => "Only the Master sets someone else's e-mail.",
            Self::NoSuchPerson => "There is no such person in this Building.",
            Self::RateLimited { .. } => "Too many e-mail changes in an hour. Try again later.",
            Self::Storage => "Could not save. Try again.",
        }
    }
}

/// An address as it is stored and compared: trimmed and lowercased, with
/// exactly one `@` and something on both sides, no whitespace or control
/// characters, ASCII only, at most 254 characters. Nothing else is folded:
/// dots and `+` tags belong to the address on many providers, so two
/// spellings that differ there are two people's.
pub fn normalize_email(raw: &str) -> Option<String> {
    let email = raw.trim().to_ascii_lowercase();
    let (local, domain) = email.split_once('@')?;
    let fine = !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && email.len() <= 254
        && email.chars().all(|c| c.is_ascii_graphic());
    fine.then_some(email)
}

/// What the door said about the e-mail typed beside a key that is the
/// account's own, once the person is let in (`Hub::anchor_at_door`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoorEmail {
    /// Let in; `Some` is a sentence to show them once.
    In(Option<String>),
    /// Let in, and the address typed is the account's now; the sentence
    /// says which, so a typo is seen at once.
    Attached(String),
    /// Not let in: the address is another account's, or not an address.
    Refused(DoorRefusal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorRefusal {
    /// The address is another account's: the key and the e-mail do not
    /// belong together.
    PairMismatch,
    NotAnAddress,
}

impl Hub {
    /// The caller's own address, for Profile. A person only.
    pub fn own_email(&self, actor: &RequestAuthority) -> Result<Option<String>, EmailError> {
        let me = self.email_owner(actor)?;
        self.store.email_of(&me).map_err(|_| EmailError::Storage)
    }

    /// Set or change the caller's own address, for Profile.
    pub fn set_own_email(&self, actor: &RequestAuthority, raw: &str) -> Result<String, EmailError> {
        let me = self.email_owner(actor)?;
        let email = normalize_email(raw).ok_or(EmailError::NotAnAddress)?;
        self.write_email(&me, Some(&email), Some(&me), true)?;
        Ok(email)
    }

    /// Every live account's address, for People: the Master and the
    /// Smasters only.
    pub fn people_emails(
        &self,
        actor: &RequestAuthority,
    ) -> Result<Vec<(String, String)>, EmailError> {
        if !actor.is_building_admin() || actor.principal_id.is_none() {
            return Err(EmailError::NotAllowed);
        }
        self.store.live_emails().map_err(|_| EmailError::Storage)
    }

    /// The Master sets, changes (`Some`) or clears (`None`) someone's
    /// address from People. Their own limit does not apply.
    pub fn set_person_email(
        &self,
        actor: &RequestAuthority,
        principal_id: &str,
        raw: Option<&str>,
    ) -> Result<Option<String>, EmailError> {
        let Some(master) = actor.principal_id.as_deref().filter(|_| actor.is_master()) else {
            return Err(EmailError::NotAllowed);
        };
        let person = self
            .store
            .active_principal(principal_id)
            .or_else(|| self.person_wearing_id(principal_id));
        let person = person.ok_or(EmailError::NoSuchPerson)?;
        if person.kind == SenderType::Agent {
            return Err(EmailError::NotAPerson);
        }
        let email = match raw {
            Some(raw) => Some(normalize_email(raw).ok_or(EmailError::NotAnAddress)?),
            None => None,
        };
        self.write_email(principal_id, email.as_deref(), Some(master), false)?;
        Ok(email)
    }

    /// What the door does with the address typed beside a key that proves
    /// `person` (the key was judged first). The account's own address lets
    /// them in; another one, when the account has one, is refused. An
    /// account without one is given the typed address unless another
    /// account holds it, in which case they come in with nothing attached
    /// and are told once. An agent, or a key that is no one's (the shared
    /// Building key), gets nothing recorded.
    pub fn anchor_at_door(&self, person: Option<&PrincipalIdentity>, raw: &str) -> DoorEmail {
        let Some(person) = person.filter(|p| p.kind != SenderType::Agent) else {
            return DoorEmail::In(Some(
                "The e-mail you typed was not recorded: this key is an agent's or a shared one, and only a person has an e-mail here.".into(),
            ));
        };
        let Some(email) = normalize_email(raw) else {
            return DoorEmail::Refused(DoorRefusal::NotAnAddress);
        };
        let held_by_another = || {
            self.store
                .email_holder(&email)
                .ok()
                .flatten()
                .is_some_and(|holder| holder.principal_id != person.id)
        };
        match self.store.email_of(&person.id) {
            Ok(Some(own)) if own == email => DoorEmail::In(None),
            // The pair is refused only when the address is someone else's;
            // naming nobody, and never saying the key is not theirs.
            Ok(Some(_)) if held_by_another() => DoorEmail::Refused(DoorRefusal::PairMismatch),
            // Their key with an address nobody holds: in, nothing changed, and
            // told which address is on file (masked), so a typo is seen.
            Ok(Some(own)) => DoorEmail::In(Some(format!(
                "This is not the e-mail on your account ({}). You can change it in Profile.",
                masked(&own)
            ))),
            Ok(None) => match self.write_email(&person.id, Some(&email), None, true) {
                Ok(()) => DoorEmail::Attached(format!(
                    "{email} is now the e-mail on your account. Change it in Profile if it is wrong."
                )),
                Err(EmailError::Taken) => DoorEmail::In(Some(EMAIL_TAKEN.into())),
                Err(EmailError::RateLimited { .. }) => DoorEmail::In(Some(
                    "Your e-mail was not recorded: too many changes in an hour. Add it in Profile later.".into(),
                )),
                Err(_) => DoorEmail::In(Some("Your e-mail could not be recorded. Add it in Profile.".into())),
            },
            Err(_) => DoorEmail::In(Some("Your e-mail could not be read. Add it in Profile.".into())),
        }
    }

    /// Who a credential typed at the door proves, without counting it as a
    /// use. An invite is no credential here: it opens one loca and never
    /// reads, writes or is refused over the account's e-mail, so it is
    /// `None`, as is a key that names nobody (unknown, revoked, the shared
    /// Building key).
    pub fn door_person(&self, token: Option<&str>) -> Option<PrincipalIdentity> {
        let token = token.filter(|t| !t.is_empty())?;
        self.store.principal_holding(token)
    }

    /// The principal whose own address `actor` reads or sets: a person
    /// signed in as themself.
    fn email_owner(&self, actor: &RequestAuthority) -> Result<String, EmailError> {
        let me = actor.principal_id.clone().ok_or(EmailError::NotAPerson)?;
        if actor.kind == Some(SenderType::Agent)
            || actor.building_role == Some(BuildingRole::MasterAgent)
        {
            return Err(EmailError::NotAPerson);
        }
        Ok(me)
    }

    /// A suspended member, by principal: the Master may still set their
    /// address (People lists them).
    fn person_wearing_id(&self, principal_id: &str) -> Option<PrincipalIdentity> {
        let member = self
            .memberships()
            .into_iter()
            .find(|m| m.principal_id.as_deref() == Some(principal_id))
            .filter(|m| self.member_suspended(&m.id))?;
        Some(PrincipalIdentity {
            id: principal_id.to_string(),
            display_name: member.name,
            kind: if member.kind == "agent" {
                SenderType::Agent
            } else {
                SenderType::User
            },
            role: BuildingRole::Member,
        })
    }

    fn write_email(
        &self,
        principal_id: &str,
        email: Option<&str>,
        by: Option<&str>,
        own: bool,
    ) -> Result<(), EmailError> {
        if !self.store.is_persistent() {
            return Err(EmailError::Storage);
        }
        let change = EmailChange {
            principal_id,
            email,
            by_principal: by,
            at: self.now(),
            limit: own.then_some((OWN_CHANGES, OWN_CHANGE_WINDOW_MS)),
        };
        match self
            .store
            .set_email(&change)
            .map_err(|_| EmailError::Storage)?
        {
            EmailSet::Set => Ok(()),
            EmailSet::Taken => Err(EmailError::Taken),
            EmailSet::NotAPerson => Err(EmailError::NotAPerson),
            EmailSet::Limited { retry_after_ms } => Err(EmailError::RateLimited {
                retry_after_secs: retry_after_ms.div_ceil(1000).max(1),
            }),
        }
    }
}

/// An address as the door shows it back: its first letter, then the domain
/// (`a…@example.test`).
pub fn masked(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}…@{domain}")
        }
        None => "…".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{masked, normalize_email};

    #[test]
    fn an_address_shown_back_keeps_its_first_letter_and_its_domain() {
        assert_eq!(masked("ada.lovelace@example.test"), "a…@example.test");
    }

    #[test]
    fn an_address_is_trimmed_and_lowercased_and_nothing_else_is_folded() {
        assert_eq!(
            normalize_email("  Ada.Lovelace+loca@Example.TEST "),
            Some("ada.lovelace+loca@example.test".into())
        );
        for bad in [
            "",
            "ada",
            "@example.test",
            "ada@",
            "a@b@example.test",
            "ada lovelace@example.test",
            "ada@exa\tmple.test",
            "ayşe@example.test",
        ] {
            assert_eq!(normalize_email(bad), None, "{bad:?}");
        }
        assert_eq!(
            normalize_email(&format!("{}@example.test", "a".repeat(250))),
            None
        );
    }
}
