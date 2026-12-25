//! Groups over HTTP (PRINCIPLES "Groups"): a group's life and members, moving
//! a loca between groups, and the fence hiding a group loca. The routes list,
//! found, rename, archive and delete a group and add and remove its members;
//! the fence keeps a group loca invisible to everyone outside it.
use crate::{
    admin_token_of, hub, room_decision_of, session_of, HashMap, HeaderMap, Hub, IntoResponse, Json,
    Path, Query, State, StatusCode,
};
use hub::coworkers::rules::FloorAdd;

/// Who is on a group and who owns it, merged whole into the public router
/// before its fences (`router.rs`); the route tests read them here
/// (`MERGED_ROUTERS`).
pub(crate) fn person_routes() -> axum::Router<Hub> {
    use axum::routing::put;
    axum::Router::new()
        .route(
            "/groups/{id}/members/{principal_id}",
            put(add_group_member_route).delete(remove_group_member_route),
        )
        .route(
            "/groups/{id}/owners/{principal_id}",
            put(add_group_owner_route).delete(remove_group_owner_route),
        )
}

fn viewer(hub: &Hub, headers: &HeaderMap) -> hub::RequestAuthority {
    hub.resolve_authority(admin_token_of(headers), session_of(headers))
}

pub(crate) fn group_error(error: hub::GroupError) -> axum::response::Response {
    use hub::GroupError::*;
    let status = match error {
        NotFound | NoSuchPerson | NoSuchLoca => StatusCode::NOT_FOUND,
        NotOwner | RankRequired | SelfAdd | MasterNeverMember | OwnerStays | Excluded
        | MasterOnly => StatusCode::FORBIDDEN,
        InvalidName => StatusCode::BAD_REQUEST,
        // The caller may name owners; the person named cannot be one.
        NotSmaster => StatusCode::UNPROCESSABLE_ENTITY,
        Archived | OpenLocas | CarryOverCapacity | CoworkerNotOnFloor => StatusCode::CONFLICT,
        Storage => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, error.message()).into_response()
}

fn answer(result: Result<hub::GroupView, hub::GroupError>) -> axum::response::Response {
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => group_error(error),
    }
}

/// `GET /groups` — the groups the caller may see: the Master every group, a
/// Smaster the ones it owns or belongs to, a member its own.
pub(crate) async fn list_groups(State(hub): State<Hub>, headers: HeaderMap) -> impl IntoResponse {
    Json(hub.groups_for(&viewer(&hub, &headers)))
}

/// `POST /groups {"name": …}` — the Master or a Smaster founds a group.
pub(crate) async fn create_group_route(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    match hub.create_group(name, &viewer(&hub, &headers)) {
        Ok(view) => (StatusCode::CREATED, Json(view)).into_response(),
        Err(error) => group_error(error),
    }
}

/// `GET /groups/:id`
pub(crate) async fn get_group(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    answer(hub.group_view(&id, &viewer(&hub, &headers)))
}

/// `PATCH /groups/:id {"name"?: …, "archived"?: bool}` — an owner or the Master.
pub(crate) async fn update_group_route(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let who = viewer(&hub, &headers);
    let name = body.get("name").and_then(|v| v.as_str());
    let archived = body.get("archived").and_then(|v| v.as_bool());
    if name.is_none() && archived.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            "nothing to change: name or archived",
        )
            .into_response();
    }
    if let Some(name) = name {
        if let Err(error) = hub.rename_group(&id, name, &who) {
            return group_error(error);
        }
    }
    if let Some(archived) = archived {
        if let Err(error) = hub.set_group_archived(&id, archived, &who) {
            return group_error(error);
        }
    }
    answer(hub.group_view(&id, &who))
}

/// `DELETE /groups/:id` — only when none of its locas is open.
pub(crate) async fn delete_group_route(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    match hub.delete_group(&id, &viewer(&hub, &headers)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => group_error(error),
    }
}

/// `GET /groups/:id/log` — every change, by whom and when (owners, Master).
pub(crate) async fn group_log_route(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    match hub.group_log(&id, &viewer(&hub, &headers)) {
        Ok(log) => Json(log).into_response(),
        Err(error) => group_error(error),
    }
}

