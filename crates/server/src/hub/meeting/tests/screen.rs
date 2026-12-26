//! The shared screen in the book: one sharer at a time, everything that ends it, and what media is told,
//! also after either side restarts.
use std::collections::{BTreeSet, HashMap};

use protocol::audio::AudioServerFrame;
use protocol::media::{CallSeats, SeatLink, SeatSummary, ToMedia};

use super::super::book::Book;
use super::super::types::{Adopted, Claim, Effect, JoinRequest, Outcome, Refusal};
use super::{at, call, frames_to, media, offer_sdp, request, T0};

const VIDEO: &str = "m=video 9 UDP/TLS/RTP/SAVPF 96\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";

/// A page that takes a shared screen.
pub(super) fn page<'a>(principal: &'a str, conn: &'a str, socket: u64) -> JoinRequest<'a> {
    JoinRequest {
        screen: true,
        ..request("desk", principal, conn, socket)
    }
}

/// A meeting of `people` (sockets 1, 2, ...), all connected with video lines.
pub(super) fn meeting(people: &[&str]) -> Book {
    let mut book = Book::default();
    book.screens = true;
    for (socket, person) in (1u64..).zip(people) {
        let joined = book.join(at(T0), &page(person, person, socket));
        assert!(joined.is_ok(), "{person} joins");
        connect(&mut book, socket as u8);
    }
    book
}

fn connect(book: &mut Book, seat: u8) {
    let sdp = offer_sdp() + VIDEO;
    let out = book.offer(at(T0), &call("desk"), seat, 1, sdp);
    assert!(media(&out).is_empty(), "the offer with video was refused");
    book.seat_state(at(T0), &call("desk"), seat, SeatLink::Connected);
}

/// Whose screen the outcome's last roster names; the outer `None`: no roster.
fn shown(out: &Outcome) -> Option<Option<String>> {
    out.effects.iter().rev().find_map(|effect| match effect {
        Effect::Roster {
            frame: AudioServerFrame::MeetingRoster { screen, .. },
            ..
        } => Some(screen.clone()),
        _ => None,
    })
}

/// The seats media was told to carry the screen of, in order.
fn named(out: &Outcome) -> Vec<Option<u8>> {
    media(out)
        .into_iter()
        .filter_map(|message| match message {
            ToMedia::Screen { seat, .. } => Some(seat),
            _ => None,
        })
        .collect()
}

fn held(seats: &[(u8, bool)]) -> Vec<CallSeats> {
    vec![CallSeats {
        call: call("desk"),
        seats: seats
            .iter()
            .map(|(seat, connected)| SeatSummary {
                seat: *seat,
                connected: *connected,
                muted: false,
            })
            .collect(),
    }]
}

#[test]
fn the_first_of_two_who_press_at_once_shares_and_the_other_is_refused() {
    let mut book = meeting(&["ada", "deniz"]);
    let out = book.share(1, "desk", true).expect("ada shares");
    assert_eq!(named(&out), [Some(1)]);
    assert_eq!(shown(&out), Some(Some("ada".into())));
    assert_eq!(book.share(2, "desk", true).err(), Some(Refusal::Sharing));
    // Pressed twice, or a stop by someone who does not share: nothing changes.
    for (socket, on) in [(1, true), (2, false)] {
        let out = book.share(socket, "desk", on).expect("no refusal");
        assert!(out.effects.is_empty(), "socket {socket}, on {on}");
    }
    let out = book.share(1, "desk", false).expect("ada stops");
    assert_eq!((named(&out), shown(&out)), (vec![None], Some(None)));
    assert!(book.share(2, "desk", true).is_ok());
}

