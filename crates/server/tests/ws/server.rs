//! Server shell, settings, persistence baseline, and boundary limits.

use super::*;

#[tokio::test]
async fn open_local_sandbox_explicit_creation_survives_restart_without_operator_identity() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory
        .path()
        .join("open-sandbox.sqlite")
        .to_string_lossy()
        .to_string();
    let client = reqwest::Client::new();
    {
        let (port, _guard) = spawn_server_env("", &[("DB_PATH", db.clone())]).await;
        let response = client
            .post(format!("http://127.0.0.1:{port}/rooms"))
            .json(&serde_json::json!({"name":"local-created"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
        let created: Value = response.json().await.unwrap();
        assert!(created["operator"].is_null());
    }
    let (port, _guard) = spawn_server_env("", &[("DB_PATH", db)]).await;
    let rooms: Vec<Value> = client
        .get(format!("http://127.0.0.1:{port}/rooms"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(rooms.iter().any(|row| row["room"] == "local-created"));
}

#[tokio::test]
async fn public_docs_serve_on_a_closed_building_but_protected_routes_stay_gated() {
    // Prod runs a CLOSED building (ROOM_TOKEN set) with REQUIRE_SESSIONS, so the
    // membership gate is live and an anonymous request is not a member. The
    // Getting Started guide links /docs/getting-started.md for the full setup
    // walkthrough; it must be publicly readable there (like /PRINCIPLES.md). It
    // once 401'd on prod because it was missing from the allow-list, and the
    // open-building shell test could not catch that. This runs prod-equivalent.
    let (port, _guard) = spawn_server_env(
        "MASTER",
        &[
            ("ROOM_TOKEN", "building".into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("LEGACY_WS_QUERY_AUTH", "0".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    // The public docs + principles serve without any credential.
    for path in ["/docs/getting-started.md", "/PRINCIPLES.md"] {
        let response = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::OK,
            "{path} must be publicly readable on a closed building"
        );
    }

    // The principles are served under their file names, in the right
    // language, and each one's link to the other language opens the other one
    // (the links are relative file names, as in the repository). The address
    // the English text had before it became PRINCIPLES.md still opens it.
    let principles = |path: &'static str| {
        let (client, base) = (client.clone(), base.clone());
        async move {
            let response = client.get(format!("{base}{path}")).send().await.unwrap();
            assert_eq!(
                response.status(),
                reqwest::StatusCode::OK,
                "{path} must be publicly readable on a closed building"
            );
            response.text().await.unwrap()
        }
    };
    let english = principles("/PRINCIPLES.md").await;
    let turkish = principles("/PRINCIPLES.tr.md").await;
    assert!(
        english.starts_with("# loca — Product Spirit"),
        "English at /PRINCIPLES.md"
    );
    assert!(
        turkish.starts_with("# loca — Proje Ruhu"),
        "Turkish at /PRINCIPLES.tr.md"
    );
    assert!(
        english.contains("](PRINCIPLES.tr.md)"),
        "the English text links to the Turkish one"
    );
    assert!(
        turkish.contains("](PRINCIPLES.md)"),
        "the Turkish text links to the English one"
    );
    assert_eq!(
        principles("/PRINCIPLES.en.md").await,
        english,
        "the old English address"
    );

    // A protected route is still gated for an anonymous caller — the allow-list
    // opened exactly one doc, not the membership wall.
    let protected = client
        .get(format!("{base}/rooms/iye/waits"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        protected.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "protected routes must still require membership"
    );
}

#[tokio::test]
async fn web_shell_has_security_headers_and_http_bodies_are_bounded() {
    let (port, _guard) = spawn_server().await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    let shell = client.get(&base).send().await.unwrap();
    assert_eq!(shell.status(), reqwest::StatusCode::OK);
    let headers = shell.headers();
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers
            .get("x-frame-options")
            .and_then(|value| value.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        headers
            .get("permissions-policy")
            .and_then(|value| value.to_str().ok()),
        Some("camera=(), microphone=(self), display-capture=(self), geolocation=()")
    );
    let csp = headers
        .get("content-security-policy")
        .and_then(|value| value.to_str().ok())
        .unwrap();
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(csp.contains("connect-src 'self'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(!csp.contains("script-src 'unsafe-inline'"));

    let shell_body = shell.text().await.unwrap();
    assert!(!shell_body.contains("<style>"));
    assert!(!shell_body.contains("<script>"));
    let assets = [
        ("favicon.svg", "image/svg+xml", "viewBox=\"0 0 64 64\""),
        ("styles.css", "text/css", ":root"),
        ("sidebar.css", "text/css", ".side > .rooms"),
        ("room.css", "text/css", ".tabs"),
        ("feed.css", "text/css", ".composer"),
        ("panels.css", "text/css", ".notes"),
        ("overlays.css", "text/css", ".mentionpop"),
        ("guide.css", "text/css", "concepts map: begin"),
        ("personal.css", "text/css", ":root[data-accent=\"blue\"]"),
        ("appearance.css", "text/css", ":root[data-theme=\"paper\"]"),
        ("themes.css", "text/css", ":root[data-theme=\"loca\"]"),
        ("profile.css", "text/css", ".profilepanel"),
        ("sounds.css", "text/css", ".soundswitch"),
        ("ranks.css", "text/css", ".rankconfirm"),
        ("caretaker.css", "text/css", ".caretakertag"),
        ("voice.css", "text/css", ".voicepanel"),
        ("voice.js", "text/javascript", "wireVoiceInput"),
        (
            "voicerecipients.js",
            "text/javascript",
            "wireVoiceRecipients",
        ),
        ("speech.js", "text/javascript", "wireSpeechOutput"),
        (
            "speech-text.js",
            "text/javascript",
            "function speechPlainText",
        ),
        ("speech.css", "text/css", ".speechpanel"),
        ("msgactions.js", "text/javascript", "function msgMoreHtml"),
        ("callsignals.js", "text/javascript", "const callSignals"),
        ("callwave.js", "text/javascript", "const callWave"),
        (
            "personactions.js",
            "text/javascript",
            "function personActions",
        ),
        ("voicemeter.js", "text/javascript", "wireVoiceMeter"),
        ("callpanel.js", "text/javascript", "const callPanel"),
        ("calltones.js", "text/javascript", "const callTones"),
        ("callscreen.js", "text/javascript", "const callScreen"),
        ("screenview.js", "text/javascript", "const screenView"),
        ("screenview.css", "text/css", ".screenstage"),
        ("personkeys.js", "text/javascript", "function openNewKey"),
        (
            "personemail.js",
            "text/javascript",
            "function profileEmailHtml",
        ),
        ("doorkey.js", "text/javascript", "function doorSignIn"),
        ("personref.js", "text/javascript", "function personRefAttrs"),
        ("personref.css", "text/css", "[data-person-ref]"),
        ("floors.css", "text/css", "--floor-6"),
        ("boardlist.css", "text/css", ".boardviewswitch"),
        ("roster.css", "text/css", ".seatmenu"),
        ("addressing.css", "text/css", ".addressline"),
        ("threads.css", "text/css", ".threadpanel"),
        ("chatsurface.css", "text/css", ".row > .face"),
        ("page-chrome.css", "text/css", ".side"),
        ("page-entry.css", "text/css", "#connBox"),
        ("page-people.css", "text/css", "#peoplePanel"),
        (
            "buildingsettings.css",
            "text/css",
            "#buildingSettings .strow",
        ),
        ("page-manage.css", "text/css", "#adminbar"),
        ("page-content.css", "text/css", "#notesPanel"),
        ("page-home.css", "text/css", "#homePanel"),
        ("calldialog.css", "text/css", ".calldialog"),
        ("avatar.js", "text/javascript", "function avatarHtml("),
        ("theme.js", "text/javascript", "function applyAppearance("),
        ("state.js", "text/javascript", "const state ="),
        ("session.js", "text/javascript", "function takeSession("),
        ("socket.js", "text/javascript", "function openWs()"),
        ("people.js", "text/javascript", "function renderMembers()"),
        ("chat.js", "text/javascript", "function renderMarkdown("),
        ("admin.js", "text/javascript", "function renderSettings()"),
        ("focus.js", "text/javascript", "function renderTasks()"),
        ("board.js", "text/javascript", "function isLocaLead()"),
        (
            "boardlist.js",
            "text/javascript",
            "function renderBoardViews(",
        ),
        (
            "taskview.js",
            "text/javascript",
            "async function openTaskView(",
        ),
        (
            "continuity.js",
            "text/javascript",
            "function refreshContinuityTab()",
        ),
        (
            "locadelete.js",
            "text/javascript",
            "function openLocaDelete(",
        ),
        ("notes.js", "text/javascript", "function renderNotes("),
        ("memory.js", "text/javascript", "function renderMemory("),
        ("api.js", "text/javascript", "async function send()"),
        ("app.js", "text/javascript", "refreshRooms();"),
        (
            "joinrequest.js",
            "text/javascript",
            "async function startJoinRequest",
        ),
        (
            "getstarted.js",
            "text/javascript",
            "window.openGettingStarted",
        ),
        ("tooltip.js", "text/javascript", "window.refreshTip"),
        (
            "clipboard.js",
            "text/javascript",
            "async function copyText(",
        ),
        ("dm.js", "text/javascript", "function openDm("),
        (
            "keys.js",
            "text/javascript",
            "async function fetchKeyLedger(",
        ),
        (
            "extensions.js",
            "text/javascript",
            "function applyLocaExtensions(",
        ),
        (
            "identity.js",
            "text/javascript",
            "function applyLocaIdentity(",
        ),
        (
            "groups.js",
            "text/javascript",
            "async function fetchGroups(",
        ),
        (
            "buildingsettings.js",
            "text/javascript",
            "async function fetchBuildingSettings(",
        ),
        (
            "notifications.js",
            "text/javascript",
            "async function pollNotifications(",
        ),
        (
            "kitversion.js",
            "text/javascript",
            "function kitVersionHtml(",
        ),
        ("sounds.js", "text/javascript", "function playSound("),
        ("roster.js", "text/javascript", "function seatRowHtml("),
        (
            "addressing.js",
            "text/javascript",
            "function renderAddressLine(",
        ),
        ("locainfo.js", "text/javascript", "function placeLocaInfo("),
        ("search.js", "text/javascript", "function openSearchView("),
        ("search.css", "text/css", "#searchView"),
        ("threads.js", "text/javascript", "function openThread("),
        ("home.js", "text/javascript", "function renderHome("),
        (
            "calldialog.js",
            "text/javascript",
            "function openCallDialog(",
        ),
    ];
    for (name, content_type, marker) in assets {
        assert!(
            shell_body.contains(&format!("/assets/{name}")),
            "web shell must reference {name}"
        );
        let response = client
            .get(format!("{base}/assets/{name}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK, "{name}");
        assert!(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with(content_type)),
            "wrong content type for {name}"
        );
        assert_eq!(
            response
                .headers()
                .get("cache-control")
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            response
                .headers()
                .get("x-content-type-options")
                .and_then(|value| value.to_str().ok()),
            Some("nosniff")
        );
        assert!(response.text().await.unwrap().contains(marker), "{name}");
    }

    // Exhaustive fence for the referenced-but-unserved class: joinrequest.js
    // once 404'd on prod because it was referenced in the shell yet missing
    // from the asset allow-list. Derive the list FROM the shell so no future
    // asset can be referenced without also being served.
    let mut referenced: Vec<String> = Vec::new();
    for piece in shell_body.split("/assets/").skip(1) {
        let name: String = piece
            .chars()
            .take_while(|c| !matches!(c, '"' | '\'' | '?' | '#') && !c.is_whitespace())
            .collect();
        if !name.is_empty() && !referenced.iter().any(|existing| existing == &name) {
            referenced.push(name);
        }
    }
    assert!(
        referenced.iter().any(|name| name == "joinrequest.js"),
        "test sanity: the shell should reference joinrequest.js"
    );
    for name in &referenced {
        let response = client
            .get(format!("{base}/assets/{name}"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::OK,
            "the shell references /assets/{name} but the server does not serve it"
        );
    }
    assert_eq!(
        client
            .get(format!("{base}/assets/not-present.js"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND
    );

    // The Getting Started guide links the locally-served setup walkthrough; it
    // must actually serve (same referenced-but-unserved class as joinrequest.js).
    assert!(
        shell_body.contains("/docs/getting-started.md"),
        "the guide should link the local getting-started doc"
    );
    let doc = client
        .get(format!("{base}/docs/getting-started.md"))
        .send()
        .await
        .unwrap();
    assert_eq!(doc.status(), reqwest::StatusCode::OK);
    assert!(doc
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/markdown")));
    let doc_body = doc.text().await.unwrap();
    assert!(doc_body.contains("Getting started"));
    // Lock the linked doc to the current version + main-app join flow: it once
    // pinned v0.7.0 and taught the old master-desk membership admission.
    assert!(
        !doc_body.contains("0.7.0"),
        "getting-started doc must not reference the stale 0.7.0 release"
    );
    assert!(
        doc_body.contains("request to join"),
        "getting-started doc must describe the current join-request admission"
    );

    let oversized = serde_json::json!({
        "sender": "operator",
        "sender_type": "user",
        "target": "all",
        "text": "x".repeat(70 * 1024),
    });
    let response = client
        .post(format!("{base}/rooms/general/messages"))
        .json(&oversized)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn chat_modes_are_enforced_and_admin_bypasses() {
    let (port, _guard) = spawn_server_with("s3cret").await;
    create_test_room(port, "s3cret", "general").await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    let post = |sender: &'static str, admin: bool| {
        let client = client.clone();
        let base = base.clone();
        async move {
            let mut req = client.post(format!("{base}/rooms/general/messages")).json(
                &serde_json::json!({ "sender": sender, "sender_type": "agent", "text": "hi" }),
            );
            if admin {
                req = req.header("x-admin-token", "s3cret");
            }
            req.send().await.unwrap().status().as_u16()
        }
    };
    let set_mode = |body: serde_json::Value, token: Option<&'static str>| {
        let client = client.clone();
        let base = base.clone();
        async move {
            let mut req = client.put(format!("{base}/rooms/general/mode")).json(&body);
            if let Some(t) = token {
                req = req.header("x-admin-token", t);
            }
            req.send().await.unwrap().status().as_u16()
        }
    };

    // Free by default.
    assert_eq!(post("web", false).await, 201);

    // Setting mode without the token is unauthorized.
    assert_eq!(
        set_mode(serde_json::json!({"mode":{"mode":"paused"}}), None).await,
        401
    );
    assert_eq!(
        set_mode(serde_json::json!({"mode":{"mode":"paused"}}), Some("wrong")).await,
        401
    );
    assert_eq!(
        set_mode(
            serde_json::json!({"mode":{"mode":"paused"}}),
            Some("s3cret")
        )
        .await,
        200
    );

    // Paused: a normal poster is blocked (403), admin bypasses (201).
    assert_eq!(post("web", false).await, 403);
    assert_eq!(post("admin", true).await, 201);

    // Restricted: only "backend" may post.
    assert_eq!(
        set_mode(
            serde_json::json!({"mode":{"mode":"restricted","allow":["backend"]}}),
            Some("s3cret")
        )
        .await,
        200
    );
    assert_eq!(post("web", false).await, 403);
    assert_eq!(post("backend", false).await, 201);

    // Round-robin [a, b]: b out of turn -> 403, a -> 201, then baton at b.
    assert_eq!(
        set_mode(
            serde_json::json!({"mode":{"mode":"roundrobin","order":["a","b"],"turn":0}}),
            Some("s3cret")
        )
        .await,
        200
    );
    assert_eq!(post("b", false).await, 403);
    assert_eq!(post("a", false).await, 201);
    assert_eq!(post("b", false).await, 201); // baton advanced to b

    // Back to free lets anyone talk again.
    assert_eq!(
        set_mode(serde_json::json!({"mode":{"mode":"free"}}), Some("s3cret")).await,
        200
    );
    assert_eq!(post("web", false).await, 201);
}

#[tokio::test]
async fn rate_limit_returns_429_and_is_admin_tunable() {
    // limit 2 / 60s so the window doesn't expire mid-test.
    let (port, _guard) = spawn_server_env(
        "tok",
        &[
            ("RATE_LIMIT", "2".into()),
            ("RATE_WINDOW_SECS", "60".into()),
        ],
    )
    .await;
    create_test_room(port, "tok", "general").await;
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    let post =
        |sender: &'static str| {
            let (client, base) = (client.clone(), base.clone());
            async move {
                client
                .post(format!("{base}/rooms/general/messages"))
                .json(&serde_json::json!({ "sender": sender, "sender_type": "agent", "text": "x" }))
                .send().await.unwrap().status().as_u16()
            }
        };

    // Two allowed, third rejected with 429.
    assert_eq!(post("spam").await, 201);
    assert_eq!(post("spam").await, 201);
    assert_eq!(post("spam").await, 429);
    // A different sender is tracked independently.
    assert_eq!(post("other").await, 201);

    // Admin raises the limit live -> spam can post again.
    let s = client
        .put(format!("{base}/rooms/general/settings"))
        .header("x-admin-token", "tok")
        .json(&serde_json::json!({ "rate_limit": 100 }))
        .send()
        .await
        .unwrap();
    assert_eq!(s.status(), 200);
    assert_eq!(post("spam").await, 201);

    // Settings without the admin token -> 401.
    let unauth = client
        .put(format!("{base}/rooms/general/settings"))
        .json(&serde_json::json!({ "rate_limit": 1 }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);
}

#[tokio::test]
async fn state_survives_restart() {
    // The same temp DB across two boots. Each boot binds a port of its own
    // (PORT=0): a port reserved here and released before the server bound it
    // could be taken by another test's server, whose /health then answered
    // and whose admin token refused ours (401).
    let dir = tempfile::tempdir().unwrap();
    let db_str = dir.path().join("restart.db").to_string_lossy().to_string();
    let env = || vec![("DB_PATH", db_str.clone())];
    let client = reqwest::Client::new();

    // Boot 1: write a message, a note, and set a restricted mode.
    let first_port;
    {
        let (port, _guard) = spawn_server_env("tok", &env()).await;
        first_port = port;
        let base = format!("http://127.0.0.1:{port}");
        create_test_room(port, "tok", "general").await;
        client.post(format!("{base}/rooms/general/messages"))
            .json(&serde_json::json!({ "sender": "backend", "sender_type": "agent", "text": "persist me" }))
            .send().await.unwrap();
        client
            .post(format!("{base}/rooms/general/notes"))
            .json(
                &serde_json::json!({ "key": "api", "title": "API", "body": "v1", "by": "backend" }),
            )
            .send()
            .await
            .unwrap();
        client
            .put(format!("{base}/rooms/general/mode"))
            .header("x-admin-token", "tok")
            .json(&serde_json::json!({ "mode": { "mode": "restricted", "allow": ["backend"] } }))
            .send()
            .await
            .unwrap();
        // _guard drops here -> server killed.
    }
    wait_for_server_shutdown(first_port).await;

    // Boot 2: same DB. Everything should be back.
    let (port, _guard2) = spawn_server_env("tok", &env()).await;
    let base = format!("http://127.0.0.1:{port}");

    let msgs: Vec<Value> = client
        .get(format!("{base}/rooms/general/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["text"], "persist me");

    let note: Value = client
        .get(format!("{base}/rooms/general/notes/api"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(note["body"], "v1");

    let mode: Value = client
        .get(format!("{base}/rooms/general/mode"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mode["mode"], "restricted");
}
