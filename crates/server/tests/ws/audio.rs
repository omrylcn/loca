//! Private audio signaling is a personal, session-bound channel, not chat.
use super::*;

const ROOT: &str = "audio-test-master";
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn person(base: &str, name: &str, kind: &str) -> (String, String) {
    let client = reqwest::Client::new();
    let member: Value = client
        .post(format!("{base}/members"))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({"name":name,"kind":kind}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(format!("{base}/sessions"))
        .header("x-room-token", member["token"].as_str().unwrap())
        .json(&serde_json::json!({"name":name,"kind":"user"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    (
        session["session_token"].as_str().unwrap().into(),
        member["id"].as_str().unwrap_or("").into(),
    )
}
async fn socket(port: u16, session: &str) -> Socket {
    let mut ws = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/audio/ws"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    let ready = next(&mut ws, "ready").await;
    assert_eq!(ready["ice_servers"], serde_json::json!([]));
    assert_eq!(ready["connectivity"], "direct-only");
    ws
}
async fn next(ws: &mut Socket, t: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await.expect("audio socket closed").unwrap() {
                WsMessage::Text(text) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    if v["t"] == t {
                        return v;
                    }
                }
                WsMessage::Ping(data) => ws.send(WsMessage::Pong(data)).await.unwrap(),
                other => panic!("unexpected audio frame {other:?}"),
            }
        }
    })
    .await
    .expect("audio frame timeout")
}
async fn send(ws: &mut Socket, v: Value) {
    ws.send(WsMessage::Text(v.to_string().into()))
        .await
        .unwrap();
}
async fn dm(base: &str, port: u16, a: &str, b: &str, session: &str) -> String {
    let _ = port;
    let client = reqwest::Client::new();
    let created = client
        .post(format!("{base}/rooms"))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({"name":"audio-table"}))
        .send()
        .await
        .unwrap();
    assert!(created.status().is_success() || created.status().as_u16() == 409);
    for name in [a, b] {
        let response = client
            .post(format!("{base}/rooms/audio-table/invites"))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({"name":name}))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success() || response.status().as_u16() == 409);
    }
    let dm: Value = client
        .post(format!("{base}/birebirs"))
        .header("x-session-token", session)
        .json(&serde_json::json!({"name":b}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    dm["birebir"]["room"].as_str().unwrap().into()
}

#[tokio::test]
async fn audio_human_session_has_a_personal_channel_and_agents_cannot_spoof_it() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("audio.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (human, _) = person(&base, "audio-human", "user").await;
    let (agent, _) = person(&base, "audio-agent", "agent").await;
    let mut ws = socket(port, &human).await;
    send(&mut ws, serde_json::json!({"t":"invite","room":"lobby"})).await;
    assert_eq!(next(&mut ws, "error").await["code"], "unavailable");
    for (query, secret) in [
        ("", agent.as_str()),
        ("?session=forbidden", human.as_str()),
        ("", "invalid-test-session"),
    ] {
        let url = format!("ws://127.0.0.1:{port}/audio/ws{query}");
        let mut request = url.into_client_request().unwrap();
        request.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            HeaderValue::from_str(&format!("loca.v1, loca.session.{secret}")).unwrap(),
        );
        assert!(tokio_tungstenite::connect_async(request).await.is_err());
    }
}

