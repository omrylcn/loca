//! What the Meeting socket tests share: a fake media process speaking the control protocol over a Unix socket, a server wired to it, people, locas and the audio channel.
//!
//! The fake holds calls and seats as media would: it answers `hello` with
//! what it holds, makes an offer for every `admit` to a call it holds and
//! answers one to a call it does not hold `lost`, reports a seat
//! `connected` when its answer arrives, drops and closes on demand, closes
//! a call as empty (`EMPTY_CALL_SECS`), and can restart (new boot, nothing
//! held) or go for good. It lives in the test
//! process, so it keeps its calls while the server is killed and started
//! again.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use protocol::media::{
    decode_body, encode_frame, frame_body_len, CallId, CallSeats, FromMedia, SeatLink, SeatSummary,
    ToMedia, MEDIA_PROTO,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::*;

pub(super) const ROOT: &str = super::moderation_kit::ROOT;
pub(super) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
/// The upper bound for a stuck test under a loaded runner, not a budget.
pub(super) const DEADLINE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Held {
    pub(super) boot: u64,
    /// Call -> seat -> (connected, the last offer's number).
    pub(super) calls: BTreeMap<CallId, BTreeMap<u8, (bool, u32)>>,
    /// Every message the server sent, in order, across connections.
    pub(super) received: Vec<ToMedia>,
    /// How many connections said hello.
    pub(super) hellos: usize,
    /// The seats whose last `muted` (or `admit`) said muted.
    pub(super) muted: std::collections::BTreeSet<(CallId, u8)>,
    /// Report a seat connected when its answer arrives.
    pub(super) connect_on_answer: bool,
    /// The control version it speaks.
    pub(super) proto: u32,
    /// The seat each call's shared screen was last named for.
    pub(super) screens: BTreeMap<CallId, Option<u8>>,
    /// Where to push a message to the server on the live connection.
    out: Option<mpsc::UnboundedSender<FromMedia>>,
}

pub(super) struct FakeMedia {
    pub(super) path: PathBuf,
    pub(super) held: Arc<Mutex<Held>>,
    listener: Option<JoinHandle<()>>,
    connection: Arc<Mutex<Option<JoinHandle<()>>>>,
    _dir: tempfile::TempDir,
}

/// The two video lines of a shared screen, as they end an offer or answer.
const SCREEN_LINES: &str = "m=video 9 UDP/TLS/RTP/SAVPF 96 97\r\na=rtpmap:96 VP8/90000\r\nm=video 9 UDP/TLS/RTP/SAVPF 96 97\r\na=rtpmap:96 VP8/90000\r\n";

/// An offer of one send line and eleven receive slots, numbered `n`.
pub(super) fn offer_sdp(n: u32) -> String {
    let mut sdp = format!("v=0\r\no=- {n} 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n");
    for _ in 0..12 {
        sdp.push_str("m=audio 7882 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n");
    }
    sdp
}

/// The browser's answer: as many audio sections as the offer.
pub(super) fn answer_sdp() -> String {
    let mut sdp = String::from("v=0\r\no=- 9 1 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n");
    for _ in 0..12 {
        sdp.push_str("m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n");
    }
    sdp
}

