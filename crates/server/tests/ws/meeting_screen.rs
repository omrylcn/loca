//! A Meeting's shared screen through the real server: who may start and stop one and what everyone is told,
//! with an older media process and with a server that restarts under it.
use protocol::media::{FromMedia, ToMedia};

use super::meeting_kit::*;
use super::moderation_kit::{master, seat, take_session};
use super::*;

/// Join as a page that takes a shared screen; the seat and its key.
async fn join_with_screen(ws: &mut Socket, room: &str, conn: &str) -> (u64, String) {
    send(
        ws,
        serde_json::json!({"t": "meeting_join", "room": room, "conn": conn, "screen": true}),
    )
    .await;
    let joined = frame(ws, "meeting_joined").await;
    connect(ws, room).await;
    (
        joined["seat"].as_u64().unwrap(),
        joined["key"].as_str().unwrap().to_string(),
    )
}

fn share(on: bool) -> Value {
    serde_json::json!({"t": "meeting_screen", "room": "desk", "on": on})
}

fn stop(principal: &str) -> Value {
    serde_json::json!({"t": "meeting_screen_stop", "room": "desk", "principal": principal})
}

/// The next roster naming `who` as the one whose screen is shared (`None`: nobody).
async fn shown(ws: &mut Socket, who: Option<&str>) -> Value {
    frame_where(ws, |v| {
        v["t"] == "meeting_roster" && v.get("screen").and_then(Value::as_str) == who
    })
    .await
}

#[tokio::test]
async fn one_shares_everyone_is_told_whose_and_a_rank_may_stop_it() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (ada, _ada_loca) = seated_member(&base, port, "desk", "scr-ada").await;
    let (deniz, _deniz_loca) = seated_member(&base, port, "desk", "scr-deniz").await;
    let (kerem, _kerem_loca) = seated_member(&base, port, "desk", "scr-kerem").await;
    let (boss_id, ada_id) = (principal(&base, &boss).await, principal(&base, &ada).await);

    let (mut b, ready) = audio(port, &boss).await;
    assert_eq!(
        ready["features"],
        serde_json::json!([
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ])
    );
    let (mut a, _) = audio(port, &ada).await;
    let (mut d, _) = audio(port, &deniz).await;
    let (mut k, _) = audio(port, &kerem).await;
    // Not in the meeting: not one who shares or stops, whoever they are.
    assert_eq!(answer(&mut a, share(true)).await, "not_seated");
    join_with_screen(&mut b, "desk", "page-boss").await;
    let (ada_seat, _) = join_with_screen(&mut a, "desk", "page-ada").await;
    join_with_screen(&mut d, "desk", "page-deniz").await;
    let call = media.call();

    assert_eq!(answer(&mut a, share(true)).await, "ok");
    for ws in [&mut b, &mut d] {
        shown(ws, Some(&ada_id)).await;
    }
    let named = |held: &Held| held.screens.get(&call).copied().flatten();
    media
        .until("the sharer named", |held| {
            named(held) == Some(ada_seat as u8)
        })
        .await;
    assert_eq!(answer(&mut d, share(true)).await, "sharing");
    assert_eq!(answer(&mut b, share(true)).await, "sharing", "a rank too");

    // Who comes later is told whose screen it is with their first roster.
    let old_page = join(&mut k, "desk", "page-kerem").await;
    shown(&mut k, Some(&ada_id)).await;
    assert!(
        media.received().iter().any(|m| matches!(
            m, ToMedia::Admit { seat, screen: false, .. } if u64::from(*seat) == old_page
        )),
        "an old page is offered no video lines"
    );

    // A member may not stop another's; a rank may, and the sharer hears who.
    assert_eq!(answer(&mut d, stop(&ada_id)).await, "forbidden");
    assert_eq!(answer(&mut a, stop(&boss_id)).await, "forbidden");
    assert_eq!(answer(&mut b, stop(&ada_id)).await, "ok");
    let stopped = frame(&mut a, "meeting_screen_stopped").await;
    assert_eq!(stopped["room"], "desk");
    assert!(stopped["by"].as_str().is_some_and(|by| !by.is_empty()));
    shown(&mut d, None).await;
    media
        .until("nobody named", |held| named(held).is_none())
        .await;

    // It ends with its sharer.
    assert_eq!(answer(&mut a, share(true)).await, "ok");
    shown(&mut d, Some(&ada_id)).await;
    send(
        &mut a,
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    )
    .await;
    shown(&mut d, None).await;
    assert_eq!(answer(&mut d, share(true)).await, "ok", "free for the next");
}

