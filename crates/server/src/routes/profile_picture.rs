//! The profile picture over HTTP: upload and clear one's own, the ranks' clear, and serving a picture a card shows.

use axum::body::Bytes;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::HeaderValue;

use super::profile::{request_principal, saved_card};
use super::rate_window::RateWindow;
use crate::hub::profile_card::picture::PictureError;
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

fn answer(error: PictureError) -> axum::response::Response {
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
        PictureError::Forbidden => (
            StatusCode::FORBIDDEN,
            "only the Master clears anyone's picture, a Smaster a member's or an agent's",
        ),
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
    if !hub.pictures_enabled() {
        return answer(PictureError::Unavailable);
    }
    if let Some(wait) = UPLOADS.wait(principal_id.clone()) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, wait.to_string())],
            format!("too many picture uploads; try again in {wait}s"),
        )
            .into_response();
    }
    match hub.set_profile_picture(&principal_id, &body) {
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
    match hub.clear_own_profile_picture(&principal_id) {
        Ok(card) => Json(saved_card(&card)).into_response(),
        Err(PictureError::NoProfile) => {
            (StatusCode::UNAUTHORIZED, "verified profile required").into_response()
        }
        Err(error) => answer(error),
    }
}

/// `DELETE /profiles/{principal}/picture` — the Master or a Smaster clears
/// someone's picture; the person is told. Nobody sets another's picture.
pub(crate) async fn clear_profile_picture_of(
    State(hub): State<Hub>,
    Path(principal): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    match hub.clear_profile_picture_of(&actor, &principal) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => answer(error),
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
