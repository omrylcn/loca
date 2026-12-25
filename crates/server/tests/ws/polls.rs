//! Polls in a loca's chat, over HTTP and the loca socket: a poll is a
//! message to everyone and a `poll` frame; the Operator, the ranks and
//! agents open one, a member does not; one ballot each, replaced or taken
//! back; an anonymous poll names nobody, on the wire or in a read; a closed
//! poll, or one whose time passed, refuses ballots and leaves one result
//! line; an option added reaches every page and its line wakes no agent, no
//! Lead and no agent at a Live table;
//! the Lobby, a mentat room and a closed loca have no polls.

use super::lead_tasks::{answer, Loca, Seat, ROOT};
use super::*;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Admit `name` as a person and seat them in `proj`, with a session.
async fn seat_person(loca: &Loca, name: &str) -> Seat {
    let admitted: Value = loca
        .client
        .post(format!("{}/members", loca.base))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({ "name": name, "kind": "user" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = admitted["token"].as_str().unwrap().to_string();
    let issued = loca
        .client
        .post(format!("{}/rooms/proj/invites", loca.base))
        .header("x-admin-token", ROOT)
        .json(&serde_json::json!({ "name": name }))
        .send()
        .await
        .unwrap();
    assert!(issued.status().is_success(), "invite {name}");
    let invite = lobby_invite(&loca.base, &key, "proj").await;
    let session: Value = loca
        .client
        .post(format!("{}/sessions", loca.base))
        .header("x-room-token", &invite)
        .json(&serde_json::json!({ "name": name, "kind": "user", "loca": "proj" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    Seat::of(
        invite,
        session["session_token"].as_str().unwrap().to_string(),
    )
}

/// Who calls: a seat, or a Building key (the root key, a Smaster's).
enum By<'a> {
    Seat(&'a Seat),
    Key(&'a str),
}

async fn call(
    loca: &Loca,
    by: By<'_>,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = loca
        .client
        .request(method.parse().unwrap(), format!("{}{path}", loca.base));
    request = match by {
        By::Seat(seat) => seat.on(request),
        By::Key(key) => request.header("x-admin-token", key),
    };
    if let Some(body) = body {
        request = request.json(&body);
    }
    answer(request).await
}

fn ask(anonymous: bool) -> Value {
    serde_json::json!({
        "question": "Which day suits the release?",
        "options": ["Monday", "Tuesday", "Friday"],
        "anonymous": anonymous
    })
}

/// The loca socket of `seat`, `filter` all (a page) or mentions (an agent).
async fn socket(loca: &Loca, seat: &Seat, filter: &str) -> Socket {
    let url = format!(
        "{}/ws?room=proj&filter={filter}&turn_max=1",
        loca.base.replacen("http", "ws", 1)
    );
    let mut ws = connect_ws_protocols(
        url,
        &["loca.v1".into(), format!("loca.session.{}", seat.session())],
    )
    .await;
    // The first frame a seated socket gets: it hears the loca from here on.
    let first = if filter == "all" { "history" } else { "memory" };
    wait_for(&mut ws, |v| v["t"] == first).await;
    ws
}

#[tokio::test]
async fn a_poll_is_a_message_to_all_and_a_frame_and_an_anonymous_one_names_nobody() {
    let loca = Loca::open().await;
    let tern = loca.seat("tern-pl").await;
    let wren = seat_person(&loca, "wren-pl").await;
    let mut page = socket(&loca, &wren, "all").await;
    let finch = loca.seat("finch-pl").await;
    let mut agent = socket(&loca, &finch, "mentions").await;

    // A person who is only a member opens no poll, and nobody posts one as a message.
    let (status, why) = call(
        &loca,
        By::Seat(&wren),
        "POST",
        "/rooms/proj/polls",
        Some(ask(true)),
    )
    .await;
    assert_eq!(status, 403, "{why}");
    assert!(why.as_str().unwrap().contains("opening a poll takes"));
    let (status, _) = call(
        &loca,
        By::Seat(&tern),
        "POST",
        "/rooms/proj/messages",
        Some(serde_json::json!({"sender": "x", "sender_type": "agent", "text": "Poll: ?", "kind": "poll"})),
    )
    .await;
    assert_eq!(status, 400, "kind poll is the server's");

    // An agent opens an anonymous poll: a message to all, then its frame.
    let (status, opened) = call(
        &loca,
        By::Seat(&tern),
        "POST",
        "/rooms/proj/polls",
        Some(ask(true)),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    let id = opened["id"].as_u64().unwrap();
    assert_eq!(
        (opened["voted"].clone(), opened["mine"].clone()),
        (Value::Bool(false), serde_json::json!([]))
    );
    let msg = wait_for(&mut page, |v| {
        v["t"] == "msg" && v["message"]["kind"] == "poll"
    })
    .await;
    assert_eq!(msg["message"]["id"], id);
    assert_eq!(msg["message"]["target"], "all");
    assert_eq!(msg["message"]["sender"], "tern-pl");
    assert!(msg["message"]["text"]
        .as_str()
        .unwrap()
        .starts_with("Poll: Which day suits the release?\n1. Monday\n2. Tuesday\n3. Friday"));
    let frame = wait_for(&mut page, |v| v["t"] == "poll").await;
    assert_eq!(frame["poll"]["id"], id);
    assert_eq!(frame["poll"]["anonymous"], true);
    // Another agent of the loca hears it as a message to everyone; the
    // frame is a page's state, not speech, so its socket skips it.
    let heard = wait_for(&mut agent, |v| v["t"] == "msg").await;
    assert_eq!(heard["message"]["kind"], "poll");

    // A ballot, replaced: the frame tells counts, never who.
    for choice in [0, 1] {
        let (status, view) = call(
            &loca,
            By::Seat(&wren),
            "POST",
            &format!("/rooms/proj/polls/{id}/vote"),
            Some(serde_json::json!({"choices": [choice]})),
        )
        .await;
        assert_eq!(status, 200, "{view}");
        assert_eq!(view["mine"], serde_json::json!([choice]));
    }
    let frame = wait_for(&mut page, |v| {
        v["t"] == "poll" && v["poll"]["options"][1]["count"] == 1
    })
    .await;
    assert_eq!(frame["poll"]["voters"], 1);
    assert_eq!(frame["poll"]["options"][0]["count"], 0);
    assert!(!frame.to_string().contains("wren-pl"), "{frame}");
    assert!(frame["poll"]["options"][1].get("voters").is_none());
    let (_, read) = call(&loca, By::Seat(&tern), "GET", "/rooms/proj/polls", None).await;
    assert!(!read.to_string().contains("wren-pl"), "{read}");
    assert_eq!(read[0]["voted"], false);
    let (_, read) = call(&loca, By::Seat(&wren), "GET", "/rooms/proj/polls", None).await;
    assert_eq!(
        (read[0]["voted"].clone(), read[0]["mine"].clone()),
        (Value::Bool(true), serde_json::json!([1]))
    );

    // A named poll, opened by the Master: each option names its voters.
    let (status, named) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        "/rooms/proj/polls",
        Some(ask(false)),
    )
    .await;
    assert_eq!(status, 201, "{named}");
    let named = named["id"].as_u64().unwrap();
    let (status, _) = call(
        &loca,
        By::Seat(&wren),
        "POST",
        &format!("/rooms/proj/polls/{named}/vote"),
        Some(serde_json::json!({"choices": [0, 2]})),
    )
    .await;
    assert_eq!(status, 400, "one choice only");
    call(
        &loca,
        By::Seat(&wren),
        "POST",
        &format!("/rooms/proj/polls/{named}/vote"),
        Some(serde_json::json!({"choices": [2]})),
    )
    .await;
    let frame = wait_for(&mut page, |v| {
        v["t"] == "poll" && v["poll"]["id"] == named && v["poll"]["voters"] == 1
    })
    .await;
    assert_eq!(
        frame["poll"]["options"][2]["voters"],
        serde_json::json!(["wren-pl"])
    );

    // Closed by the Master, not by a member or an agent that did not open it.
    for by in [By::Seat(&wren), By::Seat(&tern)] {
        let (status, _) = call(
            &loca,
            by,
            "POST",
            &format!("/rooms/proj/polls/{named}/close"),
            None,
        )
        .await;
        assert_eq!(status, 403);
    }
    let (status, closed) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        &format!("/rooms/proj/polls/{named}/close"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{closed}");
    let line = wait_for(&mut page, |v| {
        v["t"] == "msg" && v["message"]["reply_to"] == named
    })
    .await;
    assert_eq!(line["message"]["sender"], "loca");
    assert_eq!(
        line["message"]["text"],
        "Poll closed: Which day suits the release?\n1. Monday · 0\n2. Tuesday · 0\n3. Friday · 1\n1 voter"
    );
    let frame = wait_for(&mut page, |v| v["t"] == "poll" && v["poll"]["id"] == named).await;
    assert!(frame["poll"]["closed_at"].is_u64());
    let (status, _) = call(
        &loca,
        By::Seat(&wren),
        "POST",
        &format!("/rooms/proj/polls/{named}/vote"),
        Some(serde_json::json!({"choices": [0]})),
    )
    .await;
    assert_eq!(status, 409, "a closed poll takes no ballot");

    // The withdrawn ballot: an empty one.
    let (status, view) = call(
        &loca,
        By::Seat(&wren),
        "POST",
        &format!("/rooms/proj/polls/{id}/vote"),
        Some(serde_json::json!({"choices": []})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        (view["voted"].clone(), view["voters"].clone()),
        (Value::Bool(false), serde_json::json!(0))
    );
}

#[tokio::test]
async fn an_option_added_reaches_every_page_and_its_line_wakes_no_agent() {
    let loca = Loca::open().await;
    let wren = seat_person(&loca, "wren-pl").await;
    let mut page = socket(&loca, &wren, "all").await;
    let finch = loca.seat("finch-pl").await;
    let mut agent = socket(&loca, &finch, "mentions").await;
    let (status, opened) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        "/rooms/proj/polls",
        Some(ask(false)),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    let id = opened["id"].as_u64().unwrap();
    wait_for(&mut agent, |v| {
        v["t"] == "msg" && v["message"]["kind"] == "poll"
    })
    .await;
    let (status, _) = call(
        &loca,
        By::Seat(&wren),
        "POST",
        &format!("/rooms/proj/polls/{id}/vote"),
        Some(serde_json::json!({"choices": [2]})),
    )
    .await;
    assert_eq!(status, 200);
    let options = format!("/rooms/proj/polls/{id}/options");
    let add = |text: &str| {
        call(
            &loca,
            By::Seat(&wren),
            "POST",
            &options,
            Some(serde_json::json!({ "text": text })),
        )
    };
    let (status, view) = add(" Saturday ").await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["options"][3]["text"], "Saturday");
    assert_eq!(view["options"][3]["added_by"], "wren-pl");
    assert_eq!(
        view["mine"],
        serde_json::json!([2]),
        "the ballot keeps Friday"
    );
    assert_eq!(view["added"], true);

    // Every page: the quiet line, replying to the poll, then the poll's new state.
    let line = wait_for(&mut page, |v| {
        v["t"] == "msg" && v["message"]["reply_to"] == id
    })
    .await;
    assert_eq!(line["message"]["text"], "Option 4 added: Saturday");
    assert_eq!(line["message"]["sender"], "loca");
    assert!(line["message"]["target"].is_null(), "{line}");
    let frame = wait_for(&mut page, |v| {
        v["t"] == "poll" && v["poll"]["options"].as_array().map(Vec::len) == Some(4)
    })
    .await;
    assert_eq!(frame["poll"]["options"][3]["added_by"], "wren-pl");
    assert_eq!(frame["poll"]["options"][2]["count"], 1);

    // One each; a closed poll takes none.
    let (status, why) = add("Sunday").await;
    assert_eq!(status, 409, "{why}");
    assert!(why.as_str().unwrap().contains("each person adds one"));
    let (status, _) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        &format!("/rooms/proj/polls/{id}/close"),
        None,
    )
    .await;
    assert_eq!(status, 200);

    // The agent's socket never got the line: the next message that calls it
    // comes first.
    let (status, _) = call(
        &loca,
        By::Seat(&wren),
        "POST",
        "/rooms/proj/messages",
        Some(serde_json::json!({
            "sender": "wren-pl", "sender_type": "user", "text": "@finch-pl ping after the option"
        })),
    )
    .await;
    assert!(status < 300, "{status}");
    let heard_line = std::cell::Cell::new(false);
    wait_for(&mut agent, |v| {
        let text = v.to_string();
        heard_line.set(heard_line.get() || text.contains("Option 4 added"));
        text.contains("ping after the option")
    })
    .await;
    assert!(!heard_line.get(), "the added line woke an agent");
}

/// An added option's line is passive: the Lead, whose socket hears the whole
/// loca, and an agent at a Live table get no turn from it, while what is
/// said there reaches them.
#[tokio::test]
async fn an_added_options_line_reaches_no_lead_and_no_live_agent() {
    for (overview, settings) in [
        ("lead", serde_json::json!({ "lead": "finch-pl" })),
        ("live", serde_json::json!({ "live": true })),
    ] {
        let loca = Loca::open().await;
        let wren = seat_person(&loca, "wren-pl").await;
        let finch = loca.seat("finch-pl").await;
        let mut agent = socket(&loca, &finch, "mentions").await;
        let (method, path) = match overview {
            "lead" => ("POST", "/rooms/proj/lead"),
            _ => ("PUT", "/rooms/proj/settings"),
        };
        let (status, set) = call(&loca, By::Key(ROOT), method, path, Some(settings)).await;
        assert_eq!(status, 200, "{overview}: {set}");
        let (status, opened) = call(
            &loca,
            By::Key(ROOT),
            "POST",
            "/rooms/proj/polls",
            Some(ask(false)),
        )
        .await;
        assert_eq!(status, 201, "{opened}");
        let (status, view) = call(
            &loca,
            By::Seat(&wren),
            "POST",
            &format!("/rooms/proj/polls/{}/options", opened["id"]),
            Some(serde_json::json!({ "text": "Saturday" })),
        )
        .await;
        assert_eq!(status, 200, "{view}");
        // Said to nobody, after the line: only an overview brings it, so its
        // arrival shows the overview is on and the line was left out of it.
        let (status, _) = call(
            &loca,
            By::Seat(&wren),
            "POST",
            "/rooms/proj/messages",
            Some(serde_json::json!({
                "sender": "wren-pl", "sender_type": "user", "text": "plain talk at the table"
            })),
        )
        .await;
        assert!(status < 300, "{status}");
        let heard_line = std::cell::Cell::new(false);
        wait_for(&mut agent, |v| {
            let text = v.to_string();
            heard_line.set(heard_line.get() || text.contains("Option 4 added"));
            text.contains("plain talk at the table")
        })
        .await;
        assert!(!heard_line.get(), "{overview}: the added line made a turn");
    }
}

#[tokio::test]
async fn the_operator_and_a_smaster_open_polls_and_the_unvoted_are_listed_by_loca() {
    let loca = Loca::open().await;
    let wren = seat_person(&loca, "wren-pl").await;
    let kestrel = seat_person(&loca, "kestrel-pl").await;
    let (status, seat) = call(&loca, By::Key(ROOT), "GET", "/rooms/proj/operators", None).await;
    assert_eq!(status, 200, "{seat}");
    let master = seat["appointed"]["principal_id"]
        .as_str()
        .unwrap()
        .to_string();
    let who: Value = kestrel
        .on(loca.client.get(format!("{}/whoami", loca.base)))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (status, view) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        "/rooms/proj/operators",
        Some(serde_json::json!({"principal_id": who["principal_id"], "replaces": master})),
    )
    .await;
    assert!(
        status < 300,
        "kestrel takes the Operator seat: {status} {view}"
    );
    let (status, minted) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        "/smasters",
        Some(serde_json::json!({"name": "heron-pl"})),
    )
    .await;
    assert!(status < 300, "{minted}");
    let heron = minted["token"].as_str().unwrap().to_string();

    let (status, first) = call(
        &loca,
        By::Seat(&kestrel),
        "POST",
        "/rooms/proj/polls",
        Some(ask(false)),
    )
    .await;
    assert_eq!(status, 201, "the Operator: {first}");
    let (status, second) = call(
        &loca,
        By::Key(&heron),
        "POST",
        "/rooms/proj/polls",
        Some(ask(true)),
    )
    .await;
    assert_eq!(status, 201, "a Smaster: {second}");
    call(
        &loca,
        By::Seat(&wren),
        "POST",
        &format!("/rooms/proj/polls/{}/vote", first["id"]),
        Some(serde_json::json!({"choices": [0]})),
    )
    .await;
    let (status, unvoted) = call(&loca, By::Seat(&wren), "GET", "/polls/unvoted", None).await;
    assert_eq!(status, 200, "{unvoted}");
    assert_eq!(unvoted.as_array().unwrap().len(), 1, "{unvoted}");
    assert_eq!(unvoted[0]["room"], "proj");
    let listed: Vec<Value> = unvoted[0]["polls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].clone())
        .collect();
    assert_eq!(listed, vec![second["id"].clone()]);
    // The Operator closes a poll it did not open.
    let (status, _) = call(
        &loca,
        By::Seat(&kestrel),
        "POST",
        &format!("/rooms/proj/polls/{}/close", second["id"]),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let (_, unvoted) = call(&loca, By::Seat(&wren), "GET", "/polls/unvoted", None).await;
    assert_eq!(unvoted, serde_json::json!([]));
}

#[tokio::test]
async fn a_poll_past_its_time_refuses_ballots_and_some_locas_have_no_polls() {
    let loca = Loca::open().await;
    let tern = loca.seat("tern-pl").await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let mut timed = ask(false);
    timed["closes_at"] = serde_json::json!(now + 1_500);
    let (status, opened) = call(
        &loca,
        By::Seat(&tern),
        "POST",
        "/rooms/proj/polls",
        Some(timed),
    )
    .await;
    assert_eq!(status, 201, "{opened}");
    let id = opened["id"].as_u64().unwrap();
    let mut past = ask(false);
    past["closes_at"] = serde_json::json!(now - 1);
    let (status, _) = call(
        &loca,
        By::Seat(&tern),
        "POST",
        "/rooms/proj/polls",
        Some(past),
    )
    .await;
    assert_eq!(status, 400, "a closing time in the past");
    tokio::time::sleep(Duration::from_millis(1_700)).await;
    let (status, why) = call(
        &loca,
        By::Seat(&tern),
        "POST",
        &format!("/rooms/proj/polls/{id}/vote"),
        Some(serde_json::json!({"choices": [0]})),
    )
    .await;
    assert_eq!(status, 409, "{why}");
    // Its time closed it, with one result line, before the sweep came.
    let messages = get_json(&loca.client, format!("{}/rooms/proj/messages", loca.base)).await;
    let results: Vec<&Value> = messages.iter().filter(|m| m["reply_to"] == id).collect();
    assert_eq!(results.len(), 1, "{messages:?}");
    assert!(results[0]["text"]
        .as_str()
        .unwrap()
        .ends_with("Nobody voted"));
    let (_, read) = call(&loca, By::Seat(&tern), "GET", "/rooms/proj/polls", None).await;
    assert!(
        read[0]["closed_at"].is_u64() && read[0].get("closed_by").is_none(),
        "{read}"
    );

    // The Lobby has none; a closed loca takes none.
    let (status, why) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        "/rooms/lobby/polls",
        Some(ask(false)),
    )
    .await;
    assert_eq!(status, 403, "{why}");
    let (status, _) = call(
        &loca,
        By::Key(ROOT),
        "PUT",
        "/rooms/proj/settings",
        Some(serde_json::json!({"archived": true})),
    )
    .await;
    assert!(status < 300);
    let (status, why) = call(
        &loca,
        By::Key(ROOT),
        "POST",
        "/rooms/proj/polls",
        Some(ask(false)),
    )
    .await;
    assert_eq!(status, 409, "{why}");

    // A mentat room has none: its line decides who speaks.
    let mentat = Loca::open_mentat("what the release needs").await;
    let (status, why) = call(
        &mentat,
        By::Key(ROOT),
        "POST",
        "/rooms/proj/polls",
        Some(ask(false)),
    )
    .await;
    assert_eq!(status, 403, "{why}");
    assert!(why.as_str().unwrap().contains("mentat"));
}
