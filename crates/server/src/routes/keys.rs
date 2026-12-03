//! One door for issuing codes, a person's new key from the Master, and the
//! Master's ledger of every code issued.
use crate::{
    admin_token_of, hub, is_master_req, pairing_ttl_ms, session_of, HashMap, HeaderMap, Hub,
    IntoResponse, Json, Path, State, StatusCode,
};

/// `GET /keys` — Master only: every code the Building has handed out, with
/// when it was issued, until when it can be used, whether it was used, and
/// what became of it. Never a secret, only a fingerprint.
pub(crate) async fn list_keys(State(hub): State<Hub>, headers: HeaderMap) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "only the Master sees the key ledger").into_response();
    }
    match hub.key_ledger() {
        Ok(ledger) => Json(ledger).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "the key ledger could not be read",
        )
            .into_response(),
    }
}

/// `POST /keys {"kind": "master" | "smaster" | "member" | "admission" | "master_agent", ...}`
/// — the one generator. A Smaster or member key with the person's `name`
/// is that person's; without one it is a free key (`person_key`); a Master
/// code may carry `ttl_hours` (session length); admission takes `count` and
/// `ttl_hours`. The secret is returned once, here, and recorded only as a
/// fingerprint.
pub(crate) async fn issue_key(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "only the Master issues codes").into_response();
    }
    let ttl_hours = body.get("ttl_hours").and_then(|v| v.as_u64());
    match body.get("kind").and_then(|v| v.as_str()) {
        Some("master") => {
            let mut query = HashMap::new();
            if let Some(hours) = ttl_hours {
                query.insert("ttl_hours".to_string(), hours.to_string());
            }
            let ttl_ms = match pairing_ttl_ms(&query) {
                Ok(ttl) => ttl,
                Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
            };
            match hub.rotate_admin_pairing_for(ttl_ms) {
                Some((code, use_by)) => (
                    StatusCode::CREATED,
                    Json(serde_json::json!({
                        "kind": "master",
                        "code": code,
                        "use_by": use_by,
                        "session_hours": ttl_ms / 3_600_000,
                        "note": "works once; an earlier unused Master code stops working",
                    })),
                )
                    .into_response(),
                None => (StatusCode::CONFLICT, "this Building has no Master key").into_response(),
            }
        }
        Some(kind @ ("smaster" | "member")) => person_key(&hub, &headers, kind, &body),
        Some("admission") => {
            let count = body.get("count").and_then(|v| v.as_u64()).unwrap_or(5);
            if count == 0 || count > 100 {
                return (StatusCode::BAD_REQUEST, "count must be between 1 and 100")
                    .into_response();
            }
            let ttl_ms = ttl_hours.unwrap_or(24).clamp(1, 24 * 30) * 3_600_000;
            let minter = hub
                .resolve_authority(admin_token_of(&headers), session_of(&headers))
                .principal_id;
            let (minted, total, available) =
                hub.mint_admission_stock(count as u32, ttl_ms, minter.as_deref());
            (
                StatusCode::CREATED,
                Json(serde_json::json!({
                    "kind": "admission",
                    "minted": minted,
                    "total": total,
                    "available": available,
                })),
            )
                .into_response()
        }
        Some("master_agent") => super::master_agent::issue_master_agent_key(&hub, &headers, &body),
        _ => (
            StatusCode::BAD_REQUEST,
            "kind: master, smaster, member, admission or master_agent",
        )
            .into_response(),
    }
}

