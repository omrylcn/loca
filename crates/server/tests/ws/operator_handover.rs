//! Handing a loca's Operator seat over in one server step, and who may:
//! the Master always; a Smaster when the seat is theirs or they appointed
//! it, never over the Master's appointment; an Operator without a rank
//! never (PRINCIPLES: an appointment comes from a rank). And what This Loca
//! reads about who opened the loca.
use super::*;

const ROOT: &str = "handover-master-key";

async fn call(
    base: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .header("x-admin-token", token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    let status = answer.status().as_u16();
    let text = answer.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn key_for(base: &str, path: &str, name: &str, kind: Option<&str>) -> String {
    let mut body = serde_json::json!({ "name": name });
    if let Some(kind) = kind {
        body["kind"] = kind.into();
    }
    let (status, minted) = call(base, "POST", path, ROOT, Some(body)).await;
    assert!(status < 300, "{name}: {status} {minted}");
    minted["token"].as_str().unwrap().to_string()
}

async fn seat(base: &str, room: &str, token: &str) -> Value {
    let (status, view) = call(
        base,
        "GET",
        &format!("/rooms/{room}/operators"),
        token,
        None,
    )
    .await;
    assert_eq!(status, 200, "{room}: {view}");
    view
}

/// Hand `room`'s seat from `from` to `to` as `token`: the status.
async fn hand_over(base: &str, token: &str, room: &str, from: &str, to: &str) -> u16 {
    call(
        base,
        "POST",
        &format!("/rooms/{room}/operators"),
        token,
        Some(serde_json::json!({ "principal_id": to, "replaces": from })),
    )
    .await
    .0
}

#[tokio::test]
async fn the_operator_seat_hand_over_authority_matrix() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            ("REQUIRE_INVITE", "1".into()),
            (
                "DB_PATH",
                dir.path().join("handover.db").to_str().unwrap().into(),
            ),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let ayse_key = key_for(&base, "/members", "ho-ayse", Some("user")).await;
    key_for(&base, "/members", "ho-deniz", Some("user")).await;
    key_for(&base, "/members", "ho-emre", Some("user")).await;
    key_for(&base, "/members", "ho-bot", Some("agent")).await;
    let one = key_for(&base, "/smasters", "ho-sm-one", None).await;
    let two = key_for(&base, "/smasters", "ho-sm-two", None).await;
    let (_, profiles) = call(&base, "GET", "/profiles", ROOT, None).await;
    let id = |name: &str| {
        profiles
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["display_name"] == name)
            .and_then(|p| p["id"].as_str())
            .unwrap_or_else(|| panic!("no profile {name}"))
            .to_string()
    };
    let (ayse, deniz, emre, bot, sm_one, sm_two) = (
        id("ho-ayse"),
        id("ho-deniz"),
        id("ho-emre"),
        id("ho-bot"),
        id("ho-sm-one"),
        id("ho-sm-two"),
    );

    // The Master opens one loca; the first Smaster opens another; the Master
    // appoints that Smaster to a third.
    create_test_room(port, ROOT, "ho-master").await;
    let (status, opened) = call(
        &base,
        "POST",
        "/rooms",
        &one,
        Some(serde_json::json!({ "name": "ho-smaster" })),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    create_test_room(port, ROOT, "ho-mastered").await;
    let (status, _) = call(
        &base,
        "POST",
        "/rooms/ho-mastered/operators",
        ROOT,
        Some(serde_json::json!({ "principal_id": sm_one })),
    )
    .await;
    assert_eq!(status, 201);
    // The people the seat may go to hold each loca's invitation.
    for room in ["ho-master", "ho-smaster", "ho-mastered"] {
        invite_all(&base, room, &["ho-ayse", "ho-deniz", "ho-emre", "ho-bot"]).await;
    }

    let master_view = seat(&base, "ho-master", ROOT).await;
    let master_id = master_view["appointed"]["principal_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(master_view["opened_by"]["principal_id"], master_id.as_str());
    assert!(master_view["opened_by"]["at"].is_u64());
    assert_eq!(master_view["can_hand_over"], true);
    let smaster_view = seat(&base, "ho-smaster", &one).await;
    assert_eq!(smaster_view["opened_by"]["display_name"], "ho-sm-one");
    assert_eq!(smaster_view["appointed"]["principal_id"], sm_one.as_str());
    assert_eq!(smaster_view["can_hand_over"], true);
    assert_eq!(
        seat(&base, "ho-mastered", &one).await["appointed"]["appointed_by_name"],
        master_view["appointed"]["display_name"]
    );

    // A Smaster neither holding nor having appointed the seat; a Smaster over
    // the Master's appointment, their own seat included: refused, unchanged.
    assert_eq!(
        seat(&base, "ho-smaster", &two).await["can_hand_over"],
        false
    );
    assert_eq!(
        hand_over(&base, &two, "ho-smaster", &sm_one, &ayse).await,
        403
    );
    assert_eq!(
        seat(&base, "ho-mastered", &one).await["can_hand_over"],
        false
    );
    assert_eq!(
        hand_over(&base, &one, "ho-mastered", &sm_one, &ayse).await,
        403
    );
    assert_eq!(seat(&base, "ho-master", &one).await["can_hand_over"], false);
    assert_eq!(
        hand_over(&base, &one, "ho-master", &master_id, &ayse).await,
        403
    );
    for (room, holder) in [
        ("ho-smaster", &sm_one),
        ("ho-mastered", &sm_one),
        ("ho-master", &master_id),
    ] {
        assert_eq!(
            seat(&base, room, ROOT).await["appointed"]["principal_id"],
            holder.as_str(),
            "{room}"
        );
    }

    // The Smaster hands over the seat that is theirs, then the one they appointed.
    assert_eq!(
        hand_over(&base, &one, "ho-smaster", &sm_one, &ayse).await,
        201
    );
    let view = seat(&base, "ho-smaster", &one).await;
    assert_eq!(view["appointed"]["principal_id"], ayse.as_str());
    assert_eq!(view["appointed"]["appointed_by_name"], "ho-sm-one");
    assert_eq!(
        view["opened_by"]["principal_id"],
        sm_one.as_str(),
        "the opener stays"
    );
    // The Operator it went to holds no rank, and cannot pass it on.
    assert_eq!(
        hand_over(&base, &ayse_key, "ho-smaster", &ayse, &deniz).await,
        403
    );
    assert_eq!(
        hand_over(&base, &one, "ho-smaster", &ayse, &deniz).await,
        201
    );
    // A hand-over from a holder who is no longer there changes nothing.
    assert_eq!(
        hand_over(&base, &one, "ho-smaster", &ayse, &emre).await,
        409
    );
    // Agents cannot be Operator.
    assert_eq!(
        hand_over(&base, ROOT, "ho-smaster", &deniz, &bot).await,
        400
    );
    // The Master always may.
    assert_eq!(
        hand_over(&base, ROOT, "ho-smaster", &deniz, &emre).await,
        201
    );
    assert_eq!(
        hand_over(&base, ROOT, "ho-mastered", &sm_one, &ayse).await,
        201
    );

    // Each hand-over was one step: one row ended, one began, one seat.
    let history = seat(&base, "ho-smaster", ROOT).await["history"]
        .as_array()
        .unwrap()
        .clone();
    let holders: Vec<&str> = history
        .iter()
        .map(|row| row["principal_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        holders,
        [
            sm_one.as_str(),
            ayse.as_str(),
            deniz.as_str(),
            emre.as_str()
        ]
    );
    assert_eq!(
        history
            .iter()
            .filter(|row| row["revoked_at"].is_null())
            .count(),
        1
    );

    // A vacant seat has nothing to hand over.
    let (status, _) = call(&base, "DELETE", "/rooms/ho-master/operators", ROOT, None).await;
    assert_eq!(status, 204);
    assert_eq!(seat(&base, "ho-master", ROOT).await["can_hand_over"], false);
    assert_eq!(
        hand_over(&base, ROOT, "ho-master", &master_id, &ayse).await,
        404
    );

    // Someone not at the table, and a floor that does not admit them: the
    // server refuses, whatever the page offered.
    create_test_room(port, ROOT, "ho-empty").await;
    let empty_holder = seat(&base, "ho-empty", ROOT).await["appointed"]["principal_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        hand_over(&base, ROOT, "ho-empty", &empty_holder, &ayse).await,
        409
    );
    let (status, floor) = call(
        &base,
        "POST",
        "/groups",
        ROOT,
        Some(serde_json::json!({ "name": "ho-floor" })),
    )
    .await;
    assert!(status < 300, "{status} {floor}");
    let (status, made) = call(
        &base,
        "POST",
        "/rooms",
        ROOT,
        Some(serde_json::json!({ "name": "ho-floor-loca", "group": floor["id"] })),
    )
    .await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(
        hand_over(&base, ROOT, "ho-floor-loca", &empty_holder, &emre).await,
        403
    );
    assert_eq!(
        seat(&base, "ho-floor-loca", ROOT).await["appointed"]["principal_id"],
        empty_holder.as_str()
    );

    // Revoking and handing over differ in one case: a Smaster holding another
    // Smaster's appointment may hand it over but not revoke it.
    create_test_room(port, ROOT, "ho-pair").await;
    invite_all(&base, "ho-pair", &["ho-ayse"]).await;
    assert_eq!(
        call(&base, "DELETE", "/rooms/ho-pair/operators", ROOT, None)
            .await
            .0,
        204
    );
    let (status, _) = call(
        &base,
        "POST",
        "/rooms/ho-pair/operators",
        &one,
        Some(serde_json::json!({ "principal_id": sm_two })),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(
        call(&base, "DELETE", "/rooms/ho-pair/operators", &two, None)
            .await
            .0,
        403
    );
    assert_eq!(seat(&base, "ho-pair", &two).await["can_hand_over"], true);
    assert_eq!(hand_over(&base, &two, "ho-pair", &sm_two, &ayse).await, 201);
    // Now it is the second Smaster's appointment: theirs to revoke, not the first's.
    assert_eq!(
        call(&base, "DELETE", "/rooms/ho-pair/operators", &one, None)
            .await
            .0,
        403
    );
    assert_eq!(
        call(&base, "DELETE", "/rooms/ho-pair/operators", &two, None)
            .await
            .0,
        204
    );
}

async fn invite_all(base: &str, room: &str, names: &[&str]) {
    for name in names {
        let (status, invite) = call(
            base,
            "POST",
            &format!("/rooms/{room}/invites"),
            ROOT,
            Some(serde_json::json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{room} {name}: {status} {invite}");
    }
}
