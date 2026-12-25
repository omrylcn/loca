//! The Outbox over HTTP and the loca socket: an agent whose coworker asked
//! for it has its messages wait where anyone else would read them, and only
//! its approver (the coworker, the Master while it has none) lets one out,
//! from their own person session. Names are invented per test.
use super::my_loca::{
    ask, ask_and_accept, building, home, member, principal_id, send, sess, session, turn_rules,
    ADMIN, MASTER,
};
use super::*;
use serde_json::json;

/// A Building with a person, the agent whose coworker they are, another
/// person, the Master's own session, and a Ground loca where all three sit.
pub(super) struct Cast {
    pub(super) base: String,
    pub(super) port: u16,
    pub(super) wren: String,
    pub(super) wren_name: String,
    pub(super) tern: String,
    pub(super) tern_key: String,
    pub(super) tern_id: String,
    pub(super) tern_name: String,
    pub(super) heron: String,
    pub(super) heron_key: String,
    pub(super) master: String,
    pub(super) ground: String,
    /// A second Ground loca where the same three sit.
    pub(super) annex: String,
    pub(super) db: std::path::PathBuf,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
}

pub(super) async fn cast(tag: &str) -> Cast {
    let dir = tempfile::tempdir().unwrap();
    let (port, guard) = building(&dir.path().join("outbox.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let wren_name = format!("wren-{tag}");
    let tern_name = format!("tern-{tag}");
    let (_, wren) = member(&base, &wren_name, "user").await;
    let (tern_key, tern) = member(&base, &tern_name, "agent").await;
    let (heron_key, heron) = member(&base, &format!("heron-{tag}"), "user").await;
    let tern_id = principal_id(&base, &tern).await;
    ask_and_accept(&base, &tern, &wren, &wren_name).await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    let (ground, annex) = (format!("ground-{tag}"), format!("annex-{tag}"));
    for loca in [&ground, &annex] {
        create_test_room(port, MASTER, loca).await;
        for name in [&wren_name, &tern_name, &format!("heron-{tag}")] {
            let (status, v) = send(
                reqwest::Method::POST,
                format!("{base}/rooms/{loca}/invites"),
                &ADMIN,
                Some(json!({ "name": name })),
            )
            .await;
            assert!(status < 300, "seat {name}: {status} {v}");
        }
    }
    turn_rules(&base, true).await;
    Cast {
        base,
        port,
        wren,
        wren_name,
        tern,
        tern_key,
        tern_id,
        tern_name,
        heron,
        heron_key,
        master,
        ground,
        annex,
        db: dir.path().join("outbox.db"),
        _guard: guard,
        _dir: dir,
    }
}

impl Cast {
    /// `who` (a session) posts `text` in `room`, the body extended by `extra`.
    pub(super) async fn post(
        &self,
        room: &str,
        who: &str,
        text: &str,
        extra: Value,
    ) -> (u16, Value) {
        let mut body = json!({ "sender": "x", "sender_type": "agent", "text": text });
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            body[k] = v;
        }
        send(
            reqwest::Method::POST,
            format!("{}/rooms/{room}/messages", self.base),
            &sess(who),
            Some(body),
        )
        .await
    }

    pub(super) async fn policy(&self, who: &[(&str, &str)], policy: &str) -> (u16, Value) {
        send(
            reqwest::Method::PUT,
            format!("{}/people/{}/outbox-policy", self.base, self.tern_id),
            who,
            Some(json!({ "policy": policy })),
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

    pub(super) async fn decide(
        &self,
        who: &[(&str, &str)],
        id: &Value,
        verb: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        send(
            reqwest::Method::POST,
            format!("{}/outbox/{id}/{verb}", self.base),
            who,
            body,
        )
        .await
    }

    pub(super) async fn texts(&self, room: &str, who: &str) -> Vec<Value> {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/rooms/{room}/messages", self.base),
            &sess(who),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v.as_array()
            .or_else(|| v["messages"].as_array())
            .cloned()
            .unwrap_or_default()
    }

    /// `who`'s choice for agents that become theirs later.
    async fn put_default(&self, who: &str, body: Value) -> (u16, Value) {
        send(
            reqwest::Method::PUT,
            format!("{}/coworker/outbox-default", self.base),
            &sess(who),
            Some(body),
        )
        .await
    }

    /// The Outbox of `agent` as `who` reads it.
    async fn outbox_of(&self, who: &str, agent: &str) -> Value {
        send(
            reqwest::Method::GET,
            format!("{}/people/{agent}/outbox-policy", self.base),
            &sess(who),
            None,
        )
        .await
        .1
    }

    /// The Birebir `opener` opens with `name`.
    pub(super) async fn birebir(&self, opener: &str, name: &str) -> String {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/birebirs", self.base),
            &sess(opener),
            Some(json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "open a Birebir with {name}: {status} {v}");
        v["birebir"]["room"].as_str().unwrap().to_string()
    }

    /// A column of hold `id` as stored.
    fn stored(&self, id: &Value, column: &str) -> Option<String> {
        let conn = rusqlite::Connection::open(&self.db).unwrap();
        conn.query_row(
            &format!("SELECT {column} FROM outbox_holds WHERE id = ?1"),
            [id.as_i64().unwrap()],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// The person `name`'s session taken with their invite to `room` only.
    async fn invite_session(&self, room: &str, name: &str) -> String {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/rooms/{room}/invites", self.base),
            &ADMIN,
            Some(json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{v}");
        let invite = v["token"].as_str().unwrap().to_string();
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/sessions", self.base),
            &[("x-room-token", invite.as_str())],
            Some(json!({ "name": name, "kind": "user", "loca": room })),
        )
        .await;
        assert!(status < 300, "{v}");
        v["session_token"].as_str().unwrap().to_string()
    }

    pub(super) async fn notices(&self, who: &str) -> Vec<Value> {
        let (status, v) = send(
            reqwest::Method::GET,
            format!("{}/notifications", self.base),
            &sess(who),
            None,
        )
        .await;
        assert_eq!(status, 200, "{v}");
        v["notifications"].as_array().cloned().unwrap_or_default()
    }
}

fn said(messages: &[Value], text: &str) -> bool {
    messages.iter().any(|m| m["text"] == text)
}

#[tokio::test]
async fn outside_holds_an_agents_words_wherever_anyone_else_would_read_them() {
    let c = cast("ob1").await;
    let ground = c.ground.as_str();
    // Free, the default: nothing changes.
    let (status, v) = c.post(ground, &c.tern, "free words", json!({})).await;
    assert_eq!(status, 201, "{v}");
    let (status, v) = c
        .post(ground, &c.wren, "an old line of wren", json!({}))
        .await;
    assert_eq!(status, 201, "{v}");
    let wren_line = v["id"].clone();

    let (status, view) = c.policy(&sess(&c.wren), "outside").await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["policy"], "outside");
    assert_eq!(view["approver"], c.wren_name.as_str());
    assert_eq!(view["approver_is_master"], false);
    assert_eq!(view["set_by"], c.wren_name.as_str());
    assert_eq!(view["you_approve"], true);

    // A person's page in the loca sees a wordless line, never the words.
    let url = format!("ws://127.0.0.1:{}/ws?room={ground}", c.port);
    let mut page = connect_ws_protocols(
        url,
        &["loca.v1".into(), format!("loca.session.{}", c.heron)],
    )
    .await;
    wait_for(&mut page, |v| v["t"] == "history").await;
    let (status, receipt) = c.post(ground, &c.tern, "held words", json!({})).await;
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt["held"], true);
    assert!(receipt["hold_id"].as_i64().unwrap() > 0);
    assert_eq!(receipt["sender"], c.tern_name.as_str());
    assert_eq!(receipt["approver"], c.wren_name.as_str());
    assert_eq!(receipt["approver_is_master"], false);
    assert!(receipt["expires_at"].as_u64().unwrap() > 0);
    let line = wait_for(&mut page, |v| v["t"] == "outbox").await;
    assert_eq!(line["line"]["state"], "waiting");
    assert_eq!(line["line"]["agent"], c.tern_name.as_str());
    assert_eq!(line["line"]["id"], receipt["hold_id"]);
    assert!(!line.to_string().contains("held words"), "{line}");
    let (status, _) = c.post(ground, &c.heron, "heron speaks", json!({})).await;
    assert_eq!(status, 201);
    let heard = wait_for(&mut page, |v| {
        assert!(
            !v.to_string().contains("held words"),
            "the held words reached the loca: {v}"
        );
        v["t"] == "msg" && v["message"]["text"] == "heron speaks"
    })
    .await;
    assert_eq!(heard["message"]["sender"], format!("heron-ob1"));
    assert!(!said(&c.texts(ground, &c.heron).await, "held words"));
    let (status, lines) = send(
        reqwest::Method::GET,
        format!("{}/rooms/{ground}/outbox", c.base),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!(status, 200, "{lines}");
    assert_eq!(lines["lines"][0]["id"], receipt["hold_id"]);

    // A reply to its coworker's own line, and a body claiming a check, wait
    // the same: nothing the message says or answers is read.
    let (status, v) = c
        .post(
            ground,
            &c.tern,
            "a reply",
            json!({ "reply_to": wren_line, "target": c.wren_name }),
        )
        .await;
    assert_eq!(status, 202, "{v}");
    let (status, v) = c
        .post(
            ground,
            &c.tern,
            "claimed",
            json!({ "checked": { "by": c.wren_name, "edited": false }, "checked_by": c.wren_name }),
        )
        .await;
    assert_eq!(status, 202, "{v}");

    // Their own places: the coworker's Birebir and the coworker's own loca.
    let ours = c.birebir(&c.wren, &c.tern_name).await;
    let (status, v) = c.post(&ours, &c.tern, "just us", json!({})).await;
    assert_eq!(status, 201, "{v}");
    let mine = home(&c.base, &c.wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, v) = c.post(&mine, &c.tern, "in wren's loca", json!({})).await;
    assert_eq!(status, 201, "{v}");
    // Another loca is outside too.
    let (status, v) = c.post(&c.annex, &c.tern, "to heron", json!({})).await;
    assert_eq!(status, 202, "{v}");

    // No route edits a delivered message (there is none at its path); a
    // later one must meet the gate.
    let delivered = c.texts(ground, &c.tern).await[0]["id"].clone();
    for method in [reqwest::Method::PUT, reqwest::Method::PATCH] {
        let (status, _) = send(
            method,
            format!("{}/rooms/{ground}/messages/{delivered}", c.base),
            &sess(&c.tern),
            Some(json!({ "text": "rewritten" })),
        )
        .await;
        assert_eq!(status, 404);
    }
}

#[tokio::test]
async fn only_the_approver_lets_a_message_out_in_the_order_written() {
    let c = cast("ob2").await;
    let ground = c.ground.as_str();
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let (status, one) = c
        .post(ground, &c.tern, "first", json!({ "op_id": "op-1" }))
        .await;
    assert_eq!(status, 202, "{one}");
    // The same operation again is the same hold; a new one with the same
    // words is a second hold behind it.
    let (status, again) = c
        .post(ground, &c.tern, "first", json!({ "op_id": "op-1" }))
        .await;
    assert_eq!((status, &again["hold_id"]), (202, &one["hold_id"]));
    let (status, two) = c
        .post(ground, &c.tern, "first", json!({ "op_id": "op-2" }))
        .await;
    assert_eq!(status, 202, "{two}");
    assert_ne!(two["hold_id"], one["hold_id"]);

    let holds = c.holds(&c.wren).await;
    assert_eq!(holds.len(), 2, "{holds:?}");
    assert_eq!(holds[0]["text"], "first");
    assert_eq!(holds[0]["head"], true);
    assert_eq!(holds[1]["head"], false);
    assert_eq!(holds[0]["room_kind"], "ordinary");
    assert_eq!(holds[0]["readers"]["people"], 2, "{}", holds[0]);
    assert!(c.holds(&c.heron).await.is_empty(), "nobody else sees them");
    // Who approves tern now, as each reads its policy.
    let policy = |who: String| {
        let url = format!("{}/people/{}/outbox-policy", c.base, c.tern_id);
        async move { send(reqwest::Method::GET, url, &sess(&who), None).await }
    };
    let (status, v) = policy(c.wren.clone()).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        (&v["policy"], &v["you_approve"]),
        (&json!("outside"), &json!(true))
    );
    let (status, _) = policy(c.heron.clone()).await;
    assert_eq!(status, 403, "not its approver");
    let (status, v) = policy(c.master.clone()).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["you_approve"], false, "it has a coworker");

    // Nobody but wren, from wren's own session, decides.
    let id = &one["hold_id"];
    let tern_key = [("x-room-token", c.tern_key.as_str())];
    for (who, header, want) in [
        ("the agent's session", sess(&c.tern).to_vec(), 403),
        ("the agent's key", tern_key.to_vec(), 403),
        ("the root key alone", ADMIN.to_vec(), 403),
        ("another person", sess(&c.heron).to_vec(), 404),
        (
            "the Master, while a coworker exists",
            sess(&c.master).to_vec(),
            404,
        ),
        ("nobody", vec![], 401),
    ] {
        let (status, v) = c.decide(&header, id, "approve", None).await;
        assert_eq!(status, want, "{who}: {v}");
    }
    let (status, v) = c
        .decide(&sess(&c.wren), &two["hold_id"], "approve", None)
        .await;
    assert_eq!((status, v.as_str()), (409, Some("not first in line")));

    let smaster = {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{}/smasters", c.base),
            &ADMIN,
            Some(json!({ "name": "kite-ob2" })),
        )
        .await;
        assert!(status < 300, "{v}");
        session(
            &c.base,
            ("x-admin-token", v["token"].as_str().unwrap()),
            "kite-ob2",
            "user",
        )
        .await
    };
    let (status, v) = c.decide(&sess(&smaster), id, "approve", None).await;
    assert_eq!(status, 404, "a Smaster who is not the approver: {v}");
    create_test_room(c.port, MASTER, "side-ob2").await;
    let scoped = c.invite_session("side-ob2", &c.wren_name).await;
    let (status, v) = c.decide(&sess(&scoped), id, "approve", None).await;
    assert_eq!(status, 403, "the approver's invite session: {v}");
    let (status, v) = c
        .decide(
            &sess(&c.wren),
            id,
            "edit",
            Some(json!({ "text": "with a file", "attachments": ["0".repeat(64)] })),
        )
        .await;
    assert_eq!(status, 400, "a file the hold does not cite: {v}");
    let (status, v) = c
        .post(ground, &c.tern, "sly", json!({ "op_id": "outbox-1" }))
        .await;
    assert_eq!(status, 400, "a release's operation id: {v}");

    // The approval arrives as `sent` right before its message.
    let url = format!("ws://127.0.0.1:{}/ws?room={ground}", c.port);
    let mut page = connect_ws_protocols(
        url,
        &["loca.v1".into(), format!("loca.session.{}", c.heron)],
    )
    .await;
    wait_for(&mut page, |v| v["t"] == "history").await;
    let (status, out) = c.decide(&sess(&c.wren), id, "approve", None).await;
    assert_eq!(status, 200, "{out}");
    let sent = wait_for(&mut page, |v| {
        assert!(
            v["t"] != "msg" || v["message"]["text"] != "first",
            "the message came before its `sent` line"
        );
        v["t"] == "outbox" && v["line"]["state"] == "sent"
    })
    .await;
    assert_eq!(&sent["line"]["id"], id);
    wait_for(&mut page, |v| {
        v["t"] == "msg" && v["message"]["text"] == "first"
    })
    .await;
    assert_eq!(c.stored(id, "body"), None, "approved words are not kept");
    assert_eq!(c.stored(id, "attachments"), None);
    assert_eq!(out["message"]["text"], "first");
    assert_eq!(out["message"]["checked_by"], c.wren_name.as_str());
    assert!(out["message"].get("checked_edited").is_none());
    assert_eq!(out["hold"]["state"], "approved");
    assert!(out["hold"]["text"].is_null());
    let read = c.texts(ground, &c.heron).await;
    assert!(read
        .iter()
        .any(|m| m["id"] == out["message"]["id"] && m["checked_by"] == c.wren_name.as_str()));
    // The operation now answers the message it became.
    let (status, replay) = c
        .post(ground, &c.tern, "first", json!({ "op_id": "op-1" }))
        .await;
    assert_eq!((status, &replay["id"]), (201, &out["message"]["id"]));

    let (status, edited) = c
        .decide(
            &sess(&c.wren),
            &two["hold_id"],
            "edit",
            Some(json!({ "text": "second, edited" })),
        )
        .await;
    assert_eq!(status, 200, "{edited}");
    assert_eq!(edited["message"]["text"], "second, edited");
    assert_eq!(edited["message"]["checked_edited"], true);
    assert_eq!(edited["hold"]["state"], "edited");
    assert_eq!(c.stored(&two["hold_id"], "body"), None);
    let (status, v) = c
        .decide(&sess(&c.wren), &two["hold_id"], "approve", None)
        .await;
    assert_eq!((status, v.as_str()), (409, Some("already decided")));
    let told = c.notices(&c.tern).await;
    let notice = told
        .iter()
        .find(|n| n["title"] == "Outbox: edited")
        .expect("the agent hears the edit");
    assert!(notice["body"].as_str().unwrap().contains("second, edited"));

    // Discarded: never sent, and the operation is answered as dropped.
    let (_, three) = c
        .post(ground, &c.tern, "third", json!({ "op_id": "op-3" }))
        .await;
    let (status, gone) = c
        .decide(&sess(&c.wren), &three["hold_id"], "discard", None)
        .await;
    assert_eq!(status, 200, "{gone}");
    assert!(gone["hold"]["text"].is_null());
    assert_eq!(
        c.stored(&three["hold_id"], "body"),
        None,
        "discarded words are not kept"
    );
    assert_eq!(
        c.stored(&three["hold_id"], "state").as_deref(),
        Some("discarded")
    );
    let (status, dropped) = c
        .post(ground, &c.tern, "third", json!({ "op_id": "op-3" }))
        .await;
    assert_eq!(status, 410, "{dropped}");
    assert_eq!(dropped["dropped"], true);
    assert_eq!(dropped["outcome"], "discarded");
    assert!(!said(&c.texts(ground, &c.heron).await, "third"));
    let discarded = c
        .notices(&c.tern)
        .await
        .into_iter()
        .find(|n| n["title"] == "Outbox: discarded")
        .expect("the agent hears the discard");
    assert!(!discarded["body"].as_str().unwrap().contains("third"));

    // Any waiting message may be discarded, first in line or not.
    let (_, four) = c.post(ground, &c.tern, "four", json!({})).await;
    let (_, five) = c.post(ground, &c.tern, "five", json!({})).await;
    assert_eq!(
        c.decide(&sess(&c.wren), &five["hold_id"], "discard", None)
            .await
            .0,
        200
    );
    assert_eq!(
        c.decide(&sess(&c.wren), &four["hold_id"], "approve", None)
            .await
            .0,
        200
    );
    // Wren was told only when a first message began to wait: holds 1, 3, 4.
    let waits: Vec<Value> = c
        .notices(&c.wren)
        .await
        .into_iter()
        .filter(|n| n["title"] == format!("Outbox: @{} waits", c.tern_name))
        .collect();
    assert_eq!(waits.len(), 3);
    assert!(waits.iter().all(|n| n["action"] == "outbox"), "{waits:?}");
    let told = c.notices(&c.tern).await;
    assert!(told
        .iter()
        .filter(|n| n["title"].as_str().unwrap_or("").starts_with("Outbox:"))
        .all(|n| n.get("action").is_none()));
}

#[tokio::test]
async fn the_master_approves_for_an_agent_with_no_coworker() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("outbox-master.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (_, rover) = member(&base, "rover-ob3", "agent").await;
    let (_, kite) = member(&base, "kite-ob3", "user").await;
    let rover_id = principal_id(&base, &rover).await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    turn_rules(&base, true).await;
    let master_name = profile_name(&base, &master).await;
    let url = format!("{base}/people/{rover_id}/outbox-policy");
    let set = |who: String, policy: &'static str| {
        let url = url.clone();
        async move {
            send(
                reqwest::Method::PUT,
                url,
                &sess(&who),
                Some(json!({ "policy": policy })),
            )
            .await
        }
    };
    assert_eq!(
        set(kite.clone(), "outside").await.0,
        403,
        "not its approver"
    );
    let (status, v) = set(rover.clone(), "free").await;
    assert_eq!(status, 403, "an agent never relaxes its own review: {v}");
    let (status, v) = set(master.clone(), "bogus").await;
    assert_eq!(status, 400, "{v}");
    let (status, v) = set(master.clone(), "outside").await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["approver_is_master"], true);
    assert_eq!(
        (&v["you_approve"], &v["available"]),
        (&json!(true), &json!(true))
    );
    let (status, v) = send(reqwest::Method::GET, url.clone(), &ADMIN, None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["you_approve"], false,
        "the root key alone approves nothing"
    );
    let (status, v) = send(reqwest::Method::GET, url.clone(), &sess(&master), None).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["you_approve"], true,
        "an agent with no coworker asks the Master"
    );
    let (status, v) = send(reqwest::Method::GET, url.clone(), &sess(&rover), None).await;
    assert_eq!((status, &v["policy"]), (200, &json!("outside")));
    assert_eq!(
        v["you_approve"], false,
        "the agent reads it, never approves"
    );

    let (status, opened) = send(
        reqwest::Method::POST,
        format!("{base}/birebirs"),
        &sess(&master),
        Some(json!({ "name": "rover-ob3" })),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    let ours = opened["birebir"]["room"].as_str().unwrap().to_string();
    let say = |room: String, text: &'static str| {
        let (base, rover) = (base.clone(), rover.clone());
        async move {
            send(
                reqwest::Method::POST,
                format!("{base}/rooms/{room}/messages"),
                &sess(&rover),
                Some(json!({ "sender": "x", "sender_type": "agent", "text": text })),
            )
            .await
        }
    };
    let (status, v) = say(ours.clone(), "to the Master").await;
    assert_eq!(status, 201, "{v}");
    create_test_room(port, MASTER, "plaza-ob3").await;
    send(
        reqwest::Method::POST,
        format!("{base}/rooms/plaza-ob3/invites"),
        &ADMIN,
        Some(json!({ "name": "rover-ob3" })),
    )
    .await;
    let (status, receipt) = say("plaza-ob3".into(), "to the plaza").await;
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt["approver"], master_name.as_str());
    assert_eq!(receipt["approver_is_master"], true);
    let (status, out) = send(
        reqwest::Method::POST,
        format!("{base}/outbox/{}/approve", receipt["hold_id"]),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["message"]["checked_by"], master_name.as_str());

    // Always: even their Birebir waits.
    assert_eq!(set(master.clone(), "always").await.0, 200);
    let (status, v) = say(ours, "again").await;
    assert_eq!(status, 202, "{v}");
}

