//! A Meeting across restarts and losses: room-server restarting while media keeps the call, media restarting, the control channel dropping, media gone for good, and a socket that closes.
use std::time::Instant;

use protocol::media::{SeatLink, ToMedia};

use super::meeting_kit::*;
use super::moderation_kit::{master, seat};
use super::*;

/// A server wired to `media` on a database in `dir`.
async fn start(dir: &tempfile::TempDir, media: &FakeMedia) -> (u16, ServerGuard, String) {
    let (port, guard) = server(dir, media, &[]).await;
    (port, guard, format!("http://127.0.0.1:{port}"))
}

/// The people of the restart test: who, their page, their mute and hand.
const TALKERS: [(&str, &str, bool, bool); 3] = [
    ("boss", "page-boss", false, true),
    ("meet-ayse", "page-ayse", true, false),
    ("meet-can", "page-can", false, false),
];

/// A roster as compared across the restart: (principal, seat, state, muted, hand raised).
fn roster_shape(v: &Value) -> Vec<(String, u64, String, bool, bool)> {
    v["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["principal_id"].as_str().unwrap().to_string(),
                p["seat"].as_u64().unwrap(),
                p["state"].as_str().unwrap().to_string(),
                p["muted"].as_bool().unwrap(),
                p["hand_at"].is_u64(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_server_restart_keeps_every_seat_talking_and_leaves_one_line_at_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, guard, base) = start(&dir, &media).await;
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let boss_loca = seat(port, "desk", &boss).await;
    let (ayse_key, ayse, ayse_loca) =
        seated_member_with_key(&base, port, "desk", "meet-ayse").await;
    let (can_key, can, can_loca) = seated_member_with_key(&base, port, "desk", "meet-can").await;
    let sessions = [boss.clone(), ayse.clone(), can.clone()];
    let mut pages = Vec::new();
    for ((_, conn, muted, hand), session) in TALKERS.iter().zip(&sessions) {
        let (mut ws, _) = audio(port, session).await;
        let (seat, key) = join_keyed(&mut ws, "desk", conn).await;
        send(
            &mut ws,
            serde_json::json!({"t": "meeting_mute", "room": "desk", "muted": muted}),
        )
        .await;
        send(
            &mut ws,
            serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": hand}),
        )
        .await;
        pages.push((ws, seat, key));
    }
    let want_before = |v: &Value| {
        let shape = roster_shape(v);
        shape.len() == 3
            && shape.iter().all(|p| p.2 == "connected")
            && shape
                .iter()
                .zip(&TALKERS)
                .all(|(p, t)| p.3 == t.2 && p.4 == t.3)
    };
    let before = frame_where(&mut pages[0].0, |v| {
        v["t"] == "meeting_roster" && want_before(v)
    })
    .await;
    let call = media.call();

    // The server dies; media keeps the call and the three seats talking.
    drop((boss_loca, ayse_loca, can_loca));
    let kept: Vec<(u64, String)> = pages
        .into_iter()
        .map(|(_, seat, key)| (seat, key))
        .collect();
    drop(guard);
    wait_for_server_shutdown(port).await;
    assert_eq!(media.held.lock().unwrap().calls[&call].len(), 3);
    let admits_before = media
        .received()
        .iter()
        .filter(|m| matches!(m, ToMedia::Admit { .. }))
        .count();
    let (port, _guard, base) = start(&dir, &media).await;
    media
        .until("the new server's hello", |held| held.hellos >= 2)
        .await;

    // Each page comes back with its seat and key: the same seat, no new connection.
    let sessions = [
        master(&base).await,
        super::moderation_kit::take_session(&base, ("x-room-token", &ayse_key), "meet-ayse").await,
        super::moderation_kit::take_session(&base, ("x-room-token", &can_key), "meet-can").await,
    ];
    let mut pages = Vec::new();
    for (((_, conn, muted, hand), session), (seat, key)) in TALKERS.iter().zip(&sessions).zip(&kept)
    {
        let (mut ws, ready) = audio(port, session).await;
        assert_eq!(
            ready["features"],
            serde_json::json!([
                "meeting",
                "meeting_screen",
                "meeting_stage",
                "meeting_voice"
            ])
        );
        send(&mut ws, serde_json::json!({"t": "meeting_join", "room": "desk", "conn": conn, "seat": seat, "key": key, "muted": muted, "hand": hand})).await;
        let joined = frame(&mut ws, "meeting_joined").await;
        assert_eq!(
            joined["seat"].as_u64(),
            Some(*seat),
            "{conn} returns to its own seat"
        );
        pages.push(ws);
    }
    let after = frame_where(&mut pages[0], |v| {
        v["t"] == "meeting_roster" && want_before(v)
    })
    .await;
    assert_eq!(
        roster_shape(&after),
        roster_shape(&before),
        "the roster is as it was"
    );
    assert_eq!(
        (
            after["started_at"].clone(),
            after["started_by_rank"].clone()
        ),
        (
            before["started_at"].clone(),
            before["started_by_rank"].clone()
        )
    );
    assert_eq!(
        media
            .received()
            .iter()
            .filter(|m| matches!(m, ToMedia::Admit { .. }))
            .count(),
        admits_before,
        "no admit reached media: the sound never stopped"
    );
    for ws in pages.iter_mut() {
        let offer = tokio::time::timeout(
            Duration::from_millis(500),
            frame_where(ws, |v| v["t"] == "meeting_offer"),
        )
        .await;
        assert!(offer.is_err(), "no meeting_offer after a return");
    }
    assert!(
        media.received().contains(&ToMedia::Muted {
            call: call.clone(),
            seat: kept[1].0 as u8,
            muted: true
        }),
        "media hears the mute again"
    );
    assert!(
        meeting_lines(&base, "desk").await.is_empty(),
        "a restart is not an end"
    );

    // It ends with its last seat (the line it then leaves, timed from its
    // start before the restart, is held where the clock is the test's:
    // `hub/meeting/tests/hub.rs`); a meeting under 30 s leaves none.
    for ws in pages.iter_mut() {
        send(
            ws,
            serde_json::json!({"t": "meeting_leave", "room": "desk"}),
        )
        .await;
        frame(ws, "meeting_left").await;
    }
    media
        .until("the call closed", |held| held.calls.is_empty())
        .await;
    assert!(meeting_lines(&base, "desk").await.is_empty());
}

#[tokio::test]
async fn after_a_restart_a_key_replayed_by_another_person_or_page_takes_no_seat() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, guard, base) = start(&dir, &media).await;
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let boss_loca = seat(port, "desk", &boss).await;
    let (ayse_key, ayse, ayse_loca) =
        seated_member_with_key(&base, port, "desk", "meet-ayse").await;
    let (mut b, _) = audio(port, &boss).await;
    let (boss_seat, boss_seat_key) = join_keyed(&mut b, "desk", "page-boss").await;
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut a, "desk", "page-ayse").await;
    drop((boss_loca, ayse_loca, b, a));
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard, base) = start(&dir, &media).await;
    media
        .until("the new server's hello", |held| held.hellos >= 2)
        .await;
    let ayse =
        super::moderation_kit::take_session(&base, ("x-room-token", &ayse_key), "meet-ayse").await;
    let _ayse_loca = seat(port, "desk", &ayse).await;
    let (mut a, _) = audio(port, &ayse).await;
    // The Master's key from Ayse's page, then from the Master's own seat number under another page.
    for (conn, key) in [
        ("page-ayse", boss_seat_key.clone()),
        ("page-boss", boss_seat_key.clone()),
    ] {
        send(&mut a, serde_json::json!({"t": "meeting_join", "room": "desk", "conn": conn, "seat": boss_seat, "key": key})).await;
        let joined = frame(&mut a, "meeting_joined").await;
        assert_ne!(
            joined["seat"].as_u64(),
            Some(boss_seat),
            "{conn}: another's seat is not taken"
        );
        frame(&mut a, "meeting_offer").await;
        send(
            &mut a,
            serde_json::json!({"t": "meeting_leave", "room": "desk"}),
        )
        .await;
        frame(&mut a, "meeting_left").await;
    }
    // The Master's own page takes it back.
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (mut b, _) = audio(port, &boss).await;
    send(&mut b, serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-boss", "seat": boss_seat, "key": boss_seat_key})).await;
    assert_eq!(
        frame(&mut b, "meeting_joined").await["seat"].as_u64(),
        Some(boss_seat)
    );
}