#[test]
fn only_a_seated_page_that_takes_screens_shares_and_only_where_media_carries_one() {
    let mut book = meeting(&["ada"]);
    assert_eq!(book.share(9, "desk", true).err(), Some(Refusal::NotSeated));
    assert_eq!(book.share(1, "hall", true).err(), Some(Refusal::NotSeated));
    let old = request("desk", "kerem", "old-page", 2);
    let out = book.join(at(T0), &old).expect("an old page joins");
    let asked = media(&out);
    assert!(
        matches!(asked[..], [ToMedia::Admit { screen: false, .. }]),
        "{asked:?}"
    );
    assert_eq!(
        book.share(2, "desk", true).err(),
        Some(Refusal::Unavailable)
    );
    // An offer with video lines this page never asked for does not reach it.
    let out = book.offer(at(T0), &call("desk"), 2, 1, offer_sdp() + VIDEO);
    assert!(frames_to(&out, 2, &[]).is_empty());
    book.screens = false;
    assert_eq!(
        book.share(1, "desk", true).err(),
        Some(Refusal::Unavailable)
    );
}

#[test]
fn a_page_that_takes_screens_gets_no_video_lines_from_an_older_media() {
    let mut book = Book::default();
    let out = book.join(at(T0), &page("ada", "ada", 1)).expect("in");
    assert!(media(&out).iter().all(|m| !matches!(
        m,
        ToMedia::Admit { screen: true, .. } | ToMedia::Screen { .. }
    )));
}

#[test]
fn an_answer_has_the_offers_lines_exactly() {
    let mut book = meeting(&["ada"]);
    let out = book.resync(at(T0 + 10_000), 1, "desk").expect("asked");
    assert!(matches!(
        media(&out)[..],
        [ToMedia::Admit { screen: true, .. }]
    ));
    book.offer(at(T0), &call("desk"), 1, 2, offer_sdp() + VIDEO);
    let answer = |book: &mut Book, sdp: String| book.answer(at(T0), 1, "desk", 2, sdp);
    let refused = answer(&mut book, offer_sdp()).err();
    assert_eq!(refused, Some(Refusal::BadAnswer), "without the video lines");
    let one = offer_sdp() + "m=video 9 UDP/TLS/RTP/SAVPF 96\r\n";
    assert_eq!(answer(&mut book, one).err(), Some(Refusal::BadAnswer));
    assert!(answer(&mut book, offer_sdp() + VIDEO).is_ok());
}

#[test]
fn the_screen_ends_with_its_sharers_seat_however_it_goes() {
    type Go = fn(&mut Book) -> Option<Outcome>;
    let ways: [(&str, Go); 4] = [
        ("leaves", |b| b.leave(at(T0), 1, "desk", false).ok()),
        ("is evicted", |b| b.evict(at(T0), "desk", "ada", "deniz")),
        ("may stay no longer", |b| {
            b.drop_ineligible(at(T0), "desk", "ada", "ada")
        }),
        ("is lost past the hold", |b| {
            b.seat_state(at(T0), &call("desk"), 1, SeatLink::Lost);
            b.socket_lost(at(T0), 1);
            Some(b.tick(at(T0 + 120_000)))
        }),
    ];
    for (way, go) in ways {
        let mut book = meeting(&["ada", "deniz"]);
        assert!(book.share(1, "desk", true).is_ok());
        let out = go(&mut book).expect(way);
        assert_eq!(named(&out), [None], "{way}");
        assert_eq!(shown(&out), Some(None), "{way}");
        // The seat's next person is not the sharer.
        assert!(book
            .join(at(T0 + 130_000), &page("kerem", "kerem", 3))
            .is_ok());
        assert!(book.share(2, "desk", true).is_ok(), "{way}: still taken");
    }
}

#[test]
fn a_dropped_page_keeps_its_screen_and_another_page_of_the_person_does_not() {
    let mut book = meeting(&["ada", "deniz"]);
    assert!(book.share(1, "desk", true).is_ok());
    let out = book.socket_lost(at(T0), 1);
    assert_eq!(
        (named(&out), shown(&out)),
        (vec![], Some(Some("ada".into())))
    );
    let same = book.join(at(T0 + 1_000), &page("ada", "ada", 5));
    let same = same.expect("the page is back");
    assert_eq!(shown(&same), Some(Some("ada".into())));
    // Another page that only asks changes nothing.
    let asks = book.join(at(T0 + 2_000), &page("ada", "another-page", 6));
    assert_eq!(asks.err(), Some(Refusal::Elsewhere));
    assert_eq!(
        book.share(2, "desk", true).err(),
        Some(Refusal::Sharing),
        "a refused page ended the screen"
    );
    let other = JoinRequest {
        replace: true,
        ..page("ada", "another-page", 6)
    };
    let out = book.join(at(T0 + 2_000), &other).expect("replaced");
    assert_eq!((named(&out), shown(&out)), (vec![None], Some(None)));
}

