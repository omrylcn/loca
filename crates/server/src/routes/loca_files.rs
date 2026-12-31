//! `GET /rooms/:id/attachments`: the files a loca's messages carry, for the
//! Files tab.
//!
//! The door is the history's: the same `RoomAccess` extractor and the same
//! route fences as `GET /rooms/:id/messages`, so whoever may read the loca's
//! messages may list their files and nobody else (the authority matrix calls
//! both as every caller against every loca, and compares what they return).
//! The bytes are still served by `GET /rooms/:id/attachments/:att_id`.
use crate::{
    store::FilesCursor, HashMap, Hub, IntoResponse, Json, Query, RoomAccess, State, StatusCode,
};

/// Rows per page when the caller does not say.
const DEFAULT_PAGE: usize = 50;
/// A stored file name is at most 255 bytes (`sanitize_filename`); a longer
/// filter could match nothing.
const MAX_FILTER_BYTES: usize = 255;

/// `?before=<message id>&limit=<1..200, default 50>&q=<part of a name>` →
/// `{"files": [{id, sha256, name, mime, size, message_id, sender,
/// sender_type, ts}], "next": "<message id>" | null, "max_bytes": n}`, newest
/// message first; `max_bytes` is the largest file this server takes.
/// With `q`, one request reads a bounded number of rows (store
/// `LOCA_FILES_SCAN_ROWS`): a short page with a `next` means "read on".
pub(crate) async fn list_loca_files(
    State(hub): State<Hub>,
    access: RoomAccess,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let before = match q.get("before").map(String::as_str) {
        None | Some("") => None,
        Some(text) => match FilesCursor::parse(text) {
            Some(cursor) => Some(cursor),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    "before is not a cursor this list gave",
                )
                    .into_response()
            }
        },
    };
    let name = q.get("q").cloned().unwrap_or_default();
    if name.len() > MAX_FILTER_BYTES {
        return (
            StatusCode::BAD_REQUEST,
            "q is longer than a file name can be (255 bytes)",
        )
            .into_response();
    }
    let limit = q
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_PAGE);
    // The read holds the store's one connection: off the async workers, as
    // the archive is (routes/loca_removal.rs).
    let room = access.room.clone();
    let most = hub.file_limit_bytes();
    let read =
        tokio::task::spawn_blocking(move || hub.loca_files(&room, before, &name, limit)).await;
    match read {
        Ok(Ok(page)) => Json(serde_json::json!({
            "files": page.files,
            "next": page.next.map(FilesCursor::to_wire),
            "max_bytes": most,
        }))
        .into_response(),
        Ok(Err(error)) => {
            tracing::error!(%error, room = access.room, "loca files read failed");
            unavailable()
        }
        Err(error) => {
            tracing::error!(%error, room = access.room, "loca files read did not finish");
            unavailable()
        }
    }
}

fn unavailable() -> axum::response::Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "could not read this loca's files — retry",
    )
        .into_response()
}
