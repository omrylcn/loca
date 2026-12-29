//! An agent's answer read aloud in a Meeting (MEET-13): from an Ask or a spoken name to every seated page, stopped by anyone or by talk, silent where the Outbox let it out, and its echo in nobody's transcript; the real server, a fake media process and a fake scribe.
use protocol::media::CallId;
use protocol::scribe::FromScribe;

use super::meeting_agents::{agent_frame, agent_member, agents_are, listen};
use super::meeting_kit::*;
use super::moderation_kit::{master, next, none_within, post};
use super::scribe_kit::FakeScribe;
use super::*;

const WORDS: &str = "The build is green and Kerem can merge it today.";

/// Two people in the meeting of `desk`, an agent brought in, and a member
/// who has the loca open and is not in the meeting.
struct Desk {
    base: String,
    port: u16,
    media: FakeMedia,
    scribe: FakeScribe,
    ada: String,
    a: Socket,
    d: Socket,
    /// kerem's: in the loca, not in the meeting.
    k: Socket,
    seat: u64,
    bot: String,
    bot_id: String,
    bot_ws: Socket,
    _locas: Vec<Socket>,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

async fn desk() -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let scribe = FakeScribe::start().await;
    let (port, guard) = server(&dir, &media, &[scribe.env()]).await;
    let base = format!("http://127.0.0.1:{port}");
    let created = post(
        &base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": "desk", "extensions": ["meeting", "transcript"]}),
    )
    .await;
    assert_eq!(created.status(), 201);
    media.until("hello", |held| held.hellos >= 1).await;
    scribe.until("hello", |heard| heard.hellos >= 1).await;
    let (ada, ada_loca) = seated_member(&base, port, "desk", "voice-ada").await;
    let (deniz, deniz_loca) = seated_member(&base, port, "desk", "voice-deniz").await;
    let (kerem, kerem_loca) = seated_member(&base, port, "desk", "voice-kerem").await;
    let bot = agent_member(&base, "desk", "backend").await;
    let bot_id = principal(&base, &bot).await;
    let bot_ws = listen(port, "desk", &bot).await;
    let (mut a, ready) = audio(port, &ada).await;
    let offered = ready["features"].as_array().expect("features");
    assert!(offered.iter().any(|f| f == "meeting_voice"), "{ready}");
    let (mut d, _) = audio(port, &deniz).await;
    let (k, _) = audio(port, &kerem).await;
    let seat = join(&mut a, "desk", "page-ada").await;
    join(&mut d, "desk", "page-deniz").await;
    send(&mut a, agent_frame("desk", &bot_id, true)).await;
    agents_are(&mut a, "desk", &[&bot_id]).await;
    Desk {
        base,
        port,
        media,
        scribe,
        ada,
        a,
        d,
        k,
        seat,
        bot,
        bot_id,
        bot_ws,
        _locas: vec![ada_loca, deniz_loca, kerem_loca],
        _guard: guard,
        _dir: dir,
    }
}

async fn voice(ws: &mut Socket, pred: impl Fn(&Value) -> bool) -> Value {
    frame_where(ws, |v| v["t"] == "meeting_voice" && pred(v)).await
}

fn of_the_voice(v: &Value) -> bool {
    v["t"]
        .as_str()
        .is_some_and(|t| t.starts_with("meeting_voice"))
}

fn heard(message: &Value, on: bool) -> Value {
    serde_json::json!({"t": "meeting_voice_heard", "room": "desk", "message": message, "on": on})
}

fn stop(message: &Value) -> Value {
    serde_json::json!({"t": "meeting_voice_stop", "room": "desk", "message": message})
}

fn talk(on: bool) -> Value {
    serde_json::json!({"t": "meeting_voice_talk", "room": "desk", "on": on})
}

fn wall() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.unwrap().as_millis() as u64
}

