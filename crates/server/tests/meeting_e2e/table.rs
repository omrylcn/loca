//! One loca's people in an end-to-end Meeting test: their sessions, their audio channel, and the signalling their browser does on it.
//!
//! A person's page answers every `meeting_offer` with a new str0m connection (one send line, eleven
//! receive slots), drops it on `meeting_reset` or `meeting_left`, and keeps every frame it was sent.
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use futures_util::{FutureExt, SinkExt, StreamExt};
use loca_media::test_support::{Peer, PeerOpts, Transport};
use serde_json::Value;
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest, http::HeaderValue, Message as WsMessage,
};

use super::kit::{self, MediaProcess, ServerProcess, ROOT, STUCK};
use super::voices::{Line, Voices};

pub type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub struct Person {
    pub name: String,
    /// Their own member key; `None` for the Master, who takes sessions with the root key.
    pub key: Option<String>,
    pub session: String,
    pub principal: String,
    /// The loca whose meeting the person joins.
    pub room: String,
    /// The page's id, made once per page load.
    pub conn: String,
    ws: Option<Socket>,
    /// The person's open loca: a newcomer to a meeting must hold a seat there.
    loca: Option<Socket>,
    /// Every frame of the audio channel, with when it came; a closed socket is `{"t": "closed"}`.
    pub frames: Vec<(Instant, Value)>,
    /// Frames before this one were taken by a wait.
    cursor: usize,
    pub seat: Option<u8>,
    pub seat_key: Option<String>,
    pub transport: Transport,
    /// The page answers offers; one that never does is a page stuck before its answer.
    pub answers: bool,
    /// The page keeps its connection after `meeting_left`, as a page that ignores it: what it still
    /// hears or sends shows what media does.
    pub keeps_connection: bool,
    /// The page takes a shared screen: it says so as it joins, and is offered the two video lines.
    pub screen: bool,
    /// The connection sends nothing (a muted page that stops its microphone).
    pub silent: bool,
    /// The page's microphone mute; a muted page sends `meeting_mute` before it answers an offer.
    pub muted: bool,
    pub hand: bool,
    /// When the last `meeting_join` left the page, when its seat, its offer came and it was answered.
    pub join_sent: Option<Instant>,
    pub joined_at: Option<Instant>,
    pub offer_at: Option<Instant>,
    pub answer_at: Option<Instant>,
}

impl Person {
    /// Frames of type `t` received so far.
    pub fn count(&self, t: &str) -> usize {
        self.frames.iter().filter(|(_, v)| v["t"] == t).count()
    }

    pub fn online(&self) -> bool {
        self.ws.is_some()
    }
}

/// A Building with media, one loca with Meeting on, and its people. Dropped in order: the clients, then
/// room-server, then media, then the directory.
pub struct Table {
    pub voices: Voices,
    pub people: Vec<Person>,
    pub room: String,
    pub server: Option<ServerProcess>,
    pub media: Option<MediaProcess>,
    /// Where offers are answered over ICE-TCP; media's address, kept across its restarts.
    pub media_addr: SocketAddr,
    pub dir: tempfile::TempDir,
}

async fn connect(port: u16, path: &str, session: &str) -> Socket {
    try_connect(port, path, session).await.expect("websocket")
}

async fn try_connect(
    port: u16,
    path: &str,
    session: &str,
) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
    let mut request = format!("ws://127.0.0.1:{port}{path}")
        .into_client_request()
        .expect("request");
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&format!("loca.v1, loca.session.{session}")).expect("header"),
    );
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

/// The page's answer is a browser's: twelve audio lines, the first sending, the eleven others receiving.
fn assert_browser_answer(answer: &str, screen: bool) {
    let mut lines: Vec<&str> = answer.split("m=").skip(1).collect();
    let video = lines.split_off(lines.len().min(12));
    assert_eq!(lines.len(), 12, "{answer}");
    assert!(lines.iter().all(|l| l.starts_with("audio ")), "{answer}");
    assert_eq!(video.len(), if screen { 2 } else { 0 }, "{answer}");
    assert!(video.iter().all(|l| l.starts_with("video ")), "{answer}");
    assert!(
        lines[0].contains("a=sendonly") || lines[0].contains("a=sendrecv"),
        "the first line sends: {answer}"
    );
    assert!(
        lines[1..].iter().all(|l| l.contains("a=recvonly")),
        "eleven receive slots: {answer}"
    );
}

