//! E-mail and free keys over HTTP: one's own e-mail in Profile, everyone's for the ranks in People, and the Master's answer to a free key.

use axum::response::Response;

use crate::{
    admin_token_of, hub, session_of, HeaderMap, Hub, IntoResponse, Json, Path, State, StatusCode,
};

fn refused(error: hub::EmailError) -> Response {
    let status = match error {
        hub::EmailError::NotAnAddress => StatusCode::BAD_REQUEST,
        hub::EmailError::Taken => StatusCode::CONFLICT,
        hub::EmailError::NotAPerson | hub::EmailError::NotAllowed => StatusCode::FORBIDDEN,
        hub::EmailError::NoSuchPerson => StatusCode::NOT_FOUND,
        hub::EmailError::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
        hub::EmailError::Storage => StatusCode::SERVICE_UNAVAILABLE,
    };
    let mut response = (status, error.message()).into_response();
    if let hub::EmailError::RateLimited { retry_after_secs } = error {
        if let Ok(value) = retry_after_secs.to_string().parse() {
            response.headers_mut().insert("retry-after", value);
        }
    }
    response
}

/// `GET /profile/email` — the caller's own address, `{"email": … | null}`.
/// A person signed in as themself only; an agent has none.
pub(crate) async fn own_email(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    if actor.principal_id.is_none() {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    }
    match hub.own_email(&actor) {
        Ok(email) => Json(serde_json::json!({ "email": email })).into_response(),
        Err(error) => refused(error),
    }
}

/// `PUT /profile/email {"email": "…"}` — set or change one's own address.
/// An address another account holds is refused (409); ten changes an hour.
pub(crate) async fn set_own_email(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    if actor.principal_id.is_none() {
        return (StatusCode::UNAUTHORIZED, "verified profile required").into_response();
    }
    let raw = body.get("email").and_then(|v| v.as_str()).unwrap_or("");
    match hub.set_own_email(&actor, raw) {
        Ok(email) => Json(serde_json::json!({ "email": email })).into_response(),
        Err(error) => refused(error),
    }
}

/// `GET /people/emails` — the Master and the Smasters: every live account's
/// address, `[{"principal_id", "email"}]`.
pub(crate) async fn people_emails(State(hub): State<Hub>, headers: HeaderMap) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    match hub.people_emails(&actor) {
        Ok(rows) => Json(
            rows.into_iter()
                .map(|(principal_id, email)| {
                    serde_json::json!({ "principal_id": principal_id, "email": email })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => refused(error),
    }
}

/// `PUT /people/:principal_id/email {"email": "…" | null}` — the Master sets,
/// changes or clears a person's address.
pub(crate) async fn set_person_email(
    State(hub): State<Hub>,
    Path(principal_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let raw = match body.get("email") {
        Some(serde_json::Value::String(raw)) => Some(raw.as_str()),
        Some(serde_json::Value::Null) => None,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                "say the address: {\"email\": \"…\"}, or null to clear it",
            )
                .into_response()
        }
    };
    match hub.set_person_email(&actor, &principal_id, raw) {
        Ok(email) => Json(serde_json::json!({ "email": email })).into_response(),
        // The Master may ask; it is the target that cannot have one.
        Err(hub::EmailError::NotAPerson) => {
            (StatusCode::CONFLICT, hub::EmailError::NotAPerson.message()).into_response()
        }
        Err(error) => refused(error),
    }
}

/// `POST /key-claims/:id/approve` — the Master binds a free key to the
/// account its holder's e-mail is on.
pub(crate) async fn approve_key_claim(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    decide(&hub, &id, &headers, true)
}

/// `POST /key-claims/:id/refuse` — the Master says the holder is not that
/// account's person; the key stays free.
pub(crate) async fn refuse_key_claim(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    decide(&hub, &id, &headers, false)
}

fn decide(hub: &Hub, id: &str, headers: &HeaderMap, approve: bool) -> Response {
    let actor = hub.resolve_authority(admin_token_of(headers), session_of(headers));
    match hub.decide_key_claim(&actor, id, approve) {
        Ok(message) => Json(serde_json::json!({ "message": message })).into_response(),
        Err(error) => {
            let status = match error {
                hub::KeyClaimError::MasterOnly => StatusCode::FORBIDDEN,
                hub::KeyClaimError::NoSuchRequest => StatusCode::NOT_FOUND,
                hub::KeyClaimError::Storage => StatusCode::SERVICE_UNAVAILABLE,
                // Approving twice is harmless: the second says what the first did.
                hub::KeyClaimError::Already("approved") if approve => StatusCode::OK,
                _ => StatusCode::CONFLICT,
            };
            (
                status,
                Json(serde_json::json!({ "message": error.message() })),
            )
                .into_response()
        }
    }
}
