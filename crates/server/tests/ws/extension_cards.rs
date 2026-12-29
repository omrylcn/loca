//! `GET /rooms/:id/cards`: the server serves the kit's extension and role
//! cards that apply to the caller in a loca now, with a content version, so
//! an agent learns an extension from the Building it sits in. Who may read
//! them (whoever may enter) is held by `authority_matrix::`.

use super::lead_tasks::{answer, Loca, Seat, ROOT};
use super::*;
use sha2::{Digest, Sha256};

const MANIFEST: &str = include_str!("../../../../skill/agent-room/cards/manifest.json");

async fn cards(loca: &Loca, seat: Option<&Seat>, query: &str) -> (u16, Value) {
    let request = loca
        .client
        .get(format!("{}/rooms/proj/cards{query}", loca.base));
    answer(match seat {
        Some(seat) => seat.on(request),
        None => request,
    })
    .await
}

async fn ids(loca: &Loca, seat: &Seat) -> Vec<String> {
    let (status, served) = cards(loca, Some(seat), "").await;
    assert_eq!(status, 200, "{served}");
    served
        .as_array()
        .unwrap()
        .iter()
        .map(|card| card["id"].as_str().unwrap().to_string())
        .collect()
}

async fn as_root(loca: &Loca, method: reqwest::Method, path: &str, body: Option<Value>) -> u16 {
    let mut request = loca
        .client
        .request(method, format!("{}/rooms/proj{path}", loca.base))
        .header("x-admin-token", ROOT);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let (status, view) = answer(request).await;
    assert!(status < 300, "{path}: {status} {view}");
    status
}

/// The text of card `id` as the kit ships it, and its version: the first 16
/// hex digits of the SHA-256 of the trimmed text.
fn kit_card(id: &str) -> (String, String) {
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
    let entry = manifest["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["id"] == id)
        .unwrap_or_else(|| panic!("no card {id} in the kit"));
    let file = entry["file"].as_str().unwrap();
    let path = format!(
        "{}/../../skill/agent-room/cards/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    let body = std::fs::read_to_string(path).unwrap().trim().to_string();
    let hex: String = Sha256::digest(body.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (body, hex[..16].to_string())
}

/// The cards follow what is on and who the caller is: the kit's own text,
/// versioned by its content; an extension turned off takes its card away.
#[tokio::test]
async fn cards_follow_the_extensions_on_and_the_callers_roles() {
    use reqwest::Method;
    let loca = Loca::open().await;
    let ada = loca.seat("ada").await;
    let bob = loca.seat("bob").await;

    // A loca saved with no extension list has the legacy set.
    let legacy = ["notes", "focus", "journal", "wiki", "live"];
    assert_eq!(ids(&loca, &bob).await, legacy);
    let (_, served) = cards(&loca, Some(&bob), "").await;
    for card in served.as_array().unwrap() {
        let (body, version) = kit_card(card["id"].as_str().unwrap());
        assert_eq!(card["body"], body.as_str(), "the kit's own text");
        assert_eq!(card["version"], version.as_str(), "{card}");
        assert!(card["title"].as_str().is_some_and(|t| !t.is_empty()));
        assert!(card["lost"].as_str().is_some_and(|t| !t.is_empty()));
    }

    // Ada becomes the Lead and the Board goes on: hers are the Lead's.
    loca.name_lead("ada").await;
    as_root(&loca, Method::PUT, "/extensions/board", None).await;
    let with_board = ["board", "notes", "focus", "journal", "wiki", "live"];
    assert_eq!(ids(&loca, &ada).await[..2], ["lead", "lead-board"]);
    assert_eq!(ids(&loca, &ada).await[2..], with_board);
    assert_eq!(ids(&loca, &bob).await, with_board);
    // A verified caller's name is its own: saying another changes nothing.
    let (_, claimed) = cards(&loca, Some(&bob), "?name=ada").await;
    assert_eq!(claimed.as_array().unwrap().len(), 6, "{claimed}");

    // Routines on, the Board off: the cards say so on the next read.
    as_root(&loca, Method::PUT, "/extensions/routines", None).await;
    as_root(&loca, Method::DELETE, "/extensions/board", None).await;
    assert_eq!(
        ids(&loca, &ada).await,
        ["lead", "notes", "focus", "journal", "wiki", "live", "routines"]
    );
}

/// A mentat room gives its mentat and those who ask their own cards.
#[tokio::test]
async fn a_mentat_room_serves_the_mentat_and_the_askers_cards() {
    let loca = Loca::open_mentat("release order").await;
    let sage = loca.seat("sage").await;
    let ada = loca.seat("ada").await;
    // Before it has a mentat, everyone seated asks.
    let roles = |ids: Vec<String>| -> Vec<String> {
        ids.into_iter()
            .filter(|id| id.starts_with("mentat"))
            .collect()
    };
    assert_eq!(roles(ids(&loca, &sage).await), ["mentat-room"]);
    as_root(
        &loca,
        reqwest::Method::PUT,
        "/mentat",
        Some(serde_json::json!({"mentat": "sage"})),
    )
    .await;
    assert_eq!(roles(ids(&loca, &sage).await), ["mentat"]);
    assert_eq!(roles(ids(&loca, &ada).await), ["mentat-room"]);
}
