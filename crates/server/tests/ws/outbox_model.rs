//! The Outbox model over HTTP, against a fake model server on this machine
//! that speaks both shapes (a decision model's `decisions` and `systemone`,
//! a chat model's `chat/completions`, answered by the path it is asked at):
//! an agent's check step and rules, the Building's Outbox and its
//! write-only key, the judge's verdicts and every fault, and each limit on
//! what the model may send. No network, no real key; names and the key are
//! invented per test.
use super::my_loca::{ask_and_accept, member, principal_id, send, sess, session, ADMIN, MASTER};
use super::*;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How the fake model answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// Every rule kept, 0.97.
    Kept,
    /// The first rule broken, 0.04.
    Broken,
    /// Every rule 0.7: neither pass nor hold.
    Unsure,
    /// No answer for 10 s.
    Sleep,
    /// HTTP 500.
    Status500,
    /// Not JSON.
    Malformed,
    /// JSON of another shape.
    Shape,
    /// The provider declines.
    Refusal,
    /// `decisions` is 404; `systemone` answers kept.
    OnlySystemOne,
    /// A chat model that refuses a strict `json_schema` (400) and answers
    /// kept with `json_object`.
    NoStrictSchema,
    /// A redirect to a path that would answer kept.
    Redirect,
    /// A kept answer padded past 64 KiB.
    Huge,
}

#[derive(Default)]
struct Seen {
    /// `(path, Authorization header, body)` of every call.
    calls: Vec<(String, String, Value)>,
}

struct Fake {
    port: u16,
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Seen>>,
}

