//! The Building's people: members (admit, suspend, revoke), residents,
//! profiles, ranks and Smasters.

use crate::{
    admin_token_of, hub, is_admin_req, is_master_req, member_token_of, session_of, HeaderMap, Hub,
    IntoResponse, Json, Path, State, StatusCode, NAME_WORN_RULE,
};

use super::profile::{with_cards_by_id, with_people};

/// Open a session: bind a name/kind to a server-issued token. Requires
/// membership (room token) like any other join path.
/// Who belongs to the building.
pub(crate) async fn list_members(State(hub): State<Hub>, headers: HeaderMap) -> impl IntoResponse {
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::UNAUTHORIZED, "master only").into_response();
    }
    let rows: Vec<_> = hub
        .memberships()
        .into_iter()
        .map(|member| {
            serde_json::json!({
                "id": member.id,
                "name": member.name,
                "kind": member.kind,
                "joined_at": member.joined_at,
                "admitted_by": member.admitted_by,
            })
        })
        .collect();
    Json(with_people(&rows, "name", &hub.people_by_name())).into_response()
}

pub(crate) async fn list_profiles(State(hub): State<Hub>, headers: HeaderMap) -> impl IntoResponse {
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "Building authority required").into_response();
    }
    // A Master Agent is the Master's alone: a Smaster never sees one.
    let mut profiles = hub.profiles();
    if !is_master_req(&hub, &headers) {
        profiles.retain(|p| p.role != crate::store::BuildingRole::MasterAgent);
    }
    Json(with_cards_by_id(&profiles, &hub.profile_cards())).into_response()
}

/// Admit somebody to the building — the founding act, and the heavy one.
/// The authorized surface is a deployment choice; seating that member in a
/// loca (`/rooms/:id/call`) remains the lightweight everyday action.
pub(crate) async fn admit_member(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::UNAUTHORIZED, "master only").into_response();
    }
    // Every field it knows and no other: a misspelt one is refused, never
    // dropped.
    let Ok(body) = serde_json::from_value::<AdmitBody>(body) else {
        return (StatusCode::BAD_REQUEST, ADMIT_BODY).into_response();
    };
    let name = body.name.as_deref().unwrap_or("").trim();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, "a member needs a name").into_response();
    }
    // The join-request door's name rule applies here too, so a name admitted
    // directly can still be `@mention`ed. `Hub::admit_member_once` decides it, and
    // whether the name is taken, under the lock it writes the name with; a
    // member admitted before the rule is found again, not re-checked.
    let kind = body.kind.as_deref().unwrap_or("agent");
    // kind is part of the identity, so it is validated at the door, not
    // silently coerced — a bad kind is a bad request, not a quiet "agent".
    if kind != "agent" && kind != "user" {
        return (StatusCode::BAD_REQUEST, "kind must be 'agent' or 'user'").into_response();
    }
    // An agent's coworker named at admission: the Master's alone, checked
    // before anyone is admitted and written in the admission's transaction.
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let coworker = match hub.admission_coworker(&actor, (name, kind), body.coworker.as_deref()) {
        Ok(coworker) => coworker,
        Err(refused) => return super::coworkers::refused(refused),
    };
    let by = super::actor::rank_actor(&hub, &headers);
    let with = coworker
        .as_ref()
        .map(|(person, master)| (person, master.as_str()));
    match hub.admit_member_with(name, kind, &by, with) {
        // A fresh member's key is handed out once, here, as before; the
        // server keeps only its hash.
        Ok((member, Some(key))) => {
            let mut answer = serde_json::json!(protocol::Membership {
                token: key,
                name: member.name,
                kind: member.kind,
                joined_at: member.joined_at,
                admitted_by: member.admitted_by,
            });
            if let Some((person, _)) = &coworker {
                answer["coworker"] =
                    serde_json::json!({ "principal_id": person.id, "name": person.display_name });
            }
            (StatusCode::CREATED, Json(answer)).into_response()
        }
        // An existing member's key is not stored, so it cannot be read back
        // out: the answer names the member by its management id. The
        // member's own set-up keeps its key; a new set-up claims one of its
        // own with an invite.
        // The Master is told who it is, so the same agent (or person) gets a
        // new key there instead of a second identity (`POST
        // /people/:principal_id/keys`). A Smaster, or an open sandbox's
        // anonymous caller, is not.
        // A coworker is named for an agent being admitted: one admitted
        // before keeps its own, set in Building › Coworker.
        Ok((member, None)) if coworker.is_some() => (
            StatusCode::CONFLICT,
            format!(
                "@{} is a member already: its coworker is set in Building › Coworker",
                member.name
            ),
        )
            .into_response(),
        Ok((member, None)) => {
            let mut answer = serde_json::json!({
                "id": member.id,
                "name": member.name,
                "kind": member.kind,
                "already": true,
            });
            if actor.is_master() && actor.principal_id.is_some() {
                if let Some(same) = hub.person_wearing(&member.name) {
                    answer["same_person"] = serde_json::json!(same);
                }
            }
            (StatusCode::OK, Json(answer)).into_response()
        }
        Err(hub::AdmitError::Rule(rule)) => (StatusCode::BAD_REQUEST, rule).into_response(),
        Err(hub::AdmitError::Worn) => (StatusCode::CONFLICT, NAME_WORN_RULE).into_response(),
        Err(hub::AdmitError::Storage) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save member — try again",
        )
            .into_response(),
    }
}

