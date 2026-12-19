//! The Master's routes for the Building's backups: the list with its settings, a change of them, Back up, Delete.
//!
//! `GET /building/backups` answers `hub::Backups`; `PUT` changes `on`,
//! `minute` and `keep`; `POST` begins a backup and answers 202 at once;
//! `DELETE /building/backups/:backup` removes one for good. The Master's
//! alone, with `GET /building/space`, what the Building takes on the disk: a Smaster, an Operator, an agent, a Master Agent or a stranger
//! gets 401. A backup is found by its row, never by a path a client gives,
//! and no route gives out what is in one: it holds every direct message,
//! and the Master has no path to those (PRINCIPLES "Birebir").

use axum::extract::rejection::JsonRejection;

use super::access::{admin_token_of, is_master_req, session_of};
use super::loca_removal::copies::refused;
use crate::hub::{BackupChange, BackupError, Hub};
use crate::{HeaderMap, IntoResponse, Json, Path, State, StatusCode};

fn refusal(error: BackupError) -> axum::response::Response {
    let status = match error {
        BackupError::NothingToBackUp | BackupError::AlreadyRunning => StatusCode::CONFLICT,
        BackupError::NoSuchBackup => StatusCode::NOT_FOUND,
        BackupError::Minute | BackupError::Keep => StatusCode::BAD_REQUEST,
        BackupError::FileStuck | BackupError::Storage => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, error.message()).into_response()
}

/// Do `work` off the async threads and answer with the backups as they are
/// after it.
async fn then_list(
    hub: Hub,
    status: StatusCode,
    work: impl FnOnce(&Hub) -> Result<(), BackupError> + Send + 'static,
) -> axum::response::Response {
    let done = tokio::task::spawn_blocking(move || {
        work(&hub)?;
        hub.backups()
    });
    match done.await {
        Ok(Ok(backups)) => (status, Json(backups)).into_response(),
        Ok(Err(error)) => refusal(error),
        Err(_) => refusal(BackupError::Storage),
    }
}

pub(crate) async fn backups_list(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    then_list(hub, StatusCode::OK, |_| Ok(())).await
}

pub(crate) async fn building_space(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    match tokio::task::spawn_blocking(move || hub.space()).await {
        Ok(space) => Json(space).into_response(),
        Err(_) => refusal(BackupError::Storage),
    }
}

pub(crate) async fn backups_change(
    State(hub): State<Hub>,
    headers: HeaderMap,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> axum::response::Response {
    // Who asks is judged before what is asked.
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    let Json(body) = match body {
        Ok(body) => body,
        Err(unread) => return unread.into_response(),
    };
    let change: BackupChange = match serde_json::from_value(body) {
        Ok(change) => change,
        Err(error) => {
            let why = format!("on, minute and keep are set here: {error}");
            return (StatusCode::BAD_REQUEST, why).into_response();
        }
    };
    let by = hub
        .resolve_authority(admin_token_of(&headers), session_of(&headers))
        .principal_id;
    then_list(hub, StatusCode::OK, move |hub| {
        hub.change_backups(change, by.as_deref())
    })
    .await
}

pub(crate) async fn backup_now(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    let by = hub
        .resolve_authority(admin_token_of(&headers), session_of(&headers))
        .display_name
        .unwrap_or_else(|| "The Master".into());
    then_list(hub, StatusCode::ACCEPTED, move |hub| hub.back_up_now(&by)).await
}

pub(crate) async fn backup_drop(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    if !is_master_req(&hub, &headers) {
        return refused();
    }
    then_list(hub, StatusCode::OK, move |hub| hub.delete_backup(&id)).await
}
