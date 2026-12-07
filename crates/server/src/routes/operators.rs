//! A loca's Operator seat over HTTP: who holds it and who opened the loca, appointing, handing over and revoking.

use crate::hub::moderation::HandOverError;
use crate::{
    admin_token_of, hub, is_admin_req, session_of, HeaderMap, Hub, IntoResponse, Json, RoomAccess,
    State, StatusCode,
};

#[derive(serde::Deserialize)]
pub(crate) struct AppointLocaOperator {
    principal_id: String,
    /// The holder the caller saw: present, the request hands the seat over
    /// from them (`Hub::hand_over_loca_operator`), and fails if it changed.
    #[serde(default)]
    replaces: Option<String>,
}

pub(crate) async fn get_loca_operator(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> impl IntoResponse {
    let history = if is_admin_req(&hub, &headers) {
        hub.loca_operator_history(&access.room)
    } else {
        Vec::new()
    };
    let appointed = hub.loca_operator(&access.room);
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let can_hand_over = appointed
        .as_ref()
        .is_some_and(|current| Hub::may_hand_over(current, &actor));
    Json(serde_json::json!({
        "building_master": hub.master_principal().map(|master| serde_json::json!({
            "principal_id": master.id,
            "display_name": master.display_name,
            "kind": master.kind,
            "building_role": "master",
            "source": "building",
        })),
        "appointed": appointed,
        "opened_by": hub.loca_founder(&access.room).map(|founder| serde_json::json!({
            "principal_id": founder.principal_id,
            "display_name": founder.display_name,
            "at": founder.appointed_at,
        })),
        "can_hand_over": can_hand_over,
        "history": history,
    }))
}

pub(crate) async fn appoint_loca_operator_route(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Json(body): Json<AppointLocaOperator>,
) -> impl IntoResponse {
    if hub.is_mentat_room(&access.room) {
        return (
            StatusCode::CONFLICT,
            "a mentat room has no Operator seat: its mentat runs the line",
        )
            .into_response();
    }
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let to = body.principal_id.trim();
    let written = match body.replaces.as_deref() {
        Some(from) => hub.hand_over_loca_operator(&access.room, from.trim(), to, &actor),
        None => hub
            .appoint_loca_operator(&access.room, to, &actor)
            .map_err(HandOverError::Seat),
    };
    let seat_error = match written {
        Ok(assignment) => return (StatusCode::CREATED, Json(assignment)).into_response(),
        Err(HandOverError::NotAtTheTable) => {
            return (
                StatusCode::CONFLICT,
                "the seat goes only to a person at this loca's table: seated here or holding its invitation",
            )
                .into_response()
        }
        Err(HandOverError::FloorRefuses) => {
            return (
                StatusCode::FORBIDDEN,
                "this loca's floor does not admit that person, so they cannot run it",
            )
                .into_response()
        }
        Err(HandOverError::Seat(error)) => error,
    };
    match seat_error {
        hub::OperatorAssignmentError::AuthorityRequired => {
            (StatusCode::FORBIDDEN, "Building authority required").into_response()
        }
        hub::OperatorAssignmentError::MasterProtected => (
            StatusCode::FORBIDDEN,
            "a Smaster hands over only a seat they hold or appointed, never one the Master appointed",
        )
            .into_response(),
        hub::OperatorAssignmentError::NotFound => {
            (StatusCode::NOT_FOUND, "no appointed operator to hand over").into_response()
        }
        hub::OperatorAssignmentError::Conflict => (
            StatusCode::CONFLICT,
            "the Operator seat changed hands; look again",
        )
            .into_response(),
        hub::OperatorAssignmentError::EmptySeatRequired => (
            StatusCode::CONFLICT,
            "Smaster may appoint only while the explicit operator seat is empty",
        )
            .into_response(),
        hub::OperatorAssignmentError::PrincipalNotFound => {
            (StatusCode::NOT_FOUND, "no such active profile").into_response()
        }
        hub::OperatorAssignmentError::PrincipalMustBeHuman => (
            StatusCode::BAD_REQUEST,
            "Loca Operator must be a human profile",
        )
            .into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not appoint operator — try again",
        )
            .into_response(),
    }
}

pub(crate) async fn revoke_loca_operator_route(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> impl IntoResponse {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    match hub.revoke_loca_operator(&access.room, &actor) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(hub::OperatorAssignmentError::AuthorityRequired) => {
            (StatusCode::FORBIDDEN, "Building authority required").into_response()
        }
        Err(hub::OperatorAssignmentError::MasterProtected) => (
            StatusCode::FORBIDDEN,
            "Smaster cannot remove an appointment made by Master",
        )
            .into_response(),
        Err(hub::OperatorAssignmentError::NotFound) => {
            (StatusCode::NOT_FOUND, "no appointed operator").into_response()
        }
        Err(hub::OperatorAssignmentError::Conflict) => {
            (StatusCode::CONFLICT, "operator appointment changed; retry").into_response()
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not remove operator — try again",
        )
            .into_response(),
    }
}
