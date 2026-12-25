//! The coworker relation over HTTP: an agent asks, the named human answers, the Master sets it directly, and who reads which part.

use axum::response::Response;

use crate::hub::coworkers::CoworkerError;
use crate::{
    admin_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Path, State, StatusCode,
};

pub(super) fn refused(error: CoworkerError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let mut response = (status, error.message()).into_response();
    if let CoworkerError::RateLimited { retry_after_secs }
    | CoworkerError::DeclinedRecently {
        retry_after_secs, ..
    } = error
    {
        if let Ok(value) = retry_after_secs.to_string().parse() {
            response.headers_mut().insert("retry-after", value);
        }
    }
    response
}

pub(super) fn answer(result: Result<serde_json::Value, CoworkerError>) -> Response {
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => refused(error),
    }
}

/// `GET /profile/coworker`: the caller's own relation. An agent reads its
/// coworker (a human, or the Master) and the request it made; a person
/// reads their agent coworkers and the requests waiting for them.
pub(crate) async fn own_coworker(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    answer(hub.own_coworker(&actor).map(|view| with_rules(&hub, view)))
}

/// The relation beside whether the rules are on: a card, and an agent's kit,
/// speak of it only then.
fn with_rules(hub: &Hub, mut view: serde_json::Value) -> serde_json::Value {
    view["rules_on"] = hub.coworker_rules_on().into();
    view
}

/// `PUT /profile/coworker {"name": "<human>"}`: the calling agent asks that
/// human to be its coworker. 202 with the agent's view when a request was
/// made; 200 when that human was already asked and the request still waits
/// (nothing is written).
pub(crate) async fn ask_coworker(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    match hub.ask_coworker(&actor, name) {
        Ok((view, true)) => (StatusCode::ACCEPTED, Json(view)).into_response(),
        Ok((view, false)) => Json(view).into_response(),
        Err(error) => refused(error),
    }
}

/// What an Accept may carry: the Outbox the named human chooses.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptBody {
    outbox: Option<protocol::OutboxDefault>,
}

/// `POST /coworker-requests/:id/accept [{"outbox": {"policy", "check"}}]`:
/// the named human accepts, choosing how the agent's messages go out; the
/// choice is written with the relation (`Hub::accept_coworker_with`). A
/// body that is not that shape is 400 and nothing is accepted.
pub(crate) async fn accept_coworker(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    if body.iter().all(u8::is_ascii_whitespace) {
        return answer(hub.answer_coworker_request(&actor, &id, true));
    }
    // `null`, `{}` and `{"outbox": null}` choose nothing, as no body does.
    match serde_json::from_slice::<Option<AcceptBody>>(&body) {
        Ok(Some(AcceptBody {
            outbox: Some(choice),
        })) => answer(hub.accept_coworker_with(&actor, &id, choice)),
        Ok(_) => answer(hub.answer_coworker_request(&actor, &id, true)),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            "the body is {\"outbox\": {\"policy\": free, outside or always, \"check\": me, \
             advise or send}}, or nothing",
        )
            .into_response(),
    }
}

/// `POST /coworker-requests/:id/decline`: the named human declines.
pub(crate) async fn decline_coworker(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    answer(hub.answer_coworker_request(&actor, &id, false))
}

/// `GET /people/:principal_id/coworker`: an agent's coworker, for any
/// Building identity, or a person's agent coworkers, for the ranks and
/// that person (`Hub::coworker_view`).
pub(crate) async fn coworker_of(
    State(hub): State<Hub>,
    Path(principal_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let view = hub.coworker_view(&actor, &principal_id);
    answer(view.map(|view| with_rules(&hub, view)))
}

/// `PUT /people/:principal_id/coworker {"principal_id": "<human>" | null}`:
/// the Master sets an agent's coworker, or clears it (null) so the Master
/// is its coworker again.
pub(crate) async fn set_coworker_of(
    State(hub): State<Hub>,
    Path(principal_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let human = match body.get("principal_id") {
        Some(serde_json::Value::String(id)) => Some(id.as_str()),
        Some(serde_json::Value::Null) => None,
        _ if !actor.is_master() => return refused(CoworkerError::MasterOnly),
        _ => return refused(CoworkerError::BadBody),
    };
    answer(hub.set_coworker(&actor, &principal_id, human))
}
