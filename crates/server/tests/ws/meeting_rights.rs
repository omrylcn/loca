//! Who may do what in a Meeting, by the loca's hierarchy (design v2 section 8, both tables), and the sweep that takes out a person whose right ended.
use std::time::Instant;

use protocol::media::ToMedia;

use super::meeting_kit::*;
use super::moderation_kit::{master, moderate, post, seat};
use super::rank_restrictions::smaster_with_key;
use super::*;

/// A loca with Meeting on, the Master, a Smaster, an appointed Operator and
/// two members, each seated in the loca and in its meeting.
struct Table {
    base: String,
    port: u16,
    media: FakeMedia,
    _guard: ServerGuard,
    _dir: tempfile::TempDir,
    people: Vec<Person>,
    smaster_key: String,
}

struct Person {
    name: &'static str,
    id: String,
    session: String,
    ws: Socket,
    _loca: super::moderation_kit::Socket,
}

impl Table {
    fn who(&mut self, name: &str) -> &mut Person {
        self.people.iter_mut().find(|p| p.name == name).unwrap()
    }
    fn id(&self, name: &str) -> String {
        self.people
            .iter()
            .find(|p| p.name == name)
            .unwrap()
            .id
            .clone()
    }
    /// What `name` is answered for `frame`: an error's code, or `ok`.
    async fn code(&mut self, name: &str, frame: Value) -> String {
        answer(&mut self.who(name).ws, frame).await
    }
}

/// Everyone joins in the order given: the first starts the meeting.
async fn table(order: &[&'static str]) -> Table {
    let dir = tempfile::tempdir().unwrap();
    let media = FakeMedia::start().await;
    let (port, guard) = server(&dir, &media, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    meeting_room(&base, "desk").await;
    media.until("hello", |held| held.hellos >= 1).await;
    let mut people = Vec::new();
    let mut smaster_key = String::new();
    for name in order {
        let (session, loca) = match *name {
            "master" => {
                let session = master(&base).await;
                let loca = seat(port, "desk", &session).await;
                (session, loca)
            }
            "smaster" => {
                let (key, session) = smaster_with_key(&base, "meet-smaster").await;
                smaster_key = key;
                let loca = seat(port, "desk", &session).await;
                (session, loca)
            }
            other => seated_member(&base, port, "desk", &format!("meet-{other}")).await,
        };
        let id = principal(&base, &session).await;
        if *name == "operator" {
            let appointed = post(
                &base,
                "/rooms/desk/operators",
                ("x-admin-token", ROOT),
                serde_json::json!({"principal_id": id}),
            )
            .await;
            assert!(
                appointed.status().is_success(),
                "appoint: {}",
                appointed.status()
            );
        }
        let (mut ws, _) = audio(port, &session).await;
        join(&mut ws, "desk", &format!("page-{name}")).await;
        people.push(Person {
            name,
            id,
            session: session.clone(),
            ws,
            _loca: loca,
        });
    }
    Table {
        base,
        port,
        media,
        _guard: guard,
        _dir: dir,
        people,
        smaster_key,
    }
}

#[tokio::test]
async fn the_master_starts_and_leaves_the_others_moderate_but_cannot_end_it() {
    let mut t = table(&["master", "smaster", "operator", "ayse", "can"]).await;
    let ws = &mut t.who("master").ws;
    send(
        ws,
        serde_json::json!({"t": "meeting_leave", "room": "desk"}),
    )
    .await;
    frame(ws, "meeting_left").await;
    let (ayse, can) = (t.id("ayse"), t.id("can"));
    for actor in ["smaster", "operator"] {
        assert_eq!(
            t.code(
                actor,
                serde_json::json!({"t": "meeting_end", "room": "desk"})
            )
            .await,
            "forbidden",
            "{actor}"
        );
    }
    assert_eq!(
        t.code(
            "smaster",
            serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": ayse})
        )
        .await,
        "ok"
    );
    let muted_by = frame(&mut t.who("ayse").ws, "meeting_muted_by").await;
    assert_eq!(muted_by["by"], "meet-smaster");
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_evict", "room": "desk", "principal": can})
        )
        .await,
        "ok"
    );
    let left = frame(&mut t.who("can").ws, "meeting_left").await;
    assert_eq!(
        (left["reason"].as_str(), left["by"].as_str()),
        (Some("evicted"), Some("meet-operator"))
    );
    // There is no re-admit: the evicted person stays out until it ends.
    let code = refused(
        &mut t.who("can").ws,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "again"}),
    )
    .await;
    assert_eq!(code, "forbidden");
    // It ends when the last person leaves.
    for name in ["smaster", "operator", "ayse"] {
        let ws = &mut t.who(name).ws;
        send(
            ws,
            serde_json::json!({"t": "meeting_leave", "room": "desk"}),
        )
        .await;
        frame(ws, "meeting_left").await;
    }
    t.media
        .until("the call closed", |held| held.calls.is_empty())
        .await;
    // A new meeting: the eviction ended with the old one.
    join(&mut t.who("can").ws, "desk", "again").await;
}

