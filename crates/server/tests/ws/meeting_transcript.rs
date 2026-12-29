//! A Meeting's transcript through the real server (MEET-9): lines stored then shown, who reads them, the extension's fence, an agent's pull, a named wake, Summarize and Strike, with fake media and scribe processes.
use protocol::media::CallId;
use protocol::scribe::FromScribe;

use super::meeting_agents::{agent_frame, agent_member, listen};
use super::meeting_kit::*;
use super::moderation_kit::none_within;
use super::scribe_kit::FakeScribe;
use super::*;

/// A loca opened by the Master with Meeting and its Transcript on.
async fn transcript_room(base: &str, room: &str) {
    let created = super::moderation_kit::post(
        base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": room, "extensions": ["notes", "meeting", "transcript"]}),
    )
    .await;
    assert_eq!(created.status(), 201, "create {room}");
}

/// An agent of the loca, connected as a kit connects: its principal,
/// session and loca socket.
async fn agent_in(base: &str, port: u16, room: &str, name: &str) -> (String, String, Socket) {
    let session = agent_member(base, room, name).await;
    let ws = listen(port, room, &session).await;
    (principal(base, &session).await, session, ws)
}

async fn get(base: &str, path: &str, session: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .get(format!("{base}{path}"))
        .header("x-session-token", session)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

async fn read(base: &str, path: &str, session: &str) -> Value {
    let (status, body) = get(base, path, session).await;
    assert_eq!(status, 200, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

async fn post_as(base: &str, room: &str, session: &str, body: Value) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("{base}/rooms/{room}/messages"))
        .header("x-session-token", session)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// The next `meeting_text` line of `kind` on the audio socket.
async fn text_line(ws: &mut Socket, kind: &str) -> Value {
    let frame = frame_where(ws, |v| {
        v["t"] == "meeting_text"
            && v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["kind"] == kind)
    })
    .await;
    frame["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["kind"] == kind)
        .cloned()
        .unwrap()
}

/// A said line from scribe for occupant 1 of `seat`.
fn said(call: &CallId, seat: u64, text: &str) -> FromScribe {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    FromScribe::Said {
        call: call.clone(),
        seat: seat as u8,
        n: 1,
        from_ms: now,
        to_ms: now + 800,
        text: text.into(),
    }
}

fn texts(page: &Value) -> Vec<String> {
    page["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            format!(
                "{}:{}",
                l["kind"].as_str().unwrap(),
                l["text"].as_str().unwrap()
            )
        })
        .collect()
}

/// A transcribed meeting at `desk`: Ayşe seated and Deniz watching on
/// their audio channels; the transcript is on.
struct Meeting {
    port: u16,
    base: String,
    media: FakeMedia,
    scribe: FakeScribe,
    ayse: String,
    deniz: String,
    a: Socket,
    d: Socket,
    seat: u64,
    call: CallId,
    started_at: Value,
    _ayse_loca: Socket,
    _deniz_loca: Socket,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

impl Meeting {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let media = FakeMedia::start().await;
        let scribe = FakeScribe::start().await;
        let (port, guard) = server(&dir, &media, &[scribe.env()]).await;
        let base = format!("http://127.0.0.1:{port}");
        transcript_room(&base, "desk").await;
        media.until("hello", |held| held.hellos >= 1).await;
        scribe.until("hello", |heard| heard.hellos >= 1).await;
        let (ayse, ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
        let (deniz, deniz_loca) = seated_member(&base, port, "desk", "meet-deniz").await;
        let (mut a, _) = audio(port, &ayse).await;
        let (mut d, _) = audio(port, &deniz).await;
        let seat = join(&mut a, "desk", "page-ayse").await;
        // Deniz has the loca open: the sweep makes them a watcher.
        frame(&mut d, "meeting_roster").await;
        let roster = frame_where(&mut a, |v| {
            v["t"] == "meeting_roster" && v["transcript"]["transcriber"] == "up"
        })
        .await;
        assert_eq!(roster["transcript"]["state"], "off");
        let call = media.call();
        Self {
            port,
            base,
            media,
            scribe,
            ayse,
            deniz,
            a,
            d,
            seat,
            call,
            started_at: roster["started_at"].clone(),
            _ayse_loca: ayse_loca,
            _deniz_loca: deniz_loca,
            _guard: guard,
            _dir: dir,
        }
    }

