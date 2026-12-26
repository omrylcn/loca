//! The seats' media connections in the book: offers and answers, a page asking again, media losing a seat, and the reconciliation after either side restarts.
use std::collections::HashMap;

use protocol::audio::{AudioServerFrame, MeetingSeatState};
use protocol::media::{CallId, CallSeats, SeatLink, SeatSummary, ToMedia};

use super::super::book::media::{meeting_lines, Lines, READMIT_EVERY_MS};
use super::super::book::{Book, GRACE_RESTART_MS};
use super::super::types::{Adopted, Refusal};
use super::{admitted, at, call, frames_to, media, offer_sdp, request, roster, seated, T0};

fn answer_sdp(sections: usize) -> String {
    let mut sdp = String::from("v=0\r\ns=-\r\n");
    for _ in 0..sections {
        sdp.push_str("m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=recvonly\r\n");
    }
    sdp
}

fn held(room: &str, seats: &[(u8, bool)]) -> CallSeats {
    CallSeats {
        call: call(room),
        seats: seats
            .iter()
            .map(|(seat, connected)| SeatSummary {
                seat: *seat,
                connected: *connected,
                muted: false,
            })
            .collect(),
    }
}

fn audio_only(audio: usize) -> Option<Lines> {
    Some(Lines {
        audio,
        screen: false,
    })
}

#[test]
fn a_session_description_is_audio_then_a_screens_two_lines_bounded_and_clean() {
    assert_eq!(meeting_lines(&offer_sdp()), audio_only(12));
    assert_eq!(meeting_lines(&answer_sdp(1)), audio_only(1));
    assert_eq!(
        meeting_lines("v=0\r\nm=audio 9 RTP 0\r\nm=video 9 RTP 96\r\nm=video 0 RTP 96\r\n"),
        Some(Lines {
            audio: 1,
            screen: true
        })
    );
    for bad in [
        String::new(),
        "m=audio 9 RTP/AVP 0\r\n".to_string(),
        "v=0\r\n".to_string(),
        "v=0\r\nm=audio 9 RTP 0\r\nm=video 9 RTP 96\r\n".to_string(),
        "v=0\r\nm=video 9 RTP 96\r\nm=video 9 RTP 96\r\n".to_string(),
        "v=0\r\nm=video 9 RTP 96\r\nm=audio 9 RTP 0\r\nm=video 9 RTP 96\r\n".to_string(),
        "v=0\r\nm=audio 9 RTP 0\r\nm=video 9 RTP 96\r\nm=video 9 RTP 96\r\nm=video 9 RTP 96\r\n"
            .to_string(),
        "v=0\r\nm=audio 9 RTP 0\r\nm=video 9 RTP 96\r\nm=application 9 DTLS/SCTP 5000\r\n"
            .to_string(),
        "v=0\r\nm=application 9 DTLS/SCTP 5000\r\n".to_string(),
        "v=0\r\nm=audio 9 RTP 0\r\na=x\u{0}y\r\n".to_string(),
        "v=0\r\nm=audio 9 RTP 0\r\na=\u{1b}[31m\r\n".to_string(),
        format!("v=0\r\nm=audio 9 RTP 0\r\na={}\r\n", "x".repeat(16 * 1024)),
    ] {
        assert_eq!(meeting_lines(&bad), None, "{bad:?}");
    }
}