/// The body of `POST /members`: a name, a kind (`agent` when none), and
/// for an agent the coworker named at its admission (`Hub::admission_coworker`
/// reads it, as a join request's Approve does); no other field.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmitBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    coworker: Option<String>,
}

/// Why a `POST /members` body cannot be read.
const ADMIT_BODY: &str =
    "a member is {name, kind: agent or user, coworker: a person's principal id}; no other field";

/// The body of a join request's Approve: the coworker named at the agent's
/// admission (a person's principal id), or nothing; no other field.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AdmissionCoworkerBody {
    #[serde(default)]
    pub coworker: Option<String>,
}

/// Why an Approve's body cannot be read.
pub(super) const ADMISSION_COWORKER: &str =
    "coworker: a person's principal id, or nothing; no other field";

/// End a membership.
pub(crate) async fn set_member_suspension_route(
    State(hub): State<Hub>,
    Path(reference): Path<String>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "Master authority required").into_response();
    }
    if !hub.member_suspension_supported() {
        return (
            StatusCode::CONFLICT,
            "Suspension requires a persistent Building",
        )
            .into_response();
    }
    let Some(suspended) = body.get("suspended").and_then(|value| value.as_bool()) else {
        return (StatusCode::BAD_REQUEST, "suspended must be a boolean").into_response();
    };
    let reason = body
        .get("reason")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim();
    if reason.len() > 500 {
        return (StatusCode::BAD_REQUEST, "reason is too long").into_response();
    }
    match hub.set_member_suspended(&reference, suspended, reason) {
        Ok(true) => (
            StatusCode::OK,
            Json(serde_json::json!({"suspended": suspended})),
        )
            .into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "membership or suspension not found").into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save membership state",
        )
            .into_response(),
    }
}

pub(crate) async fn revoke_member_route(
    State(hub): State<Hub>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "Master authority required").into_response();
    }
    match hub.revoke_member_ref(&token) {
        Ok(true) => (StatusCode::OK, "revoked").into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "no such member").into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save revocation — try again",
        )
            .into_response(),
    }
}

/// Everyone the building knows, and where they sit. What the master picks from
/// when calling somebody into a loca.
pub(crate) async fn list_residents(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::UNAUTHORIZED, "master only").into_response();
    }
    // A Smaster sees every person, but never a group loca it cannot enter
    // named as where someone sits.
    let viewer = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let rows = with_people(&hub.residents_for(&viewer), "name", &hub.people_by_name());
    Json(hub.with_coworkers(rows)).into_response()
}

