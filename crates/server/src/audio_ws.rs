//! The `/audio/ws` socket: a person's session-authenticated channel for
//! Birebir calls and Meetings, carrying their frames to and from the Hub.
//! Signaling is transient. Birebir audio travels between browsers and a
//! Meeting's through the media process, never through this server.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::extract::{
    ws::{Message, WebSocket},
    Query, State, WebSocketUpgrade,
};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use protocol::audio::{
    AudioServerFrame, MAX_FRAME_BYTES, NEGOTIATION_TIMEOUT_MS, REJOIN_MS, RING_TIMEOUT_MS,
};
use tokio::sync::mpsc;

use crate::{hub::Hub, ws::websocket_credential};

pub(crate) async fn handler(
    State(hub): State<Hub>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> axum::response::Response {
    // No query parameters are needed. In particular, bearers never belong in
    // a URL (where logs and referrers can retain them).
    if !query.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            "Audio WebSocket credentials belong in Sec-WebSocket-Protocol.",
        )
            .into_response();
    }
    let Some(session) = websocket_credential(&headers, "loca.session.") else {
        return (
            StatusCode::UNAUTHORIZED,
            "A verified human session is required.",
        )
            .into_response();
    };
    match hub.audio_human(&session) {
        crate::hub::audio::Read::Yes(_) => {}
        crate::hub::audio::Read::No => {
            return (
                StatusCode::UNAUTHORIZED,
                "A verified human session is required.",
            )
                .into_response();
        }
        // Not a refusal: the store could not answer; the page tries again.
        crate::hub::audio::Read::Unread(why) => {
            tracing::warn!(%why, "an audio channel was not opened: the store could not answer");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "The server could not check the session now; try again.",
            )
                .into_response();
        }
    }
    ws.protocols(["loca.v1"])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |socket| run(socket, hub, session))
        .into_response()
}

async fn run(socket: WebSocket, hub: Hub, session: String) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut frames) = mpsc::channel(64);
    let (id, principal_id) = match hub.audio_register(session, tx) {
        Ok(registered) => registered,
        Err(code) => {
            if let Ok(text) = serde_json::to_string(&AudioServerFrame::error(code, None)) {
                let _ = sink.send(Message::Text(text.into())).await;
            }
            let _ = sink.send(Message::Close(None)).await;
            return;
        }
    };
    let ready = AudioServerFrame::Ready {
        principal_id,
        // Signed services come with each accepted call; this only says
        // whether the Building has a relay at all.
        ice_servers: Vec::new(),
        connectivity: hub.audio_connectivity(),
        ring_timeout_ms: RING_TIMEOUT_MS,
        negotiation_timeout_ms: NEGOTIATION_TIMEOUT_MS,
        rejoin_ms: REJOIN_MS,
        features: hub.audio_features(),
    };
    if sink
        .send(Message::Text(
            serde_json::to_string(&ready).expect("audio frame").into(),
        ))
        .await
        .is_err()
    {
        hub.audio_disconnect(id);
        return;
    }
    // From here the socket leaves through the guard, even if this task
    // panics (review 4, N9).
    let mut leaving = hub.audio_socket_guard(id);
    // The meetings this person may see, queued after `ready`.
    hub.audio_meetings_hello(id);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_ticks = 0;
    let mut last_seen = Instant::now();
    loop {
        tokio::select! {
            incoming = stream.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    last_seen = Instant::now();
                    if !hub.audio_connected(id) { break; }
                    // Past its frame limit (one decision, `Hub::audio_text`) the socket is let go.
                    if !hub.audio_text(id, &text) { leaving.flooded = true; break; }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(Message::Binary(_))) => break,
                Some(Ok(Message::Pong(_))) | Some(Ok(Message::Ping(_))) => { last_seen = Instant::now(); },
            },
            frame = frames.recv() => {
                let Some(frame) = frame else { break };
                if !hub.audio_connected(id) { break; }
                if hub.audio_delivery_allowed(id, &frame)
                    && sink.send(Message::Text(serde_json::to_string(&frame).expect("audio frame").into())).await.is_err() { break; }
            },
            _ = tick.tick() => {
                hub.audio_sweep();
                if !hub.audio_connected(id) || last_seen.elapsed() > Duration::from_secs(45) { break; }
                ping_ticks += 1;
                if ping_ticks == 15 {
                    ping_ticks = 0;
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break; }
                }
            },
        }
    }
    // A connected call waits for this tab to come back (hub/audio/resume.rs);
    // no other device or tab can take it over. A socket cut for flooding is
    // not a page going away: its call ends.
    drop(leaving);
    let _ = sink.send(Message::Close(None)).await;
}
