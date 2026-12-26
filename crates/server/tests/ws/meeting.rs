//! A loca's Meeting end to end: the real server, its audio channel and a fake media process on the control socket.
use protocol::media::ToMedia;

use super::meeting_kit::*;
use super::moderation_kit::{master, seat};
use super::*;

#[tokio::test]
async fn a_meeting_runs_through_media_and_a_short_one_leaves_no_line() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media
        .until("the server's hello", |held| held.hellos >= 1)
        .await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (deniz, _deniz_loca) = seated_member(&base, port, "desk", "meet-deniz").await;
    let (boss_id, ayse_id) = (principal(&base, &boss).await, principal(&base, &ayse).await);

    let (mut b, ready) = audio(port, &boss).await;
    assert_eq!(
        ready["features"],
        serde_json::json!([
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ])
    );
    let (mut a, _) = audio(port, &ayse).await;
    let (mut d, _) = audio(port, &deniz).await;
    assert_eq!(join(&mut b, "desk", "page-boss").await, 1);
    let started = frame(&mut b, "meeting_roster").await["started_at"].clone();
    assert_eq!(join(&mut a, "desk", "page-ayse").await, 2);
    let roster = roster_of(&mut b, "desk", &[&boss_id, &ayse_id], "connected").await;
    assert_eq!(roster["started_by_rank"], 3);
    assert_eq!(roster["started_at"], started);
    // Someone with the loca open sees the meeting and its roster, in
    // whichever order they come; no names in the summary.
    let (mut summary, mut seen_roster) = (Value::Null, false);
    while summary.is_null() || !seen_roster {
        let v = frame_where(&mut d, |v| {
            v["t"] == "meetings" || v["t"] == "meeting_roster"
        })
        .await;
        if v["t"] == "meetings" && v["rooms"][0]["count"] == 2 {
            summary = v;
        } else if v["t"] == "meeting_roster" {
            let people = v["people"].as_array().unwrap();
            seen_roster |= people.len() == 2 && people.iter().all(|p| p["state"] == "connected");
        }
    }
    assert_eq!(
        summary["rooms"][0],
        serde_json::json!({"room": "desk", "count": 2, "started_at": started, "full": false, "agents": 0, "transcript": false, "calls": true})
    );

    let call = media.call();
    let received = media.received();
    assert_eq!(
        received[0],
        ToMedia::Open {
            call: call.clone(),
            cap: 12
        }
    );
    assert!(received.contains(&ToMedia::Answer {
        call: call.clone(),
        seat: 2,
        n: 1,
        sdp: answer_sdp()
    }));
    assert!(!call.0.contains("desk"), "media never learns the loca");

    send(
        &mut a,
        serde_json::json!({"t": "meeting_mute", "room": "desk", "muted": true}),
    )
    .await;
    media
        .until("the mute", |held| {
            held.received.contains(&ToMedia::Muted {
                call: call.clone(),
                seat: 2,
                muted: true,
            })
        })
        .await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": true}),
    )
    .await;
    let raised = frame_where(&mut b, |v| {
        v["t"] == "meeting_roster" && v["people"][1]["hand_at"].is_u64()
    })
    .await;
    assert_eq!(raised["people"][1]["muted"], true);

    send(
        &mut a,
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    )
    .await;
    assert_eq!(frame(&mut a, "meeting_left").await["reason"], "left");
    media
        .until("the seat dropped", |held| {
            held.received.contains(&ToMedia::Drop {
                call: call.clone(),
                seat: 2,
            })
        })
        .await;
    send(
        &mut b,
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    )
    .await;
    frame(&mut b, "meeting_left").await;
    media
        .until("the call closed", |held| held.calls.is_empty())
        .await;
    frame_where(&mut d, |v| {
        v["t"] == "meetings" && v["rooms"] == serde_json::json!([])
    })
    .await;
    assert!(
        meeting_lines(&base, "desk").await.is_empty(),
        "under 30 s: no line"
    );
}

#[tokio::test]
async fn twelve_seats_then_the_thirteenth_is_full_and_one_person_has_one_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    // Thirteen people seated in one loca.
    let (port, _guard) = server(&dir, &media, &[("LOCA_CAPACITY", "16".into())]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "hall").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let mut keep = Vec::new();
    let mut seats = Vec::new();
    for i in 1..=13 {
        let (session, loca) = seated_member(&base, port, "hall", &format!("hall-{i}")).await;
        let (mut ws, _) = audio(port, &session).await;
        if i <= 12 {
            seats.push(join(&mut ws, "hall", &format!("page-{i}")).await);
        } else {
            let code = refused(
                &mut ws,
                serde_json::json!({"t": "meeting_join", "room": "hall", "conn": "page-13"}),
            )
            .await;
            assert_eq!(code, "full");
        }
        keep.push((session, loca, ws));
    }
    assert_eq!(seats, (1..=12).collect::<Vec<u64>>());
    // A second device of a seated person: elsewhere, unless it replaces.
    let (first_session, _, first_ws) = &mut keep[0];
    let session = first_session.clone();
    let (mut phone, _) = audio(port, &session).await;
    let code = refused(
        &mut phone,
        serde_json::json!({"t": "meeting_join", "room": "hall", "conn": "phone"}),
    )
    .await;
    assert_eq!(code, "elsewhere");
    send(
        &mut phone,
        serde_json::json!({"t": "meeting_join", "room": "hall", "conn": "phone", "replace": true}),
    )
    .await;
    assert_eq!(
        frame(&mut phone, "meeting_joined").await["seat"],
        1,
        "the same seat"
    );
    assert_eq!(frame(first_ws, "meeting_left").await["reason"], "replaced");
    connect(&mut phone, "hall").await;
    // The 13th still finds it full: the seat moved, it did not free.
    let (_, _, thirteenth) = &mut keep[12];
    let code = refused(
        thirteenth,
        serde_json::json!({"t": "meeting_join", "room": "hall", "conn": "page-13"}),
    )
    .await;
    assert_eq!(code, "full");
}