impl Fake {
    fn set(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }
    fn calls(&self) -> Vec<(String, String, Value)> {
        self.seen.lock().unwrap().calls.clone()
    }
    fn address(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

/// How surely the fake says rule `i` is kept in `mode`.
fn kept_in(mode: Mode, i: usize) -> f64 {
    match mode {
        Mode::Broken if i == 0 => 0.04,
        Mode::Unsure => 0.7,
        _ => 0.97,
    }
}

/// The answer the fake gives a chat request: its rules, each kept `yes`,
/// `no` or `unsure` as `mode` says, in the strict schema's shape.
fn chat_answer(mode: Mode, body: &Value) -> Value {
    let data: Value = body["messages"][1]["content"]
        .as_str()
        .and_then(|c| serde_json::from_str(c).ok())
        .unwrap_or(Value::Null);
    let rules: Vec<Value> = data["rules"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let kept = match kept_in(mode, i) {
                p if p < 0.5 => "no",
                p if p < 0.9 => "unsure",
                _ => "yes",
            };
            json!({ "id": r["id"], "kept": kept, "why": "-" })
        })
        .collect();
    let message = if mode == Mode::Refusal {
        json!({ "role": "assistant", "content": null, "refusal": "no" })
    } else {
        json!({ "role": "assistant", "content": json!({ "rules": rules }).to_string() })
    };
    json!({ "id": "fake", "choices": [{ "index": 0, "message": message, "finish_reason": "stop" }] })
}

/// The answer the fake gives a decision request's questions.
fn decision_answer(mode: Mode, body: &Value) -> Value {
    let keys: Vec<String> = body["questions"]
        .as_object()
        .map(|q| q.keys().cloned().collect())
        .unwrap_or_default();
    let mut answers = serde_json::Map::new();
    for (i, key) in keys.iter().enumerate() {
        let p = kept_in(mode, i);
        let one = if mode == Mode::Refusal {
            json!({ "type": "refusal" })
        } else {
            json!({ "type": "noul", "noul": p, "confidence": p })
        };
        answers.insert(key.clone(), one);
    }
    json!({ "id": "fake", "model": body["model"], "answers": answers,
            "usage": { "input_tokens": 40, "output_tokens": 1, "cost": 0.00001 } })
}

async fn fake_model() -> Fake {
    use axum::extract::{Path as AxPath, State as AxState};
    use axum::http::{HeaderMap as AxHeaders, StatusCode as AxStatus};
    use axum::response::IntoResponse as _;
    type Shared = (Arc<Mutex<Mode>>, Arc<Mutex<Seen>>);
    async fn answer(
        AxState((mode, seen)): AxState<Shared>,
        AxPath(path): AxPath<String>,
        headers: AxHeaders,
        body: String,
    ) -> axum::response::Response {
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        seen.lock()
            .unwrap()
            .calls
            .push((path.clone(), auth, body.clone()));
        let mode = *mode.lock().unwrap();
        match mode {
            Mode::Sleep => {
                tokio::time::sleep(Duration::from_secs(10)).await;
                return AxStatus::OK.into_response();
            }
            Mode::Status500 => return (AxStatus::INTERNAL_SERVER_ERROR, "down").into_response(),
            Mode::Malformed => return (AxStatus::OK, "{not json").into_response(),
            Mode::Shape => return axum::Json(json!({ "verdict": "fine" })).into_response(),
            Mode::OnlySystemOne if path == "decisions" => {
                return (AxStatus::NOT_FOUND, "no such path").into_response()
            }
            Mode::NoStrictSchema if body["response_format"]["type"] == "json_schema" => {
                return (AxStatus::BAD_REQUEST, "no strict schemas here").into_response()
            }
            Mode::Redirect if !path.starts_with("moved") => {
                return (
                    AxStatus::TEMPORARY_REDIRECT,
                    [("location", format!("/v1/moved/{path}"))],
                )
                    .into_response()
            }
            _ => {}
        }
        let mut answer = if path.ends_with("chat/completions") {
            chat_answer(mode, &body)
        } else {
            decision_answer(mode, &body)
        };
        if mode == Mode::Huge {
            answer["padding"] = json!("x".repeat(70 * 1024));
        }
        axum::Json(answer).into_response()
    }
    let mode = Arc::new(Mutex::new(Mode::Kept));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let app = axum::Router::new()
        .route("/v1/{*path}", axum::routing::post(answer))
        .with_state((mode.clone(), seen.clone()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Fake { port, mode, seen }
}

/// The words of a list of policy choices (`[{value, label, says}]`).
fn words(choices: &Value) -> Vec<String> {
    choices
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["value"].as_str().unwrap().to_string())
        .collect()
}

/// The server's log without its colours (escape sequences).
fn plain(log: &str) -> String {
    let mut out = String::with_capacity(log.len());
    let mut chars = log.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A Building with a person (`wren`), the agent whose coworker they are
/// (`tern`), a Smaster, the Master's own session, a Ground loca where both
/// sit, and the fake model connected with a made-up key.
pub(super) struct Cast {
    pub(super) base: String,
    pub(super) wren: String,
    pub(super) tern: String,
    pub(super) tern_id: String,
    pub(super) tern_name: String,
    pub(super) selin: String,
    pub(super) master: String,
    pub(super) ground: String,
    pub(super) key: String,
    pub(super) db: std::path::PathBuf,
    pub(super) log: std::path::PathBuf,
    fake: Fake,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

pub(super) async fn cast(tag: &str) -> Cast {
    cast_logged(tag, "debug").await
}

/// The cast, with the server logging at `level` (`RUST_LOG`).
pub(super) async fn cast_logged(tag: &str, level: &str) -> Cast {
    let fake = fake_model().await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("model.db");
    let log = dir.path().join("server.log");
    let (port, guard) = spawn_server_env(
        MASTER,
        &[
            ("DB_PATH", db.to_str().unwrap().into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
            ("LOCA_AGENT_ROOM", "iye".into()),
            ("RESERVED_LOCA", "iye".into()),
            ("LOCA_CARETAKERS", "loca-care".into()),
            ("RUST_LOG", level.into()),
            ("TEST_SERVER_LOG_FILE", log.to_str().unwrap().into()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let wren_name = format!("wren-{tag}");
    let tern_name = format!("tern-{tag}");
    let (_, wren) = member(&base, &wren_name, "user").await;
    let (_, tern) = member(&base, &tern_name, "agent").await;
    let tern_id = principal_id(&base, &tern).await;
    ask_and_accept(&base, &tern, &wren, &wren_name).await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/smasters"),
        &ADMIN,
        Some(json!({ "name": format!("selin-{tag}") })),
    )
    .await;
    assert!(status < 300, "{v}");
    let code = v["token"].as_str().unwrap().to_string();
    let selin = session(
        &base,
        ("x-admin-token", &code),
        &format!("selin-{tag}"),
        "user",
    )
    .await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    let ground = format!("ground-{tag}");
    create_test_room(port, MASTER, &ground).await;
    for name in [&wren_name, &tern_name] {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{base}/rooms/{ground}/invites"),
            &ADMIN,
            Some(json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "seat {name}: {status} {v}");
    }
    super::my_loca::turn_rules(&base, true).await;
    let key = format!("{}-{}-{tag}", "sk-fake", "outbox");
    let c = Cast {
        base,
        wren,
        tern,
        tern_id,
        tern_name,
        selin,
        master,
        ground,
        key,
        db,
        log,
        fake,
        _guard: guard,
        _dir: dir,
    };
    let (status, v) = c
        .building(
            &sess(&c.master),
            json!({
                "enabled": true, "kind": "decision", "address": c.fake.address(),
                "model": "fake/d1", "rules": ["No keys, passwords or tokens."],
            }),
        )
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c.put_key(&sess(&c.master), &c.key).await;
    assert_eq!(status, 200, "{v}");
    c
}

impl Cast {
    pub(super) async fn building(&self, who: &[(&str, &str)], body: Value) -> (u16, Value) {
        send(
            reqwest::Method::PUT,
            format!("{}/building/outbox", self.base),
            who,
            Some(body),
        )
        .await
    }

    async fn read_building(&self, who: &[(&str, &str)]) -> (u16, Value) {
        send(
            reqwest::Method::GET,
            format!("{}/building/outbox", self.base),
            who,
            None,
        )
        .await
    }

    async fn put_key(&self, who: &[(&str, &str)], key: &str) -> (u16, Value) {
        send(
            reqwest::Method::PUT,
            format!("{}/building/outbox/key", self.base),
            who,
            Some(json!({ "key": key })),
        )
        .await
    }

    /// Tern's Outbox as `who` reads it.
    async fn read_outbox(&self, who: &str) -> (u16, Value) {
        send(
            reqwest::Method::GET,
            format!("{}/people/{}/outbox-policy", self.base, self.tern_id),
            &sess(who),
            None,
        )
        .await
    }

    /// Wren sets tern's Outbox.
    pub(super) async fn agent_outbox(&self, who: &str, body: Value) -> (u16, Value) {
        send(
            reqwest::Method::PUT,
            format!("{}/people/{}/outbox-policy", self.base, self.tern_id),
            &sess(who),
            Some(body),
        )
        .await
    }

    /// Tern writes `text` in the Ground loca: the receipt or the message.
    pub(super) async fn say(&self, text: &str, extra: Value) -> (u16, Value) {
        let mut body = json!({ "sender": self.tern_name, "sender_type": "agent", "text": text });
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            body[k] = v;
        }
        send(
            reqwest::Method::POST,
            format!("{}/rooms/{}/messages", self.base, self.ground),
            &sess(&self.tern),
            Some(body),
        )
        .await
    }

    pub(super) async fn holds(&self, who: &str) -> Vec<Value> {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/outbox", self.base),
            &sess(who),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v["holds"].as_array().cloned().unwrap()
    }

    /// Hold `id` as wren reads it, once its check is no longer queued.
    pub(super) async fn judged(&self, id: &Value) -> Value {
        let started = Instant::now();
        loop {
            let hold = self
                .holds(&self.wren)
                .await
                .into_iter()
                .find(|h| h["id"] == *id);
            match hold {
                Some(h) if !h["judge"].is_null() && h["judge"]["state"] != "queued" => return h,
                None => return Value::Null,
                _ => {}
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "hold {id} was never judged"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A column of hold `id` as stored.
    pub(super) fn stored(&self, id: &Value, column: &str) -> Option<String> {
        let conn = rusqlite::Connection::open(&self.db).unwrap();
        conn.query_row(
            &format!("SELECT CAST({column} AS TEXT) FROM outbox_holds WHERE id = ?1"),
            [id.as_i64().unwrap()],
            |r| r.get(0),
        )
        .unwrap()
    }

    async fn messages(&self) -> Vec<Value> {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/rooms/{}/messages", self.base, self.ground),
            &sess(&self.wren),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v.as_array()
            .or_else(|| v["messages"].as_array())
            .cloned()
            .unwrap_or_default()
    }

    async fn discard(&self, id: &Value) {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/outbox/{id}/discard", self.base),
            &sess(&self.wren),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
    }

    /// Hold `id` was let out by the model. Decided once it went out, or once
    /// its check ended without a pass, or once the server logged that the
    /// model left the pass for its person (`hold=<id> why=…`): every pass
    /// ends in one of those, so nothing here waits for time to pass.
    pub(super) async fn sent_by_model(&self, id: &Value) -> bool {
        let left = format!("hold={id} why=");
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            if self.stored(id, "decided_by").as_deref() == Some("model") {
                return true;
            }
            match self.stored(id, "judge_state").as_deref() {
                None | Some("queued") => {}
                Some("pass") => {
                    let log = plain(&std::fs::read_to_string(&self.log).unwrap_or_default());
                    if log
                        .lines()
                        .any(|l| l.contains("leaves a pass for its person") && l.contains(&left))
                    {
                        return self.stored(id, "decided_by").as_deref() == Some("model");
                    }
                }
                Some(_) => return false,
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("hold {id} never ended its check");
    }

    pub(super) async fn allow_send(&self) {
        let (status, v) = self
            .building(&sess(&self.master), json!({ "may_send": true }))
            .await;
        assert_eq!(status, 200, "{v}");
        let (status, v) = self
            .agent_outbox(&self.wren, json!({ "policy": "always", "check": "send" }))
            .await;
        assert_eq!(status, 200, "{v}");
    }
}

#[tokio::test]
async fn an_agents_outbox_takes_a_check_and_rules_and_the_old_policy_body_still_works() {
    let c = cast("om1").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "outside" }))
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["policy"], "outside");
    assert_eq!(v["check"], "me", "{v}");
    let (status, v) = c
        .agent_outbox(
            &c.wren,
            json!({ "check": "advise", "rules": ["Only about Release 14.", "  "] }),
        )
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["policy"], "outside", "a part not named stays: {v}");
    assert_eq!(v["check"], "advise");
    assert_eq!(
        v["rules"],
        json!(["Only about Release 14."]),
        "blank dropped"
    );
    let nine: Vec<String> = (0..9).map(|i| format!("Rule {i}.")).collect();
    let (status, _) = c.agent_outbox(&c.wren, json!({ "rules": nine })).await;
    assert_eq!(status, 400, "at most 8 rules");
    let (status, _) = c
        .agent_outbox(&c.wren, json!({ "rules": ["x".repeat(201)] }))
        .await;
    assert_eq!(status, 400, "at most 200 characters");
    let (status, v) = c.agent_outbox(&c.wren, json!({ "check": "send" })).await;
    assert_eq!(status, 409, "send needs the Master's switch: {v}");
    let (status, _) = c.agent_outbox(&c.selin, json!({ "check": "me" })).await;
    assert_eq!(status, 403, "a Smaster who is not its coworker");
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{}/people/{}/outbox-policy", c.base, c.tern_id),
        &sess(&c.selin),
        None,
    )
    .await;
    assert_eq!(status, 403, "nor reads it");
    // The Master reads any agent's policy, as before, and nothing more of
    // an agent another person approves.
    let (status, v) = send(
        reqwest::Method::GET,
        format!("{}/people/{}/outbox-policy", c.base, c.tern_id),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["policy"], "outside", "{v}");
    assert!(v.get("rules").is_none(), "{v}");
    // The tab shows it, with the Building's layer.
    let (status, tab) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 200, "{tab}");
    assert_eq!(tab["agents"][0]["outbox"]["check"], "advise", "{tab}");
    assert_eq!(
        tab["outbox"]["building"]["rules"],
        json!(["No keys, passwords or tokens."]),
        "{tab}"
    );
    assert_eq!(
        tab["outbox"]["building"]["online_host"],
        Value::Null,
        "loopback"
    );
    assert_eq!(tab["outbox"]["building"]["available"], true, "{tab}");
}

#[tokio::test]
async fn the_least_policy_raises_the_agents_below_it_and_refuses_lower() {
    let c = cast("om2").await;
    let (status, v) = c
        .building(&sess(&c.wren), json!({ "least_policy": "outside" }))
        .await;
    assert_eq!(status, 403, "only the Master: {v}");
    let (status, v) = c
        .building(&sess(&c.master), json!({ "least_policy": "outside" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (_, policy) = c.read_outbox(&c.wren).await;
    assert_eq!(policy["policy"], "outside", "raised: {policy}");
    let (status, v) = c.agent_outbox(&c.wren, json!({ "policy": "free" })).await;
    assert_eq!(status, 409, "below the least: {v}");
    let (status, notes) = send(
        reqwest::Method::GET,
        format!("{}/notifications", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        notes.to_string().contains("raised the least Outbox policy"),
        "{notes}"
    );
    // A new agent is given the Building's policy for a new agent.
    let (status, _) = c
        .building(&sess(&c.master), json!({ "new_agent_policy": "always" }))
        .await;
    assert_eq!(status, 200);
    let (_, fresh) = member(&c.base, "fresh-om2", "agent").await;
    let fresh_id = principal_id(&c.base, &fresh).await;
    let (status, v) = send(
        reqwest::Method::GET,
        format!("{}/people/{fresh_id}/outbox-policy", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["policy"], "always", "{v}");
}

#[tokio::test]
async fn bulk_changes_only_the_callers_agents_and_all_or_nothing() {
    let c = cast("om3").await;
    let (_, other) = member(&c.base, "nova-om3", "agent").await;
    let other_id = principal_id(&c.base, &other).await;
    let bulk = |who: String, body: Value| {
        let base = c.base.clone();
        async move {
            send(
                reqwest::Method::PUT,
                format!("{base}/coworker/outbox"),
                &sess(&who),
                Some(body),
            )
            .await
        }
    };
    let (status, v) = bulk(
        c.wren.clone(),
        json!({ "policy": "always", "check": "send" }),
    )
    .await;
    assert_eq!(status, 409, "send refused: nothing changes: {v}");
    let (_, policy) = c.read_outbox(&c.wren).await;
    assert_eq!(policy["policy"], "free", "{policy}");
    let (status, v) = bulk(
        c.wren.clone(),
        json!({ "policy": "always", "check": "advise" }),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["agents"].as_array().unwrap().len(),
        1,
        "wren's one agent: {v}"
    );
    let (_, policy) = c.read_outbox(&c.wren).await;
    assert_eq!(policy["check"], "advise", "{policy}");
    let (_, theirs) = send(
        reqwest::Method::GET,
        format!("{}/people/{other_id}/outbox-policy", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(theirs["policy"], "free", "not wren's: {theirs}");
    // The default for agents that become theirs.
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/coworker/outbox-default", c.base),
        &sess(&c.wren),
        Some(json!({ "policy": "outside", "check": "advise" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["set"], true);
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{}/coworker/outbox-default", c.base),
        &[("x-admin-token", MASTER)],
        None,
    )
    .await;
    assert!(
        matches!(status, 401 | 403),
        "a key alone is no person session: {status}"
    );
}

#[tokio::test]
async fn an_accept_saves_the_chosen_outbox_with_the_relation() {
    let c = cast("om4").await;
    let (_, lyra) = member(&c.base, "lyra-om4", "agent").await;
    let lyra_id = principal_id(&c.base, &lyra).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/profile/coworker", c.base),
        &sess(&lyra),
        Some(json!({ "name": "wren-om4" })),
    )
    .await;
    assert_eq!(status, 202, "{v}");
    let id = v["pending"]["id"].as_i64().unwrap();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{id}/accept", c.base),
        &sess(&c.wren),
        Some(json!({ "outbox": { "policy": "outside", "check": "send" } })),
    )
    .await;
    assert_eq!(status, 409, "send is not allowed: {v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{id}/accept", c.base),
        &sess(&c.wren),
        Some(json!({ "outbox": { "policy": "outside", "check": "advise" } })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["state"], "awaiting_master", "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{id}/accept", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(
        status, 200,
        "the Master's word keeps the person's choice: {v}"
    );
    let (_, policy) = send(
        reqwest::Method::GET,
        format!("{}/people/{lyra_id}/outbox-policy", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(policy["policy"], "outside", "{policy}");
    assert_eq!(policy["check"], "advise", "{policy}");
    assert_eq!(policy["you_approve"], true, "{policy}");
}

#[tokio::test]
async fn the_buildings_outbox_is_the_masters_and_its_key_is_never_shown() {
    let c = cast("om5").await;
    let (status, v) = c.read_building(&sess(&c.selin)).await;
    assert_eq!(status, 200, "a Smaster reads it: {v}");
    assert_eq!(v["editable"], false);
    assert_eq!(v["key_set"], true);
    assert_eq!(v["key_state"], "saved");
    let (status, _) = c
        .building(&sess(&c.selin), json!({ "may_send": true }))
        .await;
    assert_eq!(status, 403, "a Smaster changes nothing");
    let (status, _) = c.put_key(&sess(&c.selin), "sk-fake-other").await;
    assert_eq!(status, 403);
    let (status, _) = c.read_building(&sess(&c.wren)).await;
    assert_eq!(status, 403, "a member reads nothing");
    let (status, _) = c.read_building(&sess(&c.tern)).await;
    assert_eq!(status, 403, "nor an agent");
    let (status, _) = c
        .building(
            &sess(&c.master),
            json!({ "address": "http://models.example.test/v1" }),
        )
        .await;
    assert_eq!(status, 400, "http:// only to this machine");
    // Test asks the fake with the key in the header only.
    let (status, tested) = send(
        reqwest::Method::POST,
        format!("{}/building/outbox/test", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{tested}");
    assert_eq!(tested["ok"], true, "{tested}");
    assert_eq!(tested["endpoint"], "decisions");
    let calls = c.fake.calls();
    assert_eq!(calls.last().unwrap().1, format!("Bearer {}", c.key));
    // A model at `systemone` only: Test finds it there and keeps it.
    c.fake.set(Mode::OnlySystemOne);
    let (_, tested) = send(
        reqwest::Method::POST,
        format!("{}/building/outbox/test", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(tested["endpoint"], "systemone", "{tested}");
    // A failing model: the error names no key.
    c.fake.set(Mode::Status500);
    let (_, failed) = send(
        reqwest::Method::POST,
        format!("{}/building/outbox/test", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(failed["ok"], false, "{failed}");
    for who in [&c.master, &c.selin] {
        let (_, read) = c.read_building(&sess(who)).await;
        assert!(!read.to_string().contains(&c.key), "never in an answer");
    }
    assert!(!failed.to_string().contains(&c.key), "never in an error");
    let stored = std::fs::read(&c.db).unwrap();
    assert!(
        !stored.windows(c.key.len()).any(|w| w == c.key.as_bytes()),
        "only sealed in the database"
    );
    let log = std::fs::read_to_string(&c.log).unwrap_or_default();
    assert!(!log.contains(&c.key), "never in the server's log");
    let (status, v) = send(
        reqwest::Method::DELETE,
        format!("{}/building/outbox/key", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["key_set"], false);
    let (_, read) = c.read_building(&sess(&c.master)).await;
    assert_eq!(read["key_state"], "none", "{read}");
}

#[tokio::test]
async fn advise_shows_the_verdict_and_a_person_still_decides() {
    let c = cast("om6").await;
    let (status, _) = c
        .agent_outbox(
            &c.wren,
            json!({ "policy": "always", "check": "advise",
                                        "rules": ["Only about Release 14."] }),
        )
        .await;
    assert_eq!(status, 200);
    let (status, held) = c.say("the migration passed on staging", json!({})).await;
    assert_eq!(status, 202, "{held}");
    let hold = c.judged(&held["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "pass", "{hold}");
    assert_eq!(
        hold["judge"]["rules"].as_array().unwrap().len(),
        2,
        "{hold}"
    );
    assert_eq!(hold["judge"]["rules"][1]["text"], "Only about Release 14.");
    assert_eq!(hold["judge"]["rules"][1]["kept"], 97);
    assert_eq!(hold["state"], "pending", "advice only");
    // What the model was sent: the text, the loca's title and the rules.
    let (_, _, body) = c.fake.calls().last().cloned().unwrap();
    assert_eq!(body["state"]["message"], "the migration passed on staging");
    assert_eq!(body["questions"].as_object().unwrap().len(), 2);
    let (status, out) = send(
        reqwest::Method::POST,
        format!("{}/outbox/{}/approve", c.base, held["hold_id"]),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["message"]["checked_advised"], true, "{out}");
    assert!(out["message"].get("checked_model").is_none());
}

#[tokio::test]
async fn the_model_sends_a_pass_only_where_the_master_allows_and_marks_it() {
    let c = cast("om7").await;
    // The Master allows sending; the approver chose advice only.
    let (status, _) = c
        .building(&sess(&c.master), json!({ "may_send": true }))
        .await;
    assert_eq!(status, 200);
    let (status, _) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200);
    let (_, kept) = c.say("advice only", json!({})).await;
    assert!(
        !c.sent_by_model(&kept["hold_id"]).await,
        "advise never sends"
    );
    c.discard(&kept["hold_id"]).await;
    c.allow_send().await;
    let (status, held) = c.say("tests are green", json!({})).await;
    assert_eq!(status, 202, "{held}");
    assert!(c.sent_by_model(&held["hold_id"]).await, "a pass goes out");
    let id = held["hold_id"].clone();
    assert_eq!(
        c.stored(&id, "model_for").as_deref(),
        Some(principal_id(&c.base, &c.wren).await.as_str())
    );
    let sent = c
        .messages()
        .await
        .into_iter()
        .find(|m| m["text"] == "tests are green")
        .expect("the message went out");
    assert_eq!(sent["checked_model"], "fake/d1", "{sent}");
    assert_eq!(sent["checked_by"], "wren-om7", "for its approver: {sent}");
    // The Master's switch off: a pass waits for the person.
    let (status, _) = c
        .building(&sess(&c.master), json!({ "may_send": false }))
        .await;
    assert_eq!(status, 200);
    let (_, held) = c.say("one more", json!({})).await;
    assert!(
        !c.sent_by_model(&held["hold_id"]).await,
        "the switch is off"
    );
    assert_eq!(c.judged(&held["hold_id"]).await["judge"]["state"], "pass");
}

#[tokio::test]
async fn each_send_limit_leaves_a_pass_for_its_person() {
    let c = cast("om8").await;
    c.allow_send().await;
    // Over 4,000 characters.
    let (_, long) = c.say(&"a".repeat(4_001), json!({})).await;
    assert!(!c.sent_by_model(&long["hold_id"]).await, "too long");
    c.discard(&long["hold_id"]).await;
    // With a file.
    let uploaded = reqwest::Client::new()
        .post(format!("{}/rooms/{}/attachments", c.base, c.ground))
        .header("x-session-token", &c.tern)
        .header("x-filename", "notes.txt")
        .header("content-type", "text/plain")
        .body("plain notes")
        .send()
        .await
        .unwrap();
    let file: Value = uploaded.json().await.unwrap();
    let (_, with_file) = c
        .say("see the file", json!({ "attachments": [file["id"]] }))
        .await;
    assert!(!c.sent_by_model(&with_file["hold_id"]).await, "files");
    c.discard(&with_file["hold_id"]).await;
    // Unsure: not every rule at 90 %.
    c.fake.set(Mode::Unsure);
    let (_, unsure) = c.say("maybe", json!({})).await;
    assert!(!c.sent_by_model(&unsure["hold_id"]).await, "unsure");
    assert_eq!(
        c.judged(&unsure["hold_id"]).await["judge"]["state"],
        "unsure"
    );
    c.discard(&unsure["hold_id"]).await;
    c.fake.set(Mode::Kept);
    // Thirty model releases this hour in this Building.
    {
        let conn = rusqlite::Connection::open(&c.db).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        for i in 0..30 {
            conn.execute(
                "INSERT INTO outbox_holds (agent_principal, room, state, scope_key, text_len,
                    attachment_count, created_at, decided_by, decided_at)
                 VALUES ('pr_elsewhere', 'elsewhere', 'approved', ?1, 1, 0, ?2, 'model', ?2)",
                rusqlite::params![format!("seed-{i}"), now],
            )
            .unwrap();
        }
    }
    let (_, hour) = c.say("thirty first", json!({})).await;
    assert!(!c.sent_by_model(&hour["hold_id"]).await, "30 an hour");
}

#[tokio::test]
async fn a_birebir_is_never_sent_to_the_model() {
    let c = cast("om9").await;
    c.allow_send().await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/birebirs", c.base),
        &sess(&c.wren),
        Some(json!({ "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let room = v["birebir"]["room"].as_str().unwrap().to_string();
    let before = c.fake.calls().len();
    let (status, held) = send(
        reqwest::Method::POST,
        format!("{}/rooms/{room}/messages", c.base),
        &sess(&c.tern),
        Some(json!({ "sender": c.tern_name, "sender_type": "agent", "text": "private words" })),
    )
    .await;
    assert_eq!(status, 202, "{held}");
    let hold = c.judged(&held["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "skipped", "{hold}");
    assert_eq!(c.fake.calls().len(), before, "nothing was sent");
    assert!(!c
        .fake
        .calls()
        .iter()
        .any(|(_, _, body)| body.to_string().contains("private words")));
}

#[tokio::test]
async fn every_fault_leaves_the_message_waiting_and_nothing_goes_out() {
    let c = cast("om10").await;
    c.allow_send().await;
    for (mode, why) in [
        (Mode::Broken, ""),
        (Mode::Status500, "HTTP 500"),
        (Mode::Kept, ""),
        (Mode::Malformed, "could not be read"),
        (Mode::Kept, ""),
        (Mode::Shape, "shape"),
        (Mode::Kept, ""),
        (Mode::Refusal, "refused"),
    ] {
        c.fake.set(mode);
        let (status, held) = c.say(&format!("case {mode:?}"), json!({})).await;
        assert_eq!(status, 202, "{held}");
        let id = held["hold_id"].clone();
        if mode == Mode::Kept {
            assert!(
                c.sent_by_model(&id).await,
                "a kept answer between resets the streak"
            );
            continue;
        }
        let hold = c.judged(&id).await;
        let state = if mode == Mode::Broken {
            "hold"
        } else {
            "error"
        };
        assert_eq!(hold["judge"]["state"], state, "{mode:?}: {hold}");
        assert!(
            hold["judge"]["reason"].as_str().unwrap_or("").contains(why),
            "{mode:?}: {hold}"
        );
        assert!(!c.sent_by_model(&id).await, "{mode:?} sends nothing");
        assert_eq!(c.stored(&id, "state").as_deref(), Some("pending"));
        c.discard(&id).await;
    }
}

#[tokio::test]
async fn a_slow_model_never_slows_the_receipt_and_times_out_at_eight_seconds() {
    let c = cast("om11").await;
    c.allow_send().await;
    c.fake.set(Mode::Sleep);
    let started = Instant::now();
    let (status, held) = c.say("while the model sleeps", json!({})).await;
    assert_eq!(status, 202, "{held}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the receipt waited {:?}",
        started.elapsed()
    );
    let hold = c.judged(&held["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "error", "{hold}");
    assert_eq!(hold["judge"]["reason"], "the model did not answer in 8 s");
    assert!(!c.sent_by_model(&held["hold_id"]).await);
}

#[tokio::test]
async fn three_failures_pause_the_model_and_tell_the_master_once() {
    let c = cast("om12").await;
    c.allow_send().await;
    c.fake.set(Mode::Status500);
    for i in 0..3 {
        let (_, held) = c.say(&format!("failing {i}"), json!({})).await;
        assert_eq!(c.judged(&held["hold_id"]).await["judge"]["state"], "error");
    }
    let (_, read) = c.read_building(&sess(&c.master)).await;
    assert!(read["paused_until"].as_u64().is_some(), "{read}");
    assert_eq!(read["model_on"], false);
    let (_, notes) = send(
        reqwest::Method::GET,
        format!("{}/notifications", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(
        notes.to_string().matches("paused for five minutes").count(),
        1,
        "{notes}"
    );
    let calls = c.fake.calls().len();
    let (_, held) = c.say("while paused", json!({})).await;
    // A check is claimed before the receipt is answered, or never: none
    // was, so none can reach the model.
    assert_eq!(
        c.stored(&held["hold_id"], "judge_state"),
        None,
        "not queued"
    );
    assert_eq!(c.fake.calls().len(), calls, "paused: not asked");
    let hold = c
        .holds(&c.wren)
        .await
        .into_iter()
        .find(|h| h["id"] == held["hold_id"])
        .unwrap();
    assert!(hold["judge"].is_null(), "not checked: {hold}");
    // Check again says the model is paused, not that none is connected.
    let (status, again) = send(
        reqwest::Method::POST,
        format!("{}/outbox/{}/check", c.base, held["hold_id"]),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 409, "{again}");
    assert!(again.to_string().contains("paused"), "{again}");
    assert!(!again.to_string().contains("connect a model"), "{again}");
    // The Master's notice says what it is about by a field, not its title.
    let (_, notes) = send(
        reqwest::Method::GET,
        format!("{}/notifications", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    let paused = notes.to_string();
    assert!(paused.contains("\"action\":\"outbox-model\""), "{paused}");
}

/// SEC-12: the key goes only to the origin it was saved for. Another
/// address (a host, a port) or another kind removes it, and the Master
/// enters it again; another model name keeps it.
#[tokio::test]
async fn the_key_never_follows_a_changed_address() {
    let c = cast("om-r2").await;
    let (status, v) = c
        .building(&sess(&c.master), json!({ "model": "fake/d2" }))
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["key_set"], true, "a new model name keeps it: {v}");
    let elsewhere = fake_model().await;
    let (status, v) = c
        .building(&sess(&c.master), json!({ "address": elsewhere.address() }))
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["key_set"], false, "another port, no key: {v}");
    assert_eq!(v["key_state"], "none", "{v}");
    let (status, tested) = send(
        reqwest::Method::POST,
        format!("{}/building/outbox/test", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{tested}");
    let calls = elsewhere.calls();
    assert!(!calls.is_empty(), "Test asked the new address");
    assert!(
        calls.iter().all(|(_, auth, _)| auth.is_empty()),
        "the key never went to the new address: {calls:?}"
    );
    // Another kind at the same address: entered again too.
    let (status, v) = c.put_key(&sess(&c.master), &c.key).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c
        .building(&sess(&c.master), json!({ "kind": "chat" }))
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["key_set"], false, "another kind, no key: {v}");
    // A key is saved for an address: none, none saved.
    let (status, v) = c.building(&sess(&c.master), json!({ "address": "" })).await;
    assert_eq!(status, 200, "{v}");
    let (status, _) = c.put_key(&sess(&c.master), &c.key).await;
    assert_eq!(status, 409, "no address to seal it for");
}

/// Design §1: an agent's policy is read by the agent, its approver and the
/// Master; its check step and rules by its approver alone, in GET
/// /people/{id}/outbox-policy and in the Master's Everyone's list.
#[tokio::test]
async fn only_the_approver_reads_an_agents_check_step_and_rules() {
    let c = cast("om-r3").await;
    let rule = "Private rule of wren-om-r3.";
    let (status, v) = c
        .agent_outbox(
            &c.wren,
            json!({ "policy": "always", "check": "advise", "rules": [rule] }),
        )
        .await;
    assert_eq!(status, 200, "{v}");
    let read = |who: String| {
        let url = format!("{}/people/{}/outbox-policy", c.base, c.tern_id);
        async move { send(reqwest::Method::GET, url, &sess(&who), None).await }
    };
    let (status, mine) = read(c.wren.clone()).await;
    assert_eq!(status, 200, "{mine}");
    assert_eq!(mine["check"], "advise", "{mine}");
    assert_eq!(mine["rules"][0], rule, "{mine}");
    for (who, as_) in [
        (c.master.clone(), "the Master"),
        (c.tern.clone(), "the agent"),
    ] {
        let (status, v) = read(who).await;
        assert_eq!(status, 200, "{as_}: {v}");
        assert_eq!(v["policy"], "always", "{as_}: {v}");
        assert!(v.get("check").is_none(), "{as_}: {v}");
        assert!(v.get("rules").is_none(), "{as_}: {v}");
    }
    let (status, tab) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents?all=1", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{tab}");
    let theirs = tab["everyone"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["agents"].as_array().cloned().unwrap_or_default())
        .find(|a| a["id"] == c.tern_id.as_str())
        .expect("tern in Everyone's");
    // Everyone else reads the policy, its line and whether a loca's own
    // level holds it, nothing more.
    assert_eq!(
        theirs["outbox"],
        json!({ "policy": "always", "choice": {
            "value": "always",
            "label": "Ask me always",
            "says": "Every message it writes waits for its approver, even in the approver's Birebir and My loca.",
        }, "held_somewhere": false }),
        "{theirs}"
    );
    assert!(!tab.to_string().contains(rule), "{tab}");
}

/// SEC-12: at `RUST_LOG=trace` the model client's wire log is held back:
/// neither the key nor a held message's words reach the server's log.
#[tokio::test]
async fn at_trace_the_log_holds_neither_the_key_nor_the_held_words() {
    let c = cast_logged("om-r8", "trace").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let words = format!("{}-{}", "held-words", "only-for-the-model-r8");
    let (status, held) = c.say(&words, json!({})).await;
    assert_eq!(status, 202, "{held}");
    assert_eq!(c.judged(&held["hold_id"]).await["judge"]["state"], "pass");
    assert!(
        c.fake
            .calls()
            .iter()
            .any(|(_, auth, _)| auth.contains(&c.key)),
        "the model was asked with the key"
    );
    let log = std::fs::read_to_string(&c.log).unwrap();
    assert!(log.contains("TRACE"), "the server logs at trace");
    assert!(!log.contains(&c.key), "the key is not in the log");
    assert!(!log.contains(&words), "the held words are not in the log");
    // The client's wire trace writes 16 bytes a line, the last 16
    // characters of each its text: put together, they would hold both.
    let wire: Vec<&str> = log.lines().filter(|l| l.contains("ureq")).collect();
    let text: String = wire
        .iter()
        .map(|l| &l[l.len().saturating_sub(16)..])
        .collect();
    assert!(!text.contains(&c.key), "the key is not on the wire log");
    assert!(!text.contains(&words), "nor the held words");
    assert!(
        !wire
            .iter()
            .any(|l| l.contains("TRACE") || l.contains("DEBUG")),
        "the model client logs at info at most: {:?}",
        wire.first()
    );
}

impl Cast {
    /// A file tern uploads in the Ground loca, for a message to carry.
    async fn upload(&self, name: &str) -> Value {
        let uploaded = reqwest::Client::new()
            .post(format!("{}/rooms/{}/attachments", self.base, self.ground))
            .header("x-session-token", &self.tern)
            .header("x-filename", name)
            .header("content-type", "text/plain")
            .body("plain notes")
            .send()
            .await
            .unwrap();
        uploaded.json().await.unwrap()
    }

    async fn approve(&self, who: &str, id: &Value) -> (u16, Value) {
        send(
            reqwest::Method::POST,
            format!("{}/outbox/{id}/approve", self.base),
            &sess(who),
            None,
        )
        .await
    }

    async fn test_model(&self) -> (u16, Value) {
        send(
            reqwest::Method::POST,
            format!("{}/building/outbox/test", self.base),
            &sess(&self.master),
            None,
        )
        .await
    }
}

/// Only words go to the model. A message of files alone is not
/// sent at all (skipped, saying why); one with words and files is judged on
/// its words, and its verdict says the files were not checked.
#[tokio::test]
async fn files_are_never_judged_and_a_verdict_says_so() {
    let c = cast("om-m4").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let file = c.upload("notes.txt").await;
    let before = c.fake.calls().len();
    let (status, only) = c.say("", json!({ "attachments": [file["id"]] })).await;
    assert_eq!(status, 202, "{only}");
    let hold = c.judged(&only["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "skipped", "{hold}");
    assert_eq!(hold["judge"]["reason"], "only files; a person checks it");
    assert_eq!(hold["judge"]["again"], false, "{hold}");
    assert_eq!(c.fake.calls().len(), before, "nothing was sent");
    c.discard(&only["hold_id"]).await;
    let file = c.upload("more.txt").await;
    let (_, both) = c
        .say("see the notes", json!({ "attachments": [file["id"]] }))
        .await;
    let hold = c.judged(&both["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "pass", "{hold}");
    assert_eq!(hold["judge"]["files_unchecked"], true, "{hold}");
    let (_, plain) = c.say("no files here", json!({})).await;
    let hold = c.judged(&plain["hold_id"]).await;
    assert_eq!(hold["judge"]["files_unchecked"], false, "{hold}");
}

/// A pass held behind the head of its line follows when a person releases
/// that head, as after the model's own release (one path); a verdict given
/// for rules that changed since lets nothing out (the hash).
#[tokio::test]
async fn passes_behind_a_released_head_follow_only_while_their_verdict_holds() {
    let c = cast("om-r7a").await;
    c.allow_send().await;
    // A head the model may not send (it has a file), and a pass behind it.
    let file = c.upload("head.txt").await;
    let (_, head) = c
        .say("the head", json!({ "attachments": [file["id"]] }))
        .await;
    assert!(!c.sent_by_model(&head["hold_id"]).await, "files");
    let (_, behind) = c.say("behind it", json!({})).await;
    assert!(!c.sent_by_model(&behind["hold_id"]).await, "not the head");
    let (status, v) = c.approve(&c.wren, &head["hold_id"]).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        c.stored(&behind["hold_id"], "decided_by").as_deref(),
        Some("model"),
        "the pass behind it followed"
    );
    // Again, and this time the rules change after the verdict.
    let file = c.upload("head2.txt").await;
    let (_, head) = c
        .say("the next head", json!({ "attachments": [file["id"]] }))
        .await;
    assert!(!c.sent_by_model(&head["hold_id"]).await);
    let (_, behind) = c.say("behind the next", json!({})).await;
    assert!(!c.sent_by_model(&behind["hold_id"]).await);
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "rules": ["Only about Release 14."] }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c.approve(&c.wren, &head["hold_id"]).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        c.stored(&behind["hold_id"], "state").as_deref(),
        Some("pending"),
        "a verdict on other rules lets nothing out"
    );
    assert_eq!(c.stored(&behind["hold_id"], "decided_by"), None);
}

/// A check skipped because there were no rules may be asked again once
/// there are; the server says when (`again`).
#[tokio::test]
async fn a_check_skipped_for_no_rules_can_be_asked_again() {
    let c = cast("om-n13").await;
    let (status, v) = c.building(&sess(&c.master), json!({ "rules": [] })).await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (_, held) = c.say("nothing to check yet", json!({})).await;
    let hold = c.judged(&held["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "skipped", "{hold}");
    assert_eq!(hold["judge"]["again"], true, "{hold}");
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "rules": ["No keys."] }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/outbox/{}/check", c.base, held["hold_id"]),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 202, "{v}");
    assert_eq!(c.judged(&held["hold_id"]).await["judge"]["state"], "pass");
}

/// A chat model judges, sends, and Test finds it with `json_object`
/// where it refuses a strict schema.
#[tokio::test]
async fn a_chat_model_judges_sends_and_test_falls_back_to_json_object() {
    let c = cast("om-r6").await;
    let (status, v) = c
        .building(&sess(&c.master), json!({ "kind": "chat" }))
        .await;
    assert_eq!(status, 200, "{v}");
    // Another kind: the key is entered again.
    let (status, v) = c.put_key(&sess(&c.master), &c.key).await;
    assert_eq!(status, 200, "{v}");
    let (status, tested) = c.test_model().await;
    assert_eq!(status, 200, "{tested}");
    assert_eq!(tested["endpoint"], "chat_schema", "{tested}");
    c.fake.set(Mode::NoStrictSchema);
    let (_, tested) = c.test_model().await;
    assert_eq!(tested["ok"], true, "{tested}");
    assert_eq!(tested["endpoint"], "chat_object", "{tested}");
    let (_, read) = c.read_building(&sess(&c.master)).await;
    assert_eq!(read["endpoint"], "chat_object", "{read}");
    c.allow_send().await;
    let (_, held) = c.say("a chat model checks this", json!({})).await;
    assert!(c.sent_by_model(&held["hold_id"]).await, "a pass goes out");
    let (path, _, body) = c.fake.calls().last().cloned().unwrap();
    assert_eq!(path, "chat/completions");
    assert_eq!(body["response_format"]["type"], "json_object", "{body}");
    c.fake.set(Mode::Broken);
    let (_, broken) = c.say("a chat model holds this", json!({})).await;
    let hold = c.judged(&broken["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "hold", "{hold}");
    assert!(!c.sent_by_model(&broken["hold_id"]).await);
}

/// An answer past 64 KiB is not read, and a redirect is not followed.
#[tokio::test]
async fn an_answer_past_64_kib_is_not_read_and_no_redirect_is_followed() {
    let c = cast("om-r7b").await;
    c.allow_send().await;
    c.fake.set(Mode::Huge);
    let (_, huge) = c.say("a huge answer", json!({})).await;
    let hold = c.judged(&huge["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "error", "{hold}");
    assert_eq!(
        hold["judge"]["reason"],
        "the model's answer could not be read"
    );
    assert!(!c.sent_by_model(&huge["hold_id"]).await);
    c.discard(&huge["hold_id"]).await;
    c.fake.set(Mode::Redirect);
    let before = c.fake.calls().len();
    let (_, moved) = c.say("a moved model", json!({})).await;
    let hold = c.judged(&moved["hold_id"]).await;
    assert_eq!(hold["judge"]["state"], "error", "{hold}");
    assert_eq!(hold["judge"]["reason"], "the model answered HTTP 307");
    let calls = c.fake.calls();
    assert_eq!(
        calls.len(),
        before + 1,
        "asked once, never at the new place"
    );
    assert!(!calls.iter().any(|(path, _, _)| path.starts_with("moved")));
}

/// The sweep queues a check again whose claim a restart lost.
#[tokio::test]
async fn the_sweep_checks_again_a_hold_whose_claim_was_lost() {
    let c = cast("om-r7c").await;
    let (status, v) = c.agent_outbox(&c.wren, json!({ "policy": "always" })).await;
    assert_eq!(status, 200, "{v}");
    let (_, held) = c.say("lost on the way", json!({})).await;
    let id = held["hold_id"].as_i64().unwrap();
    let calls = c.fake.calls().len();
    // As a restart leaves it: claimed long ago, never answered.
    let conn = rusqlite::Connection::open(&c.db).unwrap();
    conn.execute(
        "UPDATE outbox_holds SET judge_state = 'queued', judge_at = 1 WHERE id = ?1",
        [id],
    )
    .unwrap();
    let (status, v) = c.agent_outbox(&c.wren, json!({ "check": "advise" })).await;
    assert_eq!(status, 200, "{v}");
    let started = Instant::now();
    loop {
        let state = c.stored(&held["hold_id"], "judge_state");
        let asked = c.fake.calls().len() > calls;
        if asked && state.as_deref() == Some("pass") {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(45),
            "the sweep never asked again: {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// A changed root key reads no saved key: it must be entered again, and
/// the model is off until it is.
#[tokio::test]
async fn a_changed_root_key_turns_the_model_off_until_the_key_is_entered_again() {
    let c = cast("om-r7d").await;
    let Cast {
        db, _guard, _dir, ..
    } = c;
    drop(_guard);
    let other = format!("{MASTER}-other");
    let (port, _again) = spawn_server_env(
        &other,
        &[
            ("DB_PATH", db.to_str().unwrap().into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
        ],
    )
    .await;
    let (status, read) = send(
        reqwest::Method::GET,
        format!("http://127.0.0.1:{port}/building/outbox"),
        &[("x-admin-token", other.as_str())],
        None,
    )
    .await;
    assert_eq!(status, 200, "{read}");
    assert_eq!(read["key_set"], true, "{read}");
    assert_eq!(read["key_state"], "enter_again", "{read}");
    assert_eq!(read["model_on"], false, "{read}");
    drop(_dir);
}

/// The Master's approval of a person's own ask moves the agent with its
/// Outbox as it is (policy, check step, rules); the asker's default is not
/// applied.
#[tokio::test]
async fn an_approved_ask_keeps_the_agents_outbox() {
    let c = cast("om-r4").await;
    let (_, rook) = member(&c.base, "rook-om-r4", "agent").await;
    let rook_id = principal_id(&c.base, &rook).await;
    let url = format!("{}/people/{rook_id}/outbox-policy", c.base);
    let (status, v) = send(
        reqwest::Method::PUT,
        url.clone(),
        &sess(&c.master),
        Some(json!({ "policy": "always", "check": "advise", "rules": ["Kept rule."] })),
    )
    .await;
    assert_eq!(status, 200, "the Master approves it: {v}");
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/coworker/outbox-default", c.base),
        &sess(&c.wren),
        Some(json!({ "policy": "free", "check": "me" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, asked) = send(
        reqwest::Method::POST,
        format!("{}/coworker/agents/{rook_id}/ask", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!(
            "{}/coworker-requests/{}/accept",
            c.base,
            asked["id"].as_str().unwrap()
        ),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = send(reqwest::Method::GET, url, &sess(&c.wren), None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["you_approve"], true, "{v}");
    assert_eq!(v["policy"], "always", "{v}");
    assert_eq!(v["check"], "advise", "{v}");
    assert_eq!(v["rules"], json!(["Kept rule."]), "{v}");
}

/// The accept's body: a body that is not an accept's is 400
/// and accepts nothing; a choice is written in the accept's transaction, so
/// a refused accept leaves none, and a decline takes the one kept while it
/// waited for the Master.
#[tokio::test]
async fn an_accepts_choice_lives_and_dies_with_the_accept() {
    let c = cast("om-s12").await;
    let choices = || {
        rusqlite::Connection::open(&c.db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM outbox_accept_choices", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    let ask = |agent: String| {
        let base = c.base.clone();
        async move {
            let (status, v) = send(
                reqwest::Method::PUT,
                format!("{base}/profile/coworker"),
                &sess(&agent),
                Some(json!({ "name": "wren-om-s12" })),
            )
            .await;
            assert_eq!(status, 202, "{v}");
            v["pending"]["id"].as_i64().unwrap()
        }
    };
    let accept = |id: i64, body: &'static str| {
        let url = format!("{}/coworker-requests/{id}/accept", c.base);
        let wren = c.wren.clone();
        async move {
            let r = reqwest::Client::new()
                .post(url)
                .header("x-session-token", wren)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let (_, lyra) = member(&c.base, "lyra-om-s12", "agent").await;
    let id = ask(lyra.clone()).await;
    let (status, said) = accept(id, r#"{"outbox": {"policy": "sometimes"}}"#).await;
    assert_eq!(status, 400, "{said}");
    let (status, said) = accept(id, r#"{"outbox": {"policy": "always", "check": "send"}}"#).await;
    assert_eq!(status, 409, "send is not allowed: {said}");
    assert_eq!(choices(), 0, "a refused accept leaves no choice");
    // While the coworker rules are on, the accept waits for the Master with
    // its choice; the Master's decline takes it.
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/building/settings", c.base),
        &sess(&c.master),
        Some(json!({ "coworker_rules": true })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, said) = accept(id, r#"{"outbox": {"policy": "always", "check": "advise"}}"#).await;
    assert_eq!(status, 200, "{said}");
    assert!(said.contains("awaiting_master"), "{said}");
    assert_eq!(choices(), 1, "kept while it waits");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{id}/decline", c.base),
        &sess(&c.master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(choices(), 0, "a decline takes it");
}

/// An approver lowering an agent's policy while the Master raises the
/// least policy never leaves the agent below it, whichever write lands first.
#[tokio::test]
async fn lowering_while_the_least_rises_never_leaves_an_agent_below_it() {
    let c = cast("om-m3").await;
    for round in 0..20 {
        let (status, v) = c
            .building(&sess(&c.master), json!({ "least_policy": "free" }))
            .await;
        assert_eq!(status, 200, "{round}: {v}");
        let (status, v) = c.agent_outbox(&c.wren, json!({ "policy": "always" })).await;
        assert_eq!(status, 200, "{round}: {v}");
        let master = sess(&c.master);
        let (lowered, raised) = tokio::join!(
            c.agent_outbox(&c.wren, json!({ "policy": "free" })),
            c.building(&master, json!({ "least_policy": "outside" })),
        );
        assert!(matches!(lowered.0, 200 | 409), "{round}: {lowered:?}");
        assert_eq!(raised.0, 200, "{round}: {raised:?}");
        let (_, now) = c.read_outbox(&c.wren).await;
        assert_ne!(now["policy"], "free", "{round}: below the least: {now}");
    }
}

/// GET /outbox lists the holds alone; the Coworker tab carries the
/// Building's limits and the choices an approver may make, from the server.
#[tokio::test]
async fn the_server_says_the_choices_and_the_limits() {
    let c = cast("om-s6").await;
    let (status, v) = send(
        reqwest::Method::GET,
        format!("{}/outbox", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert!(v.get("asking").is_none(), "{v}");
    let (status, v) = c
        .building(&sess(&c.master), json!({ "least_policy": "outside" }))
        .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(words(&v["policies"]), ["outside", "always"], "{v}");
    assert_eq!(
        v["policies"][0]["label"], "Ask me outside our places",
        "{v}"
    );
    let (_, tab) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    let building = &tab["outbox"]["building"];
    assert_eq!(words(&building["policies"]), ["outside", "always"], "{tab}");
    assert_eq!(building["checks"], json!(["me", "advise"]), "{tab}");
    assert_eq!(building["rules_max"], 8);
    assert_eq!(building["rule_chars_max"], 200);
    assert_eq!(building["pause_after"], 3);
    let agent = &tab["agents"][0]["outbox"];
    assert_eq!(words(&agent["policies"]), ["outside", "always"], "{agent}");
    assert!(
        agent["choice"]["says"]
            .as_str()
            .unwrap()
            .contains("except in"),
        "{agent}"
    );
    assert_eq!(agent["checks"], json!(["me", "advise"]), "{agent}");
    let (status, v) = c
        .building(&sess(&c.master), json!({ "may_send": true }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (_, tab) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(
        tab["agents"][0]["outbox"]["checks"],
        json!(["me", "advise", "send"]),
        "{tab}"
    );
}

/// Attack: every body the new routes take, broken (a wrong type, a word
/// that is not one, a field that is not one, not JSON, empty), is 400 with
/// the route's sentence, and changes nothing.
#[tokio::test]
async fn every_broken_body_is_400_and_changes_nothing() {
    let c = cast("om-at1").await;
    let (_, before) = c.read_building(&sess(&c.master)).await;
    let raw = |method: reqwest::Method, path: String, who: String, body: &'static str| {
        let url = format!("{}{path}", c.base);
        async move {
            let r = reqwest::Client::new()
                .request(method, url)
                .header("x-session-token", who)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let policy = format!("/people/{}/outbox-policy", c.tern_id);
    let cases: Vec<(reqwest::Method, String, String, &str)> = vec![
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"enabled": "yes"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"kind": "oracle"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"rules": "be nice"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"rules": [1, 2]}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"least_policy": "sometimes"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"key": "sk-in-the-wrong-place"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"model": "two words"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            r#"{"address": "ftp://models.example.test"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            "not json",
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox".into(),
            c.master.clone(),
            "",
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox/key".into(),
            c.master.clone(),
            r#"{"key": 5}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox/key".into(),
            c.master.clone(),
            r#"{"key": "two parts"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/building/outbox/key".into(),
            c.master.clone(),
            r#"{"key": ""}"#,
        ),
        (
            reqwest::Method::PUT,
            policy.clone(),
            c.wren.clone(),
            r#"{"policy": 1}"#,
        ),
        (
            reqwest::Method::PUT,
            policy.clone(),
            c.wren.clone(),
            r#"{"check": "maybe"}"#,
        ),
        (
            reqwest::Method::PUT,
            policy.clone(),
            c.wren.clone(),
            r#"{"rules": [null]}"#,
        ),
        (
            reqwest::Method::PUT,
            policy.clone(),
            c.wren.clone(),
            r#"{"policy": "always", "owner": "me"}"#,
        ),
        (reqwest::Method::PUT, policy.clone(), c.wren.clone(), "[]"),
        (
            reqwest::Method::PUT,
            "/coworker/outbox".into(),
            c.wren.clone(),
            r#"{"policy": "never"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/coworker/outbox-default".into(),
            c.wren.clone(),
            r#"{"policy": "always"}"#,
        ),
        (
            reqwest::Method::PUT,
            "/coworker/outbox-default".into(),
            c.wren.clone(),
            r#"{"policy": "always", "check": "send", "x": 1}"#,
        ),
    ];
    for (method, path, who, body) in cases {
        let (status, said) = raw(method.clone(), path.clone(), who, body).await;
        assert_eq!(status, 400, "{method} {path} {body}: {said}");
        assert!(
            !said.contains("sk-in-the-wrong-place"),
            "a body is never quoted: {said}"
        );
    }
    let (_, after) = c.read_building(&sess(&c.master)).await;
    assert_eq!(before, after, "nothing changed");
    let (_, mine) = c.read_outbox(&c.wren).await;
    assert_eq!(
        (&mine["policy"], &mine["check"]),
        (&json!("free"), &json!("me")),
        "{mine}"
    );
}

/// Attack: the server stops while a check is in flight; the server that
/// starts on the same database asks again once the claim is old, and the
/// message, never let out meanwhile, gets its verdict.
#[tokio::test]
async fn a_check_in_flight_when_the_server_stops_is_asked_again_after_it_starts() {
    let c = cast("om-at2").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    c.fake.set(Mode::Sleep);
    let (_, held) = c.say("asked as the server stops", json!({})).await;
    let id = held["hold_id"].as_i64().unwrap();
    let started = Instant::now();
    while c.fake.calls().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(15), "never asked");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let Cast {
        db,
        fake,
        log,
        _guard,
        _dir,
        ..
    } = c;
    drop(_guard);
    assert_eq!(
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT judge_state FROM outbox_holds WHERE id = ?1",
                [id],
                |r| { r.get::<_, Option<String>>(0) }
            )
            .unwrap()
            .as_deref(),
        Some("queued"),
        "the claim the stop left"
    );
    fake.set(Mode::Kept);
    let (port, _again) = spawn_server_env(
        MASTER,
        &[
            ("DB_PATH", db.to_str().unwrap().into()),
            ("REQUIRE_SESSIONS", "1".into()),
            ("REQUIRE_INVITE", "1".into()),
            ("TEST_SERVER_LOG_FILE", log.to_str().unwrap().into()),
        ],
    )
    .await;
    // Time passes: the claim is older than a check can be.
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("UPDATE outbox_holds SET judge_at = 1 WHERE id = ?1", [id])
        .unwrap();
    let started = Instant::now();
    loop {
        let (state, decided): (Option<String>, String) = rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT judge_state, state FROM outbox_holds WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(decided, "pending", "never let out: advice only");
        if state.as_deref() == Some("pass") {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(45),
            "never asked again on port {port}: {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    drop(_dir);
}

impl Cast {
    /// An agent of wren's seated in the Ground loca: its key and session.
    async fn agent_of_wren(&self, name: &str) -> (String, String, String) {
        let (key, session) = member(&self.base, name, "agent").await;
        let id = principal_id(&self.base, &session).await;
        let (status, v) = send(
            reqwest::Method::PUT,
            format!("{}/coworker/assign", self.base),
            &sess(&self.master),
            Some(json!({ "agents": [id], "principal_id": principal_id(&self.base, &self.wren).await })),
        )
        .await;
        assert_eq!(status, 200, "{v}");
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/rooms/{}/invites", self.base, self.ground),
            &ADMIN,
            Some(json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{v}");
        (key, session, id)
    }

    /// `name` (with `session`) writes `text` in the Ground loca.
    async fn says_as(&self, (name, session): (&str, &str), text: &str) -> (u16, Value) {
        send(
            reqwest::Method::POST,
            format!("{}/rooms/{}/messages", self.base, self.ground),
            &sess(session),
            Some(json!({ "sender": name, "sender_type": "agent", "text": text })),
        )
        .await
    }

    async fn membership_of(&self, name: &str) -> String {
        let (_, members) = send(
            reqwest::Method::GET,
            format!("{}/members", self.base),
            &ADMIN,
            None,
        )
        .await;
        members
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

/// An agent suspended while the Master raised the
/// least policy writes held once it is resumed. The policy in force is the
/// stored one at least the least policy, read where it is used.
#[tokio::test]
async fn a_resumed_agent_is_held_at_the_least_raised_while_it_was_suspended() {
    let c = cast("om-r2a").await;
    let name = "kite-om-r2a";
    let (key, _, _) = c.agent_of_wren(name).await;
    let id = c.membership_of(name).await;
    let suspend = |on: bool| {
        let url = format!("{}/members/{id}/suspension", c.base);
        async move {
            send(
                reqwest::Method::POST,
                url,
                &ADMIN,
                Some(json!({ "suspended": on })),
            )
            .await
        }
    };
    let (status, v) = suspend(true).await;
    assert!(status < 300, "{v}");
    let (status, v) = c
        .building(&sess(&c.master), json!({ "least_policy": "always" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = suspend(false).await;
    assert!(status < 300, "{v}");
    // Resuming revives no seat: it is let into the loca again.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/rooms/{}/invites", c.base, c.ground),
        &ADMIN,
        Some(json!({ "name": name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let session = super::my_loca::session(&c.base, ("x-room-token", &key), name, "agent").await;
    let (status, v) = c.says_as((name, &session), "after the resume").await;
    assert_eq!(status, 202, "held at the least: {v}");
    let kite = principal_id(&c.base, &session).await;
    let (_, view) = send(
        reqwest::Method::GET,
        format!("{}/people/{kite}/outbox-policy", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(view["policy"], "always", "the policy in force: {view}");
}

/// A stored row below the least policy (written by hand here) never lets a
/// message out unheld: the policy in force is read at the least.
#[tokio::test]
async fn a_row_below_the_least_is_held_at_the_least() {
    let c = cast("om-r2b").await;
    let (status, v) = c
        .building(&sess(&c.master), json!({ "least_policy": "always" }))
        .await;
    assert_eq!(status, 200, "{v}");
    rusqlite::Connection::open(&c.db)
        .unwrap()
        .execute(
            "DELETE FROM outbox_policies WHERE agent_principal = ?1",
            [&c.tern_id],
        )
        .unwrap();
    let (status, v) = c.say("a row says free", json!({})).await;
    assert_eq!(status, 202, "{v}");
    let (_, mine) = c.read_outbox(&c.wren).await;
    assert_eq!(mine["policy"], "always", "{mine}");
    // The policy for a new agent below the least is refused.
    let (status, v) = c
        .building(&sess(&c.master), json!({ "new_agent_policy": "outside" }))
        .await;
    assert_eq!(status, 409, "{v}");
}

/// A pass behind a head that is discarded follows the line, as behind
/// a released one.
#[tokio::test]
async fn a_pass_behind_a_discarded_head_follows() {
    let c = cast("om-n2").await;
    c.allow_send().await;
    let file = c.upload("head.txt").await;
    let (_, head) = c
        .say("the head", json!({ "attachments": [file["id"]] }))
        .await;
    assert!(!c.sent_by_model(&head["hold_id"]).await, "files");
    let (_, behind) = c.say("behind it", json!({})).await;
    assert!(!c.sent_by_model(&behind["hold_id"]).await, "not the head");
    c.discard(&head["hold_id"]).await;
    assert_eq!(
        c.stored(&behind["hold_id"], "decided_by").as_deref(),
        Some("model"),
        "the pass behind it followed"
    );
}

/// Check again is the server's rule. Refused while a
/// check is queued or its verdict still holds; allowed after the rules
/// change; a verdict from an older claim is never written.
#[tokio::test]
async fn check_again_only_where_a_new_check_could_tell_more() {
    let c = cast("om-n5").await;
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "policy": "always", "check": "advise" }))
        .await;
    assert_eq!(status, 200, "{v}");
    let again = |id: Value| {
        let url = format!("{}/outbox/{id}/check", c.base);
        let wren = c.wren.clone();
        async move { send(reqwest::Method::POST, url, &sess(&wren), None).await }
    };
    c.fake.set(Mode::Sleep);
    let (_, held) = c.say("asked twice", json!({})).await;
    let id = held["hold_id"].clone();
    let started = Instant::now();
    while c.fake.calls().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(15), "never asked");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (status, v) = again(id.clone()).await;
    assert_eq!(status, 409, "queued: {v}");
    let hold = c.judged(&id).await;
    assert_eq!(
        hold["judge"]["state"], "error",
        "the sleep timed out: {hold}"
    );
    assert_eq!(hold["judge"]["again"], true, "{hold}");
    c.fake.set(Mode::Kept);
    let (status, v) = again(id.clone()).await;
    assert_eq!(status, 202, "after an error: {v}");
    let hold = c.judged(&id).await;
    assert_eq!(hold["judge"]["state"], "pass", "{hold}");
    assert_eq!(hold["judge"]["again"], false, "{hold}");
    let (status, v) = again(id.clone()).await;
    assert_eq!(status, 409, "its verdict holds: {v}");
    let (status, v) = c
        .agent_outbox(&c.wren, json!({ "rules": ["Only about Release 14."] }))
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = again(id.clone()).await;
    assert_eq!(status, 202, "the rules changed: {v}");
    assert_eq!(c.judged(&id).await["judge"]["state"], "pass");
}

/// An empty change is 400 and logs nothing; a `null`
/// accept body chooses nothing, as no body does; the Master's approval
/// with an Outbox choice is refused, not dropped.
#[tokio::test]
async fn empty_changes_and_choices_nobody_may_make_are_refused() {
    let c = cast("om-n56").await;
    let rows = || {
        rusqlite::Connection::open(&c.db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM outbox_model_log", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    let before = rows();
    for body in [json!({}), json!({ "policy": null })] {
        let (status, v) = c.agent_outbox(&c.wren, body.clone()).await;
        assert_eq!(status, 400, "{body}: {v}");
    }
    assert_eq!(rows(), before, "no log row");
    // A person's ask the Master approves: the Master's approval with a
    // choice is refused.
    let (_, rook) = member(&c.base, "rook-om-n56", "agent").await;
    let rook_id = principal_id(&c.base, &rook).await;
    let (status, asked) = send(
        reqwest::Method::POST,
        format!("{}/coworker/agents/{rook_id}/ask", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    assert_eq!(status, 202, "{asked}");
    let accept = |who: String, body: &'static str| {
        let url = format!(
            "{}/coworker-requests/{}/accept",
            c.base,
            asked["id"].as_str().unwrap()
        );
        async move {
            let r = reqwest::Client::new()
                .post(url)
                .header("x-session-token", who)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let (status, said) = accept(
        c.master.clone(),
        r#"{"outbox": {"policy": "always", "check": "me"}}"#,
    )
    .await;
    assert_eq!(status, 400, "{said}");
    let (status, said) = accept(c.master.clone(), "null").await;
    assert_eq!(status, 200, "null chooses nothing: {said}");
}

/// A least policy stored while the Outbox could work holds nobody once the
/// Building restarts where it cannot: an unproven writer speaks, an agent
/// admitted there gets no row and writes unheld, lowering the least changes
/// nothing of that, and a person's Accept is taken.
#[tokio::test]
async fn a_least_stored_where_the_outbox_cannot_work_holds_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("least.db");
    let (port, guard) = super::my_loca::building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    super::my_loca::turn_rules(&base, true).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/building/outbox"),
        &sess(&master),
        Some(json!({ "least_policy": "always" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    drop(guard);
    wait_for_server_shutdown(port).await;
    // The same database, where writers are not proven.
    let (port, _guard) =
        spawn_server_env(MASTER, &[("DB_PATH", db.to_str().unwrap().into())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    let (_, view) = send(
        reqwest::Method::GET,
        format!("{base}/building/outbox"),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(view["available"], false, "{view}");
    create_test_room(port, MASTER, "open-least").await;
    let unproven = |text: &'static str| {
        let base = base.clone();
        async move {
            send(
                reqwest::Method::POST,
                format!("{base}/rooms/open-least/messages"),
                &[],
                Some(json!({ "sender": "visitor-least", "sender_type": "user", "text": text })),
            )
            .await
        }
    };
    let (status, v) = unproven("unproven").await;
    assert!(status < 300, "an unproven writer speaks: {status} {v}");
    let (_, moth) = member(&base, "moth-least", "agent").await;
    let moth_id = principal_id(&base, &moth).await;
    let rows = || {
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM outbox_policies", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(rows(), 0, "no row for the agent admitted there");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/open-least/invites"),
        &ADMIN,
        Some(json!({ "name": "moth-least" })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/open-least/messages"),
        &sess(&moth),
        Some(json!({ "sender": "moth-least", "sender_type": "agent", "text": "new agent" })),
    )
    .await;
    assert_eq!(status, 201, "written unheld: {v}");
    let (_, mine) = send(
        reqwest::Method::GET,
        format!("{base}/people/{moth_id}/outbox-policy"),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(mine["policy"], "free", "{mine}");
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/building/outbox"),
        &sess(&master),
        Some(json!({ "least_policy": "free" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = unproven("unproven again").await;
    assert!(status < 300, "{status} {v}");
    // A person's Accept of an ask from before the door was opened is taken.
    let (_, wren) = member(&base, "wren-least", "user").await;
    let wren_id = principal_id(&base, &wren).await;
    let asked = rusqlite::Connection::open(&db).unwrap();
    asked
        .execute(
            "INSERT INTO coworkers (agent_principal, human_principal, state, asked_by, asked_at)
             VALUES (?1, ?2, 'pending', ?1, 1)",
            [&moth_id, &wren_id],
        )
        .unwrap();
    let id = asked.last_insert_rowid();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/coworker-requests/{id}/accept"),
        &sess(&wren),
        None,
    )
    .await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(rows(), 0, "still no row");
}
