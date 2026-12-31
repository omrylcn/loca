//! A loca's pin over HTTP: `GET`, `PUT` and `DELETE /rooms/:id/pin`, the one message everyone in the loca sees on top.
//!
//! - `GET /rooms/:id/pin` — the pinned message (`pin`, or `null`) and
//!   whether the caller may change it (`can_manage`). Whoever may enter; a
//!   direct message, My loca and the Lobby have no pin for everyone, and
//!   their fence refuses the route.
//! - `PUT /rooms/:id/pin` `{message_id}` — pin one of the loca's messages
//!   for everyone, replacing the pin before; `DELETE` — take it down. Only
//!   the loca's Operator, the Master and Smasters: the check Routines and the
//!   loca's extensions use (`may_manage`). The Lead pins nothing.
//!
//! A pin is core, not an extension, and says nothing in the chat: the
//! `pin` frame tells the pages that have the loca open. The routes are
//! served by the extensions' router (`extensions.rs` `routes`), beside the
//! check they share.
use super::extensions::journal_actor;
use super::routines::Caller;
use crate::{HeaderMap, Hub, IntoResponse, Json, RoomAccess, State, StatusCode};
use protocol::SetLocaPin;

fn refused(status: u16, message: &str) -> axum::response::Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, message.to_string()).into_response()
}

fn not_yours() -> axum::response::Response {
    (
        StatusCode::FORBIDDEN,
        "only this loca's operator, the Master or a Smaster pins a message for everyone",
    )
        .into_response()
}

/// `GET /rooms/:id/pin`.
pub(crate) async fn read_pin(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    match hub.loca_pin(&access.room) {
        Ok(pin) => Json(serde_json::json!({
            "pin": pin,
            "can_manage": caller.manages,
        }))
        .into_response(),
        Err(error) => refused(error.status(), error.message()),
    }
}

/// `PUT /rooms/:id/pin`. Authority first, so a caller who may not pin
/// learns nothing of which message ids exist.
pub(crate) async fn set_pin(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Json(asked): Json<SetLocaPin>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    if !caller.manages {
        return not_yours();
    }
    let (by, _) = journal_actor(&hub, &headers);
    match hub.pin_for_everyone(
        &access.room,
        asked.message_id,
        &by,
        caller.principal.as_deref(),
    ) {
        Ok(pin) => Json(pin).into_response(),
        Err(error) => refused(error.status(), error.message()),
    }
}

/// `DELETE /rooms/:id/pin`: nothing pinned is no error.
pub(crate) async fn clear_pin(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> axum::response::Response {
    if !super::extensions::may_manage(&hub, &access.room, &headers) {
        return not_yours();
    }
    match hub.unpin_for_everyone(&access.room) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refused(error.status(), error.message()),
    }
}