#[test]
fn a_sharer_whose_connection_is_made_again_is_named_again() {
    let mut book = meeting(&["ada", "deniz"]);
    assert!(book.share(1, "desk", true).is_ok());
    let out = book.seat_state(at(T0 + 10_000), &call("desk"), 1, SeatLink::Lost);
    let told = media(&out);
    let admit = told.iter().position(|m| {
        matches!(
            m,
            ToMedia::Admit {
                seat: 1,
                screen: true,
                ..
            }
        )
    });
    let screen = told
        .iter()
        .position(|m| matches!(m, ToMedia::Screen { seat: Some(1), .. }));
    assert!(admit.is_some() && admit < screen, "{told:?}");
    assert_eq!(shown(&out), Some(Some("ada".into())));
}

#[test]
fn someone_who_may_stops_a_screen_and_its_sharer_is_told_who() {
    let mut book = meeting(&["ada", "deniz"]);
    assert!(book.share(1, "desk", true).is_ok());
    let out = book.stop_screen("desk", "deniz", "boss").expect("seated");
    assert!(out.effects.is_empty(), "deniz does not share");
    let out = book.stop_screen("desk", "ada", "boss").expect("seated");
    assert_eq!((named(&out), shown(&out)), (vec![None], Some(None)));
    let told = frames_to(&out, 1, &[]);
    assert!(
        matches!(&told[..], [AudioServerFrame::MeetingScreenStopped { room, by }] if room == "desk" && by == "boss")
    );
    assert!(book.stop_screen("desk", "nobody", "boss").is_none());
    assert!(book.share(1, "desk", true).is_ok(), "they may share again");
}

/// The frames a join answers its own socket with, by what they say of the screen.
fn told_on_return(book: &mut Book, conn: &str, socket: u64) -> Vec<String> {
    let request = JoinRequest {
        replace: true,
        ..page("ada", conn, socket)
    };
    let out = book.join(at(T0 + 1_000), &request).expect("back");
    let told = frames_to(&out, socket, &[]).into_iter();
    told.filter_map(|frame| match frame {
        AudioServerFrame::MeetingScreenStopped { by, .. } => Some(format!("stopped by {by}")),
        AudioServerFrame::MeetingScreenPaused { paused, .. } => Some(format!("paused {paused}")),
        AudioServerFrame::MeetingJoined { .. } => Some("joined".into()),
        _ => None,
    })
    .collect()
}

#[test]
fn a_screen_stopped_while_its_page_was_away_stays_stopped_when_it_is_back() {
    let mut book = meeting(&["ada", "deniz"]);
    assert!(book.share(1, "desk", true).is_ok());
    book.socket_lost(at(T0), 1);
    let out = book.stop_screen("desk", "ada", "boss").expect("seated");
    assert_eq!((named(&out), shown(&out)), (vec![None], Some(None)));
    // Before the page is told its seat, on which it would ask for its share again; and on every
    // return, as a word sent to a dying socket is heard by nobody.
    for socket in [5, 6] {
        let told = told_on_return(&mut book, "ada", socket);
        assert_eq!(told, ["stopped by boss", "joined"]);
    }
    // Shared again, by a press: the stop is over.
    assert!(book.share(6, "desk", true).is_ok());
    assert_eq!(told_on_return(&mut book, "ada", 7), ["joined"]);
    // Another page of theirs never shared.
    book.stop_screen("desk", "ada", "boss").expect("seated");
    assert_eq!(told_on_return(&mut book, "another-page", 8), ["joined"]);
}