    async fn turn_on(&mut self) {
        send(
            &mut self.a,
            serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": true}),
        )
        .await;
        // The line and the roster that says it, in either order.
        let (mut line, mut roster) = (None, None);
        while line.is_none() || roster.is_none() {
            let v = frame_where(&mut self.a, |v| {
                v["t"] == "meeting_text"
                    || v["t"] == "meeting_roster" && v["transcript"]["state"] == "on"
            })
            .await;
            if v["t"] == "meeting_roster" {
                roster = Some(v);
            } else if v["lines"][0]["kind"] == "on" {
                line = Some(v["lines"][0].clone());
            }
        }
        assert_eq!(line.unwrap()["name"], "meet-ayse");
        assert_eq!(roster.unwrap()["transcript"]["by"], "meet-ayse");
        let call = self.call.clone();
        self.scribe
            .until("listen", |heard| heard.listening.contains_key(&call))
            .await;
    }

    fn text_path(&self) -> String {
        format!("/rooms/desk/transcript?meeting={}", self.started_at)
    }
}

#[tokio::test]
async fn a_transcript_is_stored_then_shown_to_the_meeting_and_read_by_the_loca_only() {
    let mut m = Meeting::start().await;
    m.turn_on().await;
    let call = m.call.clone();
    m.media
        .until("the tap", |held| {
            held.received.contains(&protocol::media::ToMedia::Tap {
                call: call.clone(),
                on: true,
            })
        })
        .await;
    m.scribe
        .say(said(&m.call, m.seat, "Bence cuma günü çıkalım."));
    let line = text_line(&mut m.a, "said").await;
    assert_eq!(line["name"], "meet-ayse");
    // Deniz has the loca open: the same line reaches the meeting's audience.
    let seen = text_line(&mut m.d, "said").await;
    assert_eq!(seen["id"], line["id"]);
    // Stored: the loca reads it; a person not seated there is turned away
    // by the loca's door, exactly as from its messages.
    let page = read(&m.base, &m.text_path(), &m.deniz).await;
    assert_eq!(texts(&page), ["on:", "said:Bence cuma günü çıkalım."]);
    assert_eq!(page["ended"], false);
    super::moderation_kit::create_room(&m.base, "plain").await;
    let (outsider, _out_loca) = seated_member(&m.base, m.port, "plain", "meet-out").await;
    let refused = get(&m.base, &m.text_path(), &outsider).await;
    let chat = get(&m.base, "/rooms/desk/messages", &outsider).await;
    assert_eq!(refused, chat, "the loca's own door, as for its messages");
    assert_ne!(refused.0, 200);
    // Pause: the tap empties, scribe stops, a line says who.
    send(
        &mut m.d,
        serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": false}),
    )
    .await;
    let error = frame(&mut m.d, "meeting_error").await;
    assert_eq!(error["code"], "not_seated", "only someone seated pauses");
    // One change a second per person.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    send(
        &mut m.a,
        serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": false}),
    )
    .await;
    text_line(&mut m.a, "paused").await;
    let call = m.call.clone();
    m.scribe
        .until("stop", |heard| !heard.listening.contains_key(&call))
        .await;
    m.scribe.say(said(&m.call, m.seat, "duyulmamalı"));
    none_within(&mut m.a, 400, |v| v["t"] == "meeting_text").await;
    let page = read(&m.base, &m.text_path(), &m.deniz).await;
    assert_eq!(texts(&page).len(), 3, "on, said, paused: {page}");
}

