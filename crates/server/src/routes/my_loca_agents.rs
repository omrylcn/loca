//! The Agents tab of a person's own loca: list its agents and those the person may add, add one, remove one.
//!
//! Each route acts on the caller's own loca and names no loca: the loca is
//! derived from the signed-in person, so nobody reaches another person's.
//! The rules are the hub's (`hub/dm/my_loca_agents.rs`, ARCHITECTURE AUTH-28).

use axum::response::Response;

use super::profile::request_principal;
use crate::hub::MyLocaAgentError;
use crate::{HeaderMap, Hub, IntoResponse, Json, Path, State, StatusCode};

fn refused(error: MyLocaAgentError) -> Response {
    let (status, why) = match error {
        MyLocaAgentError::NotAPerson => (
            StatusCode::FORBIDDEN,
            "only a person has a loca of their own",
        ),
        MyLocaAgentError::NoSuchAgent => (StatusCode::NOT_FOUND, "no such agent"),
        MyLocaAgentError::BuildingAgent => (
            StatusCode::FORBIDDEN,
            "the caretaker and a Master Agent never sit in a person's loca",
        ),
        MyLocaAgentError::HasCoworker => (
            StatusCode::FORBIDDEN,
            "this agent works with someone: only one that works with no one yet is added",
        ),
        MyLocaAgentError::AlreadyHere => (StatusCode::CONFLICT, "this agent is in your loca"),
        MyLocaAgentError::Coworker => (
            StatusCode::CONFLICT,
            "an agent you work with is always in your loca",
        ),
        MyLocaAgentError::NotAdded => (
            StatusCode::CONFLICT,
            "you did not add this agent to your loca",
        ),
        MyLocaAgentError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not change your loca's agents; try again",
        ),
    };
    (status, why).into_response()
}

/// `GET /profile/my-loca/agents`: `{"room", "agents", "addable"}`.
pub(crate) async fn my_loca_agents(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let Some(owner) = request_principal(&hub, &headers) else {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    };
    match hub.my_loca_agents_view(&owner) {
        Some(view) => Json(view).into_response(),
        None => refused(MyLocaAgentError::NotAPerson),
    }
}

/// `POST /profile/my-loca/agents/:agent_id`: `201` with the new seat.
pub(crate) async fn add_my_loca_agent(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(owner) = request_principal(&hub, &headers) else {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    };
    match hub.add_agent_to_my_loca(&owner, &agent) {
        Ok(seat) => (StatusCode::CREATED, Json(seat)).into_response(),
        Err(error) => refused(error),
    }
}

/// `DELETE /profile/my-loca/agents/:agent_id`: `204` once it has left.
pub(crate) async fn remove_my_loca_agent(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(owner) = request_principal(&hub, &headers) else {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    };
    match hub.remove_agent_from_my_loca(&owner, &agent) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refused(error),
    }
}