#[tokio::test]
async fn beside_an_older_media_the_meeting_runs_and_nobody_shares() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    media.held.lock().unwrap().proto = protocol::media::MEDIA_PROTO - 1;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (ada, _loca) = seated_member(&base, port, "desk", "scr-ada").await;
    let ada_id = principal(&base, &ada).await;
    let (mut a, ready) = audio(port, &ada).await;
    assert_eq!(
        ready["features"],
        serde_json::json!(["meeting", "meeting_stage", "meeting_voice"])
    );
    join_with_screen(&mut a, "desk", "page-ada").await;
    roster_of(&mut a, "desk", &[&ada_id], "connected").await;
    assert_eq!(answer(&mut a, share(true)).await, "unavailable");
    let told = media.received();
    assert!(
        told.iter().all(|m| !matches!(
            m,
            ToMedia::Screen { .. } | ToMedia::Admit { screen: true, .. }
        )),
        "an older media was told of a screen: {told:?}"
    );

    // The new media process comes up: the seat gets its lines and may share.
    media.held.lock().unwrap().proto = protocol::media::MEDIA_PROTO;
    media.restart();
    // The seat's reset and the new features, in either order.
    let mut features = Value::Null;
    for _ in 0..2 {
        let word = frame_where(&mut a, |v| {
            v["t"] == "meeting_reset" || v["t"] == "meeting_available"
        })
        .await;
        if word["t"] == "meeting_available" {
            features = word["features"].clone();
        }
    }
    assert_eq!(
        features,
        serde_json::json!([
            "meeting",
            "meeting_screen",
            "meeting_stage",
            "meeting_voice"
        ])
    );
    connect(&mut a, "desk").await;
    roster_of(&mut a, "desk", &[&ada_id], "connected").await;
    assert_eq!(answer(&mut a, share(true)).await, "ok");
    shown(&mut a, Some(&ada_id)).await;
}

#[tokio::test]
async fn a_page_that_was_away_hears_first_that_its_screen_was_stopped_and_that_its_picture_stands_still(
) {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let boss = master(&base).await;
    let _boss_loca = seat(port, "desk", &boss).await;
    let (ada, _ada_loca) = seated_member(&base, port, "desk", "scr-ada").await;
    let ada_id = principal(&base, &ada).await;
    let (mut b, _) = audio(port, &boss).await;
    let (mut a, _) = audio(port, &ada).await;
    join_with_screen(&mut b, "desk", "page-boss").await;
    let (number, key) = join_with_screen(&mut a, "desk", "page-ada").await;
    let call = media.call();
    assert_eq!(answer(&mut a, share(true)).await, "ok");
    shown(&mut b, Some(&ada_id)).await;

    // Their page's channel is gone; a rank stops the screen, and media holds their picture.
    drop(a);
    frame_where(&mut b, |v| {
        v["t"] == "meeting_roster"
            && v["people"]
                .as_array()
                .is_some_and(|all| all.iter().any(|p| p["state"] == "away"))
    })
    .await;
    assert_eq!(answer(&mut b, stop(&ada_id)).await, "ok");
    media.say(FromMedia::ScreenPaused {
        call,
        seat: number as u8,
        paused: true,
    });
    let (mut a, _) = audio(port, &ada).await;
    send(&mut a, serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ada", "seat": number, "key": key, "screen": true, "rejoin": true})).await;
    let first = frame_where(&mut a, |v| {
        v["t"] == "meeting_joined" || v["t"] == "meeting_screen_stopped"
    })
    .await;
    assert_eq!(first["t"], "meeting_screen_stopped", "{first}");
    frame(&mut a, "meeting_joined").await;
    let word = frame(&mut a, "meeting_screen_paused").await;
    assert_eq!(
        (&word["room"], &word["paused"]),
        (&"desk".into(), &true.into())
    );
    // Nobody shares until they ask again.
    shown(&mut a, None).await;
}

#[tokio::test]
async fn a_server_restart_ends_the_share_and_the_returning_page_takes_it_up_again() {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let (member_key, ada, loca) = seated_member_with_key(&base, port, "desk", "scr-ada").await;
    let ada_id = principal(&base, &ada).await;
    let (mut a, _) = audio(port, &ada).await;
    let (number, key) = join_with_screen(&mut a, "desk", "page-ada").await;
    roster_of(&mut a, "desk", &[&ada_id], "connected").await;
    assert_eq!(answer(&mut a, share(true)).await, "ok");
    let call = media.call();
    drop((a, loca, guard));

    let (port, _guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    media
        .until("the new server's hello", |held| held.hellos >= 2)
        .await;
    media
        .until("the share ended", |held| {
            held.screens.get(&call) == Some(&None)
        })
        .await;
    let ada = take_session(&base, ("x-room-token", &member_key), "scr-ada").await;
    let (mut a, _) = audio(port, &ada).await;
    send(&mut a, serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ada", "seat": number, "key": key, "screen": true, "rejoin": true})).await;
    shown(&mut a, None).await;
    assert_eq!(answer(&mut a, share(true)).await, "ok");
    shown(&mut a, Some(&ada_id)).await;
    media
        .until("the sharer named", |held| {
            held.screens.get(&call) == Some(&Some(number as u8))
        })
        .await;
}
