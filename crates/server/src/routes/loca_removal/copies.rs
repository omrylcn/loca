//! The Master's routes for the copies the server keeps of deleted locas: the list, a download, a longer keep, an immediate delete.
//!
//! `GET /building/deleted-locas` answers `{"keep_days", "kept_on_disk", "copies": [...]}`;
//! `GET /building/deleted-locas/:copy/zip` the zip, read from disk as it is
//! sent; `POST …/:copy/keep` keeps it `keep_days` longer; `DELETE
//! …/:copy` removes it for good. The Master's alone: a Smaster, an Operator
//! or an agent gets 401, and a copy is only ever found by its row, never by
//! a path a client gives.

use axum::body::{Body, Bytes};
use axum::http::header;
use tokio::io::AsyncReadExt;

use crate::hub::{CopyError, Hub};
use crate::routes::access::is_master_req;
use crate::{HeaderMap, IntoResponse, Path, State, StatusCode};

fn refused() -> axum::response::Response {
    (StatusCode::UNAUTHORIZED, "the Master's alone").into_response()
}

fn refusal(error: CopyError) -> axum::response::Response {
    let status = match error {
        CopyError::NoSuchCopy => StatusCode::NOT_FOUND,
        CopyError::CopiesOff => StatusCode::CONFLICT,
        CopyError::FileGone => StatusCode::GONE,
        CopyError::FileStuck | CopyError::Storage => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, error.message()).into_response()
}

pub(crate) async fn deleted_locas_list(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    match hub.deleted_loca_copies() {
        Ok(list) => axum::Json(list).into_response(),
        Err(error) => refusal(error),
    }
}

/// Open a copy's file for reading, never through a link.
fn open_copy(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

pub(crate) async fn deleted_loca_zip(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    let (name, path) = match hub.deleted_loca_copy_file(&id) {
        Ok(found) => found,
        Err(error) => return refusal(error),
    };
    let file = match tokio::task::spawn_blocking(move || open_copy(&path)).await {
        Ok(Ok(file)) => file,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return refusal(CopyError::FileGone)
        }
        _ => return refusal(CopyError::Storage),
    };
    let length = file.metadata().map(|m| m.len()).ok();
    // Sent as it is read, 64 KiB at a time: a large copy is never held whole.
    let chunks =
        futures_util::stream::unfold(Some(tokio::fs::File::from_std(file)), |file| async move {
            let mut file = file?;
            let mut buffer = vec![0_u8; 64 * 1024];
            match file.read(&mut buffer).await {
                Ok(0) => None,
                Ok(n) => {
                    buffer.truncate(n);
                    Some((Ok(Bytes::from(buffer)), Some(file)))
                }
                Err(error) => Some((Err(error), None)),
            }
        });
    let mut response = (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/zip".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        Body::from_stream(chunks),
    )
        .into_response();
    if let Some(length) = length {
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, length.into());
    }
    response
}

pub(crate) async fn deleted_loca_keep(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    match hub.keep_deleted_loca_copy(&id) {
        Ok(copy) => axum::Json(copy).into_response(),
        Err(error) => refusal(error),
    }
}

pub(crate) async fn deleted_loca_drop(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    match tokio::task::spawn_blocking(move || hub.delete_deleted_loca_copy(&id)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(error)) => refusal(error),
        Err(_) => refusal(CopyError::Storage),
    }
}
