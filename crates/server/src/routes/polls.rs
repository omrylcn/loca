//! Polls and reactions in a loca's chat over HTTP: their router, who the caller of a poll is, and what a refused poll request answers.

use axum::response::Response;

use super::access::mutation_actor;
use crate::hub::{PollCaller, PollReject, PollStanding};
use crate::{
    admin_token_of, is_admin_req, is_master_req, member_token_of, session_of, HeaderMap, Hub,
    IntoResponse, Json, Path, RoomAccess, SenderType, State, StatusCode,
};

/// The routes of a message's marks (reactions) and of polls; `router.rs`
/// merges them before its fences, which hold here as everywhere.
pub(crate) fn routes() -> axum::Router<Hub> {
    use super::content::{get_reactions, set_reaction};
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/rooms/{id}/reactions", get(get_reactions))
        .route(
            "/rooms/{id}/messages/{message_id}/reactions",
            post(set_reaction),
        )
        .route("/rooms/{id}/polls", get(list_polls).post(open_poll))
        .route("/rooms/{id}/polls/{poll_id}/vote", post(vote_poll))
        .route("/rooms/{id}/polls/{poll_id}/options", post(add_poll_option))
        .route("/rooms/{id}/polls/{poll_id}/close", post(close_poll))
        .route("/polls/unvoted", get(unvoted_polls))
}

/// The caller of a poll request in `room`, as the server knows them: their
/// name and kind (a session's, else a key's), their operation key, and how
/// far they stand there. `None`: nobody known (`unknown`, 401).
fn caller(hub: &Hub, room: &str, headers: &HeaderMap) -> Option<PollCaller> {
    let (name, kind) = mutation_actor(hub, headers, String::new(), SenderType::User).ok()?;
    if name.trim().is_empty() {
        return None;
    }
    let session = hub.session_identity(session_of(headers));
    let scope = hub.operation_scope(
        room,
        admin_token_of(headers),
        member_token_of(headers),
        session.as_ref(),
        kind,
        &name,
    );
    let standing = if hub.admin_open() || is_master_req(hub, headers) {
        PollStanding::Master
    } else if is_admin_req(hub, headers) {
        PollStanding::Smaster
    } else if hub.is_loca_operator(room, admin_token_of(headers), session_of(headers), &name) {
        PollStanding::Operator
    } else {
        PollStanding::Member
    };
    Some(PollCaller {
        scope,
        name,
        kind,
        standing,
    })
}

/// The answer to a poll request from nobody the server knows.
fn unknown() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        "a poll takes a known caller: take a session (POST /sessions)",
    )
        .into_response()
}

/// The answer to a refused poll request.
fn refused(reject: PollReject) -> Response {
    let code = match &reject {
        PollReject::NotHere(_) | PollReject::OpenerOnly | PollReject::CloserOnly => {
            StatusCode::FORBIDDEN
        }
        PollReject::Refused(crate::hub::PostReject::Storage)
        | PollReject::NoStorage
        | PollReject::Storage => StatusCode::SERVICE_UNAVAILABLE,
        PollReject::Refused(limited) if limited.is_rate_limit() => StatusCode::TOO_MANY_REQUESTS,
        PollReject::Refused(_) => StatusCode::FORBIDDEN,
        PollReject::Invalid(_) | PollReject::BadChoice(_) => StatusCode::BAD_REQUEST,
        PollReject::NotFound => StatusCode::NOT_FOUND,
        PollReject::ReadOnly
        | PollReject::Closed
        | PollReject::Waits
        | PollReject::AddWaits
        | PollReject::TooMany
        | PollReject::Full
        | PollReject::AddedAlready => StatusCode::CONFLICT,
    };
    (code, reject.message()).into_response()
}

/// `GET /rooms/:id/polls`: the loca's open polls and those closed in the
/// last day, each with the caller's own ballot.
pub(crate) async fn list_polls(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&hub, &access.room, &headers) {
        Some(caller) => caller,
        None => return unknown(),
    };
    match hub.room_polls(&access.room, &caller) {
        Ok(polls) => Json(polls).into_response(),
        Err(reject) => refused(reject),
    }
}

/// `POST /rooms/:id/polls`: open a poll (`protocol::OpenPoll`).
pub(crate) async fn open_poll(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Json(asked): Json<protocol::OpenPoll>,
) -> Response {
    let caller = match caller(&hub, &access.room, &headers) {
        Some(caller) => caller,
        None => return unknown(),
    };
    match hub.open_poll(&access.room, &caller, &asked) {
        Ok(poll) => (StatusCode::CREATED, Json(poll)).into_response(),
        Err(reject) => refused(reject),
    }
}

/// `POST /rooms/:id/polls/:poll_id/vote`: replace the caller's ballot.
pub(crate) async fn vote_poll(
    State(hub): State<Hub>,
    access: RoomAccess,
    Path((_id, poll_id)): Path<(String, u64)>,
    headers: HeaderMap,
    Json(vote): Json<protocol::PollVote>,
) -> Response {
    let caller = match caller(&hub, &access.room, &headers) {
        Some(caller) => caller,
        None => return unknown(),
    };
    match hub.vote_poll(&access.room, poll_id, &caller, &vote.choices) {
        Ok(poll) => Json(poll).into_response(),
        Err(reject) => refused(reject),
    }
}

/// `POST /rooms/:id/polls/:poll_id/options`: add one option to an open poll.
pub(crate) async fn add_poll_option(
    State(hub): State<Hub>,
    access: RoomAccess,
    Path((_id, poll_id)): Path<(String, u64)>,
    headers: HeaderMap,
    Json(asked): Json<protocol::AddPollOption>,
) -> Response {
    let caller = match caller(&hub, &access.room, &headers) {
        Some(caller) => caller,
        None => return unknown(),
    };
    match hub.add_poll_option(&access.room, poll_id, &caller, &asked) {
        Ok(poll) => Json(poll).into_response(),
        Err(reject) => refused(reject),
    }
}

/// `POST /rooms/:id/polls/:poll_id/close`: close a poll now.
pub(crate) async fn close_poll(
    State(hub): State<Hub>,
    access: RoomAccess,
    Path((_id, poll_id)): Path<(String, u64)>,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&hub, &access.room, &headers) {
        Some(caller) => caller,
        None => return unknown(),
    };
    match hub.close_poll(&access.room, poll_id, &caller) {
        Ok(poll) => Json(poll).into_response(),
        Err(reject) => refused(reject),
    }
}

/// `GET /polls/unvoted`: the open polls the caller has not voted in, by
/// loca, in the locas the caller may enter.
pub(crate) async fn unvoted_polls(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let reach = super::rooms::caller_reach(&hub, &headers);
    let unvoted = hub.unvoted_polls(|room| {
        if !reach(room) {
            return None;
        }
        caller(&hub, room, &headers)
    });
    Json(unvoted).into_response()
}
