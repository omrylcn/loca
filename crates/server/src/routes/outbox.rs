//! The Outbox over HTTP: the approver's list and decisions, an agent's policy, a loca's waiting lines, and the answers a held post gets.

use axum::response::Response;
use serde::Deserialize;

use crate::hub::outbox::{OutboxCaller, OutboxEdit, OutboxError};
use crate::{
    admin_token_of, hub, member_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Path,
    RoomAccess, State, StatusCode,
};

/// The Outbox's routes, merged whole into the public router before its fences
/// (`router.rs`); the route tests read them here (`MERGED_ROUTERS`).
pub(crate) fn routes() -> axum::Router<Hub> {
    use super::outbox_locas::{
        delete_outbox_loca, get_outbox_locas, keep_outbox_default, put_outbox_loca,
    };
    use super::outbox_model::{
        check_outbox_again, delete_outbox_key, get_building_outbox, get_outbox_default,
        put_agent_outbox, put_building_outbox, put_my_agents_outbox, put_outbox_default,
        put_outbox_key, test_outbox_model,
    };
    use axum::routing::{get, post, put};
    axum::Router::new()
        .route("/outbox", get(list_outbox))
        .route("/outbox/{id}/approve", post(approve_outbox))
        .route("/outbox/{id}/edit", post(edit_outbox))
        .route("/outbox/{id}/discard", post(discard_outbox))
        .route("/outbox/{id}/check", post(check_outbox_again))
        .route("/outbox/{id}/attachments/{file}", get(held_file))
        .route(
            "/people/{principal_id}/outbox-policy",
            get(get_outbox_policy).put(put_agent_outbox),
        )
        .route("/rooms/{id}/outbox", get(room_outbox))
        .route("/coworker/outbox", put(put_my_agents_outbox))
        .route(
            "/coworker/agents/{agent_id}/outbox/locas",
            get(get_outbox_locas),
        )
        .route(
            "/coworker/agents/{agent_id}/outbox/locas/{room}",
            put(put_outbox_loca)
                .delete(delete_outbox_loca)
                .post(keep_outbox_default),
        )
        .route(
            "/coworker/outbox-default",
            get(get_outbox_default).put(put_outbox_default),
        )
        .route(
            "/building/outbox",
            get(get_building_outbox).put(put_building_outbox),
        )
        .route(
            "/building/outbox/key",
            put(put_outbox_key).delete(delete_outbox_key),
        )
        .route("/building/outbox/test", post(test_outbox_model))
}

pub(super) fn refused(error: OutboxError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    (status, error.message()).into_response()
}

/// The person deciding, by their own session only.
pub(super) fn caller(hub: &Hub, headers: &HeaderMap) -> Result<OutboxCaller, OutboxError> {
    let keyed = member_token_of(headers).is_some_and(|key| !key.is_empty());
    hub.outbox_caller(session_of(headers), keyed)
}

/// The answer to a post the Outbox decided, when it did: `202` held,
/// `410` dropped, `429` full, `401` an unproven agent whose words wait.
/// `None` for every other refusal.
pub(crate) fn outbox_refusal(reject: &hub::PostReject) -> Option<Response> {
    Some(match reject {
        hub::PostReject::Held(receipt) => {
            (StatusCode::ACCEPTED, Json(receipt.as_ref().clone())).into_response()
        }
        hub::PostReject::OutboxDropped { hold_id, outcome } => (
            StatusCode::GONE,
            Json(serde_json::json!({ "dropped": true, "hold_id": hold_id, "outcome": outcome })),
        )
            .into_response(),
        hub::PostReject::OutboxSent {
            hold_id,
            message_id,
        } => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "sent": true, "hold_id": hold_id, "message_id": message_id })),
        )
            .into_response(),
        hub::PostReject::OutboxFull => {
            (StatusCode::TOO_MANY_REQUESTS, reject.message()).into_response()
        }
        hub::PostReject::SessionRequired => {
            (StatusCode::UNAUTHORIZED, reject.message()).into_response()
        }
        _ => return None,
    })
}

/// `GET /outbox`: the messages waiting for the signed-in person.
pub(crate) async fn list_outbox(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let caller = match caller(&hub, &headers) {
        Ok(caller) => caller,
        Err(error) => return refused(error),
    };
    match hub.outbox_list(&caller) {
        Ok(holds) => Json(serde_json::json!({ "holds": holds })).into_response(),
        Err(error) => refused(error),
    }
}

fn released(result: Result<(protocol::Hold, protocol::Message), OutboxError>) -> Response {
    match result {
        Ok((hold, message)) => {
            Json(serde_json::json!({ "hold": hold, "message": message })).into_response()
        }
        Err(error) => refused(error),
    }
}

/// `POST /outbox/{id}/approve`.
pub(crate) async fn approve_outbox(
    State(hub): State<Hub>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    match caller(&hub, &headers) {
        Ok(caller) => released(hub.outbox_release(&caller, id, None)),
        Err(error) => refused(error),
    }
}

#[derive(Deserialize)]
pub(crate) struct EditBody {
    text: String,
    #[serde(default)]
    attachments: Option<Vec<String>>,
}

/// `POST /outbox/{id}/edit {"text", "attachments"?}`.
pub(crate) async fn edit_outbox(
    State(hub): State<Hub>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Json(body): Json<EditBody>,
) -> Response {
    let edit = OutboxEdit {
        text: body.text,
        attachments: body.attachments,
    };
    match caller(&hub, &headers) {
        Ok(caller) => released(hub.outbox_release(&caller, id, Some(edit))),
        Err(error) => refused(error),
    }
}

/// `POST /outbox/{id}/discard`.
pub(crate) async fn discard_outbox(
    State(hub): State<Hub>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&hub, &headers) {
        Ok(caller) => caller,
        Err(error) => return refused(error),
    };
    match hub.outbox_discard(&caller, id) {
        Ok(hold) => Json(serde_json::json!({ "hold": hold })).into_response(),
        Err(error) => refused(error),
    }
}

/// `GET /outbox/{id}/attachments/{file}`: a held message's file, for its
/// approver only, served as every attachment is.
pub(crate) async fn held_file(
    State(hub): State<Hub>,
    Path((id, file)): Path<(i64, String)>,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&hub, &headers) {
        Ok(caller) => caller,
        Err(error) => return refused(error),
    };
    // A file may be hundreds of MB: read and hashed off the async workers.
    let read = tokio::task::spawn_blocking(move || hub.outbox_attachment(&caller, id, &file)).await;
    match read {
        Ok(Ok(serve)) => crate::routes::attachments::served_blob(serve),
        Ok(Err(error)) => refused(error),
        Err(_) => refused(OutboxError::Storage),
    }
}

/// `GET /people/{principal_id}/outbox-policy`.
pub(crate) async fn get_outbox_policy(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    let viewer = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let own = hub.outbox_caller(session_of(&headers), false).ok();
    match hub.outbox_policy_view(&viewer, own.as_ref(), &agent) {
        Ok(view) => Json(view).into_response(),
        Err(error) => refused(error),
    }
}

/// `GET /rooms/{id}/outbox`: the wordless lines of what waits in a loca,
/// for a page that opens after they were drawn.
pub(crate) async fn room_outbox(State(hub): State<Hub>, access: RoomAccess) -> Response {
    match hub.outbox_room_lines(&access.room) {
        Ok(lines) => Json(serde_json::json!({ "lines": lines })).into_response(),
        Err(error) => refused(error),
    }
}
