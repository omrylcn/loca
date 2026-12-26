//! The book's rules for seats: start, cap, one endpoint per person, the holds, leave, end, and what people do to seats.
use protocol::audio::{AudioServerFrame, MeetingSeatState};
use protocol::media::{SeatLink, ToMedia};

use super::super::book::{
    Book, CAP, GRACE_LOST_MS, GRACE_UNLOAD_MS, JOINS_PER_MINUTE, JOIN_WINDOW_MS, LOST_MEMO_MS,
    MEDIA_HOLD_MS,
};
use super::super::types::{Ended, Refusal};
use super::{
    admitted, at, call, changed, connect, frames_to, left_to, media, request, roster, seated, T0,
};

#[test]
fn the_first_join_starts_a_meeting_with_the_starters_rank_and_seat_one() {
    let mut book = Book::default();
    let mut join = request("desk", "ayse", "c-ayse", 10);
    join.rank = 3;
    let out = book.join(at(T0), &join).unwrap();
    assert_eq!(
        media(&out),
        vec![
            ToMedia::Open {
                call: call("desk"),
                cap: CAP
            },
            ToMedia::Admit {
                call: call("desk"),
                seat: 1,
                muted: false,
                screen: false,
            },
        ]
    );
    let frames = frames_to(&out, 10, &[10]);
    assert!(
        matches!(&frames[0], AudioServerFrame::MeetingJoined { seat: 1, conn, .. } if conn == "c-ayse")
    );
    assert!(matches!(
        &frames[1],
        AudioServerFrame::MeetingRoster {
            started_by_rank: 3,
            started_at: T0,
            ..
        }
    ));
    assert_eq!(changed(&out), ["desk".to_string()].into());
    let (_, people) = roster(&out).unwrap();
    assert_eq!(
        people,
        vec![(
            "ayse".into(),
            1,
            MeetingSeatState::Connecting,
            false,
            None,
            None
        )]
    );
    assert_eq!(book.summaries()[0].count, 1);
    assert_eq!(book.started_by_rank("desk"), Some(3));
}

#[test]
fn seats_are_the_lowest_free_numbers_stable_for_their_life_and_the_thirteenth_is_full() {
    let mut book = Book::default();
    for i in 1..=u64::from(CAP) {
        assert_eq!(
            seated(&mut book, at(T0), "desk", &format!("p{i}"), i),
            i as u8
        );
    }
    assert!(book.summaries()[0].full);
    let thirteenth = book.join(at(T0), &request("desk", "p13", "c-13", 13));
    assert_eq!(thirteenth.err(), Some(Refusal::Full));
    // A seat held away counts.
    book.socket_lost(at(T0), 3);
    assert_eq!(
        book.join(at(T0), &request("desk", "p13", "c-13", 13)).err(),
        Some(Refusal::Full)
    );
    // Seat 4 goes; the next newcomer takes 4, the others keep theirs.
    book.leave(at(T0), 4, "desk", false).unwrap();
    let out = book
        .join(at(T0 + 1), &request("desk", "p13", "c-13", 13))
        .unwrap();
    assert_eq!(admitted(&out).unwrap().1, 4);
    let (_, people) = roster(&out).unwrap();
    let seats: Vec<u8> = people.iter().map(|p| p.1).collect();
    assert_eq!(seats, (1..=CAP).collect::<Vec<_>>());
}

#[test]
fn a_second_page_is_elsewhere_unless_it_replaces_and_a_replace_keeps_the_seat() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    let mut other = request("desk", "ayse", "c-phone", 11);
    assert_eq!(book.join(at(T0), &other).err(), Some(Refusal::Elsewhere));
    other.replace = true;
    let out = book.join(at(T0), &other).unwrap();
    assert_eq!(left_to(&out, 10), Some(("replaced", None)));
    assert_eq!(
        admitted(&out),
        Some((call("desk"), 1, false)),
        "the new page gets the same seat, afresh"
    );
    assert!(frames_to(&out, 11, &[11])
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingJoined { seat: 1, .. })));
    // A page whose socket is gone is taken over without asking.
    book.socket_lost(at(T0), 11);
    let out = book
        .join(at(T0), &request("desk", "ayse", "c-laptop", 12))
        .unwrap();
    assert_eq!(admitted(&out).unwrap().1, 1);
}

