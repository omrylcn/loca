//! `POST /care/summons/{signal_id}/reply`: the configured caretaker answers a
//! summons in the loca it came from (`hub::care_reply`). It authenticates as
//! the caretaker's own session or membership, never with a rank's key, and
//! posts one reply to the summoning message there; it reads nothing.

use serde::Deserialize;

use crate::hub::attention::{SummonsAnswerError, SUMMONS_ANSWER_WINDOW_MS};
use crate::{
    hub, member_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Path, SenderType, State,
    StatusCode,
};

/// The most an answer may hold, in bytes of UTF-8.
const ANSWER_MAX_BYTES: usize = 8 * 1024;

#[derive(Deserialize)]
pub(crate) struct SummonsAnswer {
    text: String,
}

pub(crate) async fn answer_summons(
    State(hub): State<Hub>,
    Path(signal_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<SummonsAnswer>,
) -> impl IntoResponse {
    // The caretaker this request proves, read as every caretaker route
    // reads it (`caretaker_of_request`). An answer writes into another loca,
    // so its own session or key, never its Care invite alone (AUTH-26).
    let member = match crate::caretaker_of_request(&hub, &headers, false) {
        Ok(member) => member,
        Err(status) => return (status, crate::caretaker_refusal(status)).into_response(),
    };
    let (caretaker, principal_id) = (member.name, member.principal_id);
    let text = body.text.trim().to_string();
    if text.is_empty() {
        return (StatusCode::BAD_REQUEST, "empty text").into_response();
    }
    if text.len() > ANSWER_MAX_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "an answer holds at most 8 KiB",
        )
            .into_response();
    }
    let summons = match hub.open_summons(&caretaker, principal_id.as_deref(), &signal_id) {
        Ok(summons) => summons,
        Err(error) => return refusal(error),
    };
    let scope = hub.operation_scope(
        &summons.source_room,
        None,
        member_token_of(&headers),
        session_of(&headers)
            .and_then(|token| hub.session_identity(Some(token)))
            .as_ref(),
        SenderType::Agent,
        &caretaker,
    );
    match hub.answer_summons(
        &caretaker,
        principal_id.as_deref(),
        &signal_id,
        text,
        &scope,
    ) {
        Ok(message) => (StatusCode::CREATED, Json(message)).into_response(),
        Err(error) => refusal(error),
    }
}

fn refusal(error: SummonsAnswerError) -> axum::response::Response {
    match error {
        SummonsAnswerError::NotFound => (
            StatusCode::NOT_FOUND,
            "no summons with this id was delivered to you",
        )
            .into_response(),
        SummonsAnswerError::Expired => (
            StatusCode::GONE,
            format!(
                "this summons is older than {} hours: whoever called you asks again",
                SUMMONS_ANSWER_WINDOW_MS / 3_600_000
            ),
        )
            .into_response(),
        SummonsAnswerError::Answered => (
            StatusCode::CONFLICT,
            "you answered this summons already; a reply to your answer calls you again",
        )
            .into_response(),
        SummonsAnswerError::Closed => {
            (StatusCode::CONFLICT, "that loca is closed — read-only").into_response()
        }
        SummonsAnswerError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not read the summons — try again",
        )
            .into_response(),
        SummonsAnswerError::Post(reject) => {
            if let Some(answer) = crate::routes::outbox_refusal(&reject) {
                return answer;
            }
            let code = if reject.is_rate_limit() {
                StatusCode::TOO_MANY_REQUESTS
            } else if matches!(reject, hub::PostReject::Storage) {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::FORBIDDEN
            };
            (code, reject.message()).into_response()
        }
    }
}
