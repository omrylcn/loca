//! Building › Coworker over HTTP: the tab's lists, the Master's bulk assign, a person's hand-back and ask for an agent with no coworker.

use std::collections::HashMap;

use axum::response::Response;

use crate::routes::coworker_rules::rules_refused;
use crate::{
    admin_token_of, hub, session_of, HeaderMap, Hub, IntoResponse, Json, Path, Query, State,
};

/// Building › Coworker's routes, merged whole into the public router before
/// its fences (`router.rs`); the route tests read them here (`MERGED_ROUTERS`).
pub(crate) fn routes() -> axum::Router<Hub> {
    use axum::routing::{get, post, put};
    axum::Router::new()
        .route("/coworker/agents", get(coworker_agents))
        .route("/coworker/assign", put(assign_coworkers))
        .route("/coworker/agents/{agent_id}/hand-back", post(hand_back))
        .route("/coworker/agents/{agent_id}/ask", post(ask_for_agent))
}

fn viewer(hub: &Hub, headers: &HeaderMap) -> hub::RequestAuthority {
    hub.resolve_authority(admin_token_of(headers), session_of(headers))
}

/// `GET /coworker/agents[?all=1]`: the signed-in person's agents, where
/// they sit, the requests that concern them, and the tab's other lists.
pub(crate) async fn coworker_agents(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let all = query.get("all").is_some_and(|v| v == "1" || v == "true");
    match hub.coworker_agents(&viewer(&hub, &headers), all) {
        Ok(view) => Json(view).into_response(),
        Err(error) => rules_refused(error),
    }
}

/// `PUT /coworker/assign {"agents": [id…], "principal_id"}`: the Master.
pub(crate) async fn assign_coworkers(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let actor = viewer(&hub, &headers);
    let agents: Option<Vec<String>> = body.get("agents").and_then(|v| v.as_array()).map(|list| {
        list.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    });
    let human = body.get("principal_id").and_then(|v| v.as_str());
    let answer = match (agents, human) {
        _ if !actor.is_master() => Err(hub::coworkers::CoworkerError::MasterOnly),
        (Some(agents), Some(human)) => hub.coworker_assign(&actor, &agents, human),
        _ => Err(hub::coworkers::CoworkerError::BadBody),
    };
    super::coworkers::answer(answer)
}

/// `POST /coworker/agents/{agent_id}/hand-back`: its coworker gives it back
/// to the Master.
pub(crate) async fn hand_back(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    super::coworkers::answer(hub.coworker_hand_back(&viewer(&hub, &headers), &agent))
}

/// `POST /coworker/agents/{agent_id}/ask`: a person asks to be the coworker
/// of an agent with none; `202`, waiting for the Master.
pub(crate) async fn ask_for_agent(
    State(hub): State<Hub>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    match hub.coworker_ask(&viewer(&hub, &headers), &agent) {
        Ok(view) => (crate::StatusCode::ACCEPTED, Json(view)).into_response(),
        Err(error) => super::coworkers::answer(Err(error)),
    }
}
