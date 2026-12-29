//! The kit's extension and role cards, embedded at build time from `skill/agent-room/cards/` with their content hashes.
//!
//! A card is the short manual an agent is given where its extension is on
//! or its role holds: the server serves these, so an agent learns an
//! extension from the Building it sits in, whatever its kit knows.

include!(concat!(env!("OUT_DIR"), "/cards_data.rs"));

/// One card, as `cards/manifest.json` lists it.
#[derive(Debug)]
pub struct Card {
    /// Stable id; an extension's card carries the extension's id.
    pub id: &'static str,
    pub title: &'static str,
    /// It applies where this extension is on (and its role, if it names one, holds).
    pub extension: Option<&'static str>,
    /// It applies to whoever holds this role in the loca: `lead`, `mentat`, `asker`.
    pub role: Option<&'static str>,
    /// One line said when it no longer applies.
    pub lost: &'static str,
    /// The card's text, trimmed.
    pub body: &'static str,
    /// The first 16 hex digits of the SHA-256 of `body`: it changes when the text does.
    pub version: &'static str,
}

/// Every card, in manifest order.
pub fn all() -> &'static [Card] {
    CARDS
}

/// The card `id`, if there is one.
pub fn card(id: &str) -> Option<&'static Card> {
    CARDS.iter().find(|card| card.id == id)
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    #[test]
    fn every_card_is_embedded_with_the_hash_of_its_text() {
        assert!(super::all().len() >= 10);
        for card in super::all() {
            let hash = Sha256::digest(card.body.as_bytes());
            let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(card.version, &hex[..16], "{}", card.id);
            assert_eq!(card.body, card.body.trim(), "{}", card.id);
            assert!(super::card(card.id).is_some());
        }
        assert!(super::card("no-such-card").is_none());
    }
}
