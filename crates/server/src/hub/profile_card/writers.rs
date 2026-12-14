//! Who may write whose card and picture: the one place it is decided (ARCHITECTURE AUTH-24).
//!
//! A person's card is theirs alone. An agent's card is also written by its
//! coworker (the human whose acceptance is recorded, `hub/coworkers.rs`) and
//! by the Master, always: an agent with no accepted coworker has the Master
//! as its coworker, and an agent whose coworker is someone else still
//! answers to the Master. A Smaster writes no one else's card; the ranks
//! keep only the picture's removal (a Smaster a member's or an agent's,
//! never the Master's or another Smaster's: PRINCIPLES "Authority and
//! departure matrix"). Every write goes through the same checks as one's own
//! (`update_profile_card`, `picture_format`), and the last write wins: the
//! agent's own later edit replaces what its coworker set. The relation is
//! read here, just before the write's transaction.

use protocol::SenderType;

use crate::store::{CardNotice, CardTeller, CardTold, CardWritten, PrincipalIdentity, ProfileCard};

use super::super::{BuildingRole, Hub, RequestAuthority};
use super::picture::PictureError;

/// Who the writer is to the card's person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardHand {
    Own,
    Coworker,
    Master,
    /// Only ever for clearing a picture.
    Smaster,
}

impl CardHand {
    /// How the person hears the writer named, after their `@name`.
    fn said(self) -> &'static str {
        match self {
            Self::Own => "you",
            Self::Coworker => "your coworker",
            Self::Master => "the Master",
            Self::Smaster => "a Smaster",
        }
    }
}

/// What is done to the card: a write needs its person active; a picture's
/// removal reaches a suspended person too (`Store::picture_holder`), as
/// the ranks' always did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardDeed {
    Write,
    RemovePicture,
}

/// Why `actor` may not touch the card: `NoProfile` is said to the ranks
/// only; anyone else hears `Forbidden` for nobody too, so a refusal never
/// says who exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardRefusal {
    NoProfile,
    Forbidden,
}

impl From<CardRefusal> for PictureError {
    fn from(refusal: CardRefusal) -> Self {
        match refusal {
            CardRefusal::NoProfile => Self::NoProfile,
            CardRefusal::Forbidden => Self::Forbidden,
        }
    }
}

/// Whose card a notice speaks of: the person's own, or, to an agent's
/// coworker, the agent's.
pub(crate) enum Whose<'a> {
    Yours,
    Agents(&'a str),
}

impl Whose<'_> {
    /// "your" or "@agent's", inside a sentence.
    pub(crate) fn of(&self) -> String {
        match self {
            Self::Yours => "your".into(),
            Self::Agents(name) => format!("@{name}'s"),
        }
    }

    /// Who replaces it by changing it again: "Your own" or "@agent's own".
    pub(crate) fn own(&self) -> String {
        match self {
            Self::Yours => "Your own".into(),
            Self::Agents(name) => format!("@{name}'s own"),
        }
    }
}

/// What a write by someone else tells: the title says what `thing` `was`,
/// the body (after the writer's name) is `said` of whose it is and the
/// fields it changed.
pub(crate) struct Telling {
    /// "card", "profile picture".
    pub thing: &'static str,
    /// "changed", "removed".
    pub was: &'static str,
    pub said: fn(&Whose<'_>, &[&'static str]) -> String,
}

impl Telling {
    /// `writer` is how the person hears who did it: "@ada (your coworker)",
    /// or "The Master" for the Master's token, which names no one.
    fn told(
        &self,
        to: &str,
        writer: &str,
        whose: &Whose<'_>,
        changed: &[&'static str],
    ) -> CardTold {
        let of = whose.of();
        let mut title = format!("{of} {} was {}", self.thing, self.was);
        title[..1].make_ascii_uppercase();
        CardTold {
            to: to.into(),
            title,
            body: format!("{writer} {}", (self.said)(whose, changed)),
        }
    }
}

impl Hub {
    /// The person `target` names and who `actor` is to their card, when
    /// `actor` may do `deed`. A Master Agent is shown to the Master only, so
    /// for anyone else there is no such person (`hub/coworkers.rs`
    /// `coworker_subject`). Every card and picture route asks this.
    pub(crate) fn card_hand(
        &self,
        actor: &RequestAuthority,
        target: &str,
        deed: CardDeed,
    ) -> Result<(PrincipalIdentity, CardHand), CardRefusal> {
        let unknown = || {
            if actor.is_building_admin() {
                CardRefusal::NoProfile
            } else {
                CardRefusal::Forbidden
            }
        };
        let person = match deed {
            CardDeed::Write => self.store.active_principal(target),
            CardDeed::RemovePicture => self.store.picture_holder(target),
        }
        .ok_or_else(unknown)?;
        let own = actor.principal_id.as_deref() == Some(person.id.as_str());
        if !own && person.role == BuildingRole::MasterAgent && !actor.is_master() {
            return Err(unknown());
        }
        let hand = match deed {
            CardDeed::Write => self.card_writer(actor, &person),
            CardDeed::RemovePicture => self.picture_clearer(actor, &person),
        }
        .ok_or(CardRefusal::Forbidden)?;
        Ok((person, hand))
    }

