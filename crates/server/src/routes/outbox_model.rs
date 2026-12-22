//! The Outbox model over HTTP: agents' Outbox in bulk, a person's default, the Building's Outbox with its key and Test, a check again.
//!
//! The routes are listed in `routes::outbox::routes()`, merged before the
//! fences. A person's own choices need their own person session
//! (`OutboxCaller`); the Building's Outbox is read by the ranks and changed
//! by the Master. The key travels only in the body of its `PUT`, is never
//! answered, and no refusal quotes it.

use axum::response::Response;
use serde::Serialize;

use crate::hub::outbox::agent::{body_as, OutboxChange, CHANGE_BODY};
use crate::hub::outbox::settings::BUILDING_BODY;
use crate::hub::outbox::OutboxError;
use crate::{
    admin_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Path, State, StatusCode,
};

use super::outbox::{caller, refused};

fn answer<T: Serialize>(result: Result<T, OutboxError>) -> Response {
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => refused(error),
    }
}

/// What `PUT /coworker/outbox-default` takes.
const DEFAULT_BODY: &str = "say both: {\"policy\": free, outside or always, \"check\": me, \
     advise or send}";

/// The caller's own person session, and the body read as `T` (else 400
/// with `why`).
fn caller_and<T: serde::de::DeserializeOwned>(
    hub: &Hub,
    headers: &HeaderMap,
    (body, why): (&[u8], &'static str),
) -> Result<(crate::hub::outbox::OutboxCaller, T), OutboxError> {
    let me = caller(hub, headers)?;
    Ok((me, body_as(body, why)?))
}

/// `PUT /coworker/outbox {policy?, check?}`: every agent the caller approves.
pub(crate) async fn put_my_agents_outbox(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    answer(
        caller_and::<OutboxChange>(&hub, &headers, (&body, CHANGE_BODY))
            .and_then(|(me, change)| hub.set_my_agents_outbox(&me, change)),
    )
}

/// `GET /coworker/outbox-default`: the caller's own default.
pub(crate) async fn get_outbox_default(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    match caller(&hub, &headers) {
        Ok(me) => answer(hub.outbox_default_view(&me)),
        Err(error) => refused(error),
    }
}

/// `PUT /coworker/outbox-default {policy, check}`.
pub(crate) async fn put_outbox_default(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    answer(
        caller_and::<protocol::OutboxDefault>(&hub, &headers, (&body, DEFAULT_BODY))
            .and_then(|(me, default)| hub.set_outbox_default(&me, default)),
    )
}

fn viewer(hub: &Hub, headers: &HeaderMap) -> crate::hub::RequestAuthority {
    hub.resolve_authority(admin_token_of(headers), session_of(headers))
}

/// `GET /building/outbox`: the Master and the Smasters.
pub(crate) async fn get_building_outbox(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    answer(hub.building_outbox(&viewer(&hub, &headers)))
}

/// `PUT /building/outbox {…}`: the Master.
pub(crate) async fn put_building_outbox(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let actor = viewer(&hub, &headers);
    if !actor.is_master() {
        return refused(OutboxError::MasterOnly);
    }
    answer(body_as(&body, BUILDING_BODY).and_then(|body| hub.set_building_outbox(&actor, body)))
}

/// What `PUT /building/outbox/key` takes.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyBody {
    key: String,
}

/// `PUT /building/outbox/key {"key"}`: the Master; the answer says only that
/// it is saved. No refusal quotes the body.
pub(crate) async fn put_outbox_key(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let actor = viewer(&hub, &headers);
    if !actor.is_master() {
        return refused(OutboxError::MasterOnly);
    }
    match body_as::<KeyBody>(&body, "say the key: {\"key\": \"…\"}") {
        Ok(body) => answer(hub.set_outbox_key(&actor, Some(&body.key))),
        Err(error) => refused(error),
    }
}

/// `DELETE /building/outbox/key`: the Master removes it.
pub(crate) async fn delete_outbox_key(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    answer(hub.set_outbox_key(&viewer(&hub, &headers), None))
}

/// `POST /building/outbox/test`: the Master; the model is asked on a
/// blocking thread, never on the async runtime.
pub(crate) async fn test_outbox_model(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let actor = viewer(&hub, &headers);
    let tested = tokio::task::spawn_blocking(move || hub.test_outbox_model(&actor)).await;
    match tested {
        Ok(result) => answer(result),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "the test stopped").into_response(),
    }
}

/// `POST /outbox/{id}/check`: its approver asks the model again.
pub(crate) async fn check_outbox_again(
    State(hub): State<Hub>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let me = match caller(&hub, &headers) {
        Ok(me) => me,
        Err(error) => return refused(error),
    };
    match hub.outbox_check_again(&me, id) {
        Ok(()) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "queued": true })),
        )
            .into_response(),
        Err(error) => refused(error),
    }
}

/// `PUT /people/{principal_id}/outbox-policy {policy?, check?, rules?}`.
pub(crate) async fn put_agent_outbox(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    answer(
        caller_and::<OutboxChange>(&hub, &headers, (&body, CHANGE_BODY))
            .and_then(|(me, change)| hub.set_agent_outbox(&me, &agent, change)),
    )
}