#[tokio::test]
async fn a_media_restart_resets_every_seat_and_admits_it_again_without_ending_the_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard, base) = start(&dir, &media).await;
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (boss_id, ayse_id) = (principal(&base, &boss).await, principal(&base, &ayse).await);
    let (mut b, _) = audio(port, &boss).await;
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut b, "desk", "page-boss").await;
    join(&mut a, "desk", "page-ayse").await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_mute", "room": "desk", "muted": true}),
    )
    .await;
    roster_of(&mut b, "desk", &[&boss_id, &ayse_id], "connected").await;
    let call = media.call();
    media
        .until("the mute", |held| {
            held.received.contains(&ToMedia::Muted {
                call: call.clone(),
                seat: 2,
                muted: true,
            })
        })
        .await;

    media.restart();
    media.until("the reconnect", |held| held.hellos >= 2).await;
    for (ws, seat, muted) in [(&mut b, 1u8, false), (&mut a, 2, true)] {
        frame(ws, "meeting_reset").await;
        media
            .until("the seat admitted again", |held| {
                held.received.contains(&ToMedia::Admit {
                    call: call.clone(),
                    seat,
                    muted,
                    screen: false,
                })
            })
            .await;
        connect(ws, "desk").await;
    }
    assert!(media.received().contains(&ToMedia::Open {
        call: call.clone(),
        cap: 12
    }));
    let roster = roster_of(&mut b, "desk", &[&boss_id, &ayse_id], "connected").await;
    assert_eq!(roster["people"][1]["muted"], true, "the roster stays");
    assert!(meeting_lines(&base, "desk").await.is_empty());

    // The control connection alone drops: nothing is rebuilt.
    let admits = media
        .received()
        .iter()
        .filter(|m| matches!(m, ToMedia::Admit { .. }))
        .count();
    media.drop_connection();
    media.until("the reconnect", |held| held.hellos >= 3).await;
    media
        .until("the mute said again", |held| {
            held.received
                .iter()
                .filter(|m| {
                    **m == ToMedia::Muted {
                        call: call.clone(),
                        seat: 2,
                        muted: true,
                    }
                })
                .count()
                >= 2
        })
        .await;
    assert_eq!(
        media
            .received()
            .iter()
            .filter(|m| matches!(m, ToMedia::Admit { .. }))
            .count(),
        admits
    );
}

