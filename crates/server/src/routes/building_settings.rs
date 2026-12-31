//! `GET/PUT /building/settings`: the Building settings view. The Master and
//! Smasters read it; only the Master changes its runtime settings, the
//! Building's display name, the seats of a new loca and the coworker rules
//! switch. See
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
    Json(hub.building_settings(&viewer, public_server())).into_response()
}

/// The Building's own public address (`PUBLIC_SERVER_URL`, trimmed), when the
/// operator set one. Not a secret: `/health` says it to anyone, so a client
/// that trusts this Building at one address can learn where it now lives.
pub(crate) fn public_server() -> Option<String> {
    std::env::var("PUBLIC_SERVER_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `PUT /building/settings {"name": "…" | null, "new_loca_seats": n | null,
/// "file_limit_mb": n | null, "coworker_rules": bool}` — the Master names the Building (an empty string
/// or null clears the name), sets how many seats a new loca opens with (null
/// goes back to `LOCA_CAPACITY`) and how large one file may be (null: back to
/// `ATTACHMENT_MAX_BYTES`), and turns the coworker rules on or off; any
/// of them alone, or together.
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
    let known = ["name", "new_loca_seats", "file_limit_mb", "coworker_rules"];
    if let Some(key) = fields.keys().find(|key| !known.contains(&key.as_str())) {
        return (
            StatusCode::BAD_REQUEST,
            format!(
                "unknown field `{key}`: only name, new_loca_seats, file_limit_mb and coworker_rules are set here; the rest comes from the server's environment"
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
    let (seats, file_mb) = match (
        number_field(fields, "new_loca_seats"),
        number_field(fields, "file_limit_mb"),
    ) {
        (Ok(seats), Ok(file_mb)) => (seats, file_mb),
        (Err(refused), _) | (_, Err(refused)) => {
            return (StatusCode::BAD_REQUEST, refused).into_response()
        }
    };
    let raw = match fields.get("name") {
        Some(serde_json::Value::String(name)) => Some(name.as_str()),
        Some(serde_json::Value::Null) => Some(""),
        Some(_) => {
            return (StatusCode::BAD_REQUEST, "name must be a string or null").into_response()
        }
        None if rules.is_none() && seats.is_none() && file_mb.is_none() => {
            return (
                StatusCode::BAD_REQUEST,
                "name, new_loca_seats, file_limit_mb or coworker_rules is required",
            )
                .into_response()
        }
        None => None,
    };
    // Every field is checked before any is written, and they are written
    // together: a refusal changes nothing.
    let change = hub::SettingsChange {
        name: raw,
        rules,
        seats,
        file_mb,
    };
    match hub.apply_building_settings(&actor, change) {
        Ok(applied) => {
            let mut answer = serde_json::Map::new();
            if let Some(name) = applied.name {
                answer.insert("name".into(), name.into());
            }
            if seats.is_some() {
                answer.insert("new_loca_seats".into(), hub.new_loca_seats().into());
            }
            if file_mb.is_some() {
                answer.insert("file_limit_mb".into(), hub.file_limit_mb().into());
            }
            if let (Some(on), Some(changed)) = (rules, applied.rules_changed) {
                answer.insert("coworker_rules".into(), on.into());
                answer.insert("changed".into(), changed.into());
            }
            Json(serde_json::Value::Object(answer)).into_response()
        }
        Err(hub::SettingsRefusal::Name(error)) => name_refused(error),
        Err(hub::SettingsRefusal::Rules(error)) => rules_refused(error),
        Err(hub::SettingsRefusal::Seats(error)) => number_refused(error, |least, most| {
            format!("a new loca has {least} to {most} seats on this server")
        }),
        Err(hub::SettingsRefusal::FileLimit(error)) => number_refused(error, |least, most| {
            format!("a file may be {least} to {most} MB on this server")
        }),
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

/// A whole number or null (back to the environment's); `None`: not asked.
fn number_field(
    fields: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Option<Option<u32>>, String> {
    match fields.get(key) {
        None => Ok(None),
        Some(serde_json::Value::Null) => Ok(Some(None)),
        Some(value) => match value.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(n) => Ok(Some(Some(n))),
            None => Err(format!("{key} must be a whole number")),
        },
    }
}

fn number_refused(
    error: hub::SettingNumberError,
    range: fn(usize, usize) -> String,
) -> axum::response::Response {
    match error {
        hub::SettingNumberError::MasterOnly => master_only(),
        hub::SettingNumberError::Range(least, most) => {
            (StatusCode::BAD_REQUEST, range(least, most)).into_response()
        }
        hub::SettingNumberError::MemoryOnly => (
            StatusCode::CONFLICT,
            "this Building runs without a database (DB_PATH), so the number cannot be kept",
        )
            .into_response(),
        hub::SettingNumberError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save the number — try again",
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
        hub::CoworkerRulesError::Storage => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save the coworker rules switch — try again",
        )
            .into_response(),
    }
}