#[test]
fn a_viewer_alone_hears_that_their_picture_stands_still_also_when_back() {
    let mut book = meeting(&["ada", "deniz"]);
    assert!(book.share(2, "desk", true).is_ok());
    let paused = |book: &mut Book, paused| {
        let out = book.screen_paused(&call("desk"), 1, paused);
        assert!(out.effects.len() <= 1, "told to more than its viewer");
        matches!(
            frames_to(&out, 1, &[])[..],
            [AudioServerFrame::MeetingScreenPaused { paused: told, .. }] if told == paused
        )
    };
    assert!(paused(&mut book, true) && paused(&mut book, false));
    book.socket_lost(at(T0), 1);
    assert!(!paused(&mut book, true), "nobody is there to hear it");
    let told = told_on_return(&mut book, "ada", 5);
    assert_eq!(told, ["joined", "paused true"]);
    // A new connection starts afresh, and a seat or call nobody holds is nobody's.
    book.offer(at(T0), &call("desk"), 1, 2, offer_sdp() + VIDEO);
    assert_eq!(told_on_return(&mut book, "ada", 6), ["joined"]);
    for (of, seat) in [("desk", 9), ("loft", 1)] {
        let out = book.screen_paused(&call(of), seat, true);
        assert!(out.effects.is_empty());
    }
}

#[test]
fn a_media_restart_names_the_sharer_again_and_an_older_media_ends_the_share() {
    let mut book = meeting(&["ada", "deniz"]);
    assert!(book.share(1, "desk", true).is_ok());
    let out = book.reconcile(at(T0), Vec::new(), &HashMap::new());
    assert_eq!(named(&out).last(), Some(&Some(1)));
    assert_eq!(shown(&out), Some(Some("ada".into())));
    book.screens = false;
    let out = book.reconcile(at(T0), Vec::new(), &HashMap::new());
    assert_eq!((named(&out), shown(&out)), (vec![], Some(None)));
}

#[test]
fn a_restarted_server_ends_a_share_it_does_not_know() {
    let mut book = Book::default();
    book.screens = true;
    let adopted = Adopted {
        room: "desk".into(),
        started_at: T0,
        started_by_rank: 0,
        evicted: BTreeSet::new(),
        evictions_unread: false,
        transcribed: false,
    };
    let adopt = HashMap::from([(call("desk"), adopted)]);
    let out = book.reconcile(at(T0), held(&[(1, true), (2, true)]), &adopt);
    assert_eq!(named(&out), [None]);
}

/// Media says how the pictures stand as soon as a new server is there; the pages come back later.
#[test]
fn a_page_back_after_a_server_restart_hears_how_its_picture_stands() {
    let mut book = Book::default();
    book.screens = true;
    let adopted = Adopted {
        room: "desk".into(),
        started_at: T0,
        started_by_rank: 0,
        evicted: BTreeSet::new(),
        evictions_unread: false,
        transcribed: false,
    };
    let adopt = HashMap::from([(call("desk"), adopted)]);
    book.reconcile(at(T0), held(&[(1, true), (2, true)]), &adopt);
    for (seat, who, paused) in [(1, "ada", true), (2, "deniz", false)] {
        let out = book.screen_paused(&call("desk"), seat, paused);
        assert!(out.effects.is_empty(), "nobody is back to hear it");
        let socket = 10 + u64::from(seat);
        let request = JoinRequest {
            claim: Some(Claim {
                seat,
                key: book.key.seat_key(&call("desk"), seat, who, who),
                muted: false,
                hand: false,
            }),
            ..page(who, who, socket)
        };
        let out = book.join(at(T0 + 1_000), &request).expect("back");
        let told = frames_to(&out, socket, &[]);
        let heard = told.iter().any(|frame| {
            matches!(
                frame,
                AudioServerFrame::MeetingScreenPaused { paused: told, .. } if *told == paused
            )
        });
        assert!(heard, "{who} was not told that it stands {paused}");
    }
}