/// A key for a person, Smaster or member. With a name it is that person's,
/// made now (a name someone wears answers 409 with who wears it). With no
/// name it is a free key: it makes nobody, and its holder signs in with
/// their e-mail, becoming a new person with this rank or asking to be
/// matched to the account that e-mail is on.
fn person_key(
    hub: &Hub,
    headers: &HeaderMap,
    kind: &str,
    body: &serde_json::Value,
) -> axum::response::Response {
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let actor = hub.resolve_authority(admin_token_of(headers), session_of(headers));
    if name.is_empty() {
        return match hub.mint_free_key(&actor, kind) {
            Ok((code, use_by)) => (
                StatusCode::CREATED,
                Json(serde_json::json!({
                    "kind": kind,
                    "free": true,
                    "code": code,
                    "use_by": use_by,
                    "note": "a free key: its holder signs in with their e-mail and becomes a new person, or asks to be matched to an existing one; unused for 7 days, it stops working",
                })),
            )
                .into_response(),
            Err(why) => (StatusCode::CONFLICT, why).into_response(),
        };
    }
    let name = match hub::validate_display_name(name) {
        Ok(name) => name,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                "use the person's own name (one word, not a title like smaster)",
            )
                .into_response()
        }
    };
    // Who wears the name is told to a Master who is someone; an open
    // sandbox's anonymous caller gets the plain refusal.
    let identified = actor.principal_id.is_some();
    let wearing = |name: &str| identified.then(|| hub.person_wearing(name)).flatten();
    if let Some(same) = wearing(name) {
        return name_worn(Some(same));
    }
    if kind == "member" {
        return match hub.admit_member_once(name, "user", "master") {
            Ok((member, Some(code))) => (
                StatusCode::CREATED,
                Json(serde_json::json!({
                    "kind": "member",
                    "name": member.name,
                    "code": code,
                    "note": "it works until revoked",
                })),
            )
                .into_response(),
            Ok((_, None)) | Err(hub::AdmitError::Worn) => name_worn(wearing(name)),
            Err(hub::AdmitError::Rule(rule)) => (StatusCode::BAD_REQUEST, rule).into_response(),
            Err(hub::AdmitError::Storage) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "could not save — try again",
            )
                .into_response(),
        };
    }
    match hub.add_smaster(name) {
        Ok(token) => (
            StatusCode::CREATED,
            Json(serde_json::json!({
                "kind": "smaster",
                "name": name,
                "code": token,
                "use_by": hub.now().saturating_add(Hub::SMASTER_USE_MS),
                "note": "unused for 7 days, it stops working; once used, it works until revoked",
            })),
        )
            .into_response(),
        Err(hub::NameClaimError::Worn) => name_worn(wearing(name)),
        Err(hub::NameClaimError::Storage) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save — try again",
        )
            .into_response(),
    }
}

/// 409 for a name someone already wears. When a person wears it (not only a
/// configured caretaker's name), the answer says who, so the Master can give
/// that person a new key instead of making a second identity. Only the
/// Master generates keys, so only the Master reads it.
fn name_worn(same: Option<hub::SamePerson>) -> axum::response::Response {
    match same {
        Some(same) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": format!(
                    "@{} is already someone in this Building: give them a new key, or choose another name",
                    same.name
                ),
                "same_person": same,
            })),
        )
            .into_response(),
        None => (StatusCode::CONFLICT, "someone already wears that name").into_response(),
    }
}

/// `DELETE /keys/:id` — Master only.
pub(crate) async fn revoke_key_route(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "only the Master revokes codes").into_response();
    }
    // Ending one person's key needs a Master who is someone: an open sandbox
    // (no root key) has none, and never ends a person's key on anyone's say.
    if id.starts_with("cr_")
        && hub
            .resolve_authority(admin_token_of(&headers), session_of(&headers))
            .principal_id
            .is_none()
    {
        return (StatusCode::FORBIDDEN, hub::NewKeyError::NoMaster.message()).into_response();
    }
    match hub.revoke_key(&id) {
        Ok(message) => Json(serde_json::json!({ "message": message })).into_response(),
        Err(hub::KeyRevokeError::NotFound) => {
            (StatusCode::NOT_FOUND, "no live code with that id").into_response()
        }
        Err(hub::KeyRevokeError::NotHere) => (
            StatusCode::CONFLICT,
            "members leave through the Building directory; admission rights expire on their own",
        )
            .into_response(),
        Err(hub::KeyRevokeError::Storage) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save — try again",
        )
            .into_response(),
    }
}

