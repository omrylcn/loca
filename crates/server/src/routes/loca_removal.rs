//! The Master's delete of a closed loca, the archive taken before it, and the copies the server keeps.
//!
//! `GET /rooms/:id/archive` answers the loca's records as a zip;
//! `DELETE /rooms/:id/records` deletes them (the loca must be closed first),
//! after the server wrote its own copy unless `?copy=none`. The copies'
//! routes are in `copies.rs`. All are the Master's alone, as a seal is.

use super::access::{admin_token_of, is_master_req, session_of};
use crate::{hub, HeaderMap, Hub, IntoResponse, Path, Query, State, StatusCode};
use axum::http::header;
use hub::LocaRemovalError;

pub(crate) mod copies;

fn refusal(error: LocaRemovalError) -> axum::response::Response {
    let status = match error {
        LocaRemovalError::NotFound => StatusCode::NOT_FOUND,
        // The loca's state, not the caller's authority: the Master is the
        // only one who reaches these.
        LocaRemovalError::NotClosed
        | LocaRemovalError::Protected
        | LocaRemovalError::Changed
        | LocaRemovalError::AlreadyDeleted => StatusCode::CONFLICT,
        // Nothing was deleted; the message says why.
        LocaRemovalError::Storage | LocaRemovalError::CopyNotWritten(_) => {
            StatusCode::SERVICE_UNAVAILABLE
        }
    };
    (status, error.message()).into_response()
}

/// A file name for the archive that any system accepts.
fn archive_name(room: &str) -> String {
    let safe: String = room
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("loca-{safe}-archive.zip")
}

pub(crate) async fn loca_archive(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::UNAUTHORIZED, "the Master's alone").into_response();
    }
    let room = id.clone();
    let built = tokio::task::spawn_blocking(move || hub.loca_archive(&room)).await;
    match built {
        Ok(Ok(zip)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/zip".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", archive_name(&id)),
                ),
                (header::CACHE_CONTROL, "no-store".to_string()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            zip,
        )
            .into_response(),
        Ok(Err(error)) => refusal(error),
        Err(_) => refusal(LocaRemovalError::Storage),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct DeleteOptions {
    /// `none`: keep no copy on the server; anything else keeps one.
    copy: Option<String>,
}

/// `200 {"copy": {...} | null}`: the copy the server keeps, if it keeps one.
pub(crate) async fn delete_loca_records(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    Query(options): Query<DeleteOptions>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::UNAUTHORIZED, "the Master's alone").into_response();
    }
    let by = hub
        .resolve_authority(admin_token_of(&headers), session_of(&headers))
        .display_name
        .unwrap_or_else(|| "The Master".into());
    let keep = options.copy.as_deref() != Some("none");
    let deleted =
        tokio::task::spawn_blocking(move || hub.delete_loca(&id, keep.then_some(by.as_str())))
            .await;
    match deleted {
        Ok(Ok(copy)) => axum::Json(serde_json::json!({ "copy": copy })).into_response(),
        Ok(Err(error)) => refusal(error),
        Err(_) => refusal(LocaRemovalError::Storage),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_archive_name_is_plain() {
        assert_eq!(super::archive_name("şube 2/x"), "loca--ube-2-x-archive.zip");
        assert_eq!(super::archive_name("my-loca"), "loca-my-loca-archive.zip");
    }
}