async fn profile_name(base: &str, session: &str) -> String {
    super::my_loca::profile(base, session).await["principal"]["display_name"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn a_loca_that_refuses_it_now_keeps_it_waiting() {
    let c = cast("ob4").await;
    let ground = c.ground.as_str();
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let (_, held) = c.post(ground, &c.tern, "still waits", json!({})).await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/rooms/{ground}/moderate", c.base),
        &ADMIN,
        Some(json!({ "action": "mute", "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, v) = c
        .decide(&sess(&c.wren), &held["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 409, "{v}");
    assert!(v.as_str().unwrap().contains("muted"), "{v}");
    assert_eq!(c.holds(&c.wren).await[0]["state"], "pending");
    assert!(!said(&c.texts(ground, &c.heron).await, "still waits"));
    // Muted, a new message is refused as before, never held.
    let (status, v) = c.post(ground, &c.tern, "while muted", json!({})).await;
    assert_eq!(status, 403, "{v}");
    assert_eq!(c.holds(&c.wren).await.len(), 1);
    // Closed and deleted, the loca's waiting message ends with it, told.
    for (method, url, body) in [
        (
            reqwest::Method::PUT,
            format!("{}/rooms/{ground}/settings", c.base),
            Some(json!({ "archived": true })),
        ),
        (
            reqwest::Method::DELETE,
            format!("{}/rooms/{ground}", c.base),
            None,
        ),
    ] {
        let (status, v) = send(method, url, &ADMIN, body).await;
        assert!(status < 300, "{v}");
    }
    assert!(
        c.holds(&c.wren).await.is_empty(),
        "a deleted loca keeps nothing waiting"
    );
    assert!(c
        .notices(&c.tern)
        .await
        .iter()
        .any(|n| n["title"] == "Outbox: discarded"));
}

/// The Outbox goes off with the coworker rules: an accept that waited for the
/// Master is recorded then, nothing is held, and the policy its coworker had
/// set is neither lost nor lowered: on again, it holds for the new approver.
#[tokio::test]
async fn an_accept_recorded_when_the_rules_go_off_keeps_the_agents_policy() {
    let c = cast("ob13").await;
    let (status, asked) = super::my_loca::ask(&c.base, &c.tern, "heron-ob13").await;
    assert_eq!(status, 202);
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{}/accept", c.base, asked.unwrap()),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!(
        (status, &v["state"]),
        (200, &json!("awaiting_master")),
        "{v}"
    );
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/people/{}/outbox-policy", c.base, c.tern_id),
        &sess(&c.wren),
        Some(json!({ "check": "advise" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    // The new coworker's own default is laxer: it lowers no policy unseen,
    // and its more careful check step is theirs.
    let (status, v) = c
        .put_default(&c.heron, json!({ "policy": "free", "check": "me" }))
        .await;
    assert_eq!(status, 200, "{v}");
    turn_rules(&c.base, false).await;
    let read = |who: String| {
        let url = format!("{}/people/{}/outbox-policy", c.base, c.tern_id);
        async move { send(reqwest::Method::GET, url, &sess(&who), None).await.1 }
    };
    // The sweep runs every 15 seconds: up to 60 seconds for it.
    let mut recorded = false;
    for _ in 0..120 {
        recorded = read(c.heron.clone()).await["approver"] == "heron-ob13";
        if recorded {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(recorded, "the accept is recorded");
    let off = read(c.heron.clone()).await;
    assert_eq!(
        (&off["available"], &off["policy"]),
        (&json!(false), &json!("free")),
        "{off}"
    );
    let (status, v) = c.post(&c.ground, &c.tern, "freely", json!({})).await;
    assert_eq!(status, 201, "{v}");
    turn_rules(&c.base, true).await;
    let on = read(c.heron.clone()).await;
    assert_eq!(
        (&on["available"], &on["policy"]),
        (&json!(true), &json!("outside")),
        "{on}"
    );
    assert_eq!(on["check"], "me", "{on}");
}

/// A choice made with an accept that waited for the Master is not lost when
/// the coworker rules go off first: it holds once they are on again.
#[tokio::test]
async fn a_choice_that_waited_with_an_accept_outlives_the_rules_going_off() {
    let c = cast("ob14").await;
    let (status, asked) = super::my_loca::ask(&c.base, &c.tern, "heron-ob14").await;
    assert_eq!(status, 202);
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{}/accept", c.base, asked.unwrap()),
        &sess(&c.heron),
        Some(json!({ "outbox": { "policy": "always", "check": "advise" } })),
    )
    .await;
    assert_eq!(
        (status, &v["state"]),
        (200, &json!("awaiting_master")),
        "{v}"
    );
    turn_rules(&c.base, false).await;
    // The sweep runs every 15 seconds: up to 60 seconds for it.
    let mut recorded = false;
    for _ in 0..120 {
        recorded = c.outbox_of(&c.heron, &c.tern_id).await["approver"] == "heron-ob14";
        if recorded {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(recorded, "the accept is recorded");
    let (status, v) = c.post(&c.ground, &c.tern, "off", json!({})).await;
    assert_eq!(status, 201, "off, it holds nobody: {v}");
    turn_rules(&c.base, true).await;
    let on = c.outbox_of(&c.heron, &c.tern_id).await;
    assert_eq!(
        (&on["policy"], &on["check"]),
        (&json!("always"), &json!("advise")),
        "{on}"
    );
}

/// An agent admitted while the coworker rules are off gets its coworker's
/// choice for later agents all the same, and it holds once they are on.
#[tokio::test]
async fn an_agent_admitted_while_the_rules_are_off_is_given_its_default() {
    let c = cast("ob15").await;
    let wren_id = principal_id(&c.base, &c.wren).await;
    let (status, v) = c
        .put_default(&c.wren, json!({ "policy": "always", "check": "me" }))
        .await;
    assert_eq!(status, 200, "{v}");
    turn_rules(&c.base, false).await;
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members", c.base),
        &ADMIN,
        Some(json!({ "name": "lark-ob15", "kind": "agent", "coworker": wren_id })),
    )
    .await;
    assert_eq!(status, 201, "{v}");
    let (_, tab) = send(
        reqwest::Method::GET,
        format!("{}/coworker/agents", c.base),
        &sess(&c.wren),
        None,
    )
    .await;
    let lark = tab["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "lark-ob15")
        .unwrap_or_else(|| panic!("{tab}"));
    assert_eq!(lark["outbox"]["policy"], "free", "off: {lark}");
    let id = lark["id"].as_str().unwrap().to_string();
    turn_rules(&c.base, true).await;
    let on = c.outbox_of(&c.wren, &id).await;
    assert_eq!(on["policy"], "always", "{on}");
}

/// With the coworker rules off, an agent whose message still waits keeps
/// the approver it waits for: a person it asked before becomes its coworker
/// only once the message is decided.
#[tokio::test]
async fn an_agent_with_a_waiting_message_keeps_its_approver_while_the_rules_are_off() {
    let c = cast("ob16").await;
    let (status, id) = ask(&c.base, &c.tern, "heron-ob16").await;
    assert_eq!(status, 202);
    let id = id.unwrap();
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let (status, held) = c.post(&c.ground, &c.tern, "for wren", json!({})).await;
    assert_eq!(status, 202, "{held}");
    turn_rules(&c.base, false).await;
    let accept = || async {
        send(
            reqwest::Method::POST,
            format!("{}/coworker-requests/{id}/accept", c.base),
            &sess(&c.heron),
            None,
        )
        .await
    };
    let (status, v) = accept().await;
    assert_eq!(status, 409, "{v}");
    assert!(
        v.as_str()
            .unwrap()
            .contains("message waiting for approval: @wren-ob16"),
        "{v}"
    );
    let (status, v) = c
        .decide(&sess(&c.wren), &held["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 200, "{v}");
    let (status, v) = accept().await;
    assert_eq!(status, 200, "{v}");
}

#[tokio::test]
async fn a_socket_send_waits_like_a_post() {
    let c = cast("ob5").await;
    let ground = c.ground.as_str();
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let url = format!("ws://127.0.0.1:{}/ws?room={ground}", c.port);
    let mut agent =
        connect_ws_protocols(url, &["loca.v1".into(), format!("loca.session.{}", c.tern)]).await;
    wait_for(&mut agent, |v| v["t"] == "history").await;
    agent
        .send(WsMessage::Text(
            json!({ "t": "send", "text": "by socket" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let line = wait_for(&mut agent, |v| v["t"] == "outbox").await;
    assert_eq!(line["line"]["state"], "waiting");
    let holds = c.holds(&c.wren).await;
    assert_eq!(holds[0]["text"], "by socket");
    assert!(!said(&c.texts(ground, &c.heron).await, "by socket"));
}

#[tokio::test]
async fn a_caretakers_answer_waits_for_its_approver() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("outbox-care.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (care_key, care) = member(&base, "loca-care", "agent").await;
    let care_id = principal_id(&base, &care).await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    turn_rules(&base, true).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/people/{care_id}/outbox-policy"),
        &sess(&master),
        Some(json!({ "policy": "outside" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    create_test_room(port, MASTER, "kll-ob6").await;
    let (status, summons) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/kll-ob6/messages"),
        &sess(&master),
        Some(json!({ "sender": "x", "sender_type": "user", "text": "@loca-care who runs this?" })),
    )
    .await;
    assert_eq!(status, 201, "{summons}");
    let signal = format!("summon:kll-ob6:{}:loca-care", summons["id"]);
    let (status, receipt) = send(
        reqwest::Method::POST,
        format!("{base}/care/summons/{signal}/reply"),
        &[("x-room-token", care_key.as_str())],
        Some(json!({ "text": "the Master does" })),
    )
    .await;
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt["held"], true);
    assert_eq!(receipt["approver_is_master"], true);
    // Sent again while it waits: the same hold, never a second answer.
    let (status, again) = send(
        reqwest::Method::POST,
        format!("{base}/care/summons/{signal}/reply"),
        &[("x-room-token", care_key.as_str())],
        Some(json!({ "text": "the Master, as I said" })),
    )
    .await;
    assert_eq!(
        (status, &again["hold_id"]),
        (202, &receipt["hold_id"]),
        "{again}"
    );
    let (status, list) = send(
        reqwest::Method::GET,
        format!("{base}/outbox"),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(list["holds"].as_array().unwrap().len(), 1, "{list}");

    // Approved, it is the caretaker's answer in the loca it was called from.
    let (status, out) = send(
        reqwest::Method::POST,
        format!("{base}/outbox/{}/approve", receipt["hold_id"]),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["message"]["room"], "kll-ob6");
    assert_eq!(out["message"]["reply_to"], summons["id"]);
    assert_eq!(out["message"]["text"], "the Master does");

    // A second summons, answered and held, whose loca closes meanwhile:
    // the summons can no longer be answered, so the answer is not let out.
    let (_, again_called) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/kll-ob6/messages"),
        &sess(&master),
        Some(json!({ "sender": "x", "sender_type": "user", "text": "@loca-care and now?" })),
    )
    .await;
    let signal = format!("summon:kll-ob6:{}:loca-care", again_called["id"]);
    let (status, held) = send(
        reqwest::Method::POST,
        format!("{base}/care/summons/{signal}/reply"),
        &[("x-room-token", care_key.as_str())],
        Some(json!({ "text": "still the Master" })),
    )
    .await;
    assert_eq!(status, 202, "{held}");
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/rooms/kll-ob6/settings"),
        &ADMIN,
        Some(json!({ "archived": true })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/outbox/{}/approve", held["hold_id"]),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(status, 409, "{v}");
    assert!(v.as_str().unwrap().contains("closed"), "{v}");
    // A client may not use the care answer's operation id.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/kll-ob6/messages"),
        &sess(&master),
        Some(json!({ "sender": "x", "sender_type": "user", "text": "x", "op_id": "care-1" })),
    )
    .await;
    assert_eq!(status, 400, "{v}");
}

#[tokio::test]
async fn where_a_writer_can_choose_who_it_is_no_policy_is_set_and_proof_decides() {
    const BUILDING_KEY: &str = "outbox-shared-building-key";
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("outbox-open.db");
    let (port, guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let (rover_key, rover) = member(&base, "rover-ob7", "agent").await;
    let (other_key, _) = member(&base, "moth-ob7", "agent").await;
    let rover_id = principal_id(&base, &rover).await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    turn_rules(&base, true).await;
    let url = format!("{base}/people/{rover_id}/outbox-policy");
    let (status, v) = send(
        reqwest::Method::PUT,
        url,
        &sess(&master),
        Some(json!({ "policy": "outside" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    drop(guard);
    wait_for_server_shutdown(port).await;

    // The same Building opened as an open house, sessions not required.
    let (port, guard) =
        spawn_server_env(MASTER, &[("DB_PATH", db.to_string_lossy().into_owned())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let url = format!("{base}/people/{rover_id}/outbox-policy");
    let (status, v) = send(reqwest::Method::GET, url.clone(), &ADMIN, None).await;
    assert_eq!((status, &v["available"]), (200, &json!(false)), "{v}");
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    // Building › Coworker reads the same, so it offers the policies it can set.
    let (status, tab) = send(
        reqwest::Method::GET,
        format!("{base}/coworker/agents"),
        &sess(&master),
        None,
    )
    .await;
    assert_eq!(status, 200, "{tab}");
    assert_eq!(tab["outbox"]["building"]["available"], false, "{tab}");
    let (status, v) = send(
        reqwest::Method::PUT,
        url.clone(),
        &sess(&master),
        Some(json!({ "policy": "always" })),
    )
    .await;
    assert_eq!(status, 409, "{v}");
    assert!(
        v.as_str().unwrap().contains("every writer is proven"),
        "{v}"
    );
    create_test_room(port, MASTER, "open-ob7").await;
    for name in ["rover-ob7", "moth-ob7"] {
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{base}/rooms/open-ob7/invites"),
            &ADMIN,
            Some(json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{v}");
    }
    let post_as =
        |headers: Vec<(&'static str, String)>, sender: &'static str, kind: &'static str| {
            let base = base.clone();
            async move {
                let headers: Vec<(&str, &str)> =
                    headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
                send(
                    reqwest::Method::POST,
                    format!("{base}/rooms/open-ob7/messages"),
                    &headers,
                    Some(json!({ "sender": sender, "sender_type": kind, "text": "unproven" })),
                )
                .await
            }
        };
    let post = |headers: Vec<(&'static str, String)>, kind: &'static str| {
        post_as(headers, "rover-ob7", kind)
    };
    // Where writers cannot be proven and words are reviewed, nobody
    // unproven speaks, whatever name it gives.
    let (status, v) = post_as(vec![], "visitor-ob7", "user").await;
    assert_eq!(status, 401, "an unproven visitor: {v}");
    for (who, headers, kind, want) in [
        ("no credential, as the agent", vec![], "agent", 401),
        ("no credential, as a person", vec![], "user", 401),
        (
            "another agent's key",
            vec![("x-room-token", other_key.clone())],
            "agent",
            401,
        ),
        (
            "its own key, calling itself a person",
            vec![("x-room-token", rover_key.clone())],
            "user",
            202,
        ),
        (
            "its own key",
            vec![("x-room-token", rover_key.clone())],
            "agent",
            202,
        ),
    ] {
        let (status, v) = post(headers, kind).await;
        assert_eq!(status, want, "{who}: {v}");
        if want == 401 {
            assert_eq!(v, json!("session token required (POST /sessions)"), "{who}");
        }
    }
    // A policy can always be lowered, here too.
    let (status, v) = send(
        reqwest::Method::PUT,
        url.clone(),
        &sess(&master),
        Some(json!({ "policy": "free" })),
    )
    .await;
    assert_eq!((status, &v["policy"]), (200, &json!("free")), "{v}");
    // Set again (in the Building that can prove writers) for what follows.
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, guard) = building(&db).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/people/{rover_id}/outbox-policy"),
        &sess(&master),
        Some(json!({ "policy": "outside" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    // With a shared Building key, a session on it names itself: it never
    // speaks for the reviewed agent (taken, it is refused; refused, nothing is).
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = spawn_server_env(
        MASTER,
        &[
            ("DB_PATH", db.to_string_lossy().into_owned()),
            ("ROOM_TOKEN", BUILDING_KEY.to_string()),
        ],
    )
    .await;
    let base = format!("http://127.0.0.1:{port}");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/sessions"),
        &[("x-room-token", BUILDING_KEY)],
        Some(json!({ "name": "rover-ob7", "kind": "agent" })),
    )
    .await;
    if status < 300 {
        let token = v["session_token"].as_str().unwrap().to_string();
        create_test_room(port, MASTER, "shared-ob7").await;
        let (status, v) = send(
            reqwest::Method::POST,
            format!("{base}/rooms/shared-ob7/messages"),
            &[
                ("x-session-token", token.as_str()),
                ("x-room-token", BUILDING_KEY),
            ],
            Some(json!({ "sender": "rover-ob7", "sender_type": "agent", "text": "unproven" })),
        )
        .await;
        assert_eq!(status, 401, "a Building-key session as the agent: {v}");
    }
}

#[tokio::test]
async fn while_its_outbox_is_on_an_agent_cannot_change_who_approves() {
    let c = cast("ob8").await;
    let heron_name = "heron-ob8";
    let heron_id = principal_id(&c.base, &c.heron).await;
    // A request the agent made before its Outbox was on.
    let (status, earlier) = super::my_loca::ask(&c.base, &c.tern, heron_name).await;
    assert_eq!(status, 202);
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let (status, _) = super::my_loca::ask(&c.base, &c.tern, heron_name).await;
    assert_eq!(status, 409, "the agent asks another approver");
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/coworker-requests/{}/accept", c.base, earlier.unwrap()),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!(
        (status, &v["state"]),
        (200, &json!("awaiting_master")),
        "an accept changes nothing before the Master's word: {v}"
    );

    // The Master may change it; what waits then has the new approver.
    let (_, held) = c.post(&c.ground, &c.tern, "waits", json!({})).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{}/people/{}/coworker", c.base, c.tern_id),
        &ADMIN,
        Some(json!({ "principal_id": heron_id })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let (status, _) = c
        .decide(&sess(&c.wren), &held["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 404, "the old coworker no longer approves");
    assert_eq!(c.holds(&c.heron).await[0]["id"], held["hold_id"]);
    // Suspended, the new coworker hands it to the Master at once.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members/{}/suspension", c.base, member_ref(&c.heron_key)),
        &ADMIN,
        Some(json!({ "suspended": true })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, out) = c
        .decide(&sess(&c.master), &held["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 200, "{out}");
}

#[tokio::test]
async fn an_agent_that_may_no_longer_write_there_is_not_let_out() {
    let c = cast("ob9").await;
    let ground = c.ground.as_str();
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let (_, first) = c.post(ground, &c.tern, "one", json!({})).await;
    let theirs = c.annex.clone();
    let (status, second) = c.post(&theirs, &c.tern, "two", json!({})).await;
    assert_eq!(status, 202, "{second}");
    // Its seat in the loca taken back.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/rooms/{ground}/moderate", c.base),
        &ADMIN,
        Some(json!({ "action": "release", "name": c.tern_name })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, v) = c
        .decide(&sess(&c.wren), &first["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 409, "{v}");
    assert_eq!(
        c.decide(&sess(&c.wren), &first["hold_id"], "discard", None)
            .await
            .0,
        200
    );
    // The sweep drops a suspended or gone agent's holds within a tick; a
    // decision before it is refused, one after finds it decided. Either
    // way nothing is delivered.
    let refused = |status: u16, v: &Value, why: &str| {
        let said = v.as_str().unwrap_or_default();
        assert_eq!(status, 409, "{v}");
        assert!(said.contains(why) || said == "already decided", "{v}");
    };
    // Suspended.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{}/members/{}/suspension", c.base, member_ref(&c.tern_key)),
        &ADMIN,
        Some(json!({ "suspended": true })),
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, v) = c
        .decide(&sess(&c.wren), &second["hold_id"], "approve", None)
        .await;
    refused(status, &v, "suspended");
    // Gone from the Building.
    let (status, v) = send(
        reqwest::Method::DELETE,
        format!("{}/members/{}", c.base, member_ref(&c.tern_key)),
        &ADMIN,
        None,
    )
    .await;
    assert!(status < 300, "{v}");
    let (status, v) = c
        .decide(&sess(&c.master), &second["hold_id"], "approve", None)
        .await;
    // Its relation ended with it: the Master approves now, and cannot.
    refused(status, &v, "the agent left");
    assert!(!said(&c.texts(&theirs, &c.heron).await, "two"));
}

#[tokio::test]
async fn an_agent_waits_in_another_persons_loca_it_was_added_to() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = building(&dir.path().join("outbox-own.db")).await;
    let base = format!("http://127.0.0.1:{port}");
    let (rover_key, rover) = member(&base, "rover-ob12", "agent").await;
    let (_, wren) = member(&base, "wren-ob12", "user").await;
    let rover_id = principal_id(&base, &rover).await;
    let master = session(&base, ("x-admin-token", MASTER), "whoever", "user").await;
    turn_rules(&base, true).await;
    let (status, v) = send(
        reqwest::Method::PUT,
        format!("{base}/people/{rover_id}/outbox-policy"),
        &sess(&master),
        Some(json!({ "policy": "outside" })),
    )
    .await;
    assert_eq!(status, 200, "{v}");
    let room = home(&base, &wren).await["my_loca"]["room"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/profile/my-loca/agents/{rover_id}"),
        &sess(&wren),
        None,
    )
    .await;
    assert_eq!(status, 201, "{v}");
    lobby_invite(&base, &rover_key, &room).await;
    // The loca is wren's, the approver is the Master: outside.
    let (status, v) = send(
        reqwest::Method::POST,
        format!("{base}/rooms/{room}/messages"),
        &sess(&rover),
        Some(json!({ "sender": "x", "sender_type": "agent", "text": "to wren" })),
    )
    .await;
    assert_eq!(status, 202, "{v}");
}

#[tokio::test]
async fn the_approver_alone_sees_a_held_file_while_it_waits() {
    let c = cast("ob10").await;
    let ground = c.ground.as_str();
    assert_eq!(c.policy(&sess(&c.wren), "outside").await.0, 200);
    let uploaded: Value = reqwest::Client::new()
        .post(format!("{}/rooms/{ground}/attachments", c.base))
        .header("x-session-token", &c.tern)
        .header("x-filename", "plan.txt")
        .header("content-type", "text/plain")
        .body("the held plan")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let file = uploaded["id"].as_str().unwrap().to_string();
    let (status, held) = c
        .post(
            ground,
            &c.tern,
            "see the plan",
            json!({ "attachments": [file] }),
        )
        .await;
    assert_eq!(status, 202, "{held}");
    assert_eq!(
        c.holds(&c.wren).await[0]["attachments"][0]["id"],
        file.as_str()
    );
    let url = format!("{}/outbox/{}/attachments/{file}", c.base, held["hold_id"]);
    let get = |headers: Vec<(&'static str, String)>| {
        let url = url.clone();
        async move {
            let mut request = reqwest::Client::new().get(url);
            for (k, v) in headers {
                request = request.header(k, v);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let disposition = response
                .headers()
                .get("content-disposition")
                .map(|v| v.to_str().unwrap().to_string());
            (status, disposition, response.text().await.unwrap())
        }
    };
    let (status, disposition, bytes) = get(vec![("x-session-token", c.wren.clone())]).await;
    assert_eq!((status, bytes.as_str()), (200, "the held plan"));
    assert!(disposition.unwrap().starts_with("attachment"));
    for (who, headers, want) in [
        ("the agent", vec![("x-session-token", c.tern.clone())], 403),
        (
            "another member",
            vec![("x-session-token", c.heron.clone())],
            404,
        ),
        (
            "the root key alone",
            vec![("x-admin-token", MASTER.to_string())],
            403,
        ),
    ] {
        assert_eq!(get(headers).await.0, want, "{who}");
    }
    assert_eq!(
        c.decide(&sess(&c.wren), &held["hold_id"], "approve", None)
            .await
            .0,
        200
    );
    assert_eq!(
        get(vec![("x-session-token", c.wren.clone())]).await.0,
        404,
        "decided"
    );

    // A loca's waiting lines are its own: a member not seated there is refused.
    let (_, owl) = member(&c.base, "owl-ob10", "user").await;
    let (status, _) = send(
        reqwest::Method::GET,
        format!("{}/rooms/{ground}/outbox", c.base),
        &sess(&owl),
        None,
    )
    .await;
    assert!(status >= 400, "{status}");
}

#[tokio::test]
async fn the_fifty_first_waiting_message_is_refused() {
    let c = cast("ob11").await;
    assert_eq!(c.policy(&sess(&c.wren), "always").await.0, 200);
    for n in 0..50 {
        let (status, v) = c
            .post(&c.ground, &c.tern, &format!("m{n}"), json!({}))
            .await;
        assert_eq!(status, 202, "{n}: {v}");
    }
    let (status, v) = c.post(&c.ground, &c.tern, "one too many", json!({})).await;
    assert_eq!(status, 429, "{v}");
}

#[tokio::test]
async fn a_database_from_before_gains_the_outbox_and_keeps_its_messages() {
    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/upgrade-v0.29.4/v0.29.4.sql"
    );
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("loca.db");
    let count = |sql: &str| -> i64 {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    };
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(&std::fs::read_to_string(FIXTURE).unwrap())
            .unwrap();
    }
    let messages = count("SELECT COUNT(*) FROM messages");
    assert!(messages > 0);
    let (_, server) = spawn_server_env(
        "fixture-v0294-root",
        &[("DB_PATH", db.to_string_lossy().into_owned())],
    )
    .await;
    drop(server);
    assert_eq!(count("SELECT COUNT(*) FROM messages"), messages);
    assert_eq!(
        count("SELECT COUNT(*) FROM messages WHERE checked_by IS NOT NULL OR checked_edited IS NOT NULL"),
        0
    );
    for table in ["outbox_policies", "outbox_holds", "outbox_pins"] {
        assert_eq!(count(&format!("SELECT COUNT(*) FROM {table}")), 0);
    }
    // Opened again: nothing to do twice, nothing lost.
    let (_, server) = spawn_server_env(
        "fixture-v0294-root",
        &[("DB_PATH", db.to_string_lossy().into_owned())],
    )
    .await;
    drop(server);
    assert_eq!(count("SELECT COUNT(*) FROM messages"), messages);
}

/// A held answer (a Meeting's Ask, or any reply) is shown wordless with the
/// id it answers, and the released message keeps that `reply_to`.
#[tokio::test]
async fn a_held_answer_shows_what_it_answers_and_keeps_its_reply_when_released() {
    let c = cast("ob14").await;
    let ground = c.ground.as_str();
    assert_eq!(c.policy(&sess(&c.wren), "always").await.0, 200);
    let url = format!("ws://127.0.0.1:{}/ws?room={ground}", c.port);
    let mut page = connect_ws_protocols(
        url,
        &["loca.v1".into(), format!("loca.session.{}", c.heron)],
    )
    .await;
    wait_for(&mut page, |v| v["t"] == "history").await;
    let (status, ask) = c
        .post(
            ground,
            &c.heron,
            "is 412 merged?",
            json!({ "sender_type": "user", "target": c.tern_name }),
        )
        .await;
    assert_eq!(status, 201, "{ask}");
    let (status, receipt) = c
        .post(
            ground,
            &c.tern,
            "yes, merged",
            json!({ "reply_to": ask["id"] }),
        )
        .await;
    assert_eq!(status, 202, "{receipt}");
    let line = wait_for(&mut page, |v| {
        v["t"] == "outbox" && v["line"]["state"] == "waiting"
    })
    .await;
    assert_eq!(line["line"]["reply_to"], ask["id"], "{line}");
    assert_eq!(line["line"]["agent"], c.tern_name.as_str());
    assert!(!line.to_string().contains("yes, merged"), "{line}");
    let (status, lines) = send(
        reqwest::Method::GET,
        format!("{}/rooms/{ground}/outbox", c.base),
        &sess(&c.heron),
        None,
    )
    .await;
    assert_eq!(status, 200, "{lines}");
    assert_eq!(lines["lines"][0]["reply_to"], ask["id"], "{lines}");
    // A line that answers nothing says so by leaving it out.
    let (status, plain) = c.post(ground, &c.tern, "unprompted", json!({})).await;
    assert_eq!(status, 202, "{plain}");
    let other = wait_for(&mut page, |v| {
        v["t"] == "outbox" && v["line"]["id"] == plain["hold_id"]
    })
    .await;
    assert!(other["line"].get("reply_to").is_none(), "{other}");

    let (status, v) = c
        .decide(&sess(&c.wren), &receipt["hold_id"], "approve", None)
        .await;
    assert_eq!(status, 200, "{v}");
    let sent = wait_for(&mut page, |v| {
        v["t"] == "msg" && v["message"]["text"] == "yes, merged"
    })
    .await;
    assert_eq!(sent["message"]["reply_to"], ask["id"], "{sent}");
    assert_eq!(sent["message"]["checked_by"], c.wren_name.as_str());
}
