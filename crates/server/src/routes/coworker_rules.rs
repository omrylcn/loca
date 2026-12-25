//! The coworker rules over HTTP: a person's agents, entry requests and their answers, the coworker pass, the gate a call passes.

use axum::response::Response;

use crate::hub::coworkers::pass::{PassJoin, PassPlace};
use crate::hub::coworkers::rules::{pending_answer, RulesError};
use crate::{
    admin_token_of, hub, session_of, HeaderMap, Hub, IntoResponse, Json, Path, State, StatusCode,
};

/// The rules' refusal: its status and sentence (a call's `CallRefusal::Rules` too).
pub(crate) fn rules_refused(error: RulesError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    (status, error.message()).into_response()
}

fn answer(result: Result<serde_json::Value, RulesError>) -> Response {
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => rules_refused(error),
    }
}

fn viewer(hub: &Hub, headers: &HeaderMap) -> hub::RequestAuthority {
    hub.resolve_authority(admin_token_of(headers), session_of(headers))
}

/// The `202` a call or floor add answers when an entry request waits.
pub(crate) fn pending(hub: &Hub, id: i64) -> Response {
    let waits_for = hub.entry_waits_for(id);
    (StatusCode::ACCEPTED, Json(pending_answer(id, &waits_for))).into_response()
}

/// What an Accept's body may carry.
const ACCEPT_BODY: &str =
    "the body is empty or {\"outbox\": free, me, advise or send}: the agent's Outbox there";

/// `POST /coworker/entry-requests/:id/accept [{"outbox"}]`: with a level,
/// the agent's approver chooses its Outbox in each loca the accept opens,
/// from their own person session as for every level (`outbox::caller`).
pub(crate) async fn accept_entry_request(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let accept: protocol::EntryAccept = if body.iter().all(u8::is_ascii_whitespace) {
        protocol::EntryAccept::default()
    } else {
        match crate::hub::outbox::agent::body_as(&body, ACCEPT_BODY) {
            Ok(accept) => accept,
            Err(error) => return super::outbox::refused(error),
        }
    };
    if accept.outbox.is_some() {
        if let Err(error) = super::outbox::caller(&hub, &headers) {
            return super::outbox::refused(error);
        }
    }
    answer(hub.accept_entry_request(&viewer(&hub, &headers), &id, accept.outbox))
}

/// `POST /coworker/entry-requests/:id/decline`.
pub(crate) async fn decline_entry_request(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    answer(hub.answer_entry_request(&viewer(&hub, &headers), &id, false))
}

/// `POST /coworker/entry-requests/:id/ask-master`.
pub(crate) async fn ask_master_for_entry(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    answer(hub.ask_master_for_entry(&viewer(&hub, &headers), &id))
}

fn loca_of(body: &serde_json::Value) -> Result<String, RulesError> {
    body.get("loca")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|loca| !loca.is_empty())
        .map(str::to_string)
        .ok_or(RulesError::BadBody)
}

/// `POST /coworker/agents/:agent_id/join {"loca"}`: `201` for a new seat,
/// `200` when the coworker is in that loca already.
pub(crate) async fn coworker_pass_join(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let loca = match loca_of(&body) {
        Ok(loca) => loca,
        Err(error) => return rules_refused(error),
    };
    match hub.coworker_pass_join(&viewer(&hub, &headers), &agent, &loca) {
        Ok(PassJoin::Seated) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "loca": loca, "seated": true })),
        )
            .into_response(),
        Ok(PassJoin::Already) => {
            Json(serde_json::json!({ "loca": loca, "already": true })).into_response()
        }
        Err(error) => rules_refused(error),
    }
}

/// `POST /coworker/agents/:agent_id/leave {"loca"}` or `{"seat"}` (the
/// handle of a seat in a loca the coworker may not be told of): `204`.
pub(crate) async fn coworker_pass_leave(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let place = match body.get("seat").and_then(|v| v.as_str()) {
        Some(handle) => PassPlace::Seat(handle.to_string()),
        None => match loca_of(&body) {
            Ok(loca) => PassPlace::Loca(loca),
            Err(error) => return rules_refused(error),
        },
    };
    match hub.coworker_pass_leave(&viewer(&hub, &headers), &agent, &place) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => rules_refused(error),
    }
}

/// `POST /coworker/agents/:agent_id/stay {"floor"}`: the Master lets an
/// agent held on a floor for want of its hand stay there (a Master grant),
/// without entering the floor or naming a coworker.
pub(crate) async fn coworker_stay(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let Some(floor) = body.get("floor").and_then(|v| v.as_str()) else {
        return (
            StatusCode::BAD_REQUEST,
            "say the floor: {\"floor\": \"<id>\"}",
        )
            .into_response();
    };
    answer(hub.let_coworker_agent_stay(&viewer(&hub, &headers), &agent, floor))
}
