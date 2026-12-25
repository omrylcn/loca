//! An agent's Outbox per loca over HTTP: its approver reads the level of each loca the agent is in, chooses one, or goes back to the default.
//!
//! Listed in `routes::outbox::routes()`, merged before the fences. Only the
//! agent's approver, from their own person session (`OutboxCaller`); a
//! loca the approver may not be told of is named by its handle.

use axum::response::Response;

use crate::hub::outbox::agent::body_as;
use crate::hub::outbox::locas::LEVEL_BODY;
use crate::hub::outbox::OutboxError;
use crate::{HeaderMap, Hub, IntoResponse, Json, Path, Query, State, StatusCode};

use super::outbox::caller;

/// The refusal in words of an agent's locas: a loca gone meanwhile, and one
/// or a floor the approver may not be told of, is "not found" the same.
fn refused(error: OutboxError) -> Response {
    match error {
        OutboxError::NotFound => (
            StatusCode::NOT_FOUND,
            "no such loca, floor or agent here: it may have been deleted meanwhile",
        )
            .into_response(),
        other => super::outbox::refused(other),
    }
}

fn answer(result: Result<protocol::OutboxLocas, OutboxError>) -> Response {
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => refused(error),
    }
}

/// `GET /coworker/agents/{agent_id}/outbox/locas`.
pub(crate) async fn get_outbox_locas(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    answer(caller(&hub, &headers).and_then(|me| hub.outbox_locas(&me, &agent)))
}

/// `PUT /coworker/agents/{agent_id}/outbox/locas/{room} {"level"}`.
pub(crate) async fn put_outbox_loca(
    State(hub): State<Hub>,
    Path((agent, room)): Path<(String, String)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    answer(caller(&hub, &headers).and_then(|me| {
        let choice: protocol::OutboxLevelChoice = body_as(&body, LEVEL_BODY)?;
        hub.set_outbox_loca_level(&me, &agent, &room, Some(choice.level))
    }))
}

/// `DELETE /coworker/agents/{agent_id}/outbox/locas/{room}`: back to the default.
pub(crate) async fn delete_outbox_loca(
    State(hub): State<Hub>,
    Path((agent, room)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    answer(
        caller(&hub, &headers).and_then(|me| hub.set_outbox_loca_level(&me, &agent, &room, None)),
    )
}

/// The one name a `POST` under `/outbox/locas/` takes: no loca is posted to.
const KEEP_DEFAULT: &str = "keep-default";

/// `POST /coworker/agents/{agent_id}/outbox/locas/keep-default[?floor=]`:
/// recorded for every loca to choose (of one floor) that the default holds
/// there. `written` says how many.
/// A loca named `keep-default` is still chosen by `PUT`.
pub(crate) async fn keep_outbox_default(
    State(hub): State<Hub>,
    Path((agent, what)): Path<(String, String)>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if what != KEEP_DEFAULT {
        return (StatusCode::NOT_FOUND, "nothing is posted to a loca here").into_response();
    }
    let floor = query.get("floor").map(String::as_str);
    match caller(&hub, &headers).and_then(|me| hub.outbox_keep_default(&me, &agent, floor)) {
        Ok((written, view)) => {
            let mut body = serde_json::to_value(view).unwrap_or_default();
            body["written"] = written.into();
            Json(body).into_response()
        }
        Err(error) => refused(error),
    }
}