/// DATA-8: the extension off refuses every read and pauses the running
/// transcript within the sweep; back on, the same lines are there and
/// nothing turned itself on again.
#[tokio::test]
async fn the_extension_off_refuses_reads_pauses_the_meeting_and_deletes_nothing() {
    let mut m = Meeting::start().await;
    m.turn_on().await;
    m.scribe.say(said(&m.call, m.seat, "ilk söz"));
    text_line(&mut m.a, "said").await;
    let off = reqwest::Client::new()
        .delete(format!("{}/rooms/desk/extensions/transcript", m.base))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap();
    assert!(off.status().is_success(), "{}", off.text().await.unwrap());
    let paused = text_line(&mut m.a, "paused").await;
    assert_eq!(paused["text"], "extension_off");
    let call = m.call.clone();
    m.media
        .until("the tap emptied", |held| {
            held.received.contains(&protocol::media::ToMedia::Tap {
                call: call.clone(),
                on: false,
            })
        })
        .await;
    let (status, body) = get(&m.base, &m.text_path(), &m.deniz).await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("transcript"), "{body}");
    let (status, _) = get(&m.base, "/rooms/desk/transcript?after=0", &m.deniz).await;
    assert_eq!(status, 403);
    send(
        &mut m.a,
        serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": true}),
    )
    .await;
    assert_eq!(frame(&mut m.a, "meeting_error").await["code"], "off");
    let on = reqwest::Client::new()
        .put(format!("{}/rooms/desk/extensions/transcript", m.base))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap();
    assert!(on.status().is_success());
    let page = read(&m.base, &m.text_path(), &m.deniz).await;
    assert_eq!(
        texts(&page),
        ["on:", "said:ilk söz", "paused:extension_off"],
        "the same lines, and it stays paused"
    );
}

/// The kit's pull at a wake (§4.6) reads only what was said while the
/// agent sat in; saying its name wakes it alone, and the line shows whom it
/// woke (2b).
#[tokio::test]
async fn an_agent_pulls_what_was_said_while_it_sat_in_and_its_name_wakes_it_alone() {
    let mut m = Meeting::start().await;
    let (bot_id, bot_session, mut bot_ws) = agent_in(&m.base, m.port, "desk", "backend").await;
    let (_, _, mut other_ws) = agent_in(&m.base, m.port, "desk", "infra").await;
    m.turn_on().await;
    m.scribe.say(said(&m.call, m.seat, "önce"));
    text_line(&mut m.a, "said").await;
    send(&mut m.a, agent_frame("desk", &bot_id, true)).await;
    // The stretch's line (the roster may come before or after it).
    assert_eq!(
        text_line(&mut m.a, "agent_in").await["principal_id"],
        bot_id.as_str()
    );
    m.scribe.say(said(
        &m.call,
        m.seat,
        "Peki backend'e soralım, 412 merged mi?",
    ));
    let line = text_line(&mut m.a, "said").await;
    assert_eq!(line["named"], serde_json::json!(["backend"]), "the chip");
    let named = wait_for(&mut bot_ws, |v| v["t"] == "meeting_named").await;
    assert_eq!(named["agent"], bot_id.as_str());
    assert_eq!(named["line"]["id"], line["id"]);
    assert_eq!(
        named["before"].as_array().unwrap().len(),
        1,
        "the line before it: {named}"
    );
    none_within(&mut other_ws, 400, |v| v["t"] == "meeting_named").await;
    none_within(&mut m._ayse_loca, 300, |v| v["t"] == "meeting_named").await;
    // One act on an agent every 3 s per person (MEET-8).
    tokio::time::sleep(std::time::Duration::from_millis(3_000)).await;
    send(&mut m.a, agent_frame("desk", &bot_id, false)).await;
    text_line(&mut m.a, "agent_out").await;
    m.scribe.say(said(&m.call, m.seat, "sonra"));
    text_line(&mut m.a, "said").await;
    // The agent's own session reads its stretch; a person's is empty.
    let pulled = read(
        &m.base,
        "/rooms/desk/transcript?after=0&seated=me",
        &bot_session,
    )
    .await;
    assert_eq!(
        texts(&pulled),
        ["said:Peki backend'e soralım, 412 merged mi?"]
    );
    let cursor = pulled["cursor"].as_u64().unwrap();
    let again = read(
        &m.base,
        &format!("/rooms/desk/transcript?after={cursor}&seated=me"),
        &bot_session,
    )
    .await;
    assert!(again["lines"].as_array().unwrap().is_empty());
    let other = read(
        &m.base,
        "/rooms/desk/transcript?after=0&seated=me",
        &m.deniz,
    )
    .await;
    assert!(
        other["lines"].as_array().unwrap().is_empty(),
        "a person was never brought in"
    );
}