impl FakeMedia {
    pub(super) async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("media.sock");
        let held = Arc::new(Mutex::new(Held {
            boot: 1,
            connect_on_answer: true,
            proto: MEDIA_PROTO,
            ..Held::default()
        }));
        let mut media = Self {
            path,
            held,
            listener: None,
            connection: Arc::new(Mutex::new(None)),
            _dir: dir,
        };
        media.listen();
        media
    }

    fn listen(&mut self) {
        let listener = UnixListener::bind(&self.path).unwrap();
        let held = self.held.clone();
        let connection = self.connection.clone();
        self.listener = Some(tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let task = tokio::spawn(serve(stream, held.clone()));
                if let Some(old) = connection.lock().unwrap().replace(task) {
                    old.abort();
                }
            }
        }));
    }

    pub(super) fn env(&self) -> (&'static str, String) {
        (
            "LOCA_MEDIA_SOCKET",
            self.path.to_string_lossy().into_owned(),
        )
    }

    /// The process restarts: every connection and call is gone, a new boot.
    pub(super) fn restart(&self) {
        let mut held = self.held.lock().unwrap();
        held.boot += 1;
        held.calls.clear();
        held.screens.clear();
        held.out = None;
        if let Some(task) = self.connection.lock().unwrap().take() {
            task.abort();
        }
    }

    /// Only the control connection drops; the calls stay.
    pub(super) fn drop_connection(&self) {
        self.held.lock().unwrap().out = None;
        if let Some(task) = self.connection.lock().unwrap().take() {
            task.abort();
        }
    }

    /// Media closed `call` as empty (no seat for `EMPTY_CALL_SECS`); it
    /// tells room-server nothing.
    pub(super) fn close_as_empty(&self, call: &CallId) {
        self.held.lock().unwrap().calls.remove(call);
    }

    /// The process is gone for good.
    pub(super) fn stop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.abort();
        }
        self.restart();
        let _ = std::fs::remove_file(&self.path);
    }

    /// Media says something on its own.
    pub(super) fn say(&self, word: FromMedia) {
        let held = self.held.lock().unwrap();
        held.out
            .as_ref()
            .expect("a live connection")
            .send(word)
            .unwrap();
    }

    /// Media reports something about a seat on its own.
    pub(super) fn report(&self, call: &CallId, seat: u8, state: SeatLink) {
        let mut held = self.held.lock().unwrap();
        if state == SeatLink::Lost {
            if let Some(seats) = held.calls.get_mut(call) {
                seats.remove(&seat);
            }
        }
        let out = held.out.clone().expect("a live connection");
        out.send(FromMedia::SeatState {
            call: call.clone(),
            seat,
            state,
        })
        .unwrap();
    }

    /// Wait until `pred` holds of what media holds and received.
    pub(super) async fn until(&self, what: &str, pred: impl Fn(&Held) -> bool) {
        let ok = tokio::time::timeout(DEADLINE, async {
            loop {
                if pred(&self.held.lock().unwrap()) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        if ok.is_err() {
            let held = self.held.lock().unwrap();
            panic!(
                "media never saw {what}: holds {:?}, received {:?}",
                held.calls, held.received
            );
        }
    }

    /// The one call media holds.
    pub(super) fn call(&self) -> CallId {
        let held = self.held.lock().unwrap();
        assert_eq!(held.calls.len(), 1, "{:?}", held.calls);
        held.calls.keys().next().unwrap().clone()
    }

    pub(super) fn received(&self) -> Vec<ToMedia> {
        self.held.lock().unwrap().received.clone()
    }
}

async fn serve(stream: UnixStream, held: Arc<Mutex<Held>>) {
    let (mut read, mut write) = stream.into_split();
    let Ok(ToMedia::Hello { proto, .. }) = read_frame(&mut read).await else {
        return;
    };
    assert_eq!(proto, MEDIA_PROTO);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let hello = {
        let mut held = held.lock().unwrap();
        held.hellos += 1;
        held.out = Some(tx.clone());
        FromMedia::Hello {
            proto: held.proto,
            media_boot: held.boot,
            calls: held
                .calls
                .iter()
                .map(|(call, seats)| CallSeats {
                    call: call.clone(),
                    seats: seats
                        .iter()
                        .map(|(seat, (connected, _))| SeatSummary {
                            seat: *seat,
                            connected: *connected,
                            muted: held.muted.contains(&(call.clone(), *seat)),
                        })
                        .collect(),
                })
                .collect(),
        }
    };
    if write
        .write_all(&encode_frame(&hello).unwrap())
        .await
        .is_err()
    {
        return;
    }
    let writer = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            if write
                .write_all(&encode_frame(&message).unwrap())
                .await
                .is_err()
            {
                return;
            }
        }
    });
    while let Ok(message) = read_frame(&mut read).await {
        let replies = take(&held, message);
        for reply in replies {
            if tx.send(reply).is_err() {
                break;
            }
        }
    }
    writer.abort();
}

/// What media does with one message, and what it answers.
fn take(held: &Arc<Mutex<Held>>, message: ToMedia) -> Vec<FromMedia> {
    let mut held = held.lock().unwrap();
    held.received.push(message.clone());
    let mut replies = Vec::new();
    match message {
        ToMedia::Hello { .. } => {}
        ToMedia::Open { call, .. } => {
            held.calls.entry(call).or_default();
        }
        ToMedia::Admit { call, seat, .. } if !held.calls.contains_key(&call) => {
            replies.push(FromMedia::SeatState {
                call,
                seat,
                state: SeatLink::Lost,
            });
        }
        ToMedia::Admit {
            call,
            seat,
            muted,
            screen,
        } => {
            if muted {
                held.muted.insert((call.clone(), seat));
            } else {
                held.muted.remove(&(call.clone(), seat));
            }
            let seats = held.calls.entry(call.clone()).or_default();
            let n = seats.get(&seat).map_or(1, |(_, n)| n + 1);
            seats.insert(seat, (false, n));
            replies.push(FromMedia::Offer {
                call,
                seat,
                n,
                sdp: offer_sdp(n) + if screen { SCREEN_LINES } else { "" },
            });
        }
        ToMedia::Answer { call, seat, n, .. } => {
            let connect = held.connect_on_answer;
            if let Some(entry) = held
                .calls
                .get_mut(&call)
                .and_then(|seats| seats.get_mut(&seat))
            {
                if entry.1 == n && connect {
                    entry.0 = true;
                    replies.push(FromMedia::SeatState {
                        call,
                        seat,
                        state: SeatLink::Connected,
                    });
                }
            }
        }
        ToMedia::Muted { call, seat, muted } => {
            if muted {
                held.muted.insert((call, seat));
            } else {
                held.muted.remove(&(call, seat));
            }
        }
        ToMedia::Drop { call, seat } => {
            if let Some(seats) = held.calls.get_mut(&call) {
                seats.remove(&seat);
            }
        }
        ToMedia::Close { call } => {
            held.calls.remove(&call);
        }
        ToMedia::Screen { call, seat } => {
            held.screens.insert(call, seat);
        }
        // The transcript's tap (version 2): kept in `received`, answered with nothing.
        ToMedia::Tap { .. } => {}
    }
    replies
}

