//! An agent with a Meeting's stage (MEET-12): who gives it and to whom, who may show, who sees it, what a view may hold and what ends it; the real server, its audio channel, its loca sockets and a fake media process.
use reqwest::Method;

use super::meeting_agents::{agent_frame, agent_member, agents_are, listen};
use super::meeting_kit::*;
use super::moderation_kit::{moderate, next, none_within, post};
use super::*;

/// Two people in the meeting of `desk`, one loca member outside it, and an
/// agent brought in.
struct Desk {
    base: String,
    port: u16,
    ada: String,
    deniz: String,
    kerem: String,
    a: Socket,
    d: Socket,
    k: Socket,
    /// kerem's page on the loca.
    k_loca: super::moderation_kit::Socket,
    bot: String,
    bot_id: String,
    bot_ws: Socket,
    _locas: Vec<super::moderation_kit::Socket>,
    media: FakeMedia,
    guard: ServerGuard,
    dir: tempfile::TempDir,
}

async fn desk() -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ada, ada_loca) = seated_member(&base, port, "desk", "stage-ada").await;
    let (deniz, deniz_loca) = seated_member(&base, port, "desk", "stage-deniz").await;
    let (kerem, k_loca) = seated_member(&base, port, "desk", "stage-kerem").await;
    let bot = agent_member(&base, "desk", "stage-bot").await;
    let bot_id = principal(&base, &bot).await;
    let bot_ws = listen(port, "desk", &bot).await;
    let (mut a, _) = audio(port, &ada).await;
    let (mut d, _) = audio(port, &deniz).await;
    let (k, _) = audio(port, &kerem).await;
    join(&mut a, "desk", "page-ada").await;
    join(&mut d, "desk", "page-deniz").await;
    send(&mut a, agent_frame("desk", &bot_id, true)).await;
    agents_are(&mut a, "desk", &[&bot_id]).await;
    Desk {
        base,
        port,
        ada,
        deniz,
        kerem,
        a,
        d,
        k,
        k_loca,
        bot,
        bot_id,
        bot_ws,
        _locas: vec![ada_loca, deniz_loca],
        media,
        guard,
        dir,
    }
}

fn give(agent: &str) -> Value {
    serde_json::json!({"t": "meeting_stage_give", "room": "desk", "agent": agent})
}

fn take() -> Value {
    serde_json::json!({"t": "meeting_stage_take", "room": "desk"})
}

fn view(title: &str, body: &str) -> Value {
    serde_json::json!({"kind": "markdown", "title": title, "body": body})
}

