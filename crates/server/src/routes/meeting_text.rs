//! A Meeting's transcript over HTTP: one meeting's text, an agent's pull of what was said while it sat in, and a speaker striking a line.
//!
//! One route, `/rooms/:id/transcript`:
//! - `GET ?meeting=<started_at>&after=&limit=`: one meeting's lines after
//!   the cursor `after` (a line id), at most about 6 KB of text a page
//!   (`more`), with whether it ended and until when it is kept.
//! - `GET ?after=[&seated=me]`: the loca's lines after the cursor across its
//!   meetings; with `seated=me`, only what was said (`said`, `gap`) while
//!   the caller sat in a meeting as an agent (the kit's pull at each wake).
//! - `DELETE ?line=<id>`: the speaker strikes their own `said` line within a
//!   day (2b).
//!
//! Every reader is someone the loca's door lets in (`RoomAccess`), people
//! and agents alike, turned away as from the loca's messages otherwise (a
//! hidden loca looks like none, SEC-3). The `transcript` extension owns the
//! route (`meetings`): while it is off it is refused and the lines stay
//! (DATA-8).
use axum::response::Response;
use protocol::audio::transcript::{TRANSCRIPT_KEEP_MS, TRANSCRIPT_READ_LINES};
use serde::Deserialize;

use crate::store::messages::meeting_text::{LinePage, Strike};
use crate::{
    admin_token_of, member_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Query,
    RoomAccess, State, StatusCode,
};

#[derive(Deserialize)]
pub(crate) struct TextQuery {
    #[serde(default)]
    after: u64,
    #[serde(default)]
    limit: Option<usize>,
    /// One meeting, by its `started_at`.
    #[serde(default)]
    meeting: Option<u64>,
    /// `me`: only what was said while the caller sat in the meeting.
    #[serde(default)]
    seated: Option<String>,
    /// The line a `DELETE` strikes.
    #[serde(default)]
    line: Option<u64>,
}

/// The principal the server verified for this caller, in this loca.
pub(super) fn caller(hub: &Hub, room: &str, headers: &HeaderMap) -> Option<String> {
    let session = session_of(headers).and_then(|token| hub.session_identity(Some(token)));
    hub.caller_principal(
        room,
        admin_token_of(headers),
        member_token_of(headers),
        session.as_ref(),
    )
}

fn unavailable(error: rusqlite::Error) -> Response {
    tracing::error!(%error, "could not read a meeting transcript");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "the transcript cannot be read now",
    )
        .into_response()
}

/// `GET /rooms/:id/transcript`.
pub(crate) async fn read_text(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Query(query): Query<TextQuery>,
) -> Response {
    let room = access.room;
    let limit = query.limit.unwrap_or(TRANSCRIPT_READ_LINES);
    if let Some(started_at) = query.meeting {
        let page = match hub.transcript_of(&room, started_at, query.after, limit) {
            Ok(page) => page,
            Err(error) => return unavailable(error),
        };
        return Json(serde_json::json!({
            "room": room,
            "started_at": started_at,
            "ended": !hub.meeting_running_at(&room, started_at),
            "keep_until": started_at + TRANSCRIPT_KEEP_MS,
            "cursor": page.cursor(query.after),
            "more": page.more,
            "lines": page.lines,
        }))
        .into_response();
    }
    let read = match query.seated.as_deref() {
        Some("me") => match caller(&hub, &room, &headers) {
            Some(me) => hub.transcript_after(&room, query.after, Some(&me), limit),
            None => Ok(LinePage::default()),
        },
        Some(_) => return (StatusCode::BAD_REQUEST, "seated is me").into_response(),
        None => hub.transcript_after(&room, query.after, None, limit),
    };
    let page = match read {
        Ok(page) => page,
        Err(error) => return unavailable(error),
    };
    Json(serde_json::json!({
        "room": room,
        "cursor": page.cursor(query.after),
        "more": page.more,
        "lines": page.lines,
    }))
    .into_response()
}

/// `DELETE /rooms/:id/transcript?line=<id>`.
pub(crate) async fn strike(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Query(query): Query<TextQuery>,
) -> Response {
    let Some(line) = query.line else {
        return (StatusCode::BAD_REQUEST, "line names the line to strike").into_response();
    };
    let Some(me) = caller(&hub, &access.room, &headers) else {
        return (StatusCode::FORBIDDEN, "only its speaker strikes a line").into_response();
    };
    match hub.strike_transcript_line(&access.room, line, &me) {
        Ok(Strike::Struck(line)) => Json(serde_json::json!({ "line": line })).into_response(),
        Ok(Strike::Missing) => (StatusCode::NOT_FOUND, "no such line").into_response(),
        Ok(Strike::Refused) => (
            StatusCode::FORBIDDEN,
            "only its speaker strikes a line they said, within a day",
        )
            .into_response(),
        Err(error) => unavailable(error),
    }
}
