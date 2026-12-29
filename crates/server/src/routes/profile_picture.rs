//! The profile picture over HTTP: upload and clear one's own, the ranks' clear, and serving a picture a card shows.

use axum::body::Bytes;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::HeaderValue;

use super::profile::{card_actor, request_principal, saved_card, CARD_WRITERS_ONLY};
use super::rate_window::RateWindow;
use crate::hub::profile_card::picture::PictureError;
use crate::hub::profile_card::writers::CardDeed;
use crate::picture_format::{PictureRefusal, PICTURE_MAX_BYTES};
use crate::{
    admin_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Path, State, StatusCode,
};

/// The body `PUT /profile/picture` takes: the largest picture and room to
/// spare, so a file just over the limit hears the picture's own sentence.
pub(crate) const PICTURE_BODY_LIMIT: usize = PICTURE_MAX_BYTES + 4096;

/// Uploads one person may make in ten minutes. A picture replaces the last
/// one and the old file is deleted at once, so this guards against a
/// runaway client rewriting files, not against filling the disk.
static UPLOADS: RateWindow = RateWindow::new(30, std::time::Duration::from_secs(600));

/// The answer to a refused picture write; `forbidden` says who may.
fn refused(error: PictureError, forbidden: &'static str) -> axum::response::Response {
    let (status, said) = match error {
        PictureError::Refused(PictureRefusal::TooLarge) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            PictureRefusal::TooLarge.sentence(),
        ),
        PictureError::Refused(PictureRefusal::NotAPicture) => (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            PictureRefusal::NotAPicture.sentence(),
        ),
        PictureError::Refused(refusal) => (StatusCode::BAD_REQUEST, refusal.sentence()),
        PictureError::Forbidden => (StatusCode::FORBIDDEN, forbidden),
        PictureError::NoProfile => (StatusCode::NOT_FOUND, "no such person"),
        PictureError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "this server cannot store pictures now",
        ),
        PictureError::StorageFull => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "the building's file storage is full",
        ),
        PictureError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save the picture — try again",
        ),
    };
    (status, said).into_response()
}

fn answer(error: PictureError) -> axum::response::Response {
    refused(error, CARD_WRITERS_ONLY)
}

/// Run a picture's `write`, which waits for the disk, off the threads that
/// serve everyone else.
async fn aside<T: Send + 'static>(
    write: impl FnOnce() -> Result<T, PictureError> + Send + 'static,
) -> Result<T, PictureError> {
    tokio::task::spawn_blocking(write)
        .await
        .unwrap_or(Err(PictureError::Storage))
}

/// `PUT /profile/picture` — the raw bytes of a PNG, JPEG or WebP file
/// become the caller's own picture, checked as they are
/// (`picture_format`). Answers the card as `PUT /profile/card` does.
pub(crate) async fn put_profile_picture(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let Some(principal_id) = request_principal(&hub, &headers) else {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    };
    if let Some(wait) = upload_wait(&hub, &principal_id) {
        return wait;
    }
    match aside(move || hub.set_profile_picture(&principal_id, &body)).await {
        Ok(card) => Json(saved_card(&card)).into_response(),
        Err(error) => answer(error),
    }
}

/// Whether `writer` must wait before another upload (or the server keeps
/// no pictures): the answer that says so. The uploads count against
/// whoever sends them, whosever picture they are.
fn upload_wait(hub: &Hub, writer: &str) -> Option<axum::response::Response> {
    if !hub.pictures_enabled() {
        return Some(answer(PictureError::Unavailable));
    }
    let wait = UPLOADS.wait(writer.to_string())?;
    Some(
        (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, wait.to_string())],
            format!("too many picture uploads; try again in {wait}s"),
        )
            .into_response(),
    )
}

/// `PUT /profiles/{principal}/picture` — the same bytes and checks as
/// `PUT /profile/picture`, for an agent's picture by its coworker or the
/// Master (or one's own); recorded as set by the caller, and the agent is
/// told.
pub(crate) async fn put_profile_picture_of(
    State(hub): State<Hub>,
    Path(principal): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let actor = match card_actor(&hub, &headers) {
        Ok(actor) => actor,
        Err(refused) => return refused.into_response(),
    };
    // Who may write is asked before an upload is counted, so a refused
    // caller spends no one's budget; the write asks again.
    if let Err(refusal) = hub.card_hand(&actor, &principal, CardDeed::Write) {
        return answer(refusal.into());
    }
    let writer = actor
        .principal_id
        .clone()
        .unwrap_or_else(|| "master".into());
    if let Some(wait) = upload_wait(&hub, &writer) {
        return wait;
    }
    match aside(move || hub.set_profile_picture_of(&actor, &principal, &body)).await {
        Ok(card) => Json(saved_card(&card)).into_response(),
        Err(error) => answer(error),
    }
}

/// `DELETE /profile/picture` — the caller clears its own picture.
pub(crate) async fn clear_own_profile_picture(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(principal_id) = request_principal(&hub, &headers) else {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    };
    match aside(move || hub.clear_own_profile_picture(&principal_id)).await {
        Ok(card) => Json(saved_card(&card)).into_response(),
        Err(PictureError::NoProfile) => {
            (StatusCode::UNAUTHORIZED, "verified profile required").into_response()
        }
        Err(error) => answer(error),
    }
}

/// `DELETE /profiles/{principal}/picture` — whoever may write the card
/// (an agent's coworker, the Master), or a Smaster, clears someone's
/// picture; the person is told.
pub(crate) async fn clear_profile_picture_of(
    State(hub): State<Hub>,
    Path(principal): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    match aside(move || hub.clear_profile_picture_of(&actor, &principal)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refused(
            error,
            "only an agent's coworker and the Master clear its picture, the Master anyone's \
             and a Smaster a member's or an agent's",
        ),
    }
}

/// `GET /profile/pictures/{id}` — a picture an active person's card shows,
/// for any valid session (a loca's own included: guests and the kit see the
/// pictures beside the names they see). An id no card shows, a room
/// attachment's among them, is 404. Never cached for long: a cleared or
/// revoked picture stops being served at once.
pub(crate) async fn get_profile_picture(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let session = hub.session_identity(session_of(&headers)).is_some();
    let authority = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    if !session && authority.principal_id.is_none() && !authority.is_building_admin() {
        return (StatusCode::UNAUTHORIZED, "session required").into_response();
    }
    let Some(mime) = hub.profile_picture_type(&id) else {
        return (StatusCode::NOT_FOUND, "no such picture").into_response();
    };
    let etag = format!("\"{id}\"");
    let mut out = HeaderMap::new();
    out.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&mime)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    out.insert(
        "X-Content-Type-Options",
        HeaderValue::from_static("nosniff"),
    );
    out.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    out.insert(
        "Content-Security-Policy",
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    out.insert(
        "Cross-Origin-Resource-Policy",
        HeaderValue::from_static("same-origin"),
    );
    if let Ok(value) = HeaderValue::from_str(&etag) {
        out.insert(ETAG, value);
    }
    // The card still shows it: a client holding these bytes keeps them,
    // and the file is not read.
    let unchanged = headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|tag| tag.trim() == etag));
    if unchanged {
        return (StatusCode::NOT_MODIFIED, out).into_response();
    }
    let Some(picture) = hub.profile_picture(&id) else {
        return (StatusCode::NOT_FOUND, "no such picture").into_response();
    };
    (out, picture).into_response()
}