#[tokio::test]
async fn nobody_mutes_the_master_and_only_the_master_mutes_or_removes_a_smaster() {
    let mut t = table(&["smaster", "master", "operator", "ayse"]).await;
    let (master, smaster, ayse) = (t.id("master"), t.id("smaster"), t.id("ayse"));
    for actor in ["smaster", "operator"] {
        assert_eq!(
            t.code(
                actor,
                serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": master})
            )
            .await,
            "forbidden",
            "{actor} mutes the Master"
        );
        assert_eq!(
            t.code(
                actor,
                serde_json::json!({"t": "meeting_evict", "room": "desk", "principal": master})
            )
            .await,
            "forbidden"
        );
    }
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": smaster})
        )
        .await,
        "forbidden"
    );
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_evict", "room": "desk", "principal": smaster})
        )
        .await,
        "forbidden"
    );
    // A member may do none of it, whoever the target.
    assert_eq!(t.code("ayse", serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": t.id("operator")})).await, "forbidden");
    assert_eq!(
        t.code(
            "ayse",
            serde_json::json!({"t": "meeting_end", "room": "desk"})
        )
        .await,
        "forbidden"
    );
    assert_eq!(
        t.code(
            "ayse",
            serde_json::json!({"t": "meeting_mute_all", "room": "desk"})
        )
        .await,
        "forbidden"
    );
    // The Master mutes the Smaster; the Smaster unmutes: a meeting mute is a nudge.
    assert_eq!(
        t.code(
            "master",
            serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": smaster})
        )
        .await,
        "ok"
    );
    let by = frame(&mut t.who("smaster").ws, "meeting_muted_by").await["by"].clone();
    assert!(by.as_str().is_some_and(|name| !name.is_empty()), "{by}");
    t.media
        .until("media drops the Smaster's sound", |held| {
            held.received.contains(&ToMedia::Muted {
                call: held.calls.keys().next().unwrap().clone(),
                seat: 1,
                muted: true,
            })
        })
        .await;
    let ws = &mut t.who("smaster").ws;
    send(
        ws,
        serde_json::json!({"t": "meeting_mute", "room": "desk", "muted": false}),
    )
    .await;
    let unmuted = frame_where(ws, |v| {
        v["t"] == "meeting_roster" && v["people"][0]["muted"] == false
    })
    .await;
    assert!(unmuted["people"][0]["muted_by"].is_null());
    // Once per actor and target every 3 s.
    assert_eq!(
        t.code(
            "master",
            serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": ayse})
        )
        .await,
        "ok"
    );
    assert_eq!(
        t.code(
            "master",
            serde_json::json!({"t": "meeting_mute_person", "room": "desk", "principal": ayse})
        )
        .await,
        "rate"
    );
    assert_eq!(
        t.code(
            "master",
            serde_json::json!({"t": "meeting_hand_lower", "room": "desk", "principal": ayse})
        )
        .await,
        "ok"
    );
    assert_eq!(
        t.code(
            "master",
            serde_json::json!({"t": "meeting_hand_lower", "room": "desk", "principal": ayse})
        )
        .await,
        "rate"
    );
}

#[tokio::test]
async fn mute_all_by_an_operator_leaves_the_master_and_smasters_as_they_are() {
    let mut t = table(&["operator", "master", "smaster", "ayse", "can"]).await;
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_mute_all", "room": "desk"})
        )
        .await,
        "ok"
    );
    let ws = &mut t.who("ayse").ws;
    let roster = frame_where(ws, |v| {
        v["t"] == "meeting_roster"
            && v["people"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["muted"] == true)
                .count()
                == 2
    })
    .await;
    let people = roster["people"].as_array().unwrap();
    let muted: Vec<&str> = people
        .iter()
        .filter(|p| p["muted"] == true)
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(muted, vec!["meet-ayse", "meet-can"]);
    assert!(people
        .iter()
        .all(|p| p["muted"] == false || p["muted_by"] == "meet-operator"));
}