/// The stage's route as `session` (none: nobody signed in) calls it.
async fn call(base: &str, method: Method, session: Option<&str>, body: String) -> (u16, String) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{base}/rooms/desk/meeting/stage"))
        .header("content-type", "application/json")
        .body(body);
    if let Some(session) = session {
        request = request.header("x-session-token", session);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

impl Desk {
    async fn show(&self, body: Value) -> (u16, String) {
        call(&self.base, Method::POST, Some(&self.bot), body.to_string()).await
    }

    /// ada gives the agent the stage; both people and the agent hear it.
    async fn staged() -> Desk {
        let mut desk = desk().await;
        assert_eq!(answer(&mut desk.a, give(&desk.bot_id)).await, "ok");
        stage(&mut desk.d, |v| v["agent"] == desk.bot_id.as_str()).await;
        next(&mut desk.bot_ws, |v| v["t"] == "meeting_stage_given").await;
        desk
    }
}

async fn stage(ws: &mut Socket, pred: impl Fn(&Value) -> bool) -> Value {
    frame_where(ws, |v| v["t"] == "meeting_stage" && pred(v)).await
}

fn of_the_stage(v: &Value) -> bool {
    v["t"]
        .as_str()
        .is_some_and(|t| t.starts_with("meeting_stage"))
}

#[tokio::test]
async fn a_person_gives_the_screen_the_agent_is_told_once_and_only_the_meeting_sees_its_view() {
    let mut m = desk().await;
    // Nobody shows before it is given.
    let (status, no) = m.show(view("Early", "x")).await;
    assert_eq!(status, 403, "{no}");
    // A person outside the meeting gives it to nobody.
    assert_eq!(answer(&mut m.k, give(&m.bot_id)).await, "not_seated");
    assert_eq!(answer(&mut m.a, give(&m.bot_id)).await, "ok");
    let heard = stage(&mut m.d, |_| true).await;
    assert_eq!(
        heard,
        serde_json::json!({"t": "meeting_stage", "room": "desk", "agent": m.bot_id,
            "name": "stage-bot", "by": "stage-ada"})
    );
    let told = next(&mut m.bot_ws, |v| v["t"] == "meeting_stage_given").await;
    assert_eq!(
        (&told["agent"], &told["by"], &told["by_principal"]),
        (
            &m.bot_id.as_str().into(),
            &"stage-ada".into(),
            &principal(&m.base, &m.ada).await.into()
        )
    );
    // Pressed again by both: the agent is not woken again.
    assert_eq!(answer(&mut m.a, give(&m.bot_id)).await, "ok");
    assert_eq!(answer(&mut m.d, give(&m.bot_id)).await, "ok");

    let (status, why) = m.show(view("The fix", "- one\n- two")).await;
    assert_eq!((status, why.as_str()), (204, ""));
    let want = view("The fix", "- one\n- two");
    for ws in [&mut m.a, &mut m.d] {
        let seen = stage(ws, |v| v["view"].is_object()).await;
        assert_eq!(seen["view"], want);
    }
    // One who joins later sees it at once; before that they heard nothing,
    // on their channel or their loca page.
    none_within(&mut m.k, 700, of_the_stage).await;
    none_within(&mut m.k_loca, 200, of_the_stage).await;
    none_within(&mut m.bot_ws, 200, of_the_stage).await;
    send(
        &mut m.k,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-kerem"}),
    )
    .await;
    let first = frame_where(&mut m.k, |v| {
        v["t"] == "meeting_roster" && v["people"].as_array().unwrap().len() == 3 || of_the_stage(v)
    })
    .await;
    assert_eq!(first["view"], want, "before the roster it is in");

    // It lives in memory: the loca's history and its text hold none of it.
    let kept = format!("{:?}", history(&m.base, "desk").await);
    assert!(!kept.contains("The fix") && !kept.contains("- one"));
    let db = std::fs::read(m.dir.path().join("moderation.db")).unwrap();
    let wal = std::fs::read(m.dir.path().join("moderation.db-wal")).unwrap_or_default();
    for bytes in [db, wal] {
        assert!(!bytes.windows(7).any(|w| w == b"The fix"), "not on disk");
    }
}

#[tokio::test]
async fn nobody_but_the_agent_with_the_stage_shows_or_ends_a_view_whatever_their_rank() {
    let mut m = Desk::staged().await;
    // Another agent of the same loca, seated in the loca but not the meeting.
    let other = agent_member(&m.base, "desk", "stage-other").await;
    let other_id = principal(&m.base, &other).await;
    let _other_ws = listen(m.port, "desk", &other).await;
    // An agent of another loca.
    meeting_room(&m.base, "hall").await;
    let far = agent_member(&m.base, "hall", "stage-far").await;
    let far_id = principal(&m.base, &far).await;
    let _far_ws = listen(m.port, "hall", &far).await;
    let master = super::moderation_kit::master(&m.base).await;
    let body = view("Mine", "x").to_string();
    let mut said = std::collections::BTreeSet::new();
    for who in [&m.ada, &m.deniz, &m.kerem, &other, &master] {
        for method in [Method::POST, Method::DELETE] {
            let (status, why) = call(&m.base, method, Some(who), body.clone()).await;
            assert_eq!(status, 403, "{why}");
            said.insert(why);
        }
    }
    assert_eq!(said.len(), 1, "one answer, which tells nothing: {said:?}");
    // The door refuses these before the stage is asked.
    for who in [Some(far.as_str()), Some("not-a-session"), None] {
        for method in [Method::POST, Method::DELETE] {
            let (status, _) = call(&m.base, method, who, body.clone()).await;
            assert!((401..=404).contains(&status), "{who:?}: {status}");
        }
    }
    // Neither of the other agents can be given it, nor can a person.
    let deniz_id = principal(&m.base, &m.deniz).await;
    assert_eq!(answer(&mut m.d, take()).await, "ok");
    for who in [&other_id, &far_id, &deniz_id] {
        assert_eq!(answer(&mut m.a, give(who)).await, "forbidden", "{who}");
    }
}

#[tokio::test]
async fn it_is_taken_back_by_anyone_seated_or_given_up_by_the_agent_and_wakes_nobody() {
    let mut m = Desk::staged().await;
    assert_eq!(m.show(view("One", "x")).await.0, 204);
    assert_eq!(answer(&mut m.k, take()).await, "not_seated");
    assert_eq!(answer(&mut m.d, take()).await, "ok");
    let over = stage(&mut m.a, |v| v.get("agent").is_none()).await;
    assert_eq!(
        over,
        serde_json::json!({"t": "meeting_stage", "room": "desk", "by": "stage-deniz"})
    );
    assert_eq!(m.show(view("Two", "x")).await.0, 403);
    none_within(&mut m.bot_ws, 500, of_the_stage).await;

    let mut m = Desk::staged().await;
    let (status, _) = call(&m.base, Method::DELETE, Some(&m.bot), String::new()).await;
    assert_eq!(status, 204);
    let over = stage(&mut m.d, |v| v.get("agent").is_none()).await;
    assert!(over.get("by").is_none(), "{over}");
}

#[tokio::test]
async fn a_view_is_text_within_its_limits() {
    let mut m = Desk::staged().await;
    let raw = |body: String| call(&m.base, Method::POST, Some(&m.bot), body);
    let big = "x".repeat(64 * 1024);
    for (name, body, want) in [
        ("no JSON", "<html>".to_string(), 400),
        ("no kind", r#"{"title":"T","body":"x"}"#.into(), 400),
        (
            "HTML kind",
            r#"{"kind":"html","title":"T","body":"x"}"#.into(),
            400,
        ),
        (
            "an extra field",
            r#"{"kind":"text","title":"T","body":"x","url":"x"}"#.into(),
            400,
        ),
        ("no title", view(" ", "x").to_string(), 400),
        ("a long title", view(&"t".repeat(121), "x").to_string(), 400),
        ("a turned title", view("a\u{202E}b", "x").to_string(), 400),
        ("empty", view("T", " \n").to_string(), 400),
        ("too long", view("T", &format!("{big}x")).to_string(), 400),
        ("far too long", view("T", &big.repeat(5)).to_string(), 413),
    ] {
        let (status, why) = raw(body).await;
        assert_eq!(status, want, "{name}: {why}");
        assert!(!why.contains("xxxx"), "{name}: nothing sent comes back");
    }
    none_within(&mut m.a, 300, |v| v["view"].is_object()).await;
    // The largest view passes; markup is text; hidden characters are shown.
    let hostile = "<script>alert(1)</script> ![p](https://example.invalid/p.png) a\u{202E}b\u{0}";
    assert_eq!(m.show(view("Large", &big)).await.0, 204);
    assert_eq!(m.show(view("<b>T</b>", hostile)).await.0, 204);
    let seen = stage(&mut m.d, |v| v["view"]["title"] == "<b>T</b>").await;
    assert_eq!(
        seen["view"]["body"],
        "<script>alert(1)</script> ![p](https://example.invalid/p.png) a⟨U+202E⟩b⟨U+0000⟩"
    );
}

#[tokio::test]
async fn a_shared_screen_and_an_agents_view_never_stand_together() {
    let mut m = desk().await;
    // Pages that take a shared screen come back in place of the first ones.
    let (deniz_id, bot_id) = (principal(&m.base, &m.deniz).await, m.bot_id.clone());
    let (mut d, _) = audio(m.port, &m.deniz).await;
    send(&mut d, serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "big-deniz", "screen": true, "replace": true})).await;
    frame(&mut d, "meeting_joined").await;
    connect(&mut d, "desk").await;
    let second = agent_member(&m.base, "desk", "stage-bot-2").await;
    let second_id = principal(&m.base, &second).await;
    let _second_ws = listen(m.port, "desk", &second).await;
    send(&mut d, agent_frame("desk", &second_id, true)).await;
    agents_are(&mut m.a, "desk", &[&bot_id, &second_id]).await;
    let share = |on: bool| serde_json::json!({"t": "meeting_screen", "room": "desk", "on": on});
    assert_eq!(answer(&mut m.a, give(&bot_id)).await, "ok");
    assert_eq!(m.show(view("Mine", "x")).await.0, 204);
    assert_eq!(answer(&mut d, share(true)).await, "ok");
    let over = stage(&mut m.a, |v| v.get("agent").is_none()).await;
    assert_eq!(over["by"], "stage-deniz");
    frame_where(&mut m.a, |v| {
        v["t"] == "meeting_roster" && v["screen"] == deniz_id.as_str()
    })
    .await;
    assert_eq!(m.show(view("Mine", "x")).await.0, 403);
    assert_eq!(answer(&mut m.a, give(&second_id)).await, "sharing");
    assert_eq!(answer(&mut d, share(false)).await, "ok");
    assert_eq!(answer(&mut m.a, give(&second_id)).await, "ok");
}

