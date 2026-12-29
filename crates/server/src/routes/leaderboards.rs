//! Leaderboards over HTTP: the `/rooms/:id/leaderboards` routes, which the extension fence refuses while a loca has it off.
//!
//! - `GET /rooms/:id/leaderboards` — the loca's boards with their tables,
//!   whether the caller may change them, and the people they name; `GET
//!   …/:board_id` — one board with every attempt. Whoever may enter.
//! - `POST /rooms/:id/leaderboards` — define one; `PATCH …/:board_id` —
//!   change its rules, close (`"open": false`) or reopen it; `DELETE` —
//!   delete it with its attempts. Only the loca's Operator, the Master and
//!   Smasters: the check a routine is managed by (`may_manage`). The Lead
//!   defines none.
//! - `POST …/:board_id/attempts` — submit an attempt: whoever the board's
//!   rules let take part, with no approval; `DELETE
//!   …/:board_id/attempts/:attempt_id` — withdraw one: its submitter, or one
//!   who may change the board.
use super::extensions::{journal_actor, may_manage};
use super::routines::Caller;
use crate::{HeaderMap, Hub, IntoResponse, Json, Path, RoomAccess, State, StatusCode};
use protocol::{CreateLeaderboard, EditLeaderboard, Leaderboard, SubmitAttempt};

/// The Leaderboard routes, merged whole into the public router before its fences.
pub(crate) fn routes() -> axum::Router<Hub> {
    use axum::routing::{delete, get, post};
    axum::Router::new()
        .route(
            "/rooms/{id}/leaderboards",
            get(list_leaderboards).post(create_leaderboard),
        )
        .route(
            "/rooms/{id}/leaderboards/{board_id}",
            get(read_leaderboard)
                .patch(edit_leaderboard)
                .delete(delete_leaderboard),
        )
        .route(
            "/rooms/{id}/leaderboards/{board_id}/attempts",
            post(submit_attempt),
        )
        .route(
            "/rooms/{id}/leaderboards/{board_id}/attempts/{attempt_id}",
            delete(withdraw_attempt),
        )
}

/// A refusal from the hub, with its status and its sentence.
fn refused(status: u16, message: String) -> axum::response::Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, message).into_response()
}

fn not_yours() -> axum::response::Response {
    (
        StatusCode::FORBIDDEN,
        "only this loca's operator, the Master or a Smaster defines or changes its leaderboards",
    )
        .into_response()
}

/// `board` with what is `caller`'s own of it: who they are in it, and whether
/// its rules let them take part.
fn sees(hub: &Hub, caller: &Caller, mut board: Leaderboard) -> Leaderboard {
    let takes = caller.principal.as_deref().is_some_and(|principal| {
        hub.takes_part(&board.room, board.takers, &board.named, principal)
    });
    board.can_take = Some(board.open && takes);
    board.you = caller.principal.clone();
    board
}

macro_rules! answer {
    ($hub:expr, $caller:expr, $status:expr, $result:expr) => {
        match $result {
            Ok(board) => ($status, Json(sees(&$hub, &$caller, board))).into_response(),
            Err(error) => refused(error.status(), error.message()),
        }
    };
}

/// `GET /rooms/:id/leaderboards`.
pub(crate) async fn list_leaderboards(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    match hub.leaderboards(&access.room) {
        Ok(boards) => {
            let named = hub.leaderboard_people(&access.room, &boards, caller.manages);
            Json(serde_json::json!({
                "leaderboards": boards.into_iter().map(|b| sees(&hub, &caller, b)).collect::<Vec<_>>(),
                "can_manage": caller.manages,
                "you": caller.principal,
                "people": named,
            }))
            .into_response()
        }
        Err(error) => refused(error.status(), error.message()),
    }
}

/// `GET /rooms/:id/leaderboards/:board_id`.
pub(crate) async fn read_leaderboard(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, board_id)): Path<(String, u64)>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    answer!(
        hub,
        caller,
        StatusCode::OK,
        hub.leaderboard(&access.room, board_id)
    )
}

/// `POST /rooms/:id/leaderboards`.
pub(crate) async fn create_leaderboard(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Json(asked): Json<CreateLeaderboard>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    if !caller.manages {
        return not_yours();
    }
    let (by, _) = journal_actor(&hub, &headers);
    let defined = hub.create_leaderboard(&access.room, &by, caller.principal.clone(), asked);
    answer!(hub, caller, StatusCode::CREATED, defined)
}

/// `PATCH /rooms/:id/leaderboards/:board_id`. Authority first, so a caller
/// who may not change boards learns nothing of which ids exist.
pub(crate) async fn edit_leaderboard(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, board_id)): Path<(String, u64)>,
    Json(asked): Json<EditLeaderboard>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    if !caller.manages {
        return not_yours();
    }
    let edited = hub.edit_leaderboard(&access.room, board_id, asked);
    answer!(hub, caller, StatusCode::OK, edited)
}

/// `DELETE /rooms/:id/leaderboards/:board_id`.
pub(crate) async fn delete_leaderboard(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, board_id)): Path<(String, u64)>,
) -> axum::response::Response {
    if !may_manage(&hub, &access.room, &headers) {
        return not_yours();
    }
    match hub.delete_leaderboard(&access.room, board_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refused(error.status(), error.message()),
    }
}

/// `POST /rooms/:id/leaderboards/:board_id/attempts`. The submitter is the
/// principal the caller's credential proves, never one the body gives.
pub(crate) async fn submit_attempt(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, board_id)): Path<(String, u64)>,
    Json(asked): Json<SubmitAttempt>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    let Some(principal) = caller.principal.clone() else {
        return (
            StatusCode::FORBIDDEN,
            "an attempt is submitted from a seat of one's own, with a name the Building knows",
        )
            .into_response();
    };
    let submitted = hub.submit_attempt(&access.room, board_id, &principal, asked);
    answer!(hub, caller, StatusCode::CREATED, submitted)
}

/// `DELETE /rooms/:id/leaderboards/:board_id/attempts/:attempt_id`.
pub(crate) async fn withdraw_attempt(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, board_id, attempt_id)): Path<(String, u64, u64)>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    let withdrawn = hub.withdraw_attempt(
        &access.room,
        board_id,
        attempt_id,
        caller.principal.as_deref(),
        caller.manages,
    );
    answer!(hub, caller, StatusCode::OK, withdrawn)
}