#[test]
fn an_answer_is_taken_only_for_the_outstanding_offer_with_as_many_sections() {
    let mut book = Book::default();
    book.join(at(T0), &request("desk", "ayse", "c", 10))
        .unwrap();
    assert_eq!(
        book.answer(at(T0), 10, "desk", 1, answer_sdp(12)).err(),
        Some(Refusal::BadAnswer),
        "no offer yet"
    );
    let out = book.offer(at(T0), &call("desk"), 1, 7, offer_sdp());
    assert!(matches!(
        &frames_to(&out, 10, &[])[0],
        AudioServerFrame::MeetingOffer { n: 7, .. }
    ));
    assert_eq!(
        book.answer(at(T0), 10, "desk", 6, answer_sdp(12)).err(),
        Some(Refusal::BadAnswer),
        "a stale n"
    );
    assert_eq!(
        book.answer(at(T0), 10, "desk", 7, answer_sdp(11)).err(),
        Some(Refusal::BadAnswer),
        "a section short"
    );
    assert_eq!(
        book.answer(at(T0), 99, "desk", 7, answer_sdp(12)).err(),
        Some(Refusal::NotSeated)
    );
    let out = book.answer(at(T0), 10, "desk", 7, answer_sdp(12)).unwrap();
    assert!(matches!(
        &media(&out)[0],
        ToMedia::Answer { seat: 1, n: 7, .. }
    ));
    assert_eq!(
        book.answer(at(T0), 10, "desk", 7, answer_sdp(12)).err(),
        Some(Refusal::BadAnswer),
        "answered already"
    );
}

#[test]
fn an_offer_media_sends_that_is_not_audio_only_is_dropped_not_passed_on() {
    let mut book = Book::default();
    book.join(at(T0), &request("desk", "ayse", "c", 10))
        .unwrap();
    let out = book.offer(
        at(T0),
        &call("desk"),
        1,
        1,
        "v=0\r\nm=video 9 RTP 96\r\n".into(),
    );
    assert!(frames_to(&out, 10, &[]).is_empty());
    assert_eq!(
        media(&out),
        vec![ToMedia::Drop {
            call: call("desk"),
            seat: 1
        }]
    );
}

#[test]
fn offers_and_states_for_what_the_book_does_not_hold_are_dropped_there() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let out = book.offer(at(T0), &call("desk"), 5, 1, offer_sdp());
    assert_eq!(
        media(&out),
        vec![ToMedia::Drop {
            call: call("desk"),
            seat: 5
        }]
    );
    let out = book.offer(at(T0), &CallId("stranger".into()), 1, 1, offer_sdp());
    assert_eq!(
        media(&out),
        vec![ToMedia::Close {
            call: CallId("stranger".into())
        }]
    );
    let out = book.seat_state(at(T0), &call("desk"), 6, SeatLink::Connected);
    assert_eq!(
        media(&out),
        vec![ToMedia::Drop {
            call: call("desk"),
            seat: 6
        }]
    );
    assert!(media(&book.seat_state(at(T0), &call("desk"), 6, SeatLink::Lost)).is_empty());
}

#[test]
fn a_page_may_ask_for_a_fresh_offer_once_every_three_seconds() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let out = book.resync(at(T0), 10, "desk").unwrap();
    assert_eq!(admitted(&out), Some((call("desk"), 1, false)));
    assert_eq!(
        book.resync(at(T0 + READMIT_EVERY_MS - 1), 10, "desk").err(),
        Some(Refusal::Rate)
    );
    assert!(book.resync(at(T0 + READMIT_EVERY_MS), 10, "desk").is_ok());
    assert_eq!(
        book.resync(at(T0), 99, "desk").err(),
        Some(Refusal::NotSeated)
    );
}

#[test]
fn media_losing_a_seat_whose_page_is_here_admits_it_again_at_most_every_three_seconds() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.mute(10, "desk", true).unwrap();
    let out = book.seat_state(at(T0), &call("desk"), 1, SeatLink::Lost);
    assert_eq!(
        admitted(&out),
        Some((call("desk"), 1, true)),
        "with the seat's mute"
    );
    super::connect(&mut book, at(T0 + 500), "desk", 1);
    let out = book.seat_state(at(T0 + 1_000), &call("desk"), 1, SeatLink::Lost);
    assert_eq!(admitted(&out), None, "not in a loop");
    assert_eq!(roster(&out).unwrap().1[0].2, MeetingSeatState::Connecting);
    super::connect(&mut book, at(T0 + 2_000), "desk", 1);
    let out = book.seat_state(at(T0 + READMIT_EVERY_MS), &call("desk"), 1, SeatLink::Lost);
    assert!(admitted(&out).is_some());
}