#[tokio::test]
async fn media_gone_for_good_makes_joins_unavailable_then_ends_the_meeting_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut media = FakeMedia::start().await;
    let (port, _guard, base) = start(&dir, &media).await;
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let (can, _can_loca) = seated_member(&base, port, "desk", "meet-can").await;
    let (mut b, _) = audio(port, &boss).await;
    let (mut a, _) = audio(port, &ayse).await;
    join(&mut b, "desk", "page-boss").await;
    join(&mut a, "desk", "page-ayse").await;
    let gone = Instant::now();
    media.stop();
    // An open page hears that Meeting went, once the link stayed down.
    let went = frame_where(&mut b, |v| v["t"] == "meeting_available").await;
    assert_eq!(went["available"], false);
    // Joins are unavailable; a new channel offers no Meeting.
    let (mut c, _) = audio(port, &can).await;
    let code = tokio::time::timeout(DEADLINE, async {
        loop {
            let code = refused(
                &mut c,
                serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-can"}),
            )
            .await;
            if code == "unavailable" {
                return code;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("joins become unavailable");
    assert_eq!(code, "unavailable");
    let (_, ready) = audio(port, &can).await;
    assert_eq!(ready["features"], serde_json::json!([]));
    // After 30 s without media every meeting ends, once, with its line.
    for ws in [&mut a, &mut b] {
        let left = frame_within(ws, Duration::from_secs(45), |v| v["t"] == "meeting_left").await;
        assert_eq!(
            (left["reason"].as_str(), left["by"].as_str()),
            (Some("ended"), None)
        );
    }
    assert!(
        gone.elapsed() >= Duration::from_secs(29),
        "{:?}",
        gone.elapsed()
    );
    let lines = meeting_lines(&base, "desk").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["text"], "Meeting · 2 people · 1 min");
}

#[tokio::test]
async fn a_closed_socket_holds_the_seat_while_media_lives_and_twenty_seconds_once_it_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard, base) = start(&dir, &media).await;
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (ayse, _ayse_loca) = seated_member(&base, port, "desk", "meet-ayse").await;
    let ayse_id = principal(&base, &ayse).await;
    let (mut b, _) = audio(port, &boss).await;
    let (a, _) = audio(port, &ayse).await;
    let mut a = a;
    join(&mut b, "desk", "page-boss").await;
    join(&mut a, "desk", "page-ayse").await;
    let call = media.call();
    let away = |v: &Value| {
        v["t"] == "meeting_roster"
            && v["people"][1]["principal_id"] == ayse_id.as_str()
            && v["people"][1]["state"] == "away"
    };

    // A blip: the socket closes and the same page comes back; audio never stopped.
    drop(a);
    frame_where(&mut b, away).await;
    let admits = media
        .received()
        .iter()
        .filter(|m| matches!(m, ToMedia::Admit { seat: 2, .. }))
        .count();
    let (mut a, _) = audio(port, &ayse).await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ayse"}),
    )
    .await;
    assert_eq!(frame(&mut a, "meeting_joined").await["seat"], 2);
    frame_where(&mut b, |v| {
        v["t"] == "meeting_roster" && v["people"][1]["state"] == "connected"
    })
    .await;
    assert_eq!(
        media
            .received()
            .iter()
            .filter(|m| matches!(m, ToMedia::Admit { seat: 2, .. }))
            .count(),
        admits,
        "no new connection"
    );

    // Gone for real: the socket closes and media loses the seat: 20 s.
    drop(a);
    frame_where(&mut b, away).await;
    media.report(&call, 2, SeatLink::Lost);
    let lost = Instant::now();
    frame_within(&mut b, Duration::from_secs(30), |v| {
        v["t"] == "meeting_roster" && v["people"].as_array().unwrap().len() == 1
    })
    .await;
    // Not before its 20 s; the exact window is held on the test's clock
    // (`hub/meeting/tests/book.rs`), where a loaded host cannot stretch it.
    let held = lost.elapsed();
    assert!(held >= Duration::from_millis(19_000), "{held:?}");
    // The page that comes back later hears `lost`, once; then it may join again.
    let (mut a, _) = audio(port, &ayse).await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ayse"}),
    )
    .await;
    assert_eq!(frame(&mut a, "meeting_left").await["reason"], "lost");
    send(
        &mut a,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ayse"}),
    )
    .await;
    assert_eq!(frame(&mut a, "meeting_joined").await["seat"], 2);
}