#[tokio::test]
async fn two_people_who_press_at_once_wake_one_agent_once() {
    let mut m = desk().await;
    let second = agent_member(&m.base, "desk", "stage-bot-2").await;
    let second_id = principal(&m.base, &second).await;
    let mut second_ws = listen(m.port, "desk", &second).await;
    send(&mut m.d, agent_frame("desk", &second_id, true)).await;
    agents_are(&mut m.d, "desk", &[&m.bot_id, &second_id]).await;
    let (one, two) = (give(&m.bot_id), give(&second_id));
    let (first, other) = tokio::join!(answer(&mut m.a, one), answer(&mut m.d, two));
    let mut codes = [first.as_str(), other.as_str()];
    codes.sort_unstable();
    assert_eq!(codes, ["ok", "sharing"]);
    let (winner, loser) = if first == "ok" {
        (&mut m.bot_ws, &mut second_ws)
    } else {
        (&mut second_ws, &mut m.bot_ws)
    };
    next(winner, |v| v["t"] == "meeting_stage_given").await;
    none_within(loser, 500, of_the_stage).await;
}

#[tokio::test]
async fn the_view_ends_when_its_agent_is_taken_out_muted_or_kicked_or_its_loca_turns_meeting_off() {
    let mut m = Desk::staged().await;
    assert_eq!(m.show(view("One", "x")).await.0, 204);
    let over = |v: &Value| v.get("agent").is_none();
    // Taken out of the meeting (by the other person: one act a person and
    // agent every 3 s).
    send(&mut m.d, agent_frame("desk", &m.bot_id, false)).await;
    stage(&mut m.a, over).await;
    assert_eq!(m.show(view("Two", "x")).await.0, 403);

    // Meeting turned off: the meeting stays, the view does not.
    let mut m = Desk::staged().await;
    let set = |on: &[&str]| {
        reqwest::Client::new()
            .put(format!("{}/rooms/desk/extensions", m.base))
            .header("x-admin-token", ROOT)
            .json(&serde_json::json!({ "enabled": on }))
            .send()
    };
    assert_eq!(set(&["notes"]).await.unwrap().status(), 200);
    stage(&mut m.a, over).await;
    assert_eq!(m.show(view("Two", "x")).await.0, 403);
    assert_eq!(answer(&mut m.a, give(&m.bot_id)).await, "off");

    // Muted, or kicked out of the loca: out of the meeting, its view too.
    for act in ["mute", "kick"] {
        let mut m = Desk::staged().await;
        moderate(&m.base, "desk", act, "stage-bot").await;
        stage(&mut m.a, over).await;
        agents_are(&mut m.a, "desk", &[]).await;
    }
}