#[test]
fn a_seat_lost_because_media_closed_its_call_as_empty_comes_back_with_open_then_admit() {
    // Media closes a call that held no seat for `EMPTY_CALL_SECS`, and an
    // `admit` to a call it does not hold is answered `lost` and is final:
    // each admit of the server's own opens the call first (idempotent).
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let open_then_admit = vec![
        ToMedia::Open {
            call: call("desk"),
            cap: protocol::audio::meeting::MEETING_CAP,
        },
        ToMedia::Admit {
            call: call("desk"),
            seat: 1,
            muted: false,
            screen: false,
        },
    ];
    let out = book.seat_state(at(T0), &call("desk"), 1, SeatLink::Lost);
    assert_eq!(media(&out), open_then_admit);
    // Lost again before the next is due: nothing now; the sweep sends the
    // same two, in the same order, when it is due.
    let out = book.seat_state(at(T0 + 1_000), &call("desk"), 1, SeatLink::Lost);
    assert_eq!(media(&out), vec![]);
    let out = book.readmit_due(at(T0 + READMIT_EVERY_MS));
    assert_eq!(media(&out), open_then_admit);
}

#[test]
fn a_seat_whose_connection_never_comes_up_ends_once_as_lost_not_in_an_admit_cycle() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "can", 20);
    book.join(at(T0), &request("desk", "ayse", "page-a", 10))
        .unwrap();
    book.offer(at(T0), &call("desk"), 2, 1, offer_sdp());
    // The page never answers (or junk breaks the handshake): media gives the
    // seat up each time; the server admits it again a bounded number of times.
    let mut admits = 0;
    let mut wall = T0 + 30_000;
    loop {
        let out = book.seat_state(at(wall), &call("desk"), 2, SeatLink::Lost);
        if admitted(&out).is_some() {
            assert!(
                matches!(media(&out).first(), Some(ToMedia::Open { .. })),
                "each admit opens the call first"
            );
            assert_eq!(super::left_to(&out, 10), None, "told only once");
            admits += 1;
            assert!(admits <= 10, "an endless admit cycle");
            wall += READMIT_EVERY_MS;
            continue;
        }
        assert_eq!(super::left_to(&out, 10), Some(("lost", None)));
        assert_eq!(
            media(&out),
            vec![ToMedia::Drop {
                call: call("desk"),
                seat: 2
            }]
        );
        break;
    }
    assert_eq!(
        admits,
        usize::from(super::super::book::media::READMIT_TRIES)
    );
    assert_eq!(book.room_of("ayse"), None);
    // Its next join seats it: the page was told already.
    assert!(book
        .join(at(wall + 1_000), &request("desk", "ayse", "page-a", 10))
        .is_ok());
}

#[test]
fn a_meeting_past_the_media_call_cap_is_refused_as_unavailable() {
    let mut book = Book::default();
    for i in 0..protocol::media::MAX_CALLS as u64 {
        let room = format!("room-{i}");
        book.join(at(T0), &request(&room, &format!("p{i}"), "c", i))
            .unwrap();
    }
    let refused = book.join(at(T0), &request("one-more", "late", "c", 999));
    assert_eq!(refused.err(), Some(Refusal::Unavailable));
    assert!(
        book.join(at(T0), &request("room-3", "late", "c", 999))
            .is_ok(),
        "a running one still takes people"
    );
}

#[test]
fn a_seat_media_reports_muted_stays_muted_when_taken_back() {
    let mut book = Book::default();
    let adopt: HashMap<CallId, Adopted> = [(
        call("desk"),
        Adopted {
            room: "desk".into(),
            started_at: T0,
            started_by_rank: 1,
            evicted: Default::default(),
            evictions_unread: false,
            transcribed: false,
        },
    )]
    .into();
    let held_seats = vec![CallSeats {
        call: call("desk"),
        seats: vec![SeatSummary {
            seat: 1,
            connected: true,
            muted: true,
        }],
    }];
    book.reconcile(at(T0), held_seats, &adopt);
    let mut join = request("desk", "ayse", "page-a", 10);
    join.claim = Some(super::super::types::Claim {
        seat: 1,
        key: book.key.seat_key(&call("desk"), 1, "ayse", "page-a"),
        muted: false,
        hand: false,
    });
    let out = book.join(at(T0 + 1), &join).unwrap();
    assert_eq!(
        media(&out),
        vec![ToMedia::Muted {
            call: call("desk"),
            seat: 1,
            muted: true
        }]
    );
    assert!(roster(&out).unwrap().1[0].3);
}

