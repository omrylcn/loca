//! `GET/PUT /building/settings`: the Building settings view. The Master and
//! Smasters read it; only the Master changes its runtime settings, the
//! Building's display name and the coworker rules switch. See
//! `hub/building_settings.rs` and `hub/coworkers/rules.rs`.
use crate::{
    admin_token_of, hub, is_admin_req, session_of, HeaderMap, Hub, IntoResponse, Json, State,
    StatusCode,
};

/// `GET /building/settings` — the Master and Smasters.
pub(crate) async fn get_building_settings(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "Building authority required").into_response();
    }
    let viewer = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let public_server = std::env::var("PUBLIC_SERVER_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    Json(hub.building_settings(&viewer, public_server)).into_response()
}

/// `PUT /building/settings {"name": "…" | null, "coworker_rules": bool}` —
/// the Master names the Building (an empty string or null clears the name)
/// and turns the coworker rules on or off; either field alone, or both.
/// Nothing else is accepted: every other setting comes from the environment.
pub(crate) async fn put_building_settings(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    if !actor.is_master() {
        return master_only();
    }
    let Some(fields) = body.as_object() else {
        return (StatusCode::BAD_REQUEST, "expected a JSON object").into_response();
    };
    if let Some(key) = fields
        .keys()
        .find(|key| !matches!(key.as_str(), "name" | "coworker_rules"))
    {
        return (
            StatusCode::BAD_REQUEST,
            format!(
                "unknown field `{key}`: only name and coworker_rules are set here; the rest comes from the server's environment"
            ),
        )
            .into_response();
    }
    let rules = match fields.get("coworker_rules") {
        None => None,
        Some(serde_json::Value::Bool(on)) => Some(*on),
        Some(_) => {
            return (
                StatusCode::BAD_REQUEST,
                "coworker_rules must be true or false",
            )
                .into_response()
        }
    };
    let raw = match fields.get("name") {
        Some(serde_json::Value::String(name)) => Some(name.as_str()),
        Some(serde_json::Value::Null) => Some(""),
        Some(_) => {
            return (StatusCode::BAD_REQUEST, "name must be a string or null").into_response()
        }
        None if rules.is_none() => {
            return (
                StatusCode::BAD_REQUEST,
                "name or coworker_rules is required",
            )
                .into_response()
        }
        None => None,
    };
    // Both fields are checked before either is written, and written
    // together: a refusal changes nothing.
    match hub.apply_building_settings(&actor, raw, rules) {
        Ok(applied) => {
            let mut answer = serde_json::Map::new();
            if let Some(name) = applied.name {
                answer.insert("name".into(), name.into());
            }
            if let (Some(on), Some(changed)) = (rules, applied.rules_changed) {
                answer.insert("coworker_rules".into(), on.into());
                answer.insert("changed".into(), changed.into());
            }
            Json(serde_json::Value::Object(answer)).into_response()
        }
        Err(hub::SettingsRefusal::Name(error)) => name_refused(error),
        Err(hub::SettingsRefusal::Rules(error)) => rules_refused(error),
    }
}

fn master_only() -> axum::response::Response {
    (
        StatusCode::FORBIDDEN,
        "only the Master changes Building settings",
    )
        .into_response()
}

fn name_refused(error: hub::BuildingNameError) -> axum::response::Response {
    match error {
        hub::BuildingNameError::MasterOnly => master_only(),
        hub::BuildingNameError::Invalid(reason) => {
            (StatusCode::BAD_REQUEST, reason).into_response()
        }
        hub::BuildingNameError::MemoryOnly => (
            StatusCode::CONFLICT,
            "this Building runs without a database (DB_PATH), so its name cannot be kept",
        )
            .into_response(),
        hub::BuildingNameError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save the Building name — try again",
        )
            .into_response(),
    }
}

fn rules_refused(error: hub::CoworkerRulesError) -> axum::response::Response {
    match error {
        hub::CoworkerRulesError::MasterOnly => master_only(),
        hub::CoworkerRulesError::MemoryOnly => (
            StatusCode::CONFLICT,
            "this Building runs without a database (DB_PATH), so the coworker rules cannot be kept",
        )
            .into_response(),
        hub::CoworkerRulesError::Unavailable(why) => (StatusCode::CONFLICT, why).into_response(),
        hub::CoworkerRulesError::FloorConflicts(conflicts) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "Coworker rules need every agent on a floor to have its coworker on that floor: settle these first",
                "conflicts": conflicts,
            })),
        )
            .into_response(),
        hub::CoworkerRulesError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save the coworker rules switch — try again",
        )
            .into_response(),
    }
}