#[test]
fn the_same_page_returning_keeps_a_live_media_connection_and_admits_a_dead_one() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    book.socket_lost(at(T0), 10);
    let out = book
        .join(at(T0 + 1_000), &request("desk", "ayse", "conn-ayse", 11))
        .unwrap();
    assert_eq!(admitted(&out), None, "audio still flows: no new connection");
    assert_eq!(roster(&out).unwrap().1[0].2, MeetingSeatState::Connected);
    book.seat_state(at(T0 + 2_000), &call("desk"), 1, SeatLink::Lost);
    book.socket_lost(at(T0 + 2_000), 11);
    let out = book
        .join(at(T0 + 3_000), &request("desk", "ayse", "conn-ayse", 12))
        .unwrap();
    assert_eq!(
        admitted(&out),
        Some((call("desk"), 1, false)),
        "a dead connection is made again"
    );
}

#[test]
fn one_meeting_per_person_busy_while_here_moved_while_away() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    assert_eq!(
        book.join(at(T0), &request("loft", "ayse", "c-2", 11)).err(),
        Some(Refusal::Busy)
    );
    book.socket_lost(at(T0), 10);
    let out = book
        .join(at(T0), &request("loft", "ayse", "c-2", 11))
        .unwrap();
    assert!(media(&out).contains(&ToMedia::Drop {
        call: call("desk"),
        seat: 1
    }));
    assert_eq!(book.room_of("ayse"), Some("loft"));
    assert_eq!(
        book.summaries()
            .iter()
            .find(|s| s.room == "desk")
            .unwrap()
            .count,
        1
    );
}

#[test]
fn four_new_seats_a_minute_per_person() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "can", 20);
    for i in 0..JOINS_PER_MINUTE as u64 {
        book.join(
            at(T0 + i),
            &request("desk", "ayse", &format!("c-{i}"), 10 + i),
        )
        .unwrap();
        book.leave(at(T0 + i), 10 + i, "desk", false).unwrap();
    }
    let refused = book.join(at(T0 + 10), &request("desk", "ayse", "c-x", 99));
    assert_eq!(refused.err(), Some(Refusal::Rate));
    book.tick(at(T0 + JOIN_WINDOW_MS));
    assert!(book
        .join(at(T0 + JOIN_WINDOW_MS), &request("desk", "ayse", "c-x", 99))
        .is_ok());
}

#[test]
fn a_closed_socket_holds_the_seat_twenty_seconds_once_media_is_gone_too() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    book.seat_state(at(T0), &call("desk"), 1, SeatLink::Lost);
    let out = book.socket_lost(at(T0), 10);
    assert_eq!(roster(&out).unwrap().1[0].2, MeetingSeatState::Away);
    assert!(book.tick(at(T0 + GRACE_LOST_MS - 1)).effects.is_empty());
    assert!(book.room_of("ayse").is_some());
    let out = book.tick(at(T0 + GRACE_LOST_MS));
    assert!(media(&out).contains(&ToMedia::Drop {
        call: call("desk"),
        seat: 1
    }));
    assert_eq!(book.room_of("ayse"), None);
    assert_eq!(
        left_to(&out, 10),
        None,
        "nobody is told: the socket is gone"
    );
}