#[tokio::test]
async fn an_agent_whose_messages_wait_for_approval_neither_gets_the_screen_nor_shows() {
    let mut m = desk().await;
    let put = |path: String, body: Value| {
        reqwest::Client::new()
            .put(format!("{}{path}", m.base))
            .header("x-admin-token", ROOT)
            .json(&body)
            .send()
    };
    let rules = put(
        "/building/settings".into(),
        serde_json::json!({"coworker_rules": true}),
    );
    assert!(rules.await.unwrap().status().is_success());
    // With no coworker, its approver is the Master, signed in.
    let master = super::moderation_kit::master(&m.base).await;
    let policy = |to: &str| {
        reqwest::Client::new()
            .put(format!("{}/people/{}/outbox-policy", m.base, m.bot_id))
            .header("x-session-token", &master)
            .json(&serde_json::json!({ "policy": to }))
            .send()
    };
    assert!(policy("always").await.unwrap().status().is_success());
    assert_eq!(answer(&mut m.a, give(&m.bot_id)).await, "held");
    none_within(&mut m.bot_ws, 500, of_the_stage).await;
    assert!(policy("free").await.unwrap().status().is_success());
    assert_eq!(answer(&mut m.a, give(&m.bot_id)).await, "ok");
    assert_eq!(m.show(view("One", "x")).await.0, 204);
    // Held from now on: its view ends, and it shows nothing more.
    assert!(policy("always").await.unwrap().status().is_success());
    stage(&mut m.a, |v| v["view"].is_object()).await;
    stage(&mut m.a, |v| v.get("agent").is_none()).await;
    assert_eq!(m.show(view("Two", "x")).await.0, 403);
}