#[test]
fn the_same_media_coming_back_keeps_connected_seats_and_rebuilds_the_rest() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    seated(&mut book, at(T0), "desk", "deniz", 30);
    book.mute(10, "desk", true).unwrap();
    book.socket_lost(at(T0), 30);
    let out = book.reconcile(
        at(T0 + 500),
        vec![
            held("desk", &[(1, true), (9, true)]),
            held("stray", &[(1, true)]),
        ],
        &HashMap::new(),
    );
    let sent = media(&out);
    assert!(
        sent.contains(&ToMedia::Muted {
            call: call("desk"),
            seat: 1,
            muted: true
        }),
        "media learns the mute again"
    );
    assert!(
        sent.contains(&ToMedia::Drop {
            call: call("desk"),
            seat: 9
        }),
        "a seat nobody holds"
    );
    assert!(
        sent.contains(&ToMedia::Close {
            call: call("stray")
        }),
        "a call nobody holds"
    );
    assert!(sent.contains(&ToMedia::Admit {
        call: call("desk"),
        seat: 2,
        muted: false,
        screen: false,
    }));
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ToMedia::Admit { seat: 1 | 3, .. })),
        "{sent:?}"
    );
    assert!(frames_to(&out, 20, &[])
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingReset { .. })));
    assert!(
        frames_to(&out, 10, &[]).is_empty(),
        "a seat that kept its audio is not told to rebuild"
    );
    let people = roster(&out).unwrap().1;
    assert_eq!(people[0].2, MeetingSeatState::Connected);
    assert_eq!(people[1].2, MeetingSeatState::Connecting);
    assert_eq!(people[2].2, MeetingSeatState::Away);
}

#[test]
fn a_restarted_media_gets_every_meeting_opened_and_every_seat_here_admitted_with_a_reset() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    seated(&mut book, at(T0), "loft", "deniz", 30);
    book.mute(20, "desk", true).unwrap();
    let out = book.reconcile(at(T0 + 2_000), Vec::new(), &HashMap::new());
    let sent = media(&out);
    for room in ["desk", "loft"] {
        assert!(sent.contains(&ToMedia::Open {
            call: call(room),
            cap: 12
        }));
    }
    assert!(sent.contains(&ToMedia::Admit {
        call: call("desk"),
        seat: 1,
        muted: false,
        screen: false,
    }));
    assert!(sent.contains(&ToMedia::Admit {
        call: call("desk"),
        seat: 2,
        muted: true,
        screen: false,
    }));
    assert!(sent.contains(&ToMedia::Admit {
        call: call("loft"),
        seat: 1,
        muted: false,
        screen: false,
    }));
    for socket in [10, 20, 30] {
        assert!(frames_to(&out, socket, &[])
            .iter()
            .any(|f| matches!(f, AudioServerFrame::MeetingReset { .. })));
    }
    assert!(out.ended.is_empty(), "the meetings are not ended");
    assert_eq!(book.summaries().len(), 2);
}