#[tokio::test]
async fn hands_are_lowered_by_their_owner_or_by_the_operator_and_ranks() {
    let mut t = table(&["operator", "ayse", "can"]).await;
    let (ayse, can) = (t.id("ayse"), t.id("can"));
    for name in ["ayse", "can"] {
        assert_eq!(
            t.code(
                name,
                serde_json::json!({"t": "meeting_hand", "room": "desk", "raised": true})
            )
            .await,
            "ok"
        );
    }
    assert_eq!(
        t.code(
            "can",
            serde_json::json!({"t": "meeting_hand_lower", "room": "desk", "principal": ayse})
        )
        .await,
        "forbidden"
    );
    assert_eq!(
        t.code(
            "can",
            serde_json::json!({"t": "meeting_hand_lower", "room": "desk", "principal": can})
        )
        .await,
        "ok"
    );
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_hand_lower", "room": "desk", "principal": ayse})
        )
        .await,
        "ok"
    );
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_hand_lower", "room": "desk", "principal": "pr_nobody"})
        )
        .await,
        "not_seated"
    );
}

#[tokio::test]
async fn ending_needs_the_rank_the_meeting_started_with_whatever_the_starter_is_now() {
    let mut t = table(&["smaster", "operator", "master", "ayse"]).await;
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_end", "room": "desk"})
        )
        .await,
        "forbidden",
        "a Smaster started it"
    );
    // The starter's rank is taken away: they are out, the rank it started with stays.
    let key = t.smaster_key.clone();
    let removed = reqwest::Client::new()
        .delete(format!("{}/smasters/{key}", t.base))
        .header("x-admin-token", ROOT)
        .send()
        .await
        .unwrap();
    assert!(removed.status().is_success(), "{}", removed.status());
    assert_eq!(
        frame(&mut t.who("smaster").ws, "meeting_left").await["reason"],
        "eligibility_changed"
    );
    let roster = frame_where(&mut t.who("ayse").ws, |v| {
        v["t"] == "meeting_roster" && v["people"].as_array().unwrap().len() == 3
    })
    .await;
    assert_eq!(roster["started_by_rank"], 2);
    assert_eq!(
        t.code(
            "operator",
            serde_json::json!({"t": "meeting_end", "room": "desk"})
        )
        .await,
        "forbidden"
    );
    send(
        &mut t.who("master").ws,
        serde_json::json!({"t": "meeting_end", "room": "desk"}),
    )
    .await;
    for name in ["operator", "master", "ayse"] {
        let left = frame(&mut t.who(name).ws, "meeting_left").await;
        assert_eq!(
            (left["reason"].as_str(), left["by"].as_str().is_some()),
            (Some("ended"), true),
            "{name}"
        );
    }
}

#[tokio::test]
async fn two_ends_at_once_end_it_once() {
    // The one line it leaves, timed and addressed, is held where the clock
    // is the test's (`hub/meeting/tests`); here, one end on the wire.
    let mut t = table(&["operator", "master", "smaster", "ayse"]).await;
    let end = serde_json::json!({"t": "meeting_end", "room": "desk"});
    let master_at = t.people.iter().position(|p| p.name == "master").unwrap();
    let (before, after) = t.people.split_at_mut(master_at + 1);
    let master_ws = &mut before[master_at].ws;
    let smaster_ws = &mut after.iter_mut().find(|p| p.name == "smaster").unwrap().ws;
    tokio::join!(send(master_ws, end.clone()), send(smaster_ws, end));
    for person in &mut t.people {
        let left = frame(&mut person.ws, "meeting_left").await;
        assert_eq!(left["reason"], "ended", "{}", person.name);
    }
    // The end that came second found no meeting: `not_seated`, not a second
    // end. A refused marker frame after it bounds the read.
    let enders = [
        master_at,
        t.people.iter().position(|p| p.name == "smaster").unwrap(),
    ];
    let mut not_seated = 0;
    for at in enders {
        let ws = &mut t.people[at].ws;
        send(
            ws,
            serde_json::json!({"t": "meeting_mute", "room": "zz-marker", "muted": true}),
        )
        .await;
        loop {
            let error = frame(ws, "meeting_error").await;
            if error["room"] == "zz-marker" {
                break;
            }
            assert_eq!(error["code"], "not_seated", "{error}");
            not_seated += 1;
        }
    }
    assert_eq!(not_seated, 1, "one end ended it, the other found nothing");
}