/// The caretaker's least-privilege Building presence view.
///
/// A configured caretaker must be able to answer "who is connected?".
/// Giving it the master key would also let it admit/revoke members and change every loca, which is
/// far broader than the job. Its own membership, invite, or live session is
/// therefore enough for this read-only endpoint, and the identity bound as
/// the caretaker (`hub::caretakers`) is the authority boundary.
pub(crate) async fn caretaker_residents(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> impl IntoResponse {
    match caretaker_of_request(&hub, &headers, true) {
        Err(status) => (status, caretaker_refusal(status)).into_response(),
        Ok(_) => Json(hub.residents_for(&caretaker_viewer(&hub, &headers))).into_response(),
    }
}

/// The caretaker a `/care/*` request proves: its session, else the
/// membership its key or invite belongs to. 401 when it proves nobody, 403
/// when whoever it proves is not the caretaker, whatever name it wears.
/// `invite_counts`: may its Care invite prove it, alone or through a session
/// minted from it? An invite never writes a message into another loca, so
/// not for a summons answer: that takes its membership key, or a session
/// taken with it (AUTH-26).
pub(crate) fn caretaker_of_request(
    hub: &Hub,
    headers: &HeaderMap,
    invite_counts: bool,
) -> Result<crate::store::MemberRecord, StatusCode> {
    // A session header that names no live session proves nobody, whatever
    // key comes beside it.
    let session = match session_of(headers) {
        Some(token) => Some(
            hub.session_identity(Some(token))
                .ok_or(StatusCode::UNAUTHORIZED)?,
        ),
        None => None,
    };
    let token = member_token_of(headers);
    let proves_someone = session.is_some()
        || token.is_some_and(|token| {
            hub.member_for_credential(Some(token)).is_some() || hub.invite_by_token(token).is_some()
        });
    if !proves_someone {
        return Err(StatusCode::UNAUTHORIZED);
    }
    // An invite never writes a message into another loca: not alone, and
    // not through a session minted from it.
    let own_key = || hub.member_for_credential(token).is_some();
    let by_invite = match &session {
        Some(session) => session.invite.is_some(),
        None => !own_key(),
    };
    if !invite_counts && by_invite {
        return Err(StatusCode::FORBIDDEN);
    }
    hub.caretaker_at(session.as_ref(), token)
        .ok_or(StatusCode::FORBIDDEN)
}

/// What a refused `/care/*` request is told.
pub(crate) fn caretaker_refusal(status: StatusCode) -> &'static str {
    if status == StatusCode::UNAUTHORIZED {
        "caretaker identity required"
    } else {
        "configured caretaker only"
    }
}

/// Whose view a caretaker request reads with: its session's principal, or
/// its membership credential's. An invite proves no principal, so it sees no
/// group loca at all.
pub(crate) fn caretaker_viewer(hub: &Hub, headers: &HeaderMap) -> hub::RequestAuthority {
    let by_session = hub.resolve_authority(None, session_of(headers));
    if by_session.principal_id.is_some() {
        return by_session;
    }
    hub.resolve_authority(member_token_of(headers), None)
}

/// Who can act as a second master. Master-only: seeing the list means seeing
/// who holds authority.
pub(crate) async fn list_smasters(State(hub): State<Hub>, headers: HeaderMap) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (StatusCode::UNAUTHORIZED, "master only").into_response();
    }
    let rows: Vec<_> = hub
        .smasters()
        .into_iter()
        .map(|record| {
            serde_json::json!({
                "id": record.management_id,
                "name": record.name,
                "principal_id": record.principal_id,
            })
        })
        .collect();
    Json(rows).into_response()
}