impl Desk {
    /// The id of a message posted as `session`.
    async fn posts(&self, session: &str, body: Value) -> Value {
        let sent = post(
            &self.base,
            "/rooms/desk/messages",
            ("x-session-token", session),
            body,
        )
        .await;
        let status = sent.status().as_u16();
        let v: Value = sent.json().await.unwrap_or(Value::Null);
        assert_eq!(status, 201, "{v}");
        v["id"].clone()
    }

    /// ada asks the agent from the meeting's panel.
    async fn asks(&self) -> Value {
        let ask = serde_json::json!({"sender": "x", "sender_type": "user", "target": "backend",
            "text": "@backend how is it?", "meeting": true});
        self.posts(&self.ada, ask).await
    }

    async fn answers(&self, ask: &Value, text: &str) -> Value {
        let answer = serde_json::json!({"sender": "x", "sender_type": "agent",
            "target": "voice-ada", "text": text, "reply_to": ask});
        self.posts(&self.bot, answer).await
    }

    /// A part of the agent's answer: more of it follows.
    async fn answers_in_part(&self, ask: &Value, text: &str) -> Value {
        let part = serde_json::json!({"sender": "x", "sender_type": "agent",
            "target": "voice-ada", "text": text, "reply_to": ask, "more": true});
        self.posts(&self.bot, part).await
    }

    /// Both pages begin to read `message`, or are done with it.
    async fn both(&mut self, message: &Value, on: bool) {
        for ws in [&mut self.a, &mut self.d] {
            send(ws, heard(message, on)).await;
        }
    }