#[test]
fn the_first_hello_takes_back_sealed_calls_as_seats_held_for_their_people() {
    let mut book = Book::default();
    let adopt: HashMap<CallId, Adopted> = [(
        call("desk"),
        Adopted {
            room: "desk".into(),
            started_at: T0 - 600_000,
            started_by_rank: 3,
            evicted: Default::default(),
            evictions_unread: false,
            transcribed: false,
        },
    )]
    .into();
    let out = book.reconcile(
        at(T0),
        vec![
            held("desk", &[(1, true), (2, true), (4, false)]),
            held("stray", &[(1, true)]),
        ],
        &adopt,
    );
    assert_eq!(
        media(&out),
        vec![ToMedia::Close {
            call: call("stray")
        }]
    );
    assert_eq!(book.summaries()[0].count, 3);
    assert_eq!(book.started_by_rank("desk"), Some(3));
    // A returning person takes a free seat; the ghosts keep theirs.
    let out = book
        .join(at(T0 + 1_000), &request("desk", "ayse", "c", 10))
        .unwrap();
    assert_eq!(admitted(&out).unwrap().1, 3);
    connect_and_check(&mut book);
    // Media reports a ghost lost: it goes at once.
    book.seat_state(at(T0 + 2_000), &call("desk"), 4, SeatLink::Lost);
    assert_eq!(book.summaries()[0].count, 3);
    // The rest go when their hold runs out, and media drops them.
    let out = book.tick(at(T0 + GRACE_RESTART_MS));
    assert!(media(&out).contains(&ToMedia::Drop {
        call: call("desk"),
        seat: 1
    }));
    assert!(media(&out).contains(&ToMedia::Drop {
        call: call("desk"),
        seat: 2
    }));
    assert_eq!(book.summaries()[0].count, 1);
    let out = book
        .leave(at(T0 + GRACE_RESTART_MS + 1), 10, "desk", false)
        .unwrap();
    assert_eq!(
        out.ended.len(),
        1,
        "one end, with the start it had before the restart"
    );
    assert_eq!(out.ended[0].started_at, T0 - 600_000);
    assert_eq!(
        out.ended[0].peak, 3,
        "the three held at the restart; a rejoin is not counted twice"
    );
}

fn connect_and_check(book: &mut Book) {
    super::connect(book, at(T0 + 1_100), "desk", 3);
    assert_eq!(book.room_of("ayse"), Some("desk"));
}

#[test]
fn a_call_is_taken_back_only_once_and_only_into_a_loca_without_one() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let other = CallId("older".into());
    let adopt: HashMap<CallId, Adopted> = [(
        other.clone(),
        Adopted {
            room: "desk".into(),
            started_at: T0 - 1,
            started_by_rank: 1,
            evicted: Default::default(),
            evictions_unread: false,
            transcribed: false,
        },
    )]
    .into();
    let out = book.reconcile(
        at(T0),
        vec![
            held("desk", &[(1, true)]),
            CallSeats {
                call: other.clone(),
                seats: vec![SeatSummary {
                    seat: 1,
                    connected: true,
                    muted: false,
                }],
            },
        ],
        &adopt,
    );
    assert!(
        media(&out).contains(&ToMedia::Close { call: other }),
        "the loca has its meeting"
    );
    let empty = Adopted {
        room: "loft".into(),
        started_at: T0,
        started_by_rank: 1,
        evicted: Default::default(),
        evictions_unread: false,
        transcribed: false,
    };
    let out = book.reconcile(
        at(T0),
        vec![CallSeats {
            call: call("loft"),
            seats: Vec::new(),
        }],
        &[(call("loft"), empty)].into(),
    );
    assert!(
        media(&out).contains(&ToMedia::Close { call: call("loft") }),
        "a call with no seat is not a meeting"
    );
    assert!(book.summaries().iter().all(|s| s.room != "loft"));
}

#[test]
fn media_gone_for_good_ends_every_meeting_once() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    seated(&mut book, at(T0), "loft", "deniz", 30);
    let out = book.end_all(at(T0 + 60_000));
    assert_eq!(out.ended.len(), 2);
    for socket in [10, 20, 30] {
        assert!(frames_to(&out, socket, &[]).iter().any(|f| matches!(
            f,
            AudioServerFrame::MeetingLeft {
                reason: "ended",
                by: None,
                ..
            }
        )));
    }
    assert!(book.end_all(at(T0 + 60_001)).ended.is_empty());
}