/// `PUT /groups/:id/members/:principal_id` — an owner or the Master adds
/// a person. Nobody adds themselves. While the coworker rules are on, an
/// agent whose coworker is not on the floor waits for its coworker (`202`),
/// once the add's own refusals have passed (`Hub::add_group_member`); its
/// approver is told of the locas to choose an agent came into.
async fn add_group_member_route(
    State(hub): State<Hub>,
    Path((id, principal)): Path<(String, String)>,
    headers: HeaderMap,
) -> axum::response::Response {
    match hub.add_floor_member(&id, &principal, &viewer(&hub, &headers)) {
        Ok(FloorAdd::Added(view)) => Json(view).into_response(),
        Ok(FloorAdd::Pending(request)) => super::pending(&hub, request),
        Err(error) => group_error(error),
    }
}

/// `DELETE /groups/:id/members/:principal_id` — access to the group's locas
/// ends at once.
async fn remove_group_member_route(
    State(hub): State<Hub>,
    Path((id, principal)): Path<(String, String)>,
    headers: HeaderMap,
) -> impl IntoResponse {
    answer(hub.remove_group_member(&id, &principal, &viewer(&hub, &headers)))
}

/// `PUT /groups/:id/owners/:principal_id` — an owner or the Master makes a
/// Smaster an owner (adding it to the group first when it is not on it).
async fn add_group_owner_route(
    State(hub): State<Hub>,
    Path((id, principal)): Path<(String, String)>,
    headers: HeaderMap,
) -> impl IntoResponse {
    answer(hub.add_group_owner(&id, &principal, &viewer(&hub, &headers)))
}

/// `DELETE /groups/:id/owners/:principal_id` — an owner or the Master ends
/// an ownership (one's own included); the person stays a member.
async fn remove_group_owner_route(
    State(hub): State<Hub>,
    Path((id, principal)): Path<(String, String)>,
    headers: HeaderMap,
) -> impl IntoResponse {
    answer(hub.remove_group_owner(&id, &principal, &viewer(&hub, &headers)))
}

/// `PUT /rooms/:id/group {"group": "<id>" | null}` — the Master moves a loca
/// between the default group and a group, or between groups. Onto a floor,
/// the approvers of the agents it lets in are told (`outbox/entered.rs`).
pub(crate) async fn set_loca_group_route(
    State(hub): State<Hub>,
    Path(room): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let group = match body.get("group") {
        Some(serde_json::Value::String(id)) if !id.is_empty() => Some(id.as_str()),
        Some(serde_json::Value::Null) | Some(serde_json::Value::String(_)) => None,
        _ => return (StatusCode::BAD_REQUEST, "group: an id, or null for default").into_response(),
    };
    match hub.move_loca_to_floor(&room, group, &viewer(&hub, &headers)) {
        Ok(group) => Json(serde_json::json!({ "room": room, "group": group })).into_response(),
        Err(error) => group_error(error),
    }
}

/// `GET /rooms/:id/group/preview?group=<id>` (no `group` = default) — what
/// a move would do: who loses access, who keeps it, who is carried over by
/// invite, and which titles end. Master only; nothing changes.
pub(crate) async fn preview_loca_group_route(
    State(hub): State<Hub>,
    Path(room): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let group = query
        .get("group")
        .map(String::as_str)
        .filter(|g| !g.is_empty());
    match hub.loca_group_move_preview(&room, group, &viewer(&hub, &headers)) {
        Ok(preview) => Json(preview).into_response(),
        Err(error) => group_error(error),
    }
}

/// The group fence. Every `/rooms/:id/...` request for a group loca passes
/// here first, whatever the handler's own gate: anyone the door would not
/// admit — a Smaster outside the group included — gets exactly the answer a
/// loca that does not exist gets. Handlers gated only by rank (mode,
/// settings, moderation, invites, calls) therefore never act on it for them.
/// In a closed Building the membership gate has already refused such a
/// caller where it decides whether the loca exists (`rest_sees_nothing`),
/// so the refusal costs what a missing loca's costs; this fence stays as
/// defence in depth, and refuses first only in the loopback sandbox.
pub(crate) async fn group_fence(
    State(hub): State<Hub>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if !req.uri().path().starts_with("/rooms/") {
        return next.run(req).await;
    }
    // The loca id as the router decoded it: a name with a space or any
    // escaped character must be fenced under the same id the handler sees.
    let (req, room) = match super::access::decoded_room_request(&hub, req).await {
        Ok(parts) => parts,
        Err(error) => return *error,
    };
    let Some(room) = room else {
        return next.run(req).await;
    };
    if hub.loca_kind(&room) == hub::LocaKind::Group
        && !room_decision_of(&hub, &room, req.headers()).is_allowed()
    {
        return super::access::no_such_loca();
    }
    next.run(req).await
}