#[tokio::test]
async fn audio_is_private_explicit_and_first_accepting_device_owns_the_call() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("audio.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (a, _) = person(&base, "audio-alice", "user").await;
    let (b, _) = person(&base, "audio-bob", "user").await;
    let (outsider, _) = person(&base, "audio-outsider", "user").await;
    let room = dm(&base, port, "audio-alice", "audio-bob", &a).await;
    let mut alice = socket(port, &a).await;
    let mut bob = socket(port, &b).await;
    let mut bob_phone = socket(port, &b).await;
    let mut outsider = socket(port, &outsider).await;
    send(&mut outsider, serde_json::json!({"t":"invite","room":room})).await;
    assert_eq!(next(&mut outsider, "error").await["code"], "unavailable");
    send(&mut alice, serde_json::json!({"t":"invite","room":room})).await;
    let outgoing = next(&mut alice, "ringing").await;
    let id = outgoing["call_id"].as_str().unwrap();
    assert_eq!(outgoing["incoming"], false);
    assert_eq!(outgoing["callee"]["name"], "audio-bob");
    assert_eq!(next(&mut bob, "ringing").await["call_id"], id);
    assert_eq!(next(&mut bob_phone, "ringing").await["call_id"], id);
    // The sound, and the line a shared screen travels on.
    let sdp = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";
    send(
        &mut alice,
        serde_json::json!({"t":"offer","call_id":id,"sdp":sdp}),
    )
    .await;
    assert_eq!(next(&mut alice, "error").await["code"], "invalid_state");
    // Muted while it rings: nobody is in the call to tell yet, and no error.
    send(
        &mut alice,
        serde_json::json!({"t":"mute","call_id":id,"muted":true}),
    )
    .await;
    send(
        &mut outsider,
        serde_json::json!({"t":"accept","call_id":id}),
    )
    .await;
    assert_eq!(next(&mut outsider, "error").await["code"], "forbidden_call");
    send(&mut bob, serde_json::json!({"t":"accept","call_id":id})).await;
    assert_eq!(next(&mut alice, "accepted").await["initiator"], true);
    assert_eq!(next(&mut bob, "accepted").await["initiator"], false);
    assert_eq!(
        next(&mut bob_phone, "ended").await["reason"],
        "answered_elsewhere"
    );
    send(&mut bob_phone, serde_json::json!({"t":"end","call_id":id})).await;
    assert_eq!(
        next(&mut bob_phone, "error").await["code"],
        "forbidden_call"
    );
    send(&mut bob, serde_json::json!({"t":"invite","room":room})).await;
    assert_eq!(next(&mut bob, "error").await["code"], "busy");
    send(
        &mut alice,
        serde_json::json!({"t":"offer","call_id":id,"sdp":"m=video 9 UDP/TLS/RTP/SAVPF 96\r\n"}),
    )
    .await;
    assert_eq!(next(&mut alice, "error").await["code"], "invalid_signal");
    send(
        &mut alice,
        serde_json::json!({"t":"offer","call_id":id,"sdp":sdp}),
    )
    .await;
    assert_eq!(next(&mut bob, "offer").await["sdp"], sdp);
    send(
        &mut bob,
        serde_json::json!({"t":"answer","call_id":id,"sdp":sdp}),
    )
    .await;
    assert_eq!(next(&mut alice, "answer").await["sdp"], sdp);
    send(
        &mut alice,
        serde_json::json!({"t":"ice","call_id":id,"candidate":null}),
    )
    .await;
    assert!(next(&mut bob, "ice").await["candidate"].is_null());
    send(&mut bob,serde_json::json!({"t":"ice","call_id":id,"candidate":{"candidate":"candidate:1 1 UDP 1 127.0.0.1 1234 typ host","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"test"}})).await;
    assert_eq!(next(&mut alice, "ice").await["candidate"]["sdpMid"], "0");
    // Each browser says once that its audio connected; the first starts the
    // call's length, nothing is sent back.
    send(&mut bob, serde_json::json!({"t":"connected","call_id":id})).await;
    send(
        &mut alice,
        serde_json::json!({"t":"connected","call_id":id}),
    )
    .await;
    // A microphone muted or unmuted is shown to the other side, both ways.
    send(
        &mut bob,
        serde_json::json!({"t":"mute","call_id":id,"muted":true}),
    )
    .await;
    let muted = next(&mut alice, "peer_muted").await;
    assert_eq!(
        (muted["call_id"].as_str(), muted["muted"].as_bool()),
        (Some(id), Some(true))
    );
    // The same value again is not passed on; the next change is.
    for muted in [true, true, false] {
        send(
            &mut bob,
            serde_json::json!({"t":"mute","call_id":id,"muted":muted}),
        )
        .await;
    }
    assert_eq!(next(&mut alice, "peer_muted").await["muted"], false);
    send(
        &mut alice,
        serde_json::json!({"t":"mute","call_id":id,"muted":false}),
    )
    .await;
    assert_eq!(next(&mut bob, "peer_muted").await["muted"], false);
    // Someone outside the call cannot set it.
    send(
        &mut outsider,
        serde_json::json!({"t":"mute","call_id":id,"muted":true}),
    )
    .await;
    assert_eq!(next(&mut outsider, "error").await["code"], "forbidden_call");
    // A screen: the other side is told, one at a time, and nobody else sets it.
    let screen = |on: bool| serde_json::json!({"t":"screen","call_id":id,"on":on});
    send(&mut alice, screen(true)).await;
    let told = next(&mut bob, "peer_screen").await;
    assert_eq!(
        told,
        serde_json::json!({"t":"peer_screen","call_id":id,"on":true})
    );
    send(&mut bob, screen(true)).await;
    assert_eq!(next(&mut bob, "error").await["code"], "screen_taken");
    for stranger in [&mut outsider, &mut bob_phone] {
        send(stranger, screen(false)).await;
        assert_eq!(next(stranger, "error").await["code"], "forbidden_call");
    }
    send(&mut alice, screen(false)).await;
    assert_eq!(next(&mut bob, "peer_screen").await["on"], false);
    send(&mut alice, serde_json::json!({"t":"end","call_id":id})).await;
    assert_eq!(next(&mut bob, "ended").await["reason"], "ended");
    assert_eq!(next(&mut alice, "ended").await["reason"], "ended");
    send(
        &mut bob,
        serde_json::json!({"t":"answer","call_id":id,"sdp":sdp}),
    )
    .await;
    assert_eq!(next(&mut bob, "error").await["code"], "forbidden_call");
    let messages: Value = reqwest::Client::new()
        .get(format!("{base}/rooms/{room}/messages"))
        .header("x-session-token", &a)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    // Signaling creates no chat history: the one line is the server's record
    // that the two talked, with the call's length and nothing of its signals.
    let lines = texts_for_audio(&messages);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["kind"], "call");
    let text = lines[0]["text"].as_str().unwrap();
    assert!(protocol::audio::is_talked_call_text(text), "{text}");
    assert!(!text.contains("m=audio") && !text.contains("candidate"));
}

fn texts_for_audio(value: &Value) -> Vec<Value> {
    value
        .as_array()
        .or_else(|| value["messages"].as_array())
        .expect("messages response")
        .clone()
}

#[tokio::test]
async fn audio_revoked_session_or_closed_dm_ends_both_sides_without_reconnection() {
    for close_dm in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (port, _guard) = spawn_server_env(
            ROOT,
            &[
                (
                    "DB_PATH",
                    dir.path().join("audio.db").to_string_lossy().into_owned(),
                ),
                ("REQUIRE_SESSIONS", "1".into()),
            ],
        )
        .await;
        let base = format!("http://127.0.0.1:{port}");
        let (a, _) = person(&base, "audio-life-a", "user").await;
        let (b, _) = person(&base, "audio-life-b", "user").await;
        let room = dm(&base, port, "audio-life-a", "audio-life-b", &a).await;
        let mut alice = socket(port, &a).await;
        let mut bob = socket(port, &b).await;
        send(&mut alice, serde_json::json!({"t":"invite","room":room})).await;
        let ringing = next(&mut bob, "ringing").await;
        let id = ringing["call_id"].as_str().unwrap();
        let _ = next(&mut alice, "ringing").await;
        send(&mut bob, serde_json::json!({"t":"accept","call_id":id})).await;
        let _ = next(&mut bob, "accepted").await;
        let _ = next(&mut alice, "accepted").await;
        let client = reqwest::Client::new();
        if close_dm {
            client
                .post(format!("{base}/building/birebirs/{room}/close"))
                .header("x-admin-token", ROOT)
                .json(&serde_json::json!({"archived":true}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        } else {
            client
                .delete(format!("{base}/sessions"))
                .header("x-session-token", &b)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
        assert_eq!(
            next(&mut alice, "ended").await["reason"],
            "eligibility_changed"
        );
        if close_dm {
            assert_eq!(
                next(&mut bob, "ended").await["reason"],
                "eligibility_changed"
            );
        }
        send(&mut alice,serde_json::json!({"t":"offer","call_id":id,"sdp":"m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"})).await;
        assert_eq!(next(&mut alice, "error").await["code"], "forbidden_call");
    }
}

#[tokio::test]
async fn audio_decline_disconnect_and_agent_dm_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("audio.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (a, _) = person(&base, "audio-end-a", "user").await;
    let (b, _) = person(&base, "audio-end-b", "user").await;
    let (_, _) = person(&base, "audio-end-agent", "agent").await;
    let room = dm(&base, port, "audio-end-a", "audio-end-b", &a).await;
    let agent_dm = dm(&base, port, "audio-end-a", "audio-end-agent", &a).await;
    let mut alice = socket(port, &a).await;
    let mut bob = socket(port, &b).await;
    send(
        &mut alice,
        serde_json::json!({"t":"invite","room":agent_dm}),
    )
    .await;
    assert_eq!(next(&mut alice, "error").await["code"], "unavailable");
    send(&mut alice, serde_json::json!({"t":"invite","room":room})).await;
    let ring = next(&mut bob, "ringing").await;
    let _ = next(&mut alice, "ringing").await;
    send(
        &mut bob,
        serde_json::json!({"t":"decline","call_id":ring["call_id"]}),
    )
    .await;
    assert_eq!(next(&mut alice, "ended").await["reason"], "declined");
    let _ = next(&mut bob, "ended").await;
    send(&mut alice, serde_json::json!({"t":"invite","room":room})).await;
    assert_eq!(next(&mut alice, "error").await["code"], "rate_limited");
    // The callee can initiate a new call without inheriting the old one.
    send(&mut bob, serde_json::json!({"t":"invite","room":room})).await;
    let _ = next(&mut alice, "ringing").await;
    let _ = next(&mut bob, "ringing").await;
    alice.close(None).await.unwrap();
    assert_eq!(next(&mut bob, "ended").await["reason"], "disconnected");
}

/// A call nobody could answer leaves one line in the Birebir, which both
/// read back as history; no client may write such a line itself.
#[tokio::test]
async fn audio_unanswered_call_leaves_one_line_and_clients_cannot_write_one() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("audio.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (a, _) = person(&base, "audio-miss-a", "user").await;
    let (b, _) = person(&base, "audio-miss-b", "user").await;
    let room = dm(&base, port, "audio-miss-a", "audio-miss-b", &a).await;
    // The person called has no tab open at all.
    let mut alice = socket(port, &a).await;
    send(&mut alice, serde_json::json!({"t":"invite","room":room})).await;
    assert_eq!(next(&mut alice, "error").await["code"], "offline");
    let client = reqwest::Client::new();
    let history = |session: String| {
        let client = client.clone();
        let url = format!("{base}/rooms/{room}/messages");
        async move {
            let value: Value = client
                .get(url)
                .header("x-session-token", session)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            texts_for_audio(&value)
        }
    };
    let seen = history(b.clone()).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0]["kind"], "call");
    assert_eq!(seen[0]["text"], "Audio call · not answered");
    assert_eq!(seen[0]["sender"], "audio-miss-a");
    assert!(seen[0].get("target").is_none(), "{}", seen[0]);
    let posted = client
        .post(format!("{base}/rooms/{room}/messages"))
        .header("x-session-token", &a)
        .json(&serde_json::json!({
            "kind": "call",
            "sender": "audio-miss-a",
            "sender_type": "user",
            "text": "Audio call · declined",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(posted.status().as_u16(), 400);
    assert!(posted.text().await.unwrap().contains("server only"));
    assert_eq!(history(a.clone()).await.len(), 1);
}

/// The audio channel of a Building that names a relay, after its `ready`.
async fn relayed_socket(port: u16, session: &str) -> Socket {
    let mut ws = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/audio/ws"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    next(&mut ws, "ready").await;
    ws
}

/// A person gets one relay credential per twelve-hour window, whatever number
/// of calls they make or answer in it: the relay counts its per-user quota by
/// username, so a new username per call would hand one person a quota per
/// call. Two calls accepted about a second apart (the second rung by the other
/// side, since one person may ring only every two seconds) give each person
/// the identical credential, and the two people different ones.
#[tokio::test]
async fn audio_relay_credential_is_one_per_person_per_window() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("audio.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
            ("LOCA_TURN_URLS", "turn:turn.example.com:3478".into()),
            ("LOCA_TURN_SECRET", "relay-test-secret".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (a, _) = person(&base, "relay-alice", "user").await;
    let (b, _) = person(&base, "relay-bob", "user").await;
    let room = dm(&base, port, "relay-alice", "relay-bob", &a).await;
    let mut alice = relayed_socket(port, &a).await;
    let mut bob = relayed_socket(port, &b).await;
    // One accepted call rung by `caller`: (caller's servers, callee's servers).
    async fn call(caller: &mut Socket, callee: &mut Socket, room: &str) -> (Value, Value) {
        send(caller, serde_json::json!({"t":"invite","room":room})).await;
        let id = next(caller, "ringing").await["call_id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(next(callee, "ringing").await["call_id"], id.as_str());
        send(callee, serde_json::json!({"t":"accept","call_id":id})).await;
        let from = next(caller, "accepted").await["ice_servers"].clone();
        let to = next(callee, "accepted").await["ice_servers"].clone();
        send(caller, serde_json::json!({"t":"end","call_id":id})).await;
        next(callee, "ended").await;
        next(caller, "ended").await;
        (from, to)
    }
    let (alice_first, bob_first) = call(&mut alice, &mut bob, &room).await;
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let (bob_second, alice_second) = call(&mut bob, &mut alice, &room).await;
    assert!(
        alice_first[0]["username"]
            .as_str()
            .is_some_and(|name| name.contains(':')),
        "{alice_first}"
    );
    assert_ne!(
        alice_first, bob_first,
        "each person has a credential of their own"
    );
    assert_eq!(
        alice_first, alice_second,
        "the caller's credential, answering later"
    );
    assert_eq!(
        bob_first, bob_second,
        "the callee's credential, calling later"
    );
}

/// A page that reloads during a connected call takes it back: the other
/// side waits (`away`), only that tab's key rejoins, and both negotiate a
/// new connection with the time and the microphones as they were. The line
/// counts through the gap.
#[tokio::test]
async fn audio_a_reloaded_page_takes_its_call_back_with_its_tab_key_only() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = spawn_server_env(
        ROOT,
        &[
            (
                "DB_PATH",
                dir.path().join("audio.db").to_string_lossy().into_owned(),
            ),
            ("REQUIRE_SESSIONS", "1".into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (a, _) = person(&base, "audio-back-a", "user").await;
    let (b, _) = person(&base, "audio-back-b", "user").await;
    let (outsider, _) = person(&base, "audio-back-c", "user").await;
    let room = dm(&base, port, "audio-back-a", "audio-back-b", &a).await;
    let mut alice = socket(port, &a).await;
    let mut bob = socket(port, &b).await;
    send(&mut alice, serde_json::json!({"t":"invite","room":room})).await;
    let id = next(&mut bob, "ringing").await["call_id"]
        .as_str()
        .unwrap()
        .to_string();
    send(&mut bob, serde_json::json!({"t":"accept","call_id":id})).await;
    let accepted = next(&mut alice, "accepted").await;
    let key = accepted["resume"].as_str().unwrap().to_string();
    assert_eq!(key.len(), 32);
    assert!(accepted.get("rejoined").is_none());
    let _ = next(&mut bob, "accepted").await;
    let sdp = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    send(
        &mut alice,
        serde_json::json!({"t":"offer","call_id":id,"sdp":sdp}),
    )
    .await;
    let _ = next(&mut bob, "offer").await;
    send(
        &mut bob,
        serde_json::json!({"t":"answer","call_id":id,"sdp":sdp}),
    )
    .await;
    let _ = next(&mut alice, "answer").await;
    send(
        &mut alice,
        serde_json::json!({"t":"connected","call_id":id}),
    )
    .await;
    send(
        &mut bob,
        serde_json::json!({"t":"mute","call_id":id,"muted":true}),
    )
    .await;
    let _ = next(&mut alice, "peer_muted").await;

    // A rejoin while alice's page is still open replaces that page's socket.
    let mut early = socket(port, &a).await;
    send(
        &mut early,
        serde_json::json!({"t":"rejoin","call_id":id,"resume":key}),
    )
    .await;
    let back = next(&mut early, "accepted").await;
    let _ = next(&mut bob, "accepted").await;
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match alice.next().await {
                None | Some(Err(_)) | Some(Ok(WsMessage::Close(_))) => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the replaced page's socket ends");
    let key = back["resume"].as_str().unwrap().to_string();
    // A new connection for the page that came back: offer, answer.
    send(
        &mut early,
        serde_json::json!({"t":"offer","call_id":id,"sdp":sdp}),
    )
    .await;
    let _ = next(&mut bob, "offer").await;
    send(
        &mut bob,
        serde_json::json!({"t":"answer","call_id":id,"sdp":sdp}),
    )
    .await;
    let _ = next(&mut early, "answer").await;

    // The page goes away: bob is told and waits.
    early.close(None).await.unwrap();
    let away = next(&mut bob, "away").await;
    assert_eq!(
        (away["call_id"].as_str(), away["rejoin_ms"].as_u64()),
        (Some(id.as_str()), Some(20_000))
    );
    // Bob's candidates for the old connection go nowhere and end nothing.
    send(
        &mut bob,
        serde_json::json!({"t":"ice","call_id":id,"candidate":null}),
    )
    .await;

    // Another tab of alice (without the key), the outsider with it, and an
    // old key are all refused alike.
    let mut other_tab = socket(port, &a).await;
    send(
        &mut other_tab,
        serde_json::json!({"t":"rejoin","call_id":id,"resume":"0".repeat(32)}),
    )
    .await;
    assert_eq!(
        next(&mut other_tab, "error").await["code"],
        "forbidden_call"
    );
    let mut stranger = socket(port, &outsider).await;
    send(
        &mut stranger,
        serde_json::json!({"t":"rejoin","call_id":id,"resume":key}),
    )
    .await;
    assert_eq!(next(&mut stranger, "error").await["code"], "forbidden_call");
    send(
        &mut bob,
        serde_json::json!({"t":"rejoin","call_id":id,"resume":key}),
    )
    .await;
    assert_eq!(next(&mut bob, "error").await["code"], "forbidden_call");

    // Alice's reloaded page comes back with its key.
    let mut reloaded = socket(port, &a).await;
    send(
        &mut reloaded,
        serde_json::json!({"t":"rejoin","call_id":id,"resume":key}),
    )
    .await;
    let mine = next(&mut reloaded, "accepted").await;
    let theirs = next(&mut bob, "accepted").await;
    assert_eq!(
        (mine["initiator"].as_bool(), theirs["initiator"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(mine["rejoined"]["muted"], false);
    assert_eq!(mine["rejoined"]["peer_muted"], true);
    assert_eq!(theirs["rejoined"]["muted"], true);
    assert!(mine["rejoined"]["elapsed_ms"].as_u64().is_some());
    assert_ne!(
        mine["resume"].as_str(),
        Some(key.as_str()),
        "a new key each time"
    );
    send(
        &mut reloaded,
        serde_json::json!({"t":"rejoin","call_id":id,"resume":key}),
    )
    .await;
    assert_eq!(next(&mut reloaded, "error").await["code"], "forbidden_call");
    // A new connection: the caller offers again, the other side answers.
    send(
        &mut reloaded,
        serde_json::json!({"t":"offer","call_id":id,"sdp":sdp}),
    )
    .await;
    assert_eq!(next(&mut bob, "offer").await["sdp"], sdp);
    send(
        &mut bob,
        serde_json::json!({"t":"answer","call_id":id,"sdp":sdp}),
    )
    .await;
    assert_eq!(next(&mut reloaded, "answer").await["sdp"], sdp);
    // Reloaded once more, and this time alice leaves: an `end` with her key
    // ends the call for bob at once, from a page that is not in the call.
    let key = mine["resume"].as_str().unwrap().to_string();
    reloaded.close(None).await.unwrap();
    let _ = next(&mut bob, "away").await;
    let mut leaving = socket(port, &a).await;
    send(
        &mut leaving,
        serde_json::json!({"t":"end","call_id":id,"resume":"f".repeat(32)}),
    )
    .await;
    assert_eq!(next(&mut leaving, "error").await["code"], "forbidden_call");
    send(
        &mut leaving,
        serde_json::json!({"t":"end","call_id":id,"resume":key}),
    )
    .await;
    assert_eq!(next(&mut bob, "ended").await["reason"], "ended");
    let messages: Value = reqwest::Client::new()
        .get(format!("{base}/rooms/{room}/messages"))
        .header("x-session-token", &a)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let lines = texts_for_audio(&messages);
    assert_eq!(lines.len(), 1, "one line for the whole call: {lines:?}");
    assert!(protocol::audio::is_talked_call_text(
        lines[0]["text"].as_str().unwrap()
    ));
}
