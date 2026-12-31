//! The Files tab's list, `GET /rooms/:id/attachments`: the attachments of a
//! loca's messages, newest first, paged and filtered by name, behind exactly
//! the door its history (`GET /rooms/:id/messages`) has. The authority matrix
//! compares the two for every caller and kind of loca it builds
//! (`the_files_list_is_the_historys_attachments_for_every_caller`); here the
//! states it does not build are compared the same way: a ban, a kick, a
//! closed, sealed, removed or renamed loca, a mentat loca, the Lobby room, a
//! suspended member, a revoked key and the open sandbox.
use super::moderation_kit::*;
use super::*;
use std::collections::BTreeSet;

/// An upload of `bytes` under `name` with these credentials: the stored id.
async fn upload_as(
    base: &str,
    room: &str,
    auth: Option<(&str, &str)>,
    name: &str,
    bytes: &[u8],
) -> String {
    let mut request = reqwest::Client::new()
        .post(format!("{base}/rooms/{room}/attachments"))
        .header("content-type", "text/plain")
        .header("x-filename", percent_encode(name))
        .body(bytes.to_vec());
    if let Some((header, value)) = auth {
        request = request.header(header, value);
    }
    let answer = request.send().await.unwrap();
    assert_eq!(answer.status(), 201, "upload {name}");
    let stored: Value = answer.json().await.unwrap();
    stored["id"].as_str().unwrap().to_string()
}

async fn upload(base: &str, room: &str, session: &str, name: &str, bytes: &[u8]) -> String {
    upload_as(base, room, Some(("x-session-token", session)), name, bytes).await
}