/// `PUT /smasters/:id {"name": "..."}` — the Master names a Smaster.
pub(crate) async fn rename_smaster_route(
    State(hub): State<Hub>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "only the Master renames a Smaster").into_response();
    }
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    match hub.rename_smaster_by_master(&id, name) {
        Ok(principal) => {
            Json(serde_json::json!({ "name": principal.display_name })).into_response()
        }
        Err(hub::ProfileRenameError::AuthorityRequired) => {
            (StatusCode::NOT_FOUND, "no such Smaster").into_response()
        }
        Err(hub::ProfileRenameError::Name(_)) => (
            StatusCode::BAD_REQUEST,
            "use the person's own name (one word, not a title like smaster)",
        )
            .into_response(),
        Err(hub::ProfileRenameError::NameTaken) => {
            (StatusCode::CONFLICT, "someone already wears that name").into_response()
        }
        Err(hub::ProfileRenameError::RestrictionActive) => (
            StatusCode::FORBIDDEN,
            "a moderation restriction must be resolved before renaming this profile",
        )
            .into_response(),
        Err(hub::ProfileRenameError::Failed) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save — try again",
        )
            .into_response(),
    }
}

/// `POST /people/:principal_id/keys {"revoke_others": true|false}` — the
/// Master gives a person (a member, an agent, a Smaster, a Master Agent) a new
/// key: the same principal, so their name, rank, floors, seats and
/// conversations stay. With `revoke_others` every other key of that person,
/// and every session taken with one, ends now. The key is answered once, here;
/// the person is told with a notification, and the ledger lists the key.
pub(crate) async fn give_new_key_route(
    State(hub): State<Hub>,
    Path(principal_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    if !actor.is_master() {
        return (
            StatusCode::FORBIDDEN,
            hub::NewKeyError::MasterOnly.message(),
        )
            .into_response();
    }
    let Some(end_others) = body.get("revoke_others").and_then(|v| v.as_bool()) else {
        return (
            StatusCode::BAD_REQUEST,
            "say whether their other keys end: {\"revoke_others\": true} or false",
        )
            .into_response();
    };
    match hub.give_new_key(&actor, &principal_id, end_others) {
        Ok(given) => {
            let name = given.person.display_name.clone();
            let ended = if end_others {
                format!(
                    "{} and {} ended, and {} replaced",
                    hub::counted(given.keys_ended, "key"),
                    hub::counted(given.sessions_ended, "session"),
                    hub::counted(given.invites_replaced, "seat invitation"),
                )
            } else {
                "their other keys still work".to_string()
            };
            (
                StatusCode::CREATED,
                Json(serde_json::json!({
                    "principal_id": given.person.id,
                    "name": name,
                    "kind": if given.person.kind == protocol::SenderType::Agent { "agent" } else { "human" },
                    "role": given.person.role,
                    "credential_id": given.credential.id,
                    "label": given.credential.label,
                    "secret": given.secret,
                    "keys_ended": given.keys_ended,
                    "sessions_ended": given.sessions_ended,
                    "invites_replaced": given.invites_replaced,
                    "told": true,
                    "message": format!(
                        "New key for {name}: {ended}. They were told in their notifications. Hand the key to them yourself; it is shown only now."
                    ),
                })),
            )
                .into_response()
        }
        Err(error) => {
            let status = match error {
                hub::NewKeyError::MasterOnly | hub::NewKeyError::NoMaster => StatusCode::FORBIDDEN,
                hub::NewKeyError::NoSuchPerson => StatusCode::NOT_FOUND,
                hub::NewKeyError::TheMaster | hub::NewKeyError::NotLive => StatusCode::CONFLICT,
                hub::NewKeyError::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
                hub::NewKeyError::NeedsDatabase | hub::NewKeyError::Storage => {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            };
            let mut response = (status, error.message()).into_response();
            if let hub::NewKeyError::RateLimited { retry_after_secs } = error {
                if let Ok(value) = retry_after_secs.to_string().parse() {
                    response.headers_mut().insert("retry-after", value);
                }
            }
            response
        }
    }
}
