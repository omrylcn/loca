//! Routines over HTTP: the `/rooms/:id/routines` routes, which the extension fence refuses while a loca has Routines off.
//!
//! - `GET /rooms/:id/routines` — the loca's routines, whether the caller may
//!   change them, and the people they name. Whoever may enter.
//! - `POST /rooms/:id/routines` — declare one; `PATCH
//!   /rooms/:id/routines/:routine_id` — change, pause (`"paused": true`) or
//!   resume it; `DELETE` — delete it with its periods. Only the loca's
//!   Operator, the Master and Smasters: the check the loca's extensions use
//!   (`may_manage`). The Lead, who declares tasks, declares no routine.
//! - `POST /rooms/:id/routines/:routine_id/done` — mark a period done: its
//!   owner, or one of those; `…/undone` — take the current period's back.
use super::extensions::{journal_actor, may_manage};
use crate::{
    admin_token_of, hub, member_token_of, session_of, HeaderMap, Hub, IntoResponse, Json, Path,
    RoomAccess, State, StatusCode,
};
use protocol::{CreateRoutine, EditRoutine, FinishRoutine, Routine, UnfinishRoutine};

/// The Routines routes, merged whole into the public router before its fences.
pub(crate) fn routes() -> axum::Router<Hub> {
    use axum::routing::{get, patch, post};
    axum::Router::new()
        .route(
            "/rooms/{id}/routines",
            get(list_routines).post(create_routine),
        )
        .route(
            "/rooms/{id}/routines/{routine_id}",
            patch(edit_routine).delete(delete_routine),
        )
        .route(
            "/rooms/{id}/routines/{routine_id}/done",
            post(finish_routine),
        )
        .route(
            "/rooms/{id}/routines/{routine_id}/undone",
            post(unfinish_routine),
        )
}

fn refused(error: &hub::RoutineError) -> axum::response::Response {
    use hub::RoutineError as E;
    let status = match error {
        E::NotFound => StatusCode::NOT_FOUND,
        E::NotYours => StatusCode::FORBIDDEN,
        E::Invalid(_) | E::NotSeated(_) | E::NoSuchPeriod => StatusCode::BAD_REQUEST,
        E::NotWritable | E::Full | E::Paused | E::NotCurrent => StatusCode::CONFLICT,
        E::NoStorage | E::Storage => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, error.message()).into_response()
}

fn not_yours() -> axum::response::Response {
    (
        StatusCode::FORBIDDEN,
        "only this loca's operator, the Master or a Smaster declares or changes its routines",
    )
        .into_response()
}

/// Who asks, as far as routines (and leaderboards) care: their principal,
/// and whether they may change them, which is one check for both.
pub(super) struct Caller {
    pub(super) principal: Option<String>,
    pub(super) manages: bool,
}

impl Caller {
    pub(super) fn of(hub: &Hub, room: &str, headers: &HeaderMap) -> Self {
        let session = hub.session_identity(session_of(headers));
        Self {
            principal: hub.caller_principal(
                room,
                admin_token_of(headers),
                member_token_of(headers),
                session.as_ref(),
            ),
            manages: may_manage(hub, room, headers),
        }
    }

    /// `routine` with whether this caller may mark it done.
    fn sees(&self, mut routine: Routine) -> Routine {
        routine.can_finish =
            Some(self.manages || self.principal.as_deref() == Some(routine.owner.as_str()));
        routine
    }

    fn answer(
        &self,
        status: StatusCode,
        routine: Result<Routine, hub::RoutineError>,
    ) -> axum::response::Response {
        match routine {
            Ok(routine) => (status, Json(self.sees(routine))).into_response(),
            Err(error) => refused(&error),
        }
    }
}

/// `GET /rooms/:id/routines`.
pub(crate) async fn list_routines(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    let listed = hub.routines(&access.room).and_then(|routines| {
        let people = hub.routine_people(&access.room, &routines, caller.manages)?;
        Ok((routines, people))
    });
    match listed {
        Ok((routines, people)) => Json(serde_json::json!({
            "routines": routines.into_iter().map(|r| caller.sees(r)).collect::<Vec<_>>(),
            "can_manage": caller.manages,
            "people": people,
        }))
        .into_response(),
        Err(error) => refused(&error),
    }
}

/// `POST /rooms/:id/routines`.
pub(crate) async fn create_routine(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Json(asked): Json<CreateRoutine>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    if !caller.manages {
        return not_yours();
    }
    let (by, _) = journal_actor(&hub, &headers);
    let declared = hub.create_routine(&access.room, &by, caller.principal.clone(), asked);
    caller.answer(StatusCode::CREATED, declared)
}

/// `PATCH /rooms/:id/routines/:routine_id`. Authority first, so a caller who
/// may not change routines learns nothing of which ids exist.
pub(crate) async fn edit_routine(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, routine_id)): Path<(String, u64)>,
    Json(asked): Json<EditRoutine>,
) -> axum::response::Response {
    let caller = Caller::of(&hub, &access.room, &headers);
    if !caller.manages {
        return not_yours();
    }
    caller.answer(
        StatusCode::OK,
        hub.edit_routine(&access.room, routine_id, asked),
    )
}

/// `DELETE /rooms/:id/routines/:routine_id`.
pub(crate) async fn delete_routine(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, routine_id)): Path<(String, u64)>,
) -> axum::response::Response {
    if !may_manage(&hub, &access.room, &headers) {
        return not_yours();
    }
    match hub.delete_routine(&access.room, routine_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refused(&error),
    }
}

/// `POST /rooms/:id/routines/:routine_id/done`. The body may be empty.
pub(crate) async fn finish_routine(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, routine_id)): Path<(String, u64)>,
    asked: Option<Json<FinishRoutine>>,
) -> axum::response::Response {
    let (caller, principal) = match may_finish(&hub, &access.room, &headers) {
        Ok(who) => who,
        Err(error) => return refused(&error),
    };
    let (name, kind) = journal_actor(&hub, &headers);
    let finished = hub.finish_routine(
        &access.room,
        routine_id,
        &principal,
        (&name, kind),
        caller.manages,
        asked.map(|Json(asked)| asked).unwrap_or_default(),
    );
    caller.answer(StatusCode::OK, finished)
}

/// `POST /rooms/:id/routines/:routine_id/undone`. The body may be empty.
pub(crate) async fn unfinish_routine(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    Path((_id, routine_id)): Path<(String, u64)>,
    asked: Option<Json<UnfinishRoutine>>,
) -> axum::response::Response {
    let (caller, principal) = match may_finish(&hub, &access.room, &headers) {
        Ok(who) => who,
        Err(error) => return refused(&error),
    };
    let (name, kind) = journal_actor(&hub, &headers);
    let undone = hub.unfinish_routine(
        &access.room,
        routine_id,
        &principal,
        (&name, kind),
        caller.manages,
        asked.map(|Json(asked)| asked).unwrap_or_default(),
    );
    caller.answer(StatusCode::OK, undone)
}

/// Who asks to mark a period done or to take that back, and as which
/// principal it is written; whether they are the owner is the hub's to say.
fn may_finish(
    hub: &Hub,
    room: &str,
    headers: &HeaderMap,
) -> Result<(Caller, String), hub::RoutineError> {
    let caller = Caller::of(hub, room, headers);
    // The root key alone acts as the Master, who may have no principal.
    let principal = match &caller.principal {
        Some(principal) => principal.clone(),
        None if caller.manages => "master".to_string(),
        None => return Err(hub::RoutineError::NotYours),
    };
    Ok((caller, principal))
}