#[test]
fn a_seat_whose_media_lives_is_held_up_to_five_minutes_then_twenty_seconds_after_media_goes() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    book.socket_lost(at(T0), 10);
    book.tick(at(T0 + 60_000));
    assert!(
        book.room_of("ayse").is_some(),
        "the socket alone is gone: audio flows"
    );
    // Media then loses it: twenty seconds from that moment.
    book.seat_state(at(T0 + 100_000), &call("desk"), 1, SeatLink::Lost);
    book.tick(at(T0 + 100_000 + GRACE_LOST_MS - 1));
    assert!(book.room_of("ayse").is_some());
    book.tick(at(T0 + 100_000 + GRACE_LOST_MS));
    assert!(book.room_of("ayse").is_none());
    // A seat whose media never drops goes at five minutes.
    book.socket_lost(at(T0 + 200_000), 20);
    book.tick(at(T0 + 200_000 + MEDIA_HOLD_MS - 1));
    assert!(book.room_of("can").is_some());
    let out = book.tick(at(T0 + 200_000 + MEDIA_HOLD_MS));
    assert_eq!(book.room_of("can"), None);
    assert_eq!(out.ended.len(), 1, "the last seat ends the meeting");
}

#[test]
fn a_closing_page_holds_its_seat_five_seconds() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    book.seat_state(at(T0), &call("desk"), 1, SeatLink::Lost);
    book.leave(at(T0), 10, "desk", true).unwrap();
    book.tick(at(T0 + GRACE_UNLOAD_MS - 1));
    assert!(book.room_of("ayse").is_some());
    book.tick(at(T0 + GRACE_UNLOAD_MS));
    assert!(book.room_of("ayse").is_none());
}

#[test]
fn a_page_whose_seat_went_for_loss_hears_lost_once_then_joins() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    book.seat_state(at(T0), &call("desk"), 1, SeatLink::Lost);
    book.socket_lost(at(T0), 10);
    book.tick(at(T0 + GRACE_LOST_MS));
    let back = at(T0 + GRACE_LOST_MS + 1);
    assert_eq!(
        book.returning_lost(back, "loft", "ayse", "conn-ayse"),
        None,
        "only in its loca"
    );
    assert_eq!(
        book.returning_lost(back, "desk", "ayse", "conn-ayse"),
        Some(())
    );
    assert_eq!(
        book.returning_lost(back, "desk", "ayse", "conn-ayse"),
        None,
        "once"
    );
    assert_eq!(
        book.returning_lost(back, "desk", "ayse", "another-page"),
        None,
        "only that page"
    );
    // A memo older than its time says nothing.
    book.seat_state(at(T0), &call("desk"), 2, SeatLink::Lost);
    book.socket_lost(at(T0), 20);
    book.tick(at(T0 + GRACE_LOST_MS));
    assert_eq!(
        book.returning_lost(
            at(T0 + GRACE_LOST_MS + LOST_MEMO_MS),
            "desk",
            "can",
            "conn-can"
        ),
        None
    );
}

#[test]
fn leaving_tells_the_page_and_the_last_to_leave_ends_it_once_with_its_peak_and_last_presence() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0 + 1_000), "desk", "can", 20);
    seated(&mut book, at(T0 + 2_000), "desk", "deniz", 30);
    let out = book.leave(at(T0 + 60_000), 20, "desk", false).unwrap();
    assert_eq!(left_to(&out, 20), Some(("left", None)));
    assert_eq!(
        media(&out),
        vec![ToMedia::Drop {
            call: call("desk"),
            seat: 2
        }]
    );
    book.leave(at(T0 + 70_000), 30, "desk", false).unwrap();
    let out = book.leave(at(T0 + 125_000), 10, "desk", false).unwrap();
    assert_eq!(media(&out), vec![ToMedia::Close { call: call("desk") }]);
    assert_eq!(
        out.ended,
        vec![Ended {
            room: "desk".into(),
            started_at: T0,
            ended_at: T0 + 125_000,
            peak: 3,
            transcribed: false,
        }]
    );
    assert!(book.summaries().is_empty());
    assert_eq!(
        book.leave(at(T0 + 126_000), 10, "desk", false).err(),
        Some(Refusal::NotSeated)
    );
}