#[test]
fn a_seat_media_holds_unconnected_is_made_anew_unless_its_offer_is_out() {
    let mut book = Book::default();
    book.join(at(T0), &request("desk", "ayse", "c-a", 10))
        .unwrap();
    book.join(at(T0), &request("desk", "can", "c-c", 20))
        .unwrap();
    // Can's offer went out before the control channel dropped; ayse's never came.
    book.offer(at(T0), &call("desk"), 2, 1, offer_sdp());
    let later = at(T0 + 10_000);
    let out = book.reconcile(
        later,
        vec![held("desk", &[(1, false), (2, false)])],
        &HashMap::new(),
    );
    let sent = media(&out);
    assert!(
        sent.contains(&ToMedia::Admit {
            call: call("desk"),
            seat: 1,
            muted: false,
            screen: false,
        }),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ToMedia::Admit { seat: 2, .. })),
        "{sent:?}"
    );
    assert!(frames_to(&out, 10, &[])
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingReset { .. })));
    // The new admit is timed from now: the control channel is not taken for stalled.
    assert!(book.overdue_admits(later, 5_000).is_empty());
}

/// A book that took back `call("desk")` after a restart, its media holding
/// seats 1, 2 and 3 (seat 3 not connected).
fn adopted() -> Book {
    let mut book = Book::default();
    let adopt: HashMap<CallId, Adopted> = [(
        call("desk"),
        Adopted {
            room: "desk".into(),
            started_at: T0 - 60_000,
            started_by_rank: 2,
            evicted: Default::default(),
            evictions_unread: false,
            transcribed: false,
        },
    )]
    .into();
    book.reconcile(
        at(T0),
        vec![held("desk", &[(1, true), (2, true), (3, false)])],
        &adopt,
    );
    book
}

fn claiming<'a>(
    book: &Book,
    principal: &'a str,
    conn: &'a str,
    seat: u8,
    socket: u64,
) -> super::super::types::JoinRequest<'a> {
    let mut join = request("desk", principal, conn, socket);
    join.claim = Some(super::super::types::Claim {
        seat,
        key: book.key.seat_key(&call("desk"), seat, principal, conn),
        muted: true,
        hand: true,
    });
    join
}

#[test]
fn a_page_with_its_key_takes_its_seat_back_with_no_new_connection() {
    let mut book = adopted();
    let out = book
        .join(at(T0 + 1_000), &claiming(&book, "ayse", "page-a", 2, 10))
        .unwrap();
    assert_eq!(admitted(&out), None, "nothing admitted");
    assert_eq!(
        media(&out),
        vec![ToMedia::Muted {
            call: call("desk"),
            seat: 2,
            muted: true
        }]
    );
    let frames = frames_to(&out, 10, &[10]);
    assert!(
        !frames
            .iter()
            .any(|f| matches!(f, AudioServerFrame::MeetingOffer { .. })),
        "no offer"
    );
    let key = book.key.seat_key(&call("desk"), 2, "ayse", "page-a");
    assert!(frames.iter().any(
        |f| matches!(f, AudioServerFrame::MeetingJoined { seat: 2, key: k, .. } if *k == key)
    ));
    let people = roster(&out).unwrap().1;
    assert_eq!(
        people,
        vec![(
            "ayse".into(),
            2,
            MeetingSeatState::Connected,
            true,
            None,
            Some(T0 + 1_000)
        )]
    );
    assert_eq!(
        book.summaries()[0].count,
        3,
        "the seat moved from held to seated"
    );
}

#[test]
fn a_key_of_another_person_page_call_or_seat_takes_no_seat_and_joins_afresh() {
    for (who, conn, seat, key_for) in [
        ("can", "page-a", 2u8, ("ayse", "page-a", 2u8, "desk")),
        ("ayse", "page-b", 2, ("ayse", "page-a", 2, "desk")),
        ("ayse", "page-a", 1, ("ayse", "page-a", 2, "desk")),
        ("ayse", "page-a", 2, ("ayse", "page-a", 2, "loft")),
    ] {
        let mut book = adopted();
        let mut join = request("desk", who, conn, 10);
        join.claim = Some(super::super::types::Claim {
            seat,
            key: book
                .key
                .seat_key(&call(key_for.3), key_for.2, key_for.0, key_for.1),
            muted: false,
            hand: false,
        });
        let out = book.join(at(T0 + 1_000), &join).unwrap();
        assert_eq!(
            admitted(&out).map(|a| a.1),
            Some(4),
            "{who} {conn} {seat}: a fresh seat, the held ones untouched"
        );
        assert_eq!(book.summaries()[0].count, 4);
    }
}