async fn read_frame(read: &mut tokio::net::unix::OwnedReadHalf) -> Result<ToMedia, ()> {
    let mut header = [0u8; 4];
    read.read_exact(&mut header).await.map_err(|_| ())?;
    let len = frame_body_len(header).map_err(|_| ())?;
    let mut body = vec![0u8; len];
    read.read_exact(&mut body).await.map_err(|_| ())?;
    Ok(decode_body(&body).expect("the server sends known messages"))
}

/// A server wired to `media`, with sessions and invites required.
pub(super) async fn server(
    dir: &tempfile::TempDir,
    media: &FakeMedia,
    extra: &[(&str, String)],
) -> (u16, ServerGuard) {
    let (name, path) = media.env();
    let mut env = vec![(name, path)];
    env.extend(extra.iter().cloned());
    super::moderation_kit::server(dir, &env).await
}

/// A loca opened by the Master with Meeting on.
pub(super) async fn meeting_room(base: &str, room: &str) {
    let created = super::moderation_kit::post(
        base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": room, "extensions": ["notes", "meeting"]}),
    )
    .await;
    assert_eq!(created.status(), 201, "create {room}");
}

/// A member invited into `room` and seated there; their session.
pub(super) async fn seated_member(
    base: &str,
    port: u16,
    room: &str,
    name: &str,
) -> (String, super::moderation_kit::Socket) {
    let (_, session, loca) = seated_member_with_key(base, port, room, name).await;
    (session, loca)
}