#[test]
fn own_mute_reaches_media_and_unmuting_clears_who_muted() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    let out = book.mute(10, "desk", true).unwrap();
    assert_eq!(
        media(&out),
        vec![ToMedia::Muted {
            call: call("desk"),
            seat: 1,
            muted: true
        }]
    );
    assert!(
        book.mute(10, "desk", true).unwrap().effects.is_empty(),
        "a repeat changes nothing"
    );
    let out = book.mute_person("desk", "can", "ayse").unwrap();
    assert_eq!(
        media(&out),
        vec![ToMedia::Muted {
            call: call("desk"),
            seat: 2,
            muted: true
        }]
    );
    assert!(frames_to(&out, 20, &[])
        .iter()
        .any(|f| matches!(f, AudioServerFrame::MeetingMutedBy { by, .. } if by == "ayse")));
    let can = roster(&out).unwrap().1[1].clone();
    assert_eq!((can.3, can.4.as_deref()), (true, Some("ayse")));
    assert!(
        book.mute_person("desk", "can", "deniz")
            .unwrap()
            .effects
            .iter()
            .all(|e| !matches!(e, super::super::types::Effect::Media(_))),
        "already muted: left as is"
    );
    let out = book.mute(20, "desk", false).unwrap();
    assert_eq!(
        media(&out),
        vec![ToMedia::Muted {
            call: call("desk"),
            seat: 2,
            muted: false
        }]
    );
    assert_eq!(roster(&out).unwrap().1[1].4, None);
    assert_eq!(book.mute(99, "desk", true).err(), Some(Refusal::NotSeated));
}

#[test]
fn mute_many_mutes_each_unmuted_seat_with_one_roster() {
    let mut book = Book::default();
    for (i, who) in ["ayse", "can", "deniz", "ece"].iter().enumerate() {
        seated(&mut book, at(T0), "desk", who, 10 + i as u64);
    }
    book.mute(12, "desk", true).unwrap();
    let out = book.mute_many(
        "desk",
        &["can".into(), "deniz".into(), "ece".into(), "nobody".into()],
        "ayse",
    );
    let muted: Vec<u8> = media(&out)
        .into_iter()
        .filter_map(|m| match m {
            ToMedia::Muted {
                seat, muted: true, ..
            } => Some(seat),
            _ => None,
        })
        .collect();
    assert_eq!(muted, vec![2, 4], "deniz was muted already");
    let rosters = out
        .effects
        .iter()
        .filter(|e| matches!(e, super::super::types::Effect::Roster { .. }))
        .count();
    assert_eq!(rosters, 1);
}

#[test]
fn a_hand_keeps_its_first_moment_and_anyone_may_have_it_lowered() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    book.hand(at(T0 + 5), 10, "desk", true).unwrap();
    let out = book.hand(at(T0 + 9), 10, "desk", true).unwrap();
    assert!(out.effects.is_empty(), "raised already");
    book.hand(at(T0 + 7), 20, "desk", true).unwrap();
    let out = book.hand_lower("desk", "ayse").unwrap();
    let people = roster(&out).unwrap().1;
    assert_eq!((people[0].5, people[1].5), (None, Some(T0 + 7)));
    assert!(book.hand_lower("desk", "ayse").unwrap().effects.is_empty());
    assert!(book.hand_lower("desk", "nobody").is_none());
}

#[test]
fn an_eviction_lasts_until_the_meeting_ends() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    let out = book.evict(at(T0), "desk", "can", "ayse").unwrap();
    assert_eq!(left_to(&out, 20), Some(("evicted", Some("ayse".into()))));
    assert_eq!(
        media(&out),
        vec![ToMedia::Drop {
            call: call("desk"),
            seat: 2
        }]
    );
    assert_eq!(
        book.join(at(T0 + 1), &request("desk", "can", "c-2", 21))
            .err(),
        Some(Refusal::Forbidden)
    );
    assert!(
        book.evict(at(T0), "desk", "can", "ayse").is_none(),
        "not seated any more"
    );
    book.leave(at(T0 + 2), 10, "desk", false).unwrap();
    assert!(
        book.join(at(T0 + 3), &request("desk", "can", "c-3", 22))
            .is_ok(),
        "a new meeting"
    );
}