#[tokio::test]
async fn meetings_never_run_in_the_lobby_a_birebir_a_mentat_room_or_a_persons_own_loca() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    let plain = super::moderation_kit::post(
        &base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": "plain"}),
    )
    .await;
    assert_eq!(plain.status(), 201);
    let oracle = super::moderation_kit::post(
        &base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": "oracle", "mentat": {"topic": "where release questions are asked"}}),
    )
    .await;
    assert_eq!(oracle.status(), 201);
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _desk) = seated_member(&base, port, "desk", "meet-ayse").await;
    super::moderation_kit::invite(&base, "plain", "meet-ayse").await;
    let _plain = seat(port, "plain", &ayse).await;
    let (can, _) = seated_member(&base, port, "desk", "meet-can").await;
    let dm: Value = reqwest::Client::new()
        .post(format!("{base}/birebirs"))
        .header("x-session-token", &ayse)
        .json(&serde_json::json!({"name": "meet-can"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let dm = dm["birebir"]["room"].as_str().unwrap().to_string();
    let _ = can;
    let own: Value = reqwest::Client::new()
        .get(format!("{base}/profile?my_loca=true"))
        .header("x-session-token", &ayse)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let own = own["my_loca"]["room"]
        .as_str()
        .expect("a person's own loca")
        .to_string();
    // Seated in each, so the kind alone refuses.
    super::moderation_kit::invite(&base, "oracle", "meet-ayse").await;
    let mut seats = Vec::new();
    for room in ["lobby", dm.as_str(), "oracle", own.as_str()] {
        seats.push(seat(port, room, &ayse).await);
    }
    let (mut a, _) = audio(port, &ayse).await;
    let places = vec![
        "lobby".to_string(),
        dm,
        "oracle".into(),
        "nowhere".into(),
        own,
    ];
    for room in places {
        let code = refused(
            &mut a,
            serde_json::json!({"t": "meeting_join", "room": room, "conn": "page"}),
        )
        .await;
        assert_eq!(code, "forbidden", "{room}");
    }
    let code = refused(
        &mut a,
        serde_json::json!({"t": "meeting_join", "room": "plain", "conn": "page"}),
    )
    .await;
    assert_eq!(code, "off", "the extension is off in a loca by default");
    // The extension itself is refused where a meeting never runs.
    let lobby = reqwest::Client::new()
        .put(format!("{base}/rooms/lobby/extensions/meeting"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap();
    assert_eq!(lobby.status(), 403, "{:?}", lobby.text().await);
    // An agent never opens the channel at all.
    let agent: Value = super::moderation_kit::post(
        &base,
        "/members",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": "meet-bot", "kind": "agent"}),
    )
    .await
    .json()
    .await
    .unwrap();
    let agent_session = super::moderation_kit::take_session(
        &base,
        ("x-room-token", agent["token"].as_str().unwrap()),
        "meet-bot",
    )
    .await;
    let mut request = format!("ws://127.0.0.1:{port}/audio/ws")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&format!("loca.v1, loca.session.{agent_session}")).unwrap(),
    );
    assert!(tokio_tungstenite::connect_async(request).await.is_err());
    // Someone without a seat in the loca cannot start one there.
    let (outsider, _) = seated_member(&base, port, "plain", "meet-outsider").await;
    let (mut o, _) = audio(port, &outsider).await;
    let code = refused(
        &mut o,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page"}),
    )
    .await;
    assert_eq!(code, "forbidden");
}

#[tokio::test]
async fn answers_resyncs_and_joins_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (mut a, _) = audio(port, &ayse).await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-1"}),
    )
    .await;
    frame(&mut a, "meeting_joined").await;
    let offer = frame(&mut a, "meeting_offer").await;
    let n = offer["n"].as_u64().unwrap();
    let big = format!("{}a={}\r\n", answer_sdp(), "x".repeat(16 * 1024));
    let video =
        "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n".to_string();
    let short = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n".to_string();
    for (sdp, at) in [(big, n), (video, n), (short, n), (answer_sdp(), n + 1)] {
        let code = refused(
            &mut a,
            serde_json::json!({"t": "meeting_answer", "room": "desk", "n": at, "sdp": sdp}),
        )
        .await;
        assert_eq!(code, "bad_answer");
    }
    assert!(
        !media
            .received()
            .iter()
            .any(|m| matches!(m, ToMedia::Answer { .. })),
        "none reached media"
    );
    send(
        &mut a,
        serde_json::json!({"t": "meeting_answer", "room": "desk", "n": n, "sdp": answer_sdp()}),
    )
    .await;
    frame_where(&mut a, |v| {
        v["t"] == "meeting_roster" && v["people"][0]["state"] == "connected"
    })
    .await;
    // A fresh offer on request, at most every 3 s.
    send(
        &mut a,
        serde_json::json!({"t": "meeting_resync", "room": "desk"}),
    )
    .await;
    assert_eq!(frame(&mut a, "meeting_offer").await["n"], n + 1);
    let code = refused(
        &mut a,
        serde_json::json!({"t": "meeting_resync", "room": "desk"}),
    )
    .await;
    assert_eq!(code, "rate");
    // Four new seats a minute.
    send(
        &mut a,
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    )
    .await;
    frame(&mut a, "meeting_left").await;
    for i in 2..=4 {
        send(
            &mut a,
            serde_json::json!({"t": "meeting_join", "room": "desk", "conn": format!("page-{i}")}),
        )
        .await;
        frame(&mut a, "meeting_joined").await;
        send(
            &mut a,
            serde_json::json!({"t": "meeting_leave", "room": "desk"}),
        )
        .await;
        frame(&mut a, "meeting_left").await;
    }
    let code = refused(
        &mut a,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-5"}),
    )
    .await;
    assert_eq!(code, "rate");
    // A frame not seated where it says: not_seated.
    for frame in [
        serde_json::json!({"t": "meeting_mute", "room": "desk", "muted": true}),
        serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": true}),
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    ] {
        assert_eq!(refused(&mut a, frame).await, "not_seated");
    }
}