#[test]
fn a_key_for_a_seat_media_holds_unconnected_takes_it_back_with_a_new_connection() {
    let mut book = adopted();
    // Ayse used up her new seats this minute elsewhere: a return is none.
    for n in 0..4u64 {
        let socket = 100 + n;
        book.join(at(T0 + n), &request("loft", "ayse", "page-a", socket))
            .unwrap();
        book.leave(at(T0 + n), socket, "loft", false).unwrap();
    }
    let out = book
        .join(at(T0 + 1_000), &claiming(&book, "ayse", "page-a", 3, 10))
        .unwrap();
    let sent = media(&out);
    assert!(
        !sent.iter().any(|m| matches!(m, ToMedia::Drop { .. })),
        "{sent:?}"
    );
    assert_eq!(
        admitted(&out).map(|a| a.1),
        Some(3),
        "its own seat, made anew"
    );
    assert_eq!(book.summaries()[0].count, 3, "held became seated");
}

#[test]
fn an_evicted_person_cannot_take_a_held_seat_back() {
    let mut book = adopted();
    book.meetings
        .get_mut("desk")
        .unwrap()
        .evicted
        .insert("ayse".into());
    let refused = book.join(at(T0 + 1_000), &claiming(&book, "ayse", "page-a", 2, 10));
    assert_eq!(refused.err(), Some(Refusal::Forbidden));
}

#[test]
fn a_page_returning_after_a_socket_drop_keeps_its_seat_and_its_mute() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.socket_lost(at(T0), 10);
    let mut join = request("desk", "ayse", "conn-ayse", 11);
    join.claim = Some(super::super::types::Claim {
        seat: 1,
        key: book.key.seat_key(&call("desk"), 1, "ayse", "conn-ayse"),
        muted: true,
        hand: false,
    });
    let out = book.join(at(T0 + 2_000), &join).unwrap();
    assert_eq!(admitted(&out), None);
    assert_eq!(
        media(&out),
        vec![ToMedia::Muted {
            call: call("desk"),
            seat: 1,
            muted: true
        }]
    );
    assert!(roster(&out).unwrap().1[0].3);
}

#[test]
fn a_lone_carriage_return_cannot_hide_a_section() {
    let hidden = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=x\rm=video 9 RTP 96\r\n";
    assert_eq!(meeting_lines(hidden), None);
    assert_eq!(meeting_lines("v=0\r\nm=audio 9 RTP 0\r\n"), audio_only(1));
}

#[test]
fn of_two_calls_taken_back_for_one_loca_the_newest_is_its_meeting() {
    let mut book = Book::default();
    let older = CallId("older".into());
    let newer = CallId("newer".into());
    let adopt: HashMap<CallId, Adopted> = [
        (
            older.clone(),
            Adopted {
                room: "desk".into(),
                started_at: T0 - 600_000,
                started_by_rank: 1,
                evicted: Default::default(),
                evictions_unread: false,
                transcribed: false,
            },
        ),
        (
            newer.clone(),
            Adopted {
                room: "desk".into(),
                started_at: T0 - 60_000,
                started_by_rank: 2,
                evicted: Default::default(),
                evictions_unread: false,
                transcribed: false,
            },
        ),
    ]
    .into();
    let seats = || {
        vec![SeatSummary {
            seat: 1,
            connected: true,
            muted: false,
        }]
    };
    let out = book.reconcile(
        at(T0),
        vec![
            CallSeats {
                call: older.clone(),
                seats: seats(),
            },
            CallSeats {
                call: newer,
                seats: seats(),
            },
        ],
        &adopt,
    );
    assert!(media(&out).contains(&ToMedia::Close { call: older }));
    assert_eq!(book.started_by_rank("desk"), Some(2));
}