#[tokio::test]
async fn a_ban_a_kick_or_a_moderation_mute_takes_the_seat() {
    let mut t = table(&["master", "smaster", "ayse", "can"]).await;
    let call = t.media.call();
    for (action, name, seat) in [
        ("mute", "meet-ayse", 3u8),
        ("kick", "meet-can", 4),
        ("ban", "meet-smaster", 2),
    ] {
        let at = Instant::now();
        moderate(&t.base, "desk", action, name).await;
        let who = t
            .people
            .iter_mut()
            .find(|p| format!("meet-{}", p.name) == name)
            .unwrap();
        // Within `frame`'s generous bound: the rule's two seconds are held
        // on the test's clock (`hub/meeting/tests/hub.rs::a_ban_or_mute_takes_the_seat_at_the_next_sweep`),
        // where a loaded host cannot stretch them.
        let left = frame(&mut who.ws, "meeting_left").await;
        assert_eq!(left["reason"], "eligibility_changed", "{action}");
        assert!(at.elapsed() < DEADLINE, "{action} took {:?}", at.elapsed());
        t.media
            .until("the seat dropped", |held| {
                held.received.contains(&ToMedia::Drop {
                    call: call.clone(),
                    seat,
                })
            })
            .await;
        // Not seated any more, and not let back while the right is gone.
        let code = refused(
            &mut who.ws,
            serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "again"}),
        )
        .await;
        assert_eq!(code, "forbidden", "{action}");
    }
    assert!(t.port > 0);
}

#[tokio::test]
async fn turning_the_extension_off_refuses_new_joins_and_does_not_end_the_masters_meeting() {
    let mut t = table(&["master", "operator", "ayse"]).await;
    let operator = t.who("operator").session.clone();
    let off = reqwest::Client::new()
        .delete(format!("{}/rooms/desk/extensions/meeting", t.base))
        .header("x-session-token", &operator)
        .send()
        .await
        .unwrap();
    assert!(off.status().is_success(), "{}", off.status());
    for name in ["master", "operator", "ayse"] {
        super::moderation_kit::none_within(&mut t.who(name).ws, 2_500, |v| {
            v["t"] == "meeting_left"
        })
        .await;
    }
    // A newcomer is refused; a return of someone seated is not.
    let (newcomer, _loca) = seated_member(&t.base, t.port, "desk", "meet-late").await;
    let (mut late, _) = audio(t.port, &newcomer).await;
    let code = refused(
        &mut late,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "late"}),
    )
    .await;
    assert_eq!(code, "off");
    let ayse = t.who("ayse").session.clone();
    let (mut again, _) = audio(t.port, &ayse).await;
    send(
        &mut again,
        serde_json::json!({"t": "meeting_join", "room": "desk", "conn": "page-ayse"}),
    )
    .await;
    assert_eq!(
        frame(&mut again, "meeting_joined").await["seat"],
        3,
        "a return is not a new join"
    );
    assert!(meeting_lines(&t.base, "desk").await.is_empty());
}

#[tokio::test]
async fn ending_tells_someone_without_the_right_nothing_about_a_meeting() {
    let mut t = table(&["master", "ayse"]).await;
    let quiet = super::moderation_kit::post(
        &t.base,
        "/rooms",
        ("x-admin-token", ROOT),
        serde_json::json!({"name": "quiet", "extensions": ["meeting"]}),
    )
    .await;
    assert_eq!(quiet.status(), 201);
    for room in ["desk", "quiet", "nowhere"] {
        let code = answer(
            &mut t.who("ayse").ws,
            serde_json::json!({"t": "meeting_end", "room": room}),
        )
        .await;
        assert_eq!(code, "forbidden", "{room}");
    }
}
