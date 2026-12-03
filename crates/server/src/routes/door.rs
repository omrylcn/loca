//! The door's e-mail: what a sign-in by hand sends beside a key (`POST /sessions`), a free key's claim, and the page that waits for the Master.
//!
//! The key is always judged before the e-mail is read. A key that opens
//! nothing gets the door's usual answer, word for word, whatever was typed
//! beside it, and the address is not looked up: someone who knows an e-mail
//! and holds no valid key learns nothing and starts nothing. Without an
//! e-mail (a reload, a renewal, a kit, a saved session) a key signs in as it
//! always did.

use axum::response::Response;

use crate::{
    hub, member_token_of, CreateSession, HeaderMap, Hub, IntoResponse, Json, State, StatusCode,
};

/// `POST /sessions`' body: the session request, and what a person typed at
/// the door beside the key.
#[derive(serde::Deserialize)]
pub(crate) struct DoorRequest {
    #[serde(flatten)]
    pub(crate) session: CreateSession,
    /// Sent by the door's form only, never by a reload or a kit.
    #[serde(default)]
    email: Option<String>,
    /// The username a free key's holder chooses for a new account.
    #[serde(default)]
    username: Option<String>,
    /// The holder says the account wearing `username`, which is taken, is
    /// theirs: ask the Master to match the free key to it.
    #[serde(default, rename = "match")]
    ask_match: bool,
    /// The person pressed the door's sign-in (not a reload or a renewal): a
    /// person's key then needs an e-mail beside it, the Master's does not.
    #[serde(default)]
    by_hand: bool,
}

/// What the door says to the person once they are in, if anything, and
/// whether it is that the address typed is their account's now.
pub(crate) type DoorNote = Option<(String, bool)>;

/// The door's part before a session is made.
pub(crate) enum Judged {
    /// The sign-in goes on, with a sentence to show once.
    In(DoorNote),
    /// The whole answer: a free key waiting, a username to choose, a key that
    /// is someone else's.
    Said(Response),
}

/// Judge what was typed beside the key, the key first (`Judged`).
pub(crate) fn judge(hub: &Hub, token: Option<&str>, door: &DoorRequest) -> Judged {
    let typed = door.email.as_deref().filter(|raw| !raw.trim().is_empty());
    match hub.free_key_at_door(token, typed, door.username.as_deref(), door.ask_match) {
        hub::DoorKey::Answer(answer) => return Judged::Said(door_answer(answer)),
        hub::DoorKey::Claimed => return Judged::In(None),
        hub::DoorKey::NotFree => {}
    }
    // Who the key proves is looked up whether or not an address was typed,
    // so the work before the door's usual refusal does not depend on it.
    let person = hub.door_person(token);
    let Some(raw) = typed else {
        // By hand, a person's key goes with an e-mail; the Master's account
        // is recovered with the root key and a pairing code, so theirs need
        // not, and an agent's or a shared key has none.
        let asked = person.as_ref().is_some_and(|p| {
            p.kind != protocol::SenderType::Agent && p.role != crate::store::BuildingRole::Master
        });
        if door.by_hand && asked {
            return Judged::Said(said(
                StatusCode::CONFLICT,
                "email_needed",
                "Type your e-mail with your key: it is how this Building knows you if you ever lose your key.",
            ));
        }
        return Judged::In(None);
    };
    // A key that names nobody: the shared Building key is let in without the
    // address; anything else goes on to the door's usual refusal.
    if person.is_none() && !hub.is_member(token) && !hub.reaches_building(token) {
        return Judged::In(None);
    }
    match hub.anchor_at_door(person.as_ref(), raw) {
        hub::DoorEmail::In(note) => Judged::In(note.map(|note| (note, false))),
        hub::DoorEmail::Attached(note) => Judged::In(Some((note, true))),
        hub::DoorEmail::Refused(hub::DoorRefusal::PairMismatch) => Judged::Said(said(
            StatusCode::FORBIDDEN,
            "pair_mismatch",
            "This key and this e-mail do not go together. Check the e-mail you typed; if it is right, ask the Master.",
        )),
        hub::DoorEmail::Refused(hub::DoorRefusal::NotAnAddress) => Judged::Said(said(
            StatusCode::BAD_REQUEST,
            "email_invalid",
            hub::EmailError::NotAnAddress.message(),
        )),
    }
}

/// A session the door made, with the sentence to show once.
pub(crate) fn signed_in<T: serde::Serialize>(session: &T, note: DoorNote) -> Response {
    let mut answer = serde_json::to_value(session).unwrap_or_default();
    if let (Some((note, attached)), Some(fields)) = (note, answer.as_object_mut()) {
        fields.insert("email_note".into(), note.into());
        if attached {
            fields.insert("email_attached".into(), true.into());
        }
    }
    (StatusCode::CREATED, Json(answer)).into_response()
}

/// `GET /door/claim` with the free key in `x-room-token`: how its request
/// stands, for the page that waits (`waiting`, `approved`, `refused`,
/// `expired`, `email_needed`). Anything else is answered as `POST /sessions`
/// answers a key that opens nothing.
pub(crate) async fn door_claim(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    match hub.free_key_status(member_token_of(&headers)) {
        Some(answer) => said(StatusCode::OK, answer.door, &answer.message),
        None => (StatusCode::UNAUTHORIZED, "davet required").into_response(),
    }
}

/// `DELETE /door/claim` with the free key in `x-room-token`: its holder
/// cancels the request it has open; the key is free again. Anything else is
/// answered as an unknown key.
pub(crate) async fn withdraw_door_claim(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    match hub.withdraw_free_key_request(member_token_of(&headers)) {
        Some(answer) => said(StatusCode::OK, answer.door, &answer.message),
        None => (StatusCode::UNAUTHORIZED, "davet required").into_response(),
    }
}

fn door_answer(answer: hub::DoorAnswer) -> Response {
    let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::CONFLICT);
    let mut body = serde_json::json!({ "door": answer.door, "message": answer.message });
    if let Some(taken) = answer.taken {
        body["taken"] = taken.into();
    }
    (status, Json(body)).into_response()
}

fn said(status: StatusCode, door: &str, message: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "door": door, "message": message })),
    )
        .into_response()
}
