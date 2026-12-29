//! `GET /rooms/:id/cards`: the extension and role cards that apply to the caller in a loca, served from the embedded kit.
//!
//! A card is the short manual an agent is given where an extension is on or
//! a role holds (`docs/dev/features/extension-cards.md`). Whoever may enter
//! the loca reads them; a card grants nothing, it only says how to use what
//! is on. The caller's roles are read under its verified name: its session
//! or rank, else the name its invite seats; only a caller with neither (the
//! open sandbox's shared key) may say `?name=`, which chooses text, never
//! authority.
use super::extensions::known_actor;
use crate::{member_token_of, HeaderMap, Hub, IntoResponse, Json, Query, RoomAccess, State};
use protocol::RoomSettings;
use skill_bundles::cards::Card;

#[derive(serde::Deserialize, Default)]
pub(crate) struct CardsQuery {
    name: Option<String>,
}

/// One card as it is served.
#[derive(serde::Serialize)]
struct Served {
    id: &'static str,
    title: &'static str,
    body: &'static str,
    version: &'static str,
    lost: &'static str,
}

/// Whether `role` holds for `name` in a loca with `settings`: the Lead, a
/// mentat room's mentat, or one who asks it. The kit answers the same
/// question for a server without this route (`role_context.py`); one table
/// holds both (`skill/agent-room/tests/fixtures/card_cases.json`).
fn holds(role: &str, settings: &RoomSettings, name: Option<&str>) -> bool {
    let is = |held: Option<&str>| match (held, name) {
        (Some(held), Some(name)) => !held.is_empty() && held.to_lowercase() == name.to_lowercase(),
        _ => false,
    };
    let mentat = is(settings.mentat.as_deref());
    match role {
        "lead" => is(settings.lead.as_deref()),
        "mentat" => mentat,
        "asker" => {
            let named = settings.mentat.as_deref().is_some_and(|m| !m.is_empty());
            (settings.mentat_room || named) && !mentat
        }
        _ => false,
    }
}

/// The cards that apply in a loca with `settings` to `name`, in manifest order.
pub(crate) fn applying(settings: &RoomSettings, name: Option<&str>) -> Vec<&'static Card> {
    skill_bundles::cards::all()
        .iter()
        .filter(|card| {
            card.extension
                .is_none_or(|id| settings.extension_enabled(id))
        })
        .filter(|card| card.role.is_none_or(|role| holds(role, settings, name)))
        .collect()
}

/// `GET /rooms/:id/cards[?name=]` → `[{id, title, body, version, lost}]`.
pub(crate) async fn get_cards(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Query(query): Query<CardsQuery>,
) -> impl IntoResponse {
    let name = known_actor(&hub, &headers)
        .map(|(name, _)| name)
        .or_else(|| {
            hub.invite_for(&access.room, member_token_of(&headers))
                .map(|invite| invite.name)
        })
        .or(query.name);
    let settings = hub.settings(&access.room);
    let served: Vec<Served> = applying(&settings, name.as_deref())
        .into_iter()
        .map(|card| Served {
            id: card.id,
            title: card.title,
            body: card.body,
            version: card.version,
            lost: card.lost,
        })
        .collect();
    Json(served)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Case {
        why: String,
        settings: serde_json::Value,
        name: Option<String>,
        cards: Vec<String>,
    }

    /// The table the kit's own test reads too (`test_role_context.py`), so
    /// the server's choice and the kit's cannot drift apart.
    const CARD_CASES: &str =
        include_str!("../../../../skill/agent-room/tests/fixtures/card_cases.json");

    #[test]
    fn every_extension_has_its_card_and_every_card_a_home() {
        for spec in protocol::EXTENSIONS {
            let card = skill_bundles::cards::card(spec.card)
                .unwrap_or_else(|| panic!("{}: no card {:?} in the manifest", spec.id, spec.card));
            assert_eq!(card.extension, Some(spec.id), "{}", spec.id);
            assert_eq!(card.role, None, "{}: its own card names no role", spec.id);
        }
        for card in skill_bundles::cards::all() {
            if let Some(id) = card.extension {
                assert!(
                    protocol::extension_spec(id).is_some(),
                    "{}: no extension {id}",
                    card.id
                );
            }
        }
        for role in ["lead", "mentat", "asker"] {
            assert!(
                skill_bundles::cards::all()
                    .iter()
                    .any(|card| card.role == Some(role) && card.extension.is_none()),
                "the {role} role has no card"
            );
        }
    }

    #[test]
    fn cards_follow_the_extensions_and_the_callers_roles() {
        let cases: Vec<Case> = serde_json::from_str(CARD_CASES).unwrap();
        assert!(cases.len() >= 10);
        for case in cases {
            let mut whole = serde_json::to_value(RoomSettings::default()).unwrap();
            for (key, value) in case.settings.as_object().unwrap() {
                whole[key] = value.clone();
            }
            let settings: RoomSettings = serde_json::from_value(whole).unwrap();
            let ids: Vec<&str> = applying(&settings, case.name.as_deref())
                .iter()
                .map(|card| card.id)
                .collect();
            assert_eq!(ids, case.cards, "{}", case.why);
        }
    }
}