#[test]
fn another_page_or_a_rebuilt_connection_counts_in_the_join_rate() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "can", 20);
    book.join(at(T0), &request("desk", "ayse", "page-0", 10))
        .unwrap();
    for i in 1..super::super::book::JOINS_PER_MINUTE as u64 {
        let conn = format!("page-{i}");
        let mut join = request("desk", "ayse", &conn, 10 + i);
        join.replace = true;
        book.join(at(T0 + i), &join).unwrap();
    }
    let mut join = request("desk", "ayse", "page-x", 99);
    join.replace = true;
    assert_eq!(book.join(at(T0 + 10), &join).err(), Some(Refusal::Rate));
}

/// Review 2, M1: a proven take-back refused because the person sits in
/// another meeting changes nothing: the held seat stays until its hold runs
/// out, then media drops it and the meeting ends; no meeting is ever left
/// with no seat and nothing held.
#[test]
fn a_refused_take_back_leaves_the_held_seat_and_the_meeting_ends_with_it() {
    let mut book = Book::default();
    let adopt: HashMap<CallId, Adopted> = [(
        call("desk"),
        Adopted {
            room: "desk".into(),
            started_at: T0 - 60_000,
            started_by_rank: 1,
            evicted: Default::default(),
            evictions_unread: false,
            transcribed: false,
        },
    )]
    .into();
    book.reconcile(at(T0), vec![held("desk", &[(1, true)])], &adopt);
    // Ayse sits in another loca's meeting from another page.
    seated(&mut book, at(T0), "loft", "ayse", 20);
    let refused = book.join(at(T0 + 1_000), &claiming(&book, "ayse", "page-a", 1, 10));
    assert_eq!(refused.err(), Some(Refusal::Busy));
    assert_eq!(
        book.summaries()
            .iter()
            .find(|s| s.room == "desk")
            .map(|s| s.count),
        Some(1)
    );
    let out = book.tick(at(T0 + GRACE_RESTART_MS));
    assert!(
        media(&out).contains(&ToMedia::Close { call: call("desk") }),
        "{:?}",
        media(&out)
    );
    assert!(book.summaries().iter().all(|s| s.room != "desk"));
}

/// A person whose seat in another meeting is held away takes a held seat
/// back here: the seat there goes at once, as for a fresh join; one person
/// never holds two seats.
#[test]
fn taking_a_held_seat_back_gives_up_a_seat_held_away_elsewhere() {
    let mut book = adopted();
    seated(&mut book, at(T0), "loft", "ayse", 20);
    book.socket_lost(at(T0 + 10), 20);
    let out = book
        .join(at(T0 + 1_000), &claiming(&book, "ayse", "page-a", 2, 10))
        .unwrap();
    assert_eq!(book.room_of("ayse"), Some("desk"));
    assert!(book.summaries().iter().all(|s| s.room != "loft"));
    assert_eq!(out.ended.len(), 1, "the meeting in loft ends with its seat");
}

/// Review 5, nit 6: a meeting whose eviction rows could not be read is
/// listed as closed for its rows however it goes (closed at adoption for
/// holding no seat, or ended later), not only when its evictions were
/// read: its rows are deleted then, not left until the next start.
#[test]
fn a_meeting_with_unread_evictions_has_its_rows_deleted_when_it_goes() {
    let unread = |room: &str| Adopted {
        room: room.into(),
        started_at: T0 - 60_000,
        started_by_rank: 1,
        evicted: Default::default(),
        evictions_unread: true,
        transcribed: false,
    };
    let mut book = Book::default();
    let adopt: HashMap<CallId, Adopted> = [
        (call("desk"), unread("desk")),
        (call("loft"), unread("loft")),
    ]
    .into();
    let out = book.reconcile(
        at(T0),
        vec![held("desk", &[(0, true)]), held("loft", &[(1, true)])],
        &adopt,
    );
    assert_eq!(
        out.closed,
        vec![call("desk")],
        "closed at adoption, holding no seat"
    );
    let out = book.end(at(T0 + 1_000), "loft", None).unwrap();
    assert_eq!(out.closed, vec![call("loft")], "ended later");
}
