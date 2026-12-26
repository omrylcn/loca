//! An agent's view on a Meeting's stage over HTTP: showing it, giving the stage up, and the one line each refusal answers.
//!
//! One route, `/rooms/:id/meeting/stage`, owned by the `meeting` extension:
//! - `POST {kind, title, body}`: the agent a person gave the stage to shows
//!   a view in place of the one before (`hub/meeting/stage.rs`);
//! - `DELETE`: it gives the stage up.
//!
//! The caller is the principal its credential proves. Everyone who does not
//! have the stage, whoever they are and whether or not a meeting runs, gets
//! the same answer.
use axum::extract::Request;
use axum::response::Response;
use protocol::audio::stage::MAX_VIEW_BODY;
use protocol::audio::MeetingViewKind;
use serde::Deserialize;

use super::meeting_text::caller;
use crate::hub::audio::meeting::stage::StageReject;
use crate::{HeaderMap, Hub, IntoResponse, RoomAccess, State, StatusCode};

/// The request of the largest view: its body as JSON, where a letter
/// outside ASCII may be sent as an escape of up to three times its bytes.
/// Read here, not by the router's smaller limit, once the stage is known
/// to be the caller's.
const VIEW_REQUEST_LIMIT: usize = 4 * MAX_VIEW_BODY;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowBody {
    kind: MeetingViewKind,
    title: String,
    body: String,
}

/// The meeting's routes, merged by `router.rs` before its fences, which
/// hold here as everywhere.
pub(crate) fn routes() -> axum::Router<Hub> {
    use super::meeting_text::{read_text, strike};
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/rooms/{id}/transcript", get(read_text).delete(strike))
        .route(
            "/rooms/{id}/meeting/stage",
            post(show_view).delete(end_view),
        )
}

fn answer(result: Result<(), StageReject>) -> Response {
    let (code, why) = match result {
        Ok(()) => return StatusCode::NO_CONTENT.into_response(),
        Err(StageReject::NotYours) => (
            StatusCode::FORBIDDEN,
            "you do not have the screen here: a person in the meeting gives it".to_string(),
        ),
        Err(StageReject::Held) => (
            StatusCode::FORBIDDEN,
            "your messages wait for approval here (Outbox), so you cannot show a view; \
             say it in the loca instead"
                .to_string(),
        ),
        Err(StageReject::Rate) => (
            StatusCode::TOO_MANY_REQUESTS,
            "a view changes at most once a second; send the newest one in a moment".to_string(),
        ),
        Err(StageReject::Unavailable) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "the view cannot be shown now; try again".to_string(),
        ),
        Err(StageReject::Refused(why)) => (StatusCode::FORBIDDEN, why),
        Err(StageReject::Unfit(why)) => (StatusCode::BAD_REQUEST, why),
    };
    (code, why).into_response()
}

/// `POST /rooms/:id/meeting/stage`.
async fn show_view(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    request: Request,
) -> Response {
    let room = access.room;
    let Some(me) = caller(&hub, &room, &headers).filter(|me| hub.has_stage(&room, me)) else {
        return answer(Err(StageReject::NotYours));
    };
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), VIEW_REQUEST_LIMIT).await else {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("a view holds at most {MAX_VIEW_BODY} bytes of text"),
        )
            .into_response();
    };
    // Never the parser's own words: they could quote what was sent.
    let Ok(view) = serde_json::from_slice::<ShowBody>(&bytes) else {
        return (
            StatusCode::BAD_REQUEST,
            "a view is {kind, title, body}; kind is text, markdown, diff or table",
        )
            .into_response();
    };
    answer(hub.show_on_stage(&room, &me, (view.kind, &view.title, &view.body)))
}

/// `DELETE /rooms/:id/meeting/stage`.
async fn end_view(State(hub): State<Hub>, access: RoomAccess, headers: HeaderMap) -> Response {
    let Some(me) = caller(&hub, &access.room, &headers) else {
        return answer(Err(StageReject::NotYours));
    };
    answer(hub.leave_stage(&access.room, &me))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_refusal_has_its_own_status() {
        for (reject, status) in [
            (StageReject::NotYours, 403),
            (StageReject::Held, 403),
            (StageReject::Refused("paused".into()), 403),
            (StageReject::Rate, 429),
            (StageReject::Unavailable, 503),
            (StageReject::Unfit("empty".into()), 400),
        ] {
            assert_eq!(answer(Err(reject.clone())).status(), status, "{reject:?}");
        }
        assert_eq!(answer(Ok(())).status(), 204);
    }
}