    /// `target`'s card when `actor` may write it (`GET /profiles/:id/card`),
    /// so a client offers the editor only to its writers; `None` for anyone
    /// else and for nobody, alike.
    pub fn card_to_write(&self, actor: &RequestAuthority, target: &str) -> Option<ProfileCard> {
        let (person, _) = self.card_hand(actor, target, CardDeed::Write).ok()?;
        Some(self.store.profile_card(&person.id))
    }

    /// Who `actor` is to `target`'s card when it may set or clear any of it
    /// (a field or the picture), or `None`: the person themselves; for an
    /// agent, the Master and its accepted coworker.
    fn card_writer(
        &self,
        actor: &RequestAuthority,
        target: &PrincipalIdentity,
    ) -> Option<CardHand> {
        let me = actor.principal_id.as_deref();
        if me == Some(target.id.as_str()) {
            return Some(CardHand::Own);
        }
        if target.kind != SenderType::Agent {
            return None;
        }
        if actor.is_master() {
            return Some(CardHand::Master);
        }
        let coworker = self.accepted_coworker(&target.id)?;
        (Some(coworker.as_str()) == me).then_some(CardHand::Coworker)
    }

    /// Who `actor` is to `target` when it may clear their picture: whoever
    /// may write the card, and the ranks over it.
    fn picture_clearer(
        &self,
        actor: &RequestAuthority,
        target: &PrincipalIdentity,
    ) -> Option<CardHand> {
        if let Some(hand) = self.card_writer(actor, target) {
            return Some(hand);
        }
        match actor.building_role {
            Some(BuildingRole::Master) => Some(CardHand::Master),
            Some(BuildingRole::Smaster)
                if !matches!(target.role, BuildingRole::Master | BuildingRole::Smaster) =>
            {
                Some(CardHand::Smaster)
            }
            _ => None,
        }
    }

    /// The human whose acceptance as `agent`'s coworker is recorded.
    fn accepted_coworker(&self, agent: &str) -> Option<String> {
        let record = self.store.coworker_record(agent).ok()?;
        Some(record.accepted?.human_principal)
    }

    /// Write `target`'s card or picture as `actor` (`hand`), through
    /// `write`, which stores the notices `telling` makes in the same
    /// transaction as the change. One's own change tells no one; someone
    /// else's tells the person, and a rank's change of an agent's tells its
    /// coworker too. A write that changes nothing tells no one and sends
    /// nothing; otherwise the open rosters are sent the new card and each
    /// person told their notice.
    pub(crate) fn write_card_of<E>(
        &self,
        actor: &RequestAuthority,
        target: &PrincipalIdentity,
        hand: CardHand,
        telling: Telling,
        write: impl FnOnce(CardTeller<'_>) -> Result<CardWritten, E>,
    ) -> Result<ProfileCard, E> {
        let (by_name, writer) = writer_named(actor, hand);
        // A rank's write is told to the agent's coworker too, while the
        // coworker is active (a suspended one is told nothing).
        let coworker = matches!(hand, CardHand::Master | CardHand::Smaster)
            .then(|| self.accepted_coworker(&target.id))
            .flatten()
            .filter(|coworker| actor.principal_id.as_deref() != Some(coworker.as_str()))
            .filter(|coworker| self.store.active_principal(coworker).is_some());
        let at = self.now();
        let teller = |changed: &[&'static str]| CardNotice {
            by_principal: actor.principal_id.as_deref().unwrap_or("master").into(),
            by_name: by_name.into(),
            audience: serde_json::json!({ "person": target.display_name }).to_string(),
            at,
            told: std::iter::once(telling.told(&target.id, &writer, &Whose::Yours, changed))
                .chain(coworker.iter().map(|coworker| {
                    let whose = Whose::Agents(&target.display_name);
                    telling.told(coworker, &writer, &whose, changed)
                }))
                .collect(),
        };
        let teller: &dyn Fn(&[&'static str]) -> CardNotice = &teller;
        let written = write((hand != CardHand::Own).then_some(teller))?;
        if written.changed {
            self.announce_profile_card(&target.id);
        }
        for (to, row) in &written.told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        Ok(written.card)
    }
}

/// The sender's name a notice is filed under, and how its body names the
/// writer: "@ada (your coworker)"; the Master's token, which is no person,
/// is "The Master".
fn writer_named(actor: &RequestAuthority, hand: CardHand) -> (&str, String) {
    match (&actor.principal_id, actor.display_name.as_deref()) {
        (Some(_), Some(name)) => (name, format!("@{name} ({})", hand.said())),
        _ => ("Master", "The Master".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor(principal: Option<&str>, name: &str, role: BuildingRole) -> RequestAuthority {
        RequestAuthority {
            principal_id: principal.map(str::to_string),
            display_name: Some(name.into()),
            kind: Some(SenderType::User),
            building_role: Some(role),
        }
    }

    #[test]
    fn a_notice_names_a_person_by_their_name_and_the_masters_token_as_the_master() {
        let token = actor(None, "operator", BuildingRole::Master);
        assert_eq!(
            writer_named(&token, CardHand::Master),
            ("Master", "The Master".to_string())
        );
        let master = actor(Some("pr_m"), "mira", BuildingRole::Master);
        assert_eq!(
            writer_named(&master, CardHand::Master),
            ("mira", "@mira (the Master)".to_string())
        );
        let ada = actor(Some("pr_a"), "ada", BuildingRole::Member);
        assert_eq!(
            writer_named(&ada, CardHand::Coworker).1,
            "@ada (your coworker)"
        );
    }
}