/// Summarize (PROTO-12, widened): a person's message to an agent naming an
/// ended meeting of the loca with a transcript keeps the mark; the agent's
/// answer replies to that message, never to the end line (CALL-3).
#[tokio::test]
async fn summarize_keeps_the_mark_of_an_ended_transcribed_meeting_and_its_answer_lands() {
    let mut m = Meeting::start().await;
    let (_, bot, _bot_ws) = agent_in(&m.base, m.port, "desk", "backend").await;
    m.turn_on().await;
    m.scribe.say(said(&m.call, m.seat, "karar: cuma çıkıyoruz"));
    text_line(&mut m.a, "said").await;
    send(
        &mut m.a,
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    )
    .await;
    let ended = {
        let mut line = None;
        for _ in 0..100 {
            line = meeting_lines(&m.base, "desk").await.pop();
            if line.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        line.expect("the end line of a one-person transcribed meeting")
    };
    assert_eq!(ended["meeting"], m.started_at, "the line opens its text");
    let page = read(&m.base, &m.text_path(), &m.deniz).await;
    assert_eq!(page["ended"], true);
    let ask = |meeting: Value| {
        serde_json::json!({"sender": "x", "sender_type": "user", "target": "backend",
            "text": "@backend please summarize the meeting", "meeting": meeting})
    };
    let (status, kept) = post_as(&m.base, "desk", &m.deniz, ask(m.started_at.clone())).await;
    assert_eq!(status, 201, "{kept}");
    assert_eq!(kept["meeting"], m.started_at, "{kept}");
    assert_eq!(
        kept["summarize"], true,
        "the server says it is a Summarize: {kept}"
    );
    // Nothing of these is read aloud, so neither is answered in parts.
    for quiet in [&kept, &ended] {
        assert!(quiet.get("parts").is_none(), "{quiet}");
    }
    // Not to an agent who may not enter this loca, nor from an agent.
    super::moderation_kit::create_room(&m.base, "plain").await;
    let (_, far, _far_ws) = agent_in(&m.base, m.port, "plain", "far-bot").await;
    let mut to_far = ask(m.started_at.clone());
    to_far["target"] = "far-bot".into();
    let (status, not_kept) = post_as(&m.base, "desk", &m.deniz, to_far).await;
    assert_eq!(status, 201);
    assert!(
        not_kept.get("meeting").is_none() && not_kept.get("summarize").is_none(),
        "an agent of another loca: {not_kept}"
    );
    let mut by_agent = ask(m.started_at.clone());
    by_agent["sender_type"] = "agent".into();
    let (status, _) = post_as(&m.base, "desk", &far, by_agent.clone()).await;
    assert_ne!(
        status, 201,
        "an agent of another loca cannot post here at all"
    );
    let (_, no_text) = post_as(&m.base, "desk", &m.deniz, ask(serde_json::json!(12345))).await;
    assert!(
        no_text.get("meeting").is_none(),
        "no such meeting: {no_text}"
    );
    let (status, answer) = post_as(
        &m.base,
        "desk",
        &bot,
        serde_json::json!({"sender": "backend", "sender_type": "agent", "target": "meet-deniz",
            "text": "Decided: ship on Friday.", "reply_to": kept["id"],
            "meeting": m.started_at}),
    )
    .await;
    assert_eq!(status, 201, "{answer}");
    assert!(
        answer.get("meeting").is_none() && answer.get("summarize").is_none(),
        "an agent never keeps the mark"
    );
    let (status, _) = post_as(
        &m.base,
        "desk",
        &bot,
        serde_json::json!({"sender": "backend", "sender_type": "agent",
            "text": "on the line", "reply_to": ended["id"]}),
    )
    .await;
    assert_eq!(
        status, 400,
        "a reply to the end line is still refused (CALL-3)"
    );
    let _ = &m.ayse;
}

/// Strike (2b): a speaker clears their own line within a day; nobody else
/// can.
#[tokio::test]
async fn only_the_speaker_strikes_their_own_line() {
    let mut m = Meeting::start().await;
    m.turn_on().await;
    m.scribe.say(said(&m.call, m.seat, "bunu söylemedim"));
    let line = text_line(&mut m.a, "said").await;
    let path = format!("{}/rooms/desk/transcript?line={}", m.base, line["id"]);
    let strike = |session: String| {
        let path = path.clone();
        async move {
            reqwest::Client::new()
                .delete(path)
                .header("x-session-token", session)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    assert_eq!(strike(m.deniz.clone()).await, 403);
    assert_eq!(strike(m.ayse.clone()).await, 200);
    let struck = frame_where(&mut m.a, |v| {
        v["t"] == "meeting_text" && v["lines"][0]["struck"] == true
    })
    .await;
    assert_eq!(struck["lines"][0]["text"], "");
    let page = read(&m.base, &m.text_path(), &m.deniz).await;
    assert_eq!(texts(&page), ["on:", "said:"]);
}

/// MEET-9: the roster never claims a protection before scribe holds it.
/// While scribe has not confirmed, a person who asked to be left out is
/// `leaving_out` (not `left_out`) and a pause is `pausing` with the state
/// still `on`; scribe's confirmation turns each into the real thing.
#[tokio::test]
async fn a_leave_out_and_a_pause_show_in_force_only_once_scribe_confirms() {
    let mut m = Meeting::start().await;
    m.turn_on().await;
    let me = principal(&m.base, &m.ayse).await;
    m.scribe.hold(true);
    send(
        &mut m.a,
        serde_json::json!({"t": "meeting_leave_out", "room": "desk", "out": true}),
    )
    .await;
    let pending = frame_where(&mut m.a, |v| {
        v["t"] == "meeting_roster" && v["transcript"]["leaving_out"][0] == me.as_str()
    })
    .await;
    assert_eq!(pending["transcript"]["left_out"], serde_json::json!([]));
    let (call, seat) = (m.call.clone(), m.seat as u8);
    m.scribe
        .until("the seat in out", |heard| {
            heard
                .listening
                .get(&call)
                .is_some_and(|(out, _)| *out == vec![seat])
        })
        .await;
    none_within(&mut m.a, 600, |v| {
        v["t"] == "meeting_roster" && v["transcript"]["left_out"][0] == me.as_str()
    })
    .await;
    m.scribe.hold(false);
    let confirmed = frame_where(&mut m.a, |v| {
        v["t"] == "meeting_roster" && v["transcript"]["left_out"][0] == me.as_str()
    })
    .await;
    assert!(
        confirmed["transcript"].get("leaving_out").is_none(),
        "{confirmed}"
    );
    // A pause: `pausing`, still `on`, until scribe confirms its stop. Deniz takes a seat and pauses
    // (Ayşe turned it on less than a second ago: one change a second per person).
    join(&mut m.d, "desk", "page-deniz").await;
    m.scribe.hold(true);
    send(
        &mut m.d,
        serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": false}),
    )
    .await;
    let pausing = frame_where(&mut m.a, |v| {
        v["t"] == "meeting_roster" && v["transcript"]["pausing"] == true
    })
    .await;
    assert_eq!(pausing["transcript"]["state"], "on");
    m.scribe
        .until("stop", |heard| !heard.listening.contains_key(&call))
        .await;
    none_within(&mut m.a, 600, |v| {
        v["t"] == "meeting_roster" && v["transcript"]["state"] == "paused"
    })
    .await;
    m.scribe.hold(false);
    // The roster says paused, and `meetings` that the transcript is no longer on, in either order.
    let summary_off = |v: &Value| {
        v["t"] == "meetings"
            && v["rooms"].as_array().is_some_and(|r| {
                r.iter()
                    .any(|x| x["room"] == "desk" && x["transcript"] == false)
            })
    };
    let (mut paused, mut summary) = (None, None);
    while paused.is_none() || summary.is_none() {
        let v = frame_where(&mut m.a, |v| {
            (v["t"] == "meeting_roster" && v["transcript"]["state"] == "paused") || summary_off(v)
        })
        .await;
        if v["t"] == "meetings" {
            summary = Some(v);
        } else {
            paused = Some(v);
        }
    }
    let paused = paused.unwrap();
    assert!(paused["transcript"].get("pausing").is_none(), "{paused}");
}