#[tokio::test]
async fn a_socket_sending_past_its_limit_is_cut_and_its_seat_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ayse, _loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (can, _can_loca) = seated_member(&base, port, "desk", "meet-can").await;
    let ayse_id = principal(&base, &ayse).await;
    let (mut c, _) = audio(port, &can).await;
    join(&mut c, "desk", "page-can").await;
    // Seated: 300 frames in ten seconds (a socket not seated has 160, held by
    // the unit test of `audio_text`); a raised hand raised again sends nothing back.
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut a, "desk", "page-ayse").await;
    for _ in 0..297 {
        send(
            &mut a,
            serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": true}),
        )
        .await;
    }
    send(
        &mut a,
        serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": false}),
    )
    .await;
    frame_where(&mut c, |v| {
        v["t"] == "meeting_roster"
            && v["people"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["principal_id"] == ayse_id && p["hand_at"].is_null())
    })
    .await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": true}),
    )
    .await;
    closes(&mut a).await;
    let away = frame_where(&mut c, |v| {
        v["t"] == "meeting_roster"
            && v["people"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["principal_id"] == ayse_id && p["state"] == "away")
    })
    .await;
    assert_eq!(
        away["people"].as_array().unwrap().len(),
        2,
        "the seat is held for the page"
    );
}

/// The socket closes (a close frame, or the stream ends).
async fn closes(ws: &mut Socket) {
    tokio::time::timeout(DEADLINE, async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(WsMessage::Close(_))) => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .expect("the socket stayed open");
}

#[tokio::test]
async fn without_a_media_process_meeting_is_unavailable_and_nothing_else_changes() {
    // The socket unset, or named while nothing listens there: the compose
    // files name it whether or not the meeting profile runs media.
    for named in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("ctl.sock").to_string_lossy().into_owned();
        let env = if named {
            vec![("LOCA_MEDIA_SOCKET", socket)]
        } else {
            Vec::new()
        };
        let (port, _guard) = super::moderation_kit::server(&dir, &env).await;
        let base = format!("http://127.0.0.1:{port}");
        meeting_room(&base, "desk").await;
        let (ayse, _loca) = seated_member(&base, port, "desk", "meet-ayse").await;
        let (mut a, ready) = audio(port, &ayse).await;
        assert_eq!(ready["features"], serde_json::json!([]), "named: {named}");
        let code = refused(
            &mut a,
            serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page"}),
        )
        .await;
        assert_eq!(code, "unavailable", "named: {named}");
    }
}

#[tokio::test]
async fn without_a_root_key_meeting_is_unavailable_even_with_a_media_process() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let log = dir.path().join("server.log");
    let (name, path) = media.env();
    let (port, _guard) = spawn_server_env(
        "",
        &[
            (name, path),
            (SERVER_LOG_FILE, log.to_string_lossy().into_owned()),
        ],
    )
    .await;
    let said = tokio::time::timeout(DEADLINE, async {
        loop {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            if text.contains("Meeting is unavailable: the Building has no root key") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(said.is_ok(), "the server says why");
    assert_eq!(
        media.held.lock().unwrap().hellos,
        0,
        "media is never reached"
    );
    assert!(port > 0);
}