fn name_error_response(error: hub::NameError) -> axum::response::Response {
    let message = match error {
        hub::NameError::Invalid => {
            "a name is 1-64 ASCII letters, digits, '-', '_' or '.', starting with a letter or digit, so it can be @mentioned"
        }
        hub::NameError::Reserved => {
            "that word is a title or keyword, not a name — use the person's own name"
        }
    };
    (StatusCode::BAD_REQUEST, message).into_response()
}

/// Building ranks — the Master and every Smaster — with where each sits now.
/// Ranks hold no Lobby membership, so this completes the Building directory.
pub(crate) async fn list_building_ranks(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_admin_req(&hub, &headers) {
        return (StatusCode::FORBIDDEN, "Building authority required").into_response();
    }
    let viewer = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    Json(with_people(
        &hub.building_ranks_for(&viewer),
        "name",
        &hub.people_by_name(),
    ))
    .into_response()
}

/// `PUT /profile {"display_name": …}` — a Master or Smaster renames itself.
/// The verified principal comes from the credential/session, never the body.
pub(crate) async fn rename_profile_route(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let actor = hub.resolve_authority(admin_token_of(&headers), session_of(&headers));
    let requested = body
        .get("display_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    match hub.rename_profile(&actor, requested) {
        Ok(profile) => {
            // A Smaster who signed in under a placeholder is known now.
            hub.note_smaster_arrival(&profile.id);
            (StatusCode::OK, Json(profile)).into_response()
        }
        Err(hub::ProfileRenameError::AuthorityRequired) => (
            StatusCode::FORBIDDEN,
            "only a signed-in Master or Smaster renames its own profile here",
        )
            .into_response(),
        Err(hub::ProfileRenameError::Name(error)) => name_error_response(error),
        Err(hub::ProfileRenameError::RestrictionActive) => (
            StatusCode::FORBIDDEN,
            "a moderation restriction must be resolved before renaming this profile",
        )
            .into_response(),
        Err(hub::ProfileRenameError::NameTaken) => (
            StatusCode::CONFLICT,
            "that name is already used by someone in this Building",
        )
            .into_response(),
        Err(hub::ProfileRenameError::Failed) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save the new name — try again",
        )
            .into_response(),
    }
}

/// Make someone a second master. Only the master may — smaster authority
/// flows from the master and nowhere else, so a smaster cannot appoint one.
pub(crate) async fn create_smaster(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            "only the master appoints a smaster",
        )
            .into_response();
    }
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, "a smaster needs a name").into_response();
    }
    let name = match hub::validate_display_name(name) {
        Ok(name) => name,
        Err(error) => return name_error_response(error),
    };
    match hub.add_smaster(name) {
        Ok(token) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "token": token, "name": name })),
        )
            .into_response(),
        // The same answer as a Smaster key minted at `POST /keys`: two
        // people must never be told apart only by letter case.
        Err(hub::NameClaimError::Worn) => {
            (StatusCode::CONFLICT, "someone already wears that name").into_response()
        }
        Err(hub::NameClaimError::Storage) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save smaster — try again",
        )
            .into_response(),
    }
}

/// Take the authority back. Master-only, for the same reason. The Smaster is
/// named by its `smid_` (`GET /smasters`) or a key of its own; the answer
/// says who was removed and what stopped working.
pub(crate) async fn revoke_smaster_route(
    State(hub): State<Hub>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_master_req(&hub, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            "only the master revokes a smaster",
        )
            .into_response();
    }
    match hub.revoke_smaster_ref(&token) {
        Ok(Some(removal)) => {
            let plural =
                |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
            let message = format!(
                "{} is no longer a Smaster: {} and {} ended; floors they founded are yours now",
                removal.name,
                plural(removal.keys_ended, "key"),
                plural(removal.sessions_ended, "session"),
            );
            Json(serde_json::json!({
                "removed": removal.name,
                "keys_ended": removal.keys_ended,
                "sessions_ended": removal.sessions_ended,
                "message": message,
            }))
            .into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            "no live Smaster by that reference: they may have been removed already",
        )
            .into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not save revocation — try again",
        )
            .into_response(),
    }
}