#[test]
fn ending_tells_everyone_who_ended_it_and_a_second_end_finds_nothing() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    book.socket_lost(at(T0), 20);
    let out = book.end(at(T0 + 40_000), "desk", Some("ayse")).unwrap();
    assert_eq!(left_to(&out, 10), Some(("ended", Some("ayse".into()))));
    assert_eq!(media(&out), vec![ToMedia::Close { call: call("desk") }]);
    assert_eq!(out.ended.len(), 1);
    assert!(book.end(at(T0 + 40_001), "desk", Some("can")).is_none());
}

#[test]
fn a_seat_judged_ineligible_goes_but_is_not_kept_out_and_only_for_the_page_judged() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    seated(&mut book, at(T0), "desk", "can", 20);
    assert!(book
        .drop_ineligible(at(T0), "desk", "can", "another-page")
        .is_none());
    let out = book
        .drop_ineligible(at(T0), "desk", "can", "conn-can")
        .unwrap();
    assert_eq!(left_to(&out, 20), Some(("eligibility_changed", None)));
    assert!(book
        .join(at(T0 + 1), &request("desk", "can", "c-2", 21))
        .is_ok());
}

#[test]
fn every_roster_has_a_higher_rev_than_the_last_across_meetings() {
    let mut book = Book::default();
    let mut last = 0;
    for (room, who, socket) in [
        ("desk", "a", 1),
        ("loft", "b", 2),
        ("desk", "c", 3),
        ("loft", "d", 4),
    ] {
        let out = book
            .join(at(T0), &request(room, who, "c-1", socket))
            .unwrap();
        let (rev, _) = roster(&out).unwrap();
        assert!(rev > last);
        last = rev;
    }
}

#[test]
fn a_join_refuses_a_bad_room_or_conn() {
    let mut book = Book::default();
    for (room, conn) in [
        ("", "c"),
        ("desk", ""),
        ("desk", "has space"),
        ("desk", &"x".repeat(65)),
    ] {
        assert_eq!(
            book.join(at(T0), &request(room, "ayse", conn, 1)).err(),
            Some(Refusal::Forbidden),
            "{room:?} {conn:?}"
        );
    }
    let long = "r".repeat(129);
    assert_eq!(
        book.join(at(T0), &request(&long, "ayse", "c", 1)).err(),
        Some(Refusal::Forbidden)
    );
}

#[test]
fn connecting_shows_until_media_says_connected() {
    let mut book = Book::default();
    let out = book
        .join(at(T0), &request("desk", "ayse", "c", 10))
        .unwrap();
    assert_eq!(roster(&out).unwrap().1[0].2, MeetingSeatState::Connecting);
    connect(&mut book, at(T0), "desk", 1);
    let out = book.mute(10, "desk", true).unwrap();
    assert_eq!(roster(&out).unwrap().1[0].2, MeetingSeatState::Connected);
}

/// Review 2, S1 (contract item 11): a duplicated tab sends the same `conn`
/// from another socket. The seat moves to it and the first socket is told
/// `replaced`, so neither page keeps talking to a seat it no longer holds.
#[test]
fn the_same_page_from_another_socket_takes_the_seat_and_the_first_hears_replaced() {
    let mut book = Book::default();
    seated(&mut book, at(T0), "desk", "ayse", 10);
    let out = book
        .join(at(T0 + 1_000), &request("desk", "ayse", "conn-ayse", 11))
        .unwrap();
    assert_eq!(left_to(&out, 10), Some(("replaced", None)));
    assert_eq!(left_to(&out, 11), None);
    assert_eq!(book.socket_room(11), Some("desk"));
    assert_eq!(book.socket_room(10), None);
    let again = book
        .join(at(T0 + 2_000), &request("desk", "ayse", "conn-ayse", 11))
        .unwrap();
    assert_eq!(
        left_to(&again, 11),
        None,
        "the same socket again is no replacement"
    );
}