impl Table {
    /// Media, room-server on it, and the loca `room` with Meeting on.
    pub async fn open(room: &str) -> Table {
        Table::open_with(room, &[]).await
    }

    pub async fn open_with(room: &str, env: &[(&str, &str)]) -> Table {
        let dir = tempfile::tempdir().expect("test directory");
        let media = MediaProcess::start(dir.path());
        let server = ServerProcess::start(dir.path(), env).await;
        kit::meeting_loca(&server.base(), room).await;
        let table = Table {
            voices: Voices::start(),
            people: Vec::new(),
            room: room.into(),
            media_addr: media.addr(),
            server: Some(server),
            media: Some(media),
            dir,
        };
        table.until_media_linked().await;
        table
    }

    pub fn base(&self) -> String {
        self.server.as_ref().expect("room-server runs").base()
    }

    pub fn port(&self) -> u16 {
        self.server.as_ref().expect("room-server runs").port
    }

    pub fn media(&self) -> &MediaProcess {
        self.media.as_ref().expect("media runs")
    }

    /// Waits until room-server's control connection is media's controller.
    pub async fn until_media_linked(&self) {
        let by = Instant::now() + STUCK;
        while !self.media().status().controller {
            assert!(Instant::now() < by, "room-server never reached media");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn add(
        &mut self,
        name: &str,
        key: Option<String>,
        session: String,
        principal: String,
    ) -> usize {
        self.people.push(Person {
            name: name.into(),
            key,
            session,
            principal,
            room: self.room.clone(),
            conn: format!("page-{name}"),
            ws: None,
            loca: None,
            frames: Vec::new(),
            cursor: 0,
            seat: None,
            seat_key: None,
            transport: Transport::Udp,
            answers: true,
            keeps_connection: false,
            screen: false,
            silent: false,
            muted: false,
            hand: false,
            join_sent: None,
            joined_at: None,
            offer_at: None,
            answer_at: None,
        });
        self.people.len() - 1
    }

    /// The Master, seated in the loca, their audio channel open.
    pub async fn master(&mut self) -> usize {
        let base = self.base();
        let session = kit::session(&base, ("x-admin-token", ROOT), "master").await;
        let principal = kit::principal(&base, &session).await;
        let me = self.add("master", None, session, principal);
        self.seat(me, &self.room.clone()).await;
        self.open_audio(me).await;
        me
    }

    /// A new member invited and seated in the loca, their audio channel open.
    pub async fn member(&mut self, name: &str) -> usize {
        self.member_of(name, &self.room.clone()).await
    }

    /// A new member invited and seated in `room`, their audio channel open.
    pub async fn member_of(&mut self, name: &str, room: &str) -> usize {
        let base = self.base();
        let key = kit::member(&base, name).await;
        let session = kit::session(&base, ("x-room-token", &key), name).await;
        let principal = kit::principal(&base, &session).await;
        let me = self.add(name, Some(key), session, principal);
        self.people[me].room = room.into();
        kit::invite(&base, room, name).await;
        self.seat(me, room).await;
        self.open_audio(me).await;
        me
    }

    /// The same person on a second page (another device or tab), its audio channel open.
    pub async fn another_page(&mut self, of: usize) -> usize {
        let p = &self.people[of];
        let (name, key, session, principal) = (
            p.name.clone(),
            p.key.clone(),
            p.session.clone(),
            p.principal.clone(),
        );
        let room = p.room.clone();
        let me = self.add(&name, key, session, principal);
        self.people[me].room = room;
        self.people[me].conn = format!("page-{name}-2");
        self.open_audio(me).await;
        me
    }

    /// Opens the loca and keeps it open: the person's seat there.
    pub async fn seat(&mut self, me: usize, room: &str) {
        let mut loca = connect(
            self.port(),
            &format!("/ws?room={room}"),
            &self.people[me].session,
        )
        .await;
        tokio::time::timeout(STUCK, async {
            loop {
                match loca.next().await {
                    Some(Ok(WsMessage::Text(text))) => {
                        let v: Value = serde_json::from_str(&text).expect("json");
                        if v["t"] == "history" {
                            return;
                        }
                    }
                    Some(Ok(_)) => {}
                    other => panic!("the loca socket ended before history: {other:?}"),
                }
            }
        })
        .await
        .expect("seated in the loca");
        self.people[me].loca = Some(loca);
    }

    /// A new session for the person, as a page does after room-server restarted.
    pub async fn new_session(&mut self, me: usize) {
        let base = self.base();
        let session = match &self.people[me].key {
            Some(key) => kit::session(&base, ("x-room-token", key), &self.people[me].name).await,
            None => kit::session(&base, ("x-admin-token", ROOT), "master").await,
        };
        self.people[me].session = session;
    }

    /// Opens the person's audio channel again after room-server restarted, with a new session if the
    /// old one is refused, as the page signs in again; its `ready`, and whether it took a new session.
    pub async fn reopen_audio(&mut self, me: usize) -> (Value, bool) {
        let port = self.port();
        let refused = try_connect(port, "/audio/ws", &self.people[me].session)
            .await
            .is_err();
        if refused {
            self.new_session(me).await;
        }
        (self.open_audio(me).await, refused)
    }

    /// Opens the person's audio channel; its `ready`.
    pub async fn open_audio(&mut self, me: usize) -> Value {
        let ws = connect(self.port(), "/audio/ws", &self.people[me].session).await;
        self.people[me].ws = Some(ws);
        self.people[me].cursor = self.people[me].frames.len();
        let ready = self.next(me, "ready", |v| v["t"] == "ready").await;
        self.next(me, "meetings", |v| v["t"] == "meetings").await;
        ready
    }

    /// Closes the person's audio channel, as a page that goes away.
    pub fn close_audio(&mut self, me: usize) {
        self.people[me].ws = None;
    }

    pub async fn send(&mut self, me: usize, v: Value) {
        let ws = self.people[me]
            .ws
            .as_mut()
            .expect("the audio channel is open");
        ws.send(WsMessage::Text(v.to_string().into()))
            .await
            .expect("send on the audio channel");
    }

    /// `meeting_join` as the page sends it: with its seat, key, mute and hand when it had a seat.
    pub async fn join(&mut self, me: usize) {
        let p = &self.people[me];
        let mut join = serde_json::json!({"t": "meeting_join", "room": p.room, "conn": p.conn});
        if p.screen {
            join["screen"] = true.into();
        }
        if let (Some(seat), Some(key)) = (p.seat, &p.seat_key) {
            join["seat"] = seat.into();
            join["key"] = key.clone().into();
            join["muted"] = p.muted.into();
            join["hand"] = p.hand.into();
        }
        self.people[me].join_sent = Some(Instant::now());
        self.send(me, join).await;
    }

    /// Joins and waits for the seat; its number.
    pub async fn seated(&mut self, me: usize) -> u8 {
        self.join(me).await;
        let joined = self
            .next(me, "meeting_joined", |v| {
                v["t"] == "meeting_joined" || v["t"] == "meeting_error" || v["t"] == "meeting_left"
            })
            .await;
        assert_eq!(
            joined["t"], "meeting_joined",
            "{}: {joined}",
            self.people[me].name
        );
        joined["seat"].as_u64().expect("seat") as u8
    }

    /// Joins and waits for the refusal; its code.
    pub async fn refused(&mut self, me: usize) -> String {
        self.join(me).await;
        let error = self
            .next(me, "a refusal", |v| {
                v["t"] == "meeting_error" || v["t"] == "meeting_joined"
            })
            .await;
        assert_eq!(error["t"], "meeting_error", "{error}");
        error["code"].as_str().expect("code").into()
    }

    pub async fn mute(&mut self, me: usize, muted: bool) -> Instant {
        self.people[me].muted = muted;
        let room = self.people[me].room.clone();
        self.send(
            me,
            serde_json::json!({"t": "meeting_mute", "room": room, "muted": muted}),
        )
        .await;
        Instant::now()
    }

    /// Reads every frame waiting on every audio channel and does what the page does with it; reads the
    /// open locas too, so they stay open.
    pub async fn poll(&mut self) {
        for me in 0..self.people.len() {
            while let Some(loca) = self.people[me].loca.as_mut() {
                match loca.next().now_or_never() {
                    None => break,
                    Some(Some(Ok(WsMessage::Ping(data)))) => {
                        if loca.send(WsMessage::Pong(data)).await.is_err() {
                            self.people[me].loca = None;
                        }
                    }
                    Some(Some(Ok(_))) => {}
                    Some(Some(Err(_)) | None) => self.people[me].loca = None,
                }
            }
            loop {
                let Some(ws) = self.people[me].ws.as_mut() else {
                    break;
                };
                let Some(next) = ws.next().now_or_never() else {
                    break;
                };
                match next {
                    Some(Ok(WsMessage::Text(text))) => {
                        let v: Value = serde_json::from_str(&text).expect("json frame");
                        self.take(me, &v).await;
                        self.people[me].frames.push((Instant::now(), v));
                    }
                    Some(Ok(WsMessage::Ping(data))) => {
                        if ws.send(WsMessage::Pong(data)).await.is_err() {
                            self.closed(me);
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => self.closed(me),
                    Some(Ok(_)) => {}
                }
            }
        }
    }

    fn closed(&mut self, me: usize) {
        let p = &mut self.people[me];
        p.ws = None;
        p.frames
            .push((Instant::now(), serde_json::json!({"t": "closed"})));
    }

    /// What the page does with a frame.
    async fn take(&mut self, me: usize, v: &Value) {
        match v["t"].as_str().unwrap_or_default() {
            "meeting_joined" => {
                let p = &mut self.people[me];
                p.joined_at = Some(Instant::now());
                p.seat = v["seat"].as_u64().map(|s| s as u8);
                p.seat_key = v["key"].as_str().map(str::to_string);
            }
            "meeting_offer" if self.people[me].answers => {
                let p = &mut self.people[me];
                p.offer_at = Some(Instant::now());
                let seat = p.seat.expect("an offer comes after meeting_joined");
                let opts = PeerOpts {
                    transport: p.transport,
                    screen: p.screen,
                    ..PeerOpts::default()
                };
                let (peer, answer) = Peer::answer_with(
                    seat,
                    v["sdp"].as_str().expect("offer sdp"),
                    self.media_addr,
                    opts,
                );
                assert_browser_answer(&answer, p.screen);
                let (silent, muted) = (p.silent, p.muted);
                self.voices.remove(me);
                self.voices.put(me, peer);
                self.voices.speaking(me, !silent);
                if muted {
                    self.send(
                        me,
                        serde_json::json!({"t": "meeting_mute", "room": v["room"], "muted": true}),
                    )
                    .await;
                }
                self.send(
                    me,
                    serde_json::json!({"t": "meeting_answer", "room": v["room"], "n": v["n"], "sdp": answer}),
                )
                .await;
                self.people[me].answer_at = Some(Instant::now());
            }
            "meeting_reset" => {
                self.voices.remove(me);
            }
            "meeting_left" => {
                if !self.people[me].keeps_connection {
                    self.voices.remove(me);
                }
                let p = &mut self.people[me];
                p.seat = None;
                p.seat_key = None;
            }
            _ => {}
        }
    }

    /// Runs the pages until `done` holds of them and their connections; fails after `within`.
    pub async fn until(
        &mut self,
        what: &str,
        within: Duration,
        mut done: impl FnMut(&Table, &Line) -> bool,
    ) {
        let started = Instant::now();
        loop {
            self.poll().await;
            {
                let line = self.voices.line();
                if done(self, &line) {
                    return;
                }
                assert!(
                    started.elapsed() < within,
                    "not reached within {within:?}: {what}; {}",
                    line.summary(started)
                );
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Runs the pages for `long`, a span the rule under test names.
    pub async fn run_for(&mut self, long: Duration) {
        let until = Instant::now() + long;
        self.until("time passing", long + STUCK, |_, _| Instant::now() >= until)
            .await;
    }

    /// The next frame on the person's channel, after those already taken, that `pred` accepts.
    pub async fn next(&mut self, me: usize, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        self.next_within(me, what, STUCK, pred).await
    }

    pub async fn next_within(
        &mut self,
        me: usize,
        what: &str,
        within: Duration,
        pred: impl Fn(&Value) -> bool,
    ) -> Value {
        let name = format!("{}: {what}", self.people[me].name);
        let mut found = None;
        self.until(&name, within, |t, _| {
            let p = &t.people[me];
            found = p.frames[p.cursor..]
                .iter()
                .position(|(_, v)| pred(v))
                .map(|i| p.cursor + i);
            found.is_some()
        })
        .await;
        let at = found.expect("found");
        self.people[me].cursor = at + 1;
        self.people[me].frames[at].1.clone()
    }

    /// Everyone in `people` hears every other one: `n` packets sent from now on.
    pub async fn all_hear_all(&mut self, people: &[usize], n: usize) {
        let from = Instant::now();
        let what = format!("{people:?} hear each other");
        self.until(&what, STUCK, |_, line| line.all_hear_all(people, from, n))
            .await;
    }

    /// Kills room-server and starts it again on the same database and media socket.
    pub async fn restart_server(&mut self) {
        self.server = None;
        self.poll().await;
        let server = ServerProcess::start(self.dir.path(), &[]).await;
        self.server = Some(server);
    }
}