/// `seated_member`, with the member's own key, to take another session.
pub(super) async fn seated_member_with_key(
    base: &str,
    port: u16,
    room: &str,
    name: &str,
) -> (String, String, super::moderation_kit::Socket) {
    let admitted: Value = super::moderation_kit::post(
        base,
        "/members",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": name, "kind": "user"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let key = admitted["token"].as_str().unwrap().to_string();
    let session = super::moderation_kit::take_session(base, ("x-room-token", &key), name).await;
    super::moderation_kit::invite(base, room, name).await;
    let loca = super::moderation_kit::seat(port, room, &session).await;
    (key, session, loca)
}

/// The person's audio channel, past `ready` and the first `meetings`.
pub(super) async fn audio(port: u16, session: &str) -> (Socket, Value) {
    let mut ws = connect_ws_protocols(
        format!("ws://127.0.0.1:{port}/audio/ws"),
        &["loca.v1".into(), format!("loca.session.{session}")],
    )
    .await;
    let ready = frame(&mut ws, "ready").await;
    frame(&mut ws, "meetings").await;
    (ws, ready)
}

/// The next audio frame tagged `t`; others are passed over.
pub(super) async fn frame(ws: &mut Socket, t: &str) -> Value {
    frame_where(ws, |v| v["t"] == t).await
}

pub(super) async fn frame_where(ws: &mut Socket, pred: impl Fn(&Value) -> bool) -> Value {
    frame_within(ws, DEADLINE, pred).await
}

/// `frame_where` for a wait the rules make longer than the usual bound (a
/// hold of 20 s, media gone for 30 s): `bound` is that wait plus margin.
pub(super) async fn frame_within(
    ws: &mut Socket,
    bound: Duration,
    pred: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(bound, async {
        loop {
            match ws.next().await.expect("audio socket closed").unwrap() {
                WsMessage::Text(text) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    assert_meeting_frame_listed(&v);
                    if pred(&v) {
                        return v;
                    }
                }
                WsMessage::Ping(data) => ws.send(WsMessage::Pong(data)).await.unwrap(),
                WsMessage::Close(_) => panic!("audio socket closed"),
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no audio frame matched in time"))
}

/// Every Meeting frame the server sends carries exactly the fields
/// docs/protocol-frames.json lists for it.
fn assert_meeting_frame_listed(frame: &Value) {
    static LIST: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let list = LIST.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../docs/protocol-frames.json")).unwrap()
    });
    let tag = frame["t"].as_str().unwrap();
    let entry = if tag.starts_with("meeting") {
        &list["meeting_server_frames"][tag]
    } else {
        &list["audio_server_frames"][tag]
    };
    assert!(entry.is_object(), "t={tag} is not listed");
    let fields = entry["fields"].as_object().unwrap();
    let optional = entry["optional"].as_array().cloned().unwrap_or_default();
    for key in frame.as_object().unwrap().keys() {
        assert!(
            key == "t" || fields.contains_key(key),
            "t={tag} carries {key:?}"
        );
    }
    for name in fields.keys() {
        assert!(
            frame.get(name).is_some() || optional.iter().any(|o| o == name.as_str()),
            "t={tag} lacks {name:?}"
        );
    }
}

pub(super) async fn send(ws: &mut Socket, v: Value) {
    ws.send(WsMessage::Text(v.to_string().into()))
        .await
        .unwrap();
}

/// Join `room` on page `conn`: seated, offered, answered and connected.
/// Returns the seat.
pub(super) async fn join(ws: &mut Socket, room: &str, conn: &str) -> u64 {
    join_keyed(ws, room, conn).await.0
}

/// `join`, with the seat's key from `meeting_joined`.
pub(super) async fn join_keyed(ws: &mut Socket, room: &str, conn: &str) -> (u64, String) {
    send(
        ws,
        serde_json::json!({"t": "meeting_join", "room": room, "conn": conn}),
    )
    .await;
    let joined = frame_where(ws, |v| {
        v["t"] == "meeting_joined" || v["t"] == "meeting_error"
    })
    .await;
    assert_eq!(joined["t"], "meeting_joined", "{joined}");
    connect(ws, room).await;
    (
        joined["seat"].as_u64().unwrap(),
        joined["key"].as_str().unwrap().to_string(),
    )
}

/// Take the next offer and answer it.
pub(super) async fn connect(ws: &mut Socket, room: &str) {
    let offer = frame(ws, "meeting_offer").await;
    let screen = offer["sdp"].as_str().unwrap().contains("m=video");
    let sdp = answer_sdp() + if screen { SCREEN_LINES } else { "" };
    send(
        ws,
        serde_json::json!({"t": "meeting_answer", "room": room, "n": offer["n"], "sdp": sdp}),
    )
    .await;
}

/// What `v` is answered: the code of a `meeting_error` about its loca, or
/// `ok`. A marker frame that is always refused follows it on the same
/// socket; frames are answered in order, so whatever came before the
/// marker's error is the answer to `v`.
pub(super) async fn answer(ws: &mut Socket, v: Value) -> String {
    let room = v["room"].as_str().unwrap().to_string();
    send(ws, v).await;
    send(
        ws,
        serde_json::json!({"t": "meeting_mute", "room": "zz-marker", "muted": true}),
    )
    .await;
    let mut code = "ok".to_string();
    loop {
        let next = frame(ws, "meeting_error").await;
        if next["room"] == "zz-marker" {
            return code;
        }
        if next["room"] == room.as_str() {
            code = next["code"].as_str().unwrap().to_string();
        }
    }
}

/// The next `meeting_error`'s code after sending `v`.
pub(super) async fn refused(ws: &mut Socket, v: Value) -> String {
    send(ws, v).await;
    frame(ws, "meeting_error").await["code"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A roster of `room` with exactly these principals seated, each connected.
pub(super) async fn roster_of(ws: &mut Socket, room: &str, people: &[&str], state: &str) -> Value {
    let mut want: Vec<String> = people.iter().map(|p| p.to_string()).collect();
    want.sort();
    frame_where(ws, |v| {
        if v["t"] != "meeting_roster" || v["room"] != room {
            return false;
        }
        let list = v["people"].as_array().unwrap();
        let mut got: Vec<String> = list
            .iter()
            .map(|p| p["principal_id"].as_str().unwrap().to_string())
            .collect();
        got.sort();
        got == want && list.iter().all(|p| p["state"] == state)
    })
    .await
}

/// The principal behind a session.
pub(super) async fn principal(base: &str, session: &str) -> String {
    let profile: Value = reqwest::Client::new()
        .get(format!("{base}/profile"))
        .header("x-session-token", session)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    profile["principal"]["id"].as_str().unwrap().to_string()
}

/// The loca's history over REST, as the Master reads it.
pub(super) async fn history(base: &str, room: &str) -> Vec<Value> {
    reqwest::Client::new()
        .get(format!("{base}/rooms/{room}/messages"))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// The meeting lines the loca holds.
pub(super) async fn meeting_lines(base: &str, room: &str) -> Vec<Value> {
    history(base, room)
        .await
        .into_iter()
        .filter(|m| {
            m["kind"] == "call"
                && m["text"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("Meeting · "))
        })
        .collect()
}