    /// What the agent says waits for approval from now on; the Master's
    /// session, who approves it.
    async fn outbox_holds_the_agent(&self) -> String {
        let client = reqwest::Client::new();
        let rules = client
            .put(format!("{}/building/settings", self.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({"coworker_rules": true}))
            .send();
        assert!(rules.await.unwrap().status().is_success());
        let master = master(&self.base).await;
        let path = format!("{}/people/{}/outbox-policy", self.base, self.bot_id);
        let always = client
            .put(path)
            .header("x-session-token", &master)
            .json(&serde_json::json!({"policy": "always"}))
            .send();
        assert!(always.await.unwrap().status().is_success());
        master
    }

    /// The agent answers and its message is held: the hold's id.
    async fn held(&self, ask: &Value, text: &str) -> i64 {
        let held = post(
            &self.base,
            "/rooms/desk/messages",
            ("x-session-token", &self.bot),
            serde_json::json!({"sender": "x", "sender_type": "agent", "target": "voice-ada",
                "text": text, "reply_to": ask}),
        )
        .await;
        let held: Value = held.json().await.unwrap();
        held["hold_id"].as_i64().unwrap_or_else(|| panic!("{held}"))
    }

    async fn approves(&self, master: &str, id: i64) {
        let path = format!("/outbox/{id}/approve");
        let header = ("x-session-token", master);
        let out = post(&self.base, &path, header, serde_json::json!({})).await;
        assert!(out.status().is_success());
    }

    /// An answer both pages are reading.
    async fn speaking(&mut self) -> Value {
        let ask = self.asks().await;
        let answer = self.answers(&ask, WORDS).await;
        for ws in [&mut self.a, &mut self.d] {
            voice(ws, |v| v["speaking"]["message"] == answer).await;
            send(ws, heard(&answer, true)).await;
        }
        answer
    }

    async fn transcribing(&mut self) -> CallId {
        let on = serde_json::json!({"t": "meeting_transcript", "room": "desk", "on": true});
        frame_where(&mut self.d, |v| {
            v["t"] == "meeting_roster" && v["transcript"]["transcriber"] == "up"
        })
        .await;
        send(&mut self.a, on).await;
        let call = self.media.call();
        self.scribe
            .until("listen", |heard| heard.listening.contains_key(&call))
            .await;
        call
    }

    /// Scribe turned what ada's seat said from `from` to `to` into text.
    fn said(&self, call: &CallId, (from, to): (u64, u64), text: &str) {
        self.scribe.say(FromScribe::Said {
            call: call.clone(),
            seat: self.seat as u8,
            n: 1,
            from_ms: from,
            to_ms: to,
            text: text.into(),
        });
    }

    /// The next transcript line of what a person said or did not get in.
    async fn line(&mut self) -> Value {
        let spoken = |v: &Value| matches!(v["lines"][0]["kind"].as_str(), Some("said" | "gap"));
        let frame = frame_where(&mut self.a, |v| v["t"] == "meeting_text" && spoken(v)).await;
        frame["lines"][0].clone()
    }
}

#[tokio::test]
async fn an_answer_is_read_by_the_seated_pages_only_and_its_words_are_sent_once() {
    let mut m = desk().await;
    let ask = m.asks().await;
    let answer = m.answers(&ask, WORDS).await;
    let row = serde_json::json!({"agent": m.bot_id, "name": "backend", "message": answer});
    let waiting = voice(&mut m.a, |_| true).await;
    assert_eq!(
        waiting,
        serde_json::json!({"t": "meeting_voice", "room": "desk", "waiting": [row]})
    );
    let mut spoken = row.clone();
    spoken["text"] = WORDS.into();
    for ws in [&mut m.a, &mut m.d] {
        let starts = voice(ws, |v| v["speaking"].is_object()).await;
        assert_eq!(
            starts,
            serde_json::json!({"t": "meeting_voice", "room": "desk", "speaking": spoken})
        );
        send(ws, heard(&answer, true)).await;
    }
    // Somebody comes in meanwhile: who speaks, before any roster, no words.
    send(
        &mut m.k,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-kerem"}),
    )
    .await;
    let first = frame_where(&mut m.k, |v| {
        of_the_voice(v) || v["t"] == "meeting_roster" && v["people"].as_array().unwrap().len() == 3
    })
    .await;
    assert_eq!(
        first,
        serde_json::json!({"t": "meeting_voice", "room": "desk", "speaking": row})
    );
    send(&mut m.a, heard(&answer, false)).await;
    send(&mut m.d, heard(&answer, false)).await;
    let over = voice(&mut m.d, |v| v["ended"].is_object()).await;
    assert_eq!(over["ended"]["why"], "read", "{over}");
    assert!(over.get("speaking").is_none());
}

#[tokio::test]
async fn a_third_answer_raises_a_hand_and_anyone_seated_gives_it_the_word() {
    let mut m = desk().await;
    // ada talks: no answer starts meanwhile. A refusal says that it arrived.
    send(&mut m.a, talk(true)).await;
    let elsewhere = serde_json::json!({"t": "meeting_voice_word", "room": "nowhere", "message": 1});
    assert_eq!(answer_of(&mut m.a, elsewhere).await, "not_seated");
    let mut answers = Vec::new();
    for text in [
        WORDS,
        WORDS,
        "@voice-ada, **two tests** failed.\n\nBoth in Calls.",
    ] {
        let ask = m.asks().await;
        answers.push(m.answers(&ask, text).await);
    }
    let third = answers[2].clone();
    let hand = serde_json::json!({"agent": m.bot_id, "name": "backend", "message": third,
        "topic": "two tests failed."});
    let raised = voice(&mut m.d, |v| v["hands"].is_array()).await;
    assert_eq!(raised["hands"], serde_json::json!([hand]), "{raised}");
    assert_eq!(raised["ended"]["why"], "unread", "{raised}");
    // Nobody outside the meeting gives the word.
    let word = serde_json::json!({"t": "meeting_voice_word", "room": "desk", "message": third});
    assert_eq!(answer_of(&mut m.k, word.clone()).await, "not_seated");
    // Said again: a page's word that its person talks holds ten seconds.
    send(&mut m.a, talk(true)).await;
    send(&mut m.d, word).await;
    let next = voice(&mut m.a, |v| v["waiting"][0]["message"] == third).await;
    assert!(next.get("hands").is_none(), "{next}");
    send(&mut m.a, talk(false)).await;
    let spoken = voice(&mut m.a, |v| v["speaking"].is_object()).await;
    assert_eq!(spoken["speaking"]["message"], third, "{spoken}");
    assert!(spoken["speaking"]["text"].is_string(), "{spoken}");
}

#[tokio::test]
async fn who_is_not_in_the_meeting_hears_nothing_and_stops_nothing() {
    let mut m = desk().await;
    let answer = m.speaking().await;
    for frame in [stop(&answer), talk(true), heard(&answer, true)] {
        assert_eq!(answer_of(&mut m.k, frame).await, "not_seated");
    }
    none_within(&mut m.k, 500, of_the_voice).await;
    // The agent hears nothing of it either: it has no part in its reading.
    none_within(&mut m.bot_ws, 300, of_the_voice).await;
    send(&mut m.d, stop(&answer)).await;
    let over = voice(&mut m.a, |v| v["ended"].is_object()).await;
    assert_eq!(
        over,
        serde_json::json!({"t": "meeting_voice", "room": "desk", "ended": {
            "agent": m.bot_id, "name": "backend", "message": answer,
            "why": "stopped", "by": "voice-deniz"}})
    );
}

/// The code a frame was refused with.
async fn answer_of(ws: &mut Socket, frame: Value) -> String {
    let sent = frame["t"].clone();
    send(ws, frame).await;
    let refused = frame_where(ws, |v| v["t"] == "meeting_error" && v["for"] == sent).await;
    refused["code"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_person_who_talks_ends_it_and_a_muted_one_does_not() {
    let mut m = desk().await;
    let answer = m.speaking().await;
    let mute = serde_json::json!({"t": "meeting_mute", "room": "desk", "muted": true});
    send(&mut m.d, mute).await;
    send(&mut m.d, talk(true)).await;
    none_within(&mut m.a, 700, |v| of_the_voice(v) && v["ended"].is_object()).await;
    send(&mut m.a, talk(true)).await;
    let over = voice(&mut m.d, |v| v["ended"].is_object()).await;
    assert_eq!(over["ended"]["why"], "talk", "{over}");
    assert_eq!(over["ended"]["message"], answer);
}

#[tokio::test]
async fn an_answer_the_outbox_let_out_is_text() {
    let mut m = desk().await;
    let master = m.outbox_holds_the_agent().await;
    let ask = m.asks().await;
    let id = m.held(&ask, WORDS).await;
    m.approves(&master, id).await;
    next(&mut m._locas[0], |v| {
        v["t"] == "msg" && v["message"]["text"] == WORDS
    })
    .await;
    none_within(&mut m.a, 1_500, of_the_voice).await;
}

#[tokio::test]
async fn an_answer_in_parts_is_read_part_by_part_and_the_agent_works_between() {
    let mut m = desk().await;
    let ask = m.asks().await;
    // The question says to the agent that this server reads parts.
    let asked = next(&mut m.bot_ws, |v| {
        v["t"] == "msg" && v["message"]["id"] == ask
    })
    .await;
    assert_eq!(asked["message"]["parts"], true, "{asked}");
    let part = m.answers_in_part(&ask, "Checking the last run.").await;
    let limit = voice(&mut m.a, |v| v["speaking"]["message"] == part).await;
    assert_eq!(limit["speaking"]["limit_ms"], 15_000, "{limit}");
    voice(&mut m.d, |v| v["speaking"]["message"] == part).await;
    m.both(&part, true).await;
    m.both(&part, false).await;
    let row = serde_json::json!({"agent": m.bot_id, "name": "backend", "message": part});
    let between = voice(&mut m.a, |v| v["ended"].is_object()).await;
    assert_eq!(between["working"], serde_json::json!([row]), "{between}");
    assert_eq!(between["ended"]["why"], "read", "{between}");
    // Somebody who comes in now hears who works, before any roster.
    let joins = serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-kerem"});
    send(&mut m.k, joins).await;
    let first = frame_where(&mut m.k, of_the_voice).await;
    assert_eq!(
        first,
        serde_json::json!({"t": "meeting_voice", "room": "desk", "working": [row]})
    );
    let answer = m.answers(&ask, WORDS).await;
    let spoken = voice(&mut m.d, |v| v["speaking"]["message"] == answer).await;
    assert_eq!(spoken["speaking"]["text"], WORDS);
    assert!(spoken.get("working").is_none(), "{spoken}");
    // The whole of it is one speech: Stop on its first part ends it.
    send(&mut m.d, stop(&part)).await;
    let over = voice(&mut m.a, |v| v["ended"]["why"] == "stopped").await;
    assert_eq!(over["ended"]["message"], answer, "{over}");
}

#[tokio::test]
async fn a_part_that_waited_for_approval_ends_the_speech_unread() {
    let mut m = desk().await;
    let ask = m.asks().await;
    let part = m.answers_in_part(&ask, "Checking the last run.").await;
    voice(&mut m.a, |v| v["speaking"]["message"] == part).await;
    m.both(&part, false).await;
    voice(&mut m.a, |v| v["working"].is_array()).await;
    voice(&mut m.d, |v| v["working"].is_array()).await;
    let master = m.outbox_holds_the_agent().await;
    let id = m.held(&ask, WORDS).await;
    // The row clears for everyone as it is held, not only for who asked.
    for ws in [&mut m.d, &mut m.a] {
        let over = voice(ws, |v| v.get("working").is_none()).await;
        assert_eq!(
            over,
            serde_json::json!({"t": "meeting_voice", "room": "desk"})
        );
    }
    // Let out, the answer is nobody's to hear.
    m.approves(&master, id).await;
    none_within(&mut m.a, 1_500, of_the_voice).await;
}

#[tokio::test]
async fn a_name_said_over_a_part_stops_what_the_agent_was_still_at() {
    let mut m = desk().await;
    let call = m.transcribing().await;
    let at = wall();
    m.said(&call, (at, at + 900), "Backend, how is the build?");
    next(&mut m.bot_ws, |v| v["t"] == "meeting_named").await;
    let says = |text: &str, more: bool| {
        serde_json::json!({"sender": "x",
        "sender_type": "agent", "target": "voice-ada", "text": text, "more": more})
    };
    let part = m.posts(&m.bot, says("Checking the last run.", true)).await;
    voice(&mut m.a, |v| v["speaking"]["message"] == part).await;
    m.both(&part, true).await;
    let at = wall();
    let stop = "Backend, stop, I will look at it myself later.";
    m.said(&call, (at, at + 1_800), stop);
    let over = voice(&mut m.a, |v| v["ended"].is_object()).await;
    assert_eq!(over["ended"]["why"], "talk", "{over}");
    // The same words called the agent again: a question of its own.
    next(&mut m.bot_ws, |v| v["t"] == "meeting_named").await;
    m.posts(&m.bot, says(WORDS, false)).await;
    none_within(&mut m.a, 1_500, of_the_voice).await;
    let anew = m.posts(&m.bot, says("Stopped.", false)).await;
    voice(&mut m.a, |v| v["speaking"]["message"] == anew).await;
}

#[tokio::test]
async fn only_an_agent_keeps_more_and_only_where_meeting_is_on() {
    let mut m = desk().await;
    let more = |kind: &str| serde_json::json!({"sender": "x", "sender_type": kind, "text": "wait", "more": true});
    let stored = |id: Value| {
        let base = m.base.clone();
        async move {
            let all = history(&base, "desk").await;
            all.into_iter().find(|v| v["id"] == id).unwrap()
        }
    };
    let kept = m.posts(&m.bot, more("agent")).await;
    assert_eq!(stored(kept).await["more"], true);
    // A person's, also one that calls itself an agent.
    for kind in ["user", "agent"] {
        let dropped = m.posts(&m.ada, more(kind)).await;
        assert!(stored(dropped).await.get("more").is_none(), "{kind}");
    }
    let off = reqwest::Client::new()
        .put(format!("{}/rooms/desk/extensions", m.base))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({"enabled": ["notes"]}))
        .send();
    assert!(off.await.unwrap().status().is_success());
    let dropped = m.posts(&m.bot, more("agent")).await;
    assert!(
        stored(dropped).await.get("more").is_none(),
        "Meeting is off"
    );
    none_within(&mut m.a, 500, of_the_voice).await;
}

#[tokio::test]
async fn an_agent_taken_out_while_it_speaks_is_silent_within_a_second() {
    let mut m = desk().await;
    let answer = m.speaking().await;
    // Its own later message to the same question is text.
    send(&mut m.d, agent_frame("desk", &m.bot_id, false)).await;
    let bound = Duration::from_secs(1);
    let over = frame_within(&mut m.a, bound, |v| {
        of_the_voice(v) && v["ended"].is_object()
    })
    .await;
    assert_eq!(over["ended"]["why"], "left", "{over}");
    assert_eq!(over["ended"]["message"], answer);
}

#[tokio::test]
async fn a_name_said_aloud_is_answered_aloud_and_the_echo_is_nobodys_line() {
    let mut m = desk().await;
    let call = m.transcribing().await;
    let at = wall();
    m.said(&call, (at, at + 900), "Backend, how is the build?");
    assert_eq!(m.line().await["named"], serde_json::json!(["backend"]));
    let called = next(&mut m.bot_ws, |v| v["t"] == "meeting_named").await;
    assert_eq!(called["parts"], true, "{called}");
    let words = "Backend here: the build is green and Kerem can merge it.";
    let answer = serde_json::json!({"sender": "x", "sender_type": "agent",
        "target": "voice-ada", "text": words});
    let answer = m.posts(&m.bot, answer).await;
    voice(&mut m.a, |v| v["speaking"]["message"] == answer).await;
    for ws in [&mut m.a, &mut m.d] {
        send(ws, heard(&answer, true)).await;
    }
    // ada's loudspeaker, heard by ada's microphone.
    let at = wall();
    m.said(&call, (at, at + 1_800), "backend here the build is green");
    let gap = m.line().await;
    assert_eq!(
        (&gap["kind"], &gap["text"]),
        (&"gap".into(), &"echo".into())
    );
    assert_eq!(gap["name"], "voice-ada");
    // It woke nobody, and it did not stop the agent.
    none_within(&mut m.bot_ws, 500, |v| v["t"] == "meeting_named").await;
    // Told once; then ada's own words, which do both.
    m.said(&call, (at, at + 1_800), "kerem can merge it");
    let own = "Backend, wait, what about the slow tests from yesterday?";
    m.said(&call, (at + 100, at + 1_900), own);
    let line = m.line().await;
    assert_eq!(
        (&line["kind"], &line["text"]),
        (&"said".into(), &own.into())
    );
    // The answer said that name too; this line is ada's, and calls the agent.
    assert_eq!(line["named"], serde_json::json!(["backend"]));
    next(&mut m.bot_ws, |v| v["t"] == "meeting_named").await;
    let over = voice(&mut m.d, |v| v["ended"].is_object()).await;
    assert_eq!(over["ended"]["why"], "talk", "{over}");
}

#[tokio::test]
async fn a_page_that_returns_hears_how_it_stands_and_one_that_left_is_not_waited_for() {
    let mut m = desk().await;
    let answer = m.speaking().await;
    // ada's page breaks off and comes back under the same name.
    let (mut back, _) = audio(m.port, &m.ada).await;
    std::mem::swap(&mut m.a, &mut back);
    drop(back);
    let again = serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ada",
        "replace": true});
    send(&mut m.a, again).await;
    let stands = voice(&mut m.a, |_| true).await;
    assert_eq!(stands["speaking"]["message"], answer, "{stands}");
    assert!(stands["speaking"].get("text").is_none(), "{stands}");
    // Only deniz's page still reads: when it is done, so is the answer.
    send(&mut m.d, heard(&answer, false)).await;
    let over = voice(&mut m.a, |v| v["ended"].is_object()).await;
    assert_eq!(over["ended"]["why"], "read", "{over}");
}
