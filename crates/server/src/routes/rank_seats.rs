//! A rank's seats over HTTP: read in `GET /profile` (`seats`) and kept with `PUT /profile/seats`, the rank's own only.

use super::profile::request_principal;
use super::{caller_reach, is_admin_req};
use crate::hub::profile_card::seats::SeatSaveError;
use crate::{HeaderMap, Hub, IntoResponse, Json, State, StatusCode};

/// What `GET /profile` carries as `seats` for a rank, by the caller's own
/// door: `{"stored", "seats"}`, or `{"error"}` when they could not be read
/// (a client must not take that for "nothing kept").
pub(super) fn seats_view(hub: &Hub, headers: &HeaderMap, principal_id: &str) -> serde_json::Value {
    hub.own_seats(principal_id, caller_reach(hub, headers))
        .unwrap_or_else(|| serde_json::json!({ "error": "seats could not be read — try again" }))
}

/// `PUT /profile/seats {"seats": [{"room", "seated"}]}` — keep where the
/// signed-in Master or Smaster sits, and answer `{"stored", "seats"}` as
/// `GET /profile` would. Anyone else is refused as at the ranks' other
/// routes.
pub(crate) async fn put_profile_seats(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> impl IntoResponse {
    let Some(principal_id) = request_principal(&hub, &headers) else {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    };
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "Building authority required").into_response();
    }
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "the body must be a JSON object").into_response();
    };
    let unavailable = || {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save — try again",
        )
            .into_response()
    };
    match hub.save_seats(&principal_id, &body, caller_reach(&hub, &headers)) {
        Ok(()) => match hub.own_seats(&principal_id, caller_reach(&hub, &headers)) {
            Some(seats) => Json(seats).into_response(),
            None => unavailable(),
        },
        Err(SeatSaveError::Invalid(reason)) => (StatusCode::BAD_REQUEST, reason).into_response(),
        Err(SeatSaveError::TooMany) => {
            (StatusCode::PAYLOAD_TOO_LARGE, "too many seats kept").into_response()
        }
        Err(SeatSaveError::Storage) => unavailable(),
    }
}