/// The browser's `encodeURIComponent`, enough for these names.
fn percent_encode(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A message citing `files`, with these credentials: its id.
async fn cite_as(
    base: &str,
    room: &str,
    auth: Option<(&str, &str)>,
    text: &str,
    files: &[&str],
) -> u64 {
    let mut request = reqwest::Client::new()
        .post(format!("{base}/rooms/{room}/messages"))
        .json(&serde_json::json!({"sender": "x", "sender_type": "user", "text": text, "attachments": files}));
    if let Some((header, value)) = auth {
        request = request.header(header, value);
    }
    let answer = request.send().await.unwrap();
    assert_eq!(answer.status(), 201, "post {text}");
    let message: Value = answer.json().await.unwrap();
    message["id"].as_u64().unwrap()
}

async fn cite(base: &str, room: &str, session: &str, text: &str, files: &[&str]) -> u64 {
    cite_as(base, room, Some(("x-session-token", session)), text, files).await
}

/// A GET with one credential header (or none): status and body.
async fn get(base: &str, path: &str, auth: Option<(&str, &str)>) -> (u16, String) {
    let mut request = reqwest::Client::new().get(format!("{base}{path}"));
    if let Some((name, value)) = auth {
        request = request.header(name, value);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

/// The files page `query` names, read as `session`.
async fn files(base: &str, room: &str, session: &str, query: &str) -> Value {
    let (status, body) = get(
        base,
        &format!("/rooms/{room}/attachments{query}"),
        Some(("x-session-token", session)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

fn names(page: &Value) -> Vec<String> {
    page["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap().to_string())
        .collect()
}

/// Whoever is refused the history is refused the files with the same status
/// and bytes; whoever reads the history reads exactly the (message, file)
/// pairs it carries. Returns whether the caller could read.
async fn same_as_history(base: &str, room: &str, auth: Option<(&str, &str)>, who: &str) -> bool {
    let (history, history_body) = get(
        base,
        &format!("/rooms/{room}/messages?since=0&limit=1000"),
        auth,
    )
    .await;
    let (listed, listed_body) =
        get(base, &format!("/rooms/{room}/attachments?limit=200"), auth).await;
    if history != 200 {
        assert_eq!(
            (listed, listed_body.as_str()),
            (history, history_body.as_str()),
            "{who}: the files door answers {room} unlike its history"
        );
        return false;
    }
    assert_eq!(
        listed, 200,
        "{who} reads {room}'s history, not its files: {listed_body}"
    );
    let messages: Value = serde_json::from_str(&history_body).unwrap();
    let carried: BTreeSet<(u64, String)> = messages
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|m| {
            let id = m["id"].as_u64().unwrap();
            m["attachments"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |a| (id, a["id"].as_str().unwrap().to_string()))
        })
        .collect();
    let page: Value = serde_json::from_str(&listed_body).unwrap();
    assert_eq!(page["next"], Value::Null, "{who}");
    let shown: BTreeSet<(u64, String)> = page["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["message_id"].as_u64().unwrap(),
                f["id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        shown, carried,
        "{who}: {room}'s list is not its history's attachments"
    );
    true
}

/// The membership id `/residents` gives `name`, for suspension and revoke.
async fn membership_id(base: &str, name: &str) -> String {
    let (status, body) = get(base, "/residents", Some(("x-admin-token", ROOT))).await;
    assert_eq!(status, 200, "{body}");
    let residents: Value = serde_json::from_str(&body).unwrap();
    residents
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no resident {name}"))["membership_id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn admin(base: &str, method: reqwest::Method, path: &str, body: Option<Value>) -> u16 {
    let mut request = reqwest::Client::new()
        .request(method, format!("{base}{path}"))
        .header("x-admin-token", ROOT);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn a_locas_files_are_listed_newest_first_paged_and_found_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    create_room(&base, "other").await;
    let _ayse = member(&base, "ayse").await;
    let ayse = take_session(
        &base,
        ("x-room-token", &invite(&base, "desk", "ayse").await),
        "ayse",
    )
    .await;
    let elsewhere = take_session(
        &base,
        ("x-room-token", &invite(&base, "other", "ayse").await),
        "ayse",
    )
    .await;

    // A loca nobody shared anything in has an empty list, not an error.
    let empty = files(&base, "desk", &ayse, "").await;
    assert_eq!(
        empty,
        serde_json::json!({"files": [], "next": null, "max_bytes": 10 * 1024 * 1024})
    );

    let plan = upload(&base, "desk", &ayse, "plan.md", b"# plan\n").await;
    let first = cite(&base, "desk", &ayse, "the plan", &[&plan]).await;
    cite(&base, "desk", &ayse, "words only", &[]).await;
    // Hostile names come back as the text they are: the list is data, and
    // drawing it safely is the client's job.
    let hostile = "<img src=x onerror=alert(1)>.txt";
    let quoted = "\"q\" & 'a' `b` İzmir.txt";
    let a = upload(&base, "desk", &ayse, hostile, b"one\n").await;
    let b = upload(&base, "desk", &ayse, quoted, b"two\n").await;
    let c = upload(&base, "desk", &ayse, "rapor.csv", b"a,b\n").await;
    let many = cite(&base, "desk", &ayse, "three at once", &[&a, &b, &c]).await;
    // The same file shared again is listed again: once per message.
    let again = cite(&base, "desk", &ayse, "the plan again", &[&plan]).await;
    // Another loca's file never shows here.
    let secret = upload(&base, "other", &elsewhere, "other.txt", b"secret\n").await;
    cite(&base, "other", &elsewhere, "elsewhere", &[&secret]).await;

    let all = files(&base, "desk", &ayse, "").await;
    let rows = all["files"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{all}");
    assert_eq!(all["next"], Value::Null);
    let order: Vec<u64> = rows
        .iter()
        .map(|f| f["message_id"].as_u64().unwrap())
        .collect();
    assert_eq!(order, [again, many, many, many, first]);
    // The files of one message in the order they were attached.
    assert_eq!(names(&all)[1..4], [hostile, quoted, "rapor.csv"]);
    let plan_row = &rows[4];
    assert_eq!(plan_row["id"], plan.as_str());
    assert_eq!(plan_row["sha256"], plan.as_str());
    assert_eq!(plan_row["mime"], "text/plain");
    assert_eq!(plan_row["size"], 7);
    assert_eq!(plan_row["sender"], "ayse");
    assert_eq!(plan_row["sender_type"], "user");
    assert!(plan_row["ts"].as_u64().unwrap() > 0);

    // Two at a time: a page holds whole messages, the cursor is a message id,
    // and the walk gives the same rows in the same order.
    let mut walked = Vec::new();
    let mut query = "?limit=2".to_string();
    loop {
        let page = files(&base, "desk", &ayse, &query).await;
        assert!(page["files"].as_array().unwrap().len() <= 2 + 3);
        walked.extend(names(&page));
        match page["next"].as_str() {
            Some(next) => {
                assert!(next.bytes().all(|b| b.is_ascii_digit()), "{next}");
                query = format!("?limit=2&before={next}");
            }
            None => break,
        }
    }
    assert_eq!(walked, names(&all));

    // The filter: part of a name, any case, the dotted capital I included.
    assert_eq!(
        names(&files(&base, "desk", &ayse, "?q=PLAN").await),
        ["plan.md", "plan.md"]
    );
    assert_eq!(
        names(&files(&base, "desk", &ayse, "?q=izmir").await),
        [quoted]
    );
    assert_eq!(
        names(&files(&base, "desk", &ayse, "?q=%3Cimg").await),
        [hostile]
    );
    assert!(names(&files(&base, "desk", &ayse, "?q=nothing").await).is_empty());

    // Bounds: a cursor the list did not give and an impossible filter are
    // refused; a huge limit is capped, a nonsense one is the default.
    for bad in [
        "?before=x",
        "?before=1-2",
        "?before=-3",
        "?before=1%2F..%2Fetc",
    ] {
        let (status, _) = get(
            &base,
            &format!("/rooms/desk/attachments{bad}"),
            Some(("x-session-token", &ayse)),
        )
        .await;
        assert_eq!(status, 400, "{bad}");
    }
    let long = "a".repeat(256);
    let (status, reason) = get(
        &base,
        &format!("/rooms/desk/attachments?q={long}"),
        Some(("x-session-token", &ayse)),
    )
    .await;
    assert_eq!(
        (status, reason.as_str()),
        (400, "q is longer than a file name can be (255 bytes)")
    );
    let all_rows = |page: Value| page["files"].as_array().unwrap().len();
    assert_eq!(
        all_rows(files(&base, "desk", &ayse, "?limit=100000").await),
        5
    );
    assert_eq!(
        all_rows(files(&base, "desk", &ayse, "?limit=nope").await),
        5
    );

    // The bytes are still the existing route's, under the listed id, and text
    // says it is UTF-8.
    let answer = reqwest::Client::new()
        .get(format!("{base}/rooms/desk/attachments/{b}"))
        .header("x-session-token", &ayse)
        .send()
        .await
        .unwrap();
    assert_eq!(
        answer.headers()["content-type"],
        "text/plain; charset=utf-8"
    );
    assert_eq!(answer.headers()["x-content-type-options"], "nosniff");
    assert!(answer.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .starts_with("attachment;"));
    assert_eq!(answer.text().await.unwrap(), "two\n");
}

#[tokio::test]
async fn whoever_is_refused_a_locas_history_is_refused_its_files_the_same_way() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let ayse_own = member(&base, "ayse").await;
    let stranger = member(&base, "stranger").await;
    let _bora = member(&base, "bora").await;
    let _cem = member(&base, "cem").await;
    let ayse = take_session(
        &base,
        ("x-room-token", &invite(&base, "desk", "ayse").await),
        "ayse",
    )
    .await;
    let bora = take_session(
        &base,
        ("x-room-token", &invite(&base, "desk", "bora").await),
        "bora",
    )
    .await;
    let cem = take_session(
        &base,
        ("x-room-token", &invite(&base, "desk", "cem").await),
        "cem",
    )
    .await;
    let (_deputy_key, deputy) = super::rank_restrictions::smaster_with_key(&base, "deputy").await;
    let master = master(&base).await;
    let file = upload(&base, "desk", &ayse, "shared.txt", b"shared\n").await;
    cite(&base, "desk", &ayse, "a file", &[&file]).await;

    let callers = [
        ("nobody", None),
        ("a wrong session", Some("not-a-session".to_string())),
        ("a member with no invite", Some(stranger.session.clone())),
        ("the seated member", Some(ayse.clone())),
        ("a member later banned", Some(bora.clone())),
        ("a member later kicked", Some(cem.clone())),
        ("a Smaster at the door", Some(deputy.clone())),
        ("the Master", Some(master.clone())),
    ];
    let door = |state: &'static str| {
        let (base, callers) = (base.clone(), callers.clone());
        async move {
            let mut readers = Vec::new();
            for (who, session) in &callers {
                let auth = session.as_deref().map(|s| ("x-session-token", s));
                if same_as_history(&base, "desk", auth, &format!("{who} ({state})")).await {
                    readers.push(*who);
                }
            }
            readers
        }
    };
    let open = door("open").await;
    assert!(
        open.contains(&"the seated member") && open.contains(&"the Master"),
        "{open:?}"
    );
    assert!(
        !open.contains(&"nobody") && !open.contains(&"a member with no invite"),
        "{open:?}"
    );
    moderate(&base, "desk", "ban", "bora").await;
    moderate(&base, "desk", "kick", "cem").await;
    let after = door("after a ban and a kick").await;
    assert!(!after.contains(&"a member later banned"), "{after:?}");
    assert_eq!(
        admin(
            &base,
            reqwest::Method::PUT,
            "/rooms/desk/settings",
            Some(serde_json::json!({"archived": true}))
        )
        .await,
        200
    );
    door("closed").await;
    assert_eq!(
        admin(&base, reqwest::Method::DELETE, "/rooms/desk", None).await,
        204
    );
    door("sealed").await;

    // A direct message: its two people see its files, nobody else does, and
    // a stranger is answered as for a loca that does not exist.
    let opened = post(
        &base,
        "/birebirs",
        ("x-session-token", &master),
        serde_json::json!({"name": "ayse"}),
    )
    .await;
    assert!(opened.status().is_success());
    let opened: Value = opened.json().await.unwrap();
    let dm = opened["birebir"]["room"].as_str().unwrap().to_string();
    let private = upload(&base, &dm, &ayse_own.session, "private.txt", b"ours\n").await;
    cite(&base, &dm, &ayse_own.session, "for you", &[&private]).await;
    for (who, session) in [
        ("one of the two", &ayse_own.session),
        ("the other", &master),
    ] {
        assert!(same_as_history(&base, &dm, Some(("x-session-token", session)), who).await);
    }
    for (who, session) in [("a stranger", &stranger.session), ("a Smaster", &deputy)] {
        assert!(!same_as_history(&base, &dm, Some(("x-session-token", session)), who).await);
        let nothing = get(
            &base,
            "/rooms/bb-nothing-here/attachments",
            Some(("x-session-token", session)),
        )
        .await;
        let answer = get(
            &base,
            &format!("/rooms/{dm}/attachments"),
            Some(("x-session-token", session)),
        )
        .await;
        assert_eq!(answer, nothing, "{who}");
    }
}

/// The Files tab of a direct message: its two people list every file either
/// of them shared there, and everyone the history refuses (a third member at
/// their table, by their own key or their seat's invite, a Smaster, the
/// Master even when called in to read, one of the two with a session taken
/// for another loca, nobody) is refused the list with the history's answer
/// and a listed file's bytes with an unknown file's answer: both the answer
/// for a conversation that does not exist.
#[tokio::test]
async fn a_direct_messages_files_are_its_two_peoples_and_nobody_elses() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    create_room(&base, "desk").await;
    let orvek = member(&base, "orvek").await;
    let pallun = member(&base, "pallun").await;
    let tazmir_own = member(&base, "tazmir").await;
    // All three share a table, so either of the pair may open the conversation.
    let mut desk = Vec::new();
    for name in ["orvek", "pallun", "tazmir"] {
        desk.push(
            take_session(
                &base,
                ("x-room-token", &invite(&base, "desk", name).await),
                name,
            )
            .await,
        );
    }
    let tazmir = desk.pop().unwrap();
    let _pallun_desk = desk.pop().unwrap();
    let orvek_desk = desk.pop().unwrap();
    let (_deputy_key, deputy) = super::rank_restrictions::smaster_with_key(&base, "deputy").await;
    let master = master(&base).await;

    let opened = post(
        &base,
        "/birebirs",
        ("x-session-token", &orvek.session),
        serde_json::json!({"name": "pallun"}),
    )
    .await;
    assert_eq!(opened.status(), 201);
    let opened: Value = opened.json().await.unwrap();
    let dm = opened["birebir"]["room"].as_str().unwrap().to_string();

    // Nothing shared yet: an empty list, not an error, for both.
    for session in [&orvek.session, &pallun.session] {
        let empty = files(&base, &dm, session, "").await;
        assert_eq!(
            empty,
            serde_json::json!({"files": [], "next": null, "max_bytes": 10 * 1024 * 1024})
        );
    }

    // Each side shares a file; both read both, newest first.
    let sketch = upload(&base, &dm, &orvek.session, "sketch.txt", b"draft\n").await;
    let first = cite(&base, &dm, &orvek.session, "a sketch", &[&sketch]).await;
    let reply = upload(&base, &dm, &pallun.session, "reply notes.md", b"# notes\n").await;
    let second = cite(&base, &dm, &pallun.session, "my notes", &[&reply]).await;
    for (who, session) in [("orvek", &orvek.session), ("pallun", &pallun.session)] {
        let page = files(&base, &dm, session, "").await;
        assert_eq!(names(&page), ["reply notes.md", "sketch.txt"], "{who}");
        let order: Vec<u64> = page["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["message_id"].as_u64().unwrap())
            .collect();
        assert_eq!(order, [second, first], "{who}");
        assert_eq!(page["files"][0]["sender"], "pallun", "{who}");
        assert_eq!(page["files"][1]["sender"], "orvek", "{who}");
        assert_eq!(
            names(&files(&base, &dm, session, "?q=SKETCH").await),
            ["sketch.txt"]
        );
        assert!(same_as_history(&base, &dm, Some(("x-session-token", session)), who).await);
        let (status, text) = get(
            &base,
            &format!("/rooms/{dm}/attachments/{sketch}"),
            Some(("x-session-token", session)),
        )
        .await;
        assert_eq!(
            (status, text.as_str()),
            (200, "draft\n"),
            "{who} opens a file"
        );
    }

    // Everyone else: refused as the history refuses them, with the bytes an
    // id that names nothing gets; a listed file's bytes as an unknown file's.
    let unknown = "0".repeat(64);
    let refused = |master_state: &'static str| {
        let (base, dm, sketch, unknown) =
            (base.clone(), dm.clone(), sketch.clone(), unknown.clone());
        let callers = [
            (
                "a third member at their table, by their own key",
                Some(tazmir_own.session.clone()),
            ),
            (
                "a third member at their table, by their seat's invite",
                Some(tazmir.clone()),
            ),
            ("a Smaster", Some(deputy.clone())),
            ("the Master", Some(master.clone())),
            ("orvek, in a session for desk", Some(orvek_desk.clone())),
            ("nobody", None),
        ];
        async move {
            for (who, session) in &callers {
                let who = format!("{who} ({master_state})");
                let auth = session.as_deref().map(|s| ("x-session-token", s));
                assert!(!same_as_history(&base, &dm, auth, &who).await, "{who}");
                let nothing = get(&base, "/rooms/bb-nothing-here/attachments", auth).await;
                let answer = get(&base, &format!("/rooms/{dm}/attachments"), auth).await;
                assert_eq!(answer, nothing, "{who}");
                let bytes = get(&base, &format!("/rooms/{dm}/attachments/{sketch}"), auth).await;
                let unknown_here =
                    get(&base, &format!("/rooms/{dm}/attachments/{unknown}"), auth).await;
                let unknown_nowhere = get(
                    &base,
                    &format!("/rooms/bb-nothing-here/attachments/{sketch}"),
                    auth,
                )
                .await;
                assert_ne!(bytes.0, 200, "{who} read a file's bytes");
                assert_eq!(bytes, unknown_here, "{who}: a listed file");
                assert_eq!(bytes, unknown_nowhere, "{who}: no such conversation");
            }
        }
    };
    refused("the Master not called in").await;

    // Called in, the Master reads the conversation through the witness route
    // only; the room's own routes, the files list among them, stay shut.
    let called = post(
        &base,
        &format!("/birebirs/{dm}/master"),
        ("x-session-token", &pallun.session),
        serde_json::json!({"action": "call"}),
    )
    .await;
    assert_eq!(called.status(), 200);
    let (witness, _) = get(
        &base,
        &format!("/building/birebirs/{dm}/messages"),
        Some(("x-session-token", &master)),
    )
    .await;
    assert_eq!(witness, 200, "the Master is called in");
    refused("the Master called in").await;
}

/// A suspended member, a revoked key, a mentat loca, the Lobby room and a
/// loca whose records were removed answer as their history does.
#[tokio::test]
async fn suspension_revocation_mentat_lobby_and_removal_follow_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master = master(&base).await;
    let m = Some(("x-session-token", master.as_str()));
    create_room(&base, "desk").await;
    for name in ["susan", "rex"] {
        member(&base, name).await;
    }
    let susan = take_session(
        &base,
        ("x-room-token", &invite(&base, "desk", "susan").await),
        "susan",
    )
    .await;
    let rex = take_session(
        &base,
        ("x-room-token", &invite(&base, "desk", "rex").await),
        "rex",
    )
    .await;
    let file = upload(&base, "desk", &master, "desk.txt", b"desk\n").await;
    cite(&base, "desk", &master, "a file", &[&file]).await;
    for (who, session) in [("susan", &susan), ("rex", &rex)] {
        assert!(same_as_history(&base, "desk", Some(("x-session-token", session)), who).await);
    }
    let susan_id = membership_id(&base, "susan").await;
    let suspend = serde_json::json!({"suspended": true});
    assert!(
        admin(
            &base,
            reqwest::Method::POST,
            &format!("/members/{susan_id}/suspension"),
            Some(suspend)
        )
        .await
            < 300
    );
    assert!(
        !same_as_history(
            &base,
            "desk",
            Some(("x-session-token", &susan)),
            "suspended"
        )
        .await
    );
    let rex_id = membership_id(&base, "rex").await;
    assert!(
        admin(
            &base,
            reqwest::Method::DELETE,
            &format!("/members/{rex_id}"),
            None
        )
        .await
            < 300
    );
    assert!(!same_as_history(&base, "desk", Some(("x-session-token", &rex)), "revoked").await);

    // A mentat loca: its files door is its history's, whoever asks.
    let founded = post(
        &base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": "oracle", "mentat": {"topic": "files shared in a loca"}}),
    )
    .await;
    let status = founded.status();
    assert_eq!(
        status,
        201,
        "found the mentat loca: {}",
        founded.text().await.unwrap()
    );
    // Nobody may write in it out of the line (not even the Master: 403), so
    // its door is compared with nothing shared yet.
    member(&base, "sage-helper").await;
    let helper = take_session(
        &base,
        (
            "x-room-token",
            &invite(&base, "oracle", "sage-helper").await,
        ),
        "sage-helper",
    )
    .await;
    for (who, auth) in [
        ("the Master", m),
        ("a seat", Some(("x-session-token", helper.as_str()))),
        ("nobody", None),
    ] {
        same_as_history(&base, "oracle", auth, &format!("{who} in a mentat loca")).await;
    }

    // The Lobby room: every member may read it, and so its files.
    let lena = member(&base, "lena").await;
    let hello = upload(&base, "lobby", &lena.session, "hello.txt", b"hi\n").await;
    cite(&base, "lobby", &lena.session, "hello", &[&hello]).await;
    let other = member(&base, "olaf").await;
    for (who, auth) in [
        (
            "its writer",
            Some(("x-session-token", lena.session.as_str())),
        ),
        (
            "another member",
            Some(("x-session-token", other.session.as_str())),
        ),
        ("the Master", m),
        ("nobody", None),
    ] {
        same_as_history(&base, "lobby", auth, &format!("{who} in the Lobby")).await;
    }
    assert!(
        same_as_history(
            &base,
            "lobby",
            Some(("x-session-token", &other.session)),
            "a member"
        )
        .await
    );

    // A loca whose records were removed: nothing, as its history.
    create_room(&base, "gone").await;
    let left = upload(&base, "gone", &master, "left.txt", b"left\n").await;
    cite(&base, "gone", &master, "left", &[&left]).await;
    assert_eq!(
        admin(
            &base,
            reqwest::Method::PUT,
            "/rooms/gone/settings",
            Some(serde_json::json!({"archived": true}))
        )
        .await,
        200
    );
    assert!(admin(&base, reqwest::Method::DELETE, "/rooms/gone/records", None).await < 300);
    assert!(!same_as_history(&base, "gone", m, "the Master after removal").await);
}

/// A renamed loca lists its files under its new name, and its old name
/// answers as its history does; the open sandbox reads as its history.
#[tokio::test]
async fn a_renamed_loca_and_the_sandbox_follow_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let (port, guard) = server(&dir, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master_session = master(&base).await;
    create_room(&base, "atelier").await;
    let file = upload(&base, "atelier", &master_session, "kept.txt", b"kept\n").await;
    let said = cite(&base, "atelier", &master_session, "a file", &[&file]).await;
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = server(&dir, &[("ROOM_RENAME", "atelier:workshop".into())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let master_session = master(&base).await;
    let auth = Some(("x-session-token", master_session.as_str()));
    assert!(same_as_history(&base, "workshop", auth, "the Master, renamed").await);
    let page = files(&base, "workshop", &master_session, "").await;
    assert_eq!(page["files"][0]["message_id"], said);
    assert_eq!(names(&page), ["kept.txt"]);
    assert!(!same_as_history(&base, "atelier", auth, "the old name").await);

    // The sandbox: no credentials anywhere, the door open on loopback.
    let sandbox = tempfile::tempdir().unwrap();
    let db = sandbox
        .path()
        .join("sandbox.db")
        .to_string_lossy()
        .into_owned();
    let (port, _sandbox) = spawn_server_env("", &[("DB_PATH", db)]).await;
    let base = format!("http://127.0.0.1:{port}");
    reqwest::Client::new()
        .post(format!("{base}/rooms"))
        .json(&serde_json::json!({"name": "open"}))
        .send()
        .await
        .unwrap();
    let id = upload_as(&base, "open", None, "open.txt", b"open\n").await;
    cite_as(&base, "open", None, "open file", &[&id]).await;
    assert!(same_as_history(&base, "open", None, "anyone in the sandbox").await);
}