/// Media closes a call that held no seat for `EMPTY_CALL_SECS` and answers
/// an `admit` to a call it does not hold `lost`, final. The server's own
/// admit opens the call first, so the seat comes back instead of being
/// admitted into nothing until it is given up.
#[tokio::test]
async fn a_seat_admitted_again_after_media_closed_its_call_as_empty_opens_it_first() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard, base) = start(&dir, &media).await;
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (mut b, _) = audio(port, &boss).await;
    join(&mut b, "desk", "page-boss").await;
    frame_where(&mut b, |v| {
        v["t"] == "meeting_roster" && v["people"][0]["state"] == "connected"
    })
    .await;
    let call = media.call();
    let sent = media.received().len();
    // The one seat's connection ends, and media closes the call it left empty.
    media.close_as_empty(&call);
    media.report(&call, 1, SeatLink::Lost);
    connect(&mut b, "desk").await;
    frame_where(&mut b, |v| {
        v["t"] == "meeting_roster" && v["people"][0]["state"] == "connected"
    })
    .await;
    let after: Vec<ToMedia> = media.received()[sent..].to_vec();
    let open = after
        .iter()
        .position(|m| matches!(m, ToMedia::Open { call: c, .. } if *c == call));
    let admit = after
        .iter()
        .position(|m| matches!(m, ToMedia::Admit { call: c, seat: 1, .. } if *c == call));
    assert!(
        open.is_some() && open < admit,
        "open before the admit: {after:?}"
    );
    media
        .until("the call held again", |held| held.calls.contains_key(&call))
        .await;
}