#[tokio::test]
async fn an_agent_not_connected_is_not_given_the_screen_and_a_restart_keeps_no_view() {
    let mut m = Desk::staged().await;
    let body = view("One", "x").to_string();
    // Another agent of the meeting, whose listener is gone.
    let second = agent_member(&m.base, "desk", "stage-bot-2").await;
    let second_id = principal(&m.base, &second).await;
    let mut second_ws = listen(m.port, "desk", &second).await;
    send(&mut m.d, agent_frame("desk", &second_id, true)).await;
    agents_are(&mut m.a, "desk", &[&m.bot_id, &second_id]).await;
    assert_eq!(answer(&mut m.a, take()).await, "ok");
    second_ws.close(None).await.unwrap();
    // The server sees the listener go in its own time; the first give after
    // that is `away`. One before it is taken back.
    let gone = async {
        while answer(&mut m.a, give(&second_id)).await != "away" {
            answer(&mut m.a, take()).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), gone)
        .await
        .expect("away once its listener is gone");
    drop(m);

    let m = Desk::staged().await;
    assert_eq!(m.show(view("One", "x")).await.0, 204);
    let Desk {
        port,
        a,
        bot_ws,
        bot,
        media,
        guard,
        dir,
        d,
        k,
        k_loca,
        _locas,
        ..
    } = m;
    // The server restarts: the agents and their view are gone with it.
    drop((a, d, k, k_loca, bot_ws, _locas, guard));
    wait_for_server_shutdown(port).await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    media.until("the new hello", |held| held.hellos >= 2).await;
    let back = post(
        &base,
        "/sessions",
        ("x-session-token", &bot),
        serde_json::json!({"name": "stage-bot", "kind": "agent"}),
    )
    .await;
    assert!(!back.status().is_server_error());
    let (status, _) = call(&base, Method::POST, Some(&bot), body).await;
    assert!((401..=403).contains(&status), "{status}");
}
