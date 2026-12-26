//! Who may use media: only seats room-server admitted connect, only one room-server controls it, through a
//! handshake of a version both speak, and calls do not outlive room-server's absence past the orphan time.
use std::time::{Duration, Instant};

use protocol::media::{CallId, FromMedia, SeatSummary, ToMedia, MEDIA_PROTO};

use super::harness::{deadline, Media, Peer, Room};

const ORPHAN: Duration = Duration::from_secs(300);

#[test]
fn a_peer_with_credentials_no_seat_was_given_cannot_connect() {
    let mut room = Room::open(2, 12, ORPHAN);
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 3,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(5));
    let (_, offer) = room.control.offer_in(&room.call, 3, by, &mut room.frames);
    let ufrag = offer
        .lines()
        .find_map(|l| l.strip_prefix("a=ice-ufrag:"))
        .expect("an ICE ufrag")
        .to_string();
    let (intruder, _) = Peer::answer(4, &offer.replace(&ufrag, "intruder"));
    room.peers.push(intruder);
    room.silent.push(4);
    let start = Instant::now();
    room.run_until(
        "the intruder's checks discarded while seats 1 and 2 talk",
        Duration::from_secs(5),
        |r| r.peer(1).heard_from_after(r.peer(2), start) >= 25 && r.media.status().discarded >= 3,
    );
    assert!(
        !room.peer(4).connected,
        "a peer with no admitted ufrag connected"
    );
    assert_eq!(room.media.status().seats_connected, 2);
}

#[test]
fn an_unknown_control_version_is_refused_after_media_names_its_own() {
    let media = Media::start(ORPHAN);
    let mut control = media.connect(0);
    let by = deadline(Duration::from_secs(5));
    assert!(matches!(
        control.next(by),
        Some(FromMedia::Hello {
            proto: MEDIA_PROTO,
            ..
        })
    ));
    assert_eq!(control.next(by), None, "the connection stays open");
    assert!(!media.status().controller);
    let mut newer = media.connect(MEDIA_PROTO + 1);
    assert!(
        matches!(
            newer.next(by),
            Some(FromMedia::Hello {
                proto: MEDIA_PROTO,
                ..
            })
        ),
        "a newer room-server speaks ours"
    );
    assert!(media.status().controller);
}

#[test]
fn only_one_room_server_controls_media_and_a_bad_frame_ends_its_connection() {
    let media = Media::start(ORPHAN);
    let (mut first, _) = media.control();
    let mut second = media.connect(MEDIA_PROTO);
    let by = deadline(Duration::from_secs(5));
    assert_eq!(second.next(by), None, "a second room-server was let in");
    let mut silent = super::harness::Control::raw(&media);
    silent.send(&ToMedia::Open {
        call: CallId("c".into()),
        cap: 3,
    });
    assert_eq!(
        silent.next(by),
        None,
        "a connection that skipped hello stayed open"
    );
    first.write_raw(&frame(r#"{"t":"open","call":"c","cap":3,"loca":"a-room"}"#));
    assert_eq!(first.next(by), None, "a frame naming a loca was taken");
    let (_, hello) = media.control();
    assert!(
        matches!(hello, FromMedia::Hello { ref calls, .. } if calls.is_empty()),
        "{hello:?}"
    );
}

fn frame(json: &str) -> Vec<u8> {
    let mut frame = (json.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(json.as_bytes());
    frame
}

#[test]
fn calls_close_once_room_server_is_gone_for_the_orphan_time() {
    let orphan = Duration::from_millis(300);
    let mut room = Room::open(2, 12, orphan);
    room.control.close();
    let gone = Instant::now();
    let mut closed_at = None;
    room.run_until("every call closed", Duration::from_secs(5), |r| {
        let status = r.media.status();
        if status.calls == 0 && closed_at.is_none() {
            closed_at = Some(Instant::now());
        }
        closed_at.is_some()
    });
    let waited = closed_at.expect("closed").duration_since(gone);
    assert!(
        waited >= orphan,
        "calls closed {waited:?} after room-server left, before the orphan time"
    );
    assert_eq!(room.media.status().seats, 0);
}

#[test]
fn room_server_back_within_the_orphan_time_keeps_every_call() {
    let orphan = Duration::from_millis(300);
    let mut room = Room::open(2, 12, orphan);
    room.control.close();
    let gone = Instant::now();
    let (back, hello) = room.media.control_when_free();
    room.control = back;
    let FromMedia::Hello { calls, .. } = hello else {
        panic!("{hello:?}")
    };
    assert_eq!(calls.len(), 1);
    let seats = [
        SeatSummary {
            seat: 1,
            connected: true,
            muted: false,
        },
        SeatSummary {
            seat: 2,
            connected: true,
            muted: false,
        },
    ];
    assert_eq!(calls[0].seats, seats);
    let later = gone + orphan * 3;
    room.run_until(
        "seat 1 hears seat 2 well past the orphan time",
        Duration::from_secs(5),
        |r| r.peer(1).heard_from_after(r.peer(2), later) >= 10,
    );
    assert_eq!(room.media.status().calls, 1);
}

#[test]
fn an_answer_to_an_older_offer_changes_nothing() {
    let mut room = Room::open(1, 3, ORPHAN);
    let by = deadline(Duration::from_secs(5));
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 2,
        muted: false,
        screen: false,
    });
    let (old_n, old_offer) = room
        .control
        .offer_in(&room.call.clone(), 2, by, &mut room.frames);
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 2,
        muted: false,
        screen: false,
    });
    let (n, offer) = room
        .control
        .offer_in(&room.call.clone(), 2, by, &mut room.frames);
    assert!(n > old_n);
    let (stale, stale_answer) = Peer::answer(2, &old_offer);
    let (fresh, fresh_answer) = Peer::answer(2, &offer);
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 2,
        n: old_n,
        sdp: stale_answer.clone(),
    });
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 2,
        n,
        sdp: fresh_answer,
    });
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 2,
        n,
        sdp: stale_answer,
    });
    room.peers.push(fresh);
    let start = Instant::now();
    room.run_until("the fresh peer talks", Duration::from_secs(10), |r| {
        r.all_hear_all(start, 25)
    });
    let mut stale = stale;
    stale.pump();
    assert!(!stale.connected, "the peer of the older offer connected");
}

#[test]
fn a_dropped_seats_browser_with_its_old_credentials_reaches_nothing() {
    let mut room = Room::open(3, 3, ORPHAN);
    let dropped = room.send(ToMedia::Drop {
        call: room.call.clone(),
        seat: 1,
    });
    let before = room.media.status().discarded;
    let after = dropped + Duration::from_millis(100);
    room.run_until(
        "seats 2 and 3 talk on while seat 1 keeps trying",
        Duration::from_secs(10),
        |r| {
            r.peer(2).heard_from_after(r.peer(3), after) >= 100
                && r.media.status().discarded >= before + 50
        },
    );
    for other in [2, 3] {
        assert_eq!(room.peer(other).heard_from_after(room.peer(1), after), 0);
        assert_eq!(room.peer(1).heard_from_after(room.peer(other), after), 0);
    }
    assert_eq!(
        room.media.status().routes,
        2,
        "the dropped seat's address is still learned"
    );
}

#[test]
fn status_holds_counts_only() {
    let room = Room::open(2, 3, ORPHAN);
    let json = serde_json::to_string(&room.media.status()).expect("status JSON");
    for secret in [
        room.call.0.clone(),
        "127.0.0.1".into(),
        room.media.port.to_string(),
    ] {
        assert!(!json.contains(&secret), "status shows {secret}: {json}");
    }
}

#[test]
fn an_answer_from_an_earlier_call_of_the_same_id_does_not_match_its_offer() {
    let mut room = Room::open(1, 3, ORPHAN);
    let by = deadline(Duration::from_secs(5));
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 2,
        muted: false,
        screen: false,
    });
    let (old_n, old_offer) = room
        .control
        .offer_in(&room.call.clone(), 2, by, &mut room.frames);
    room.control.send(&ToMedia::Close {
        call: room.call.clone(),
    });
    room.control.send(&ToMedia::Open {
        call: room.call.clone(),
        cap: 3,
    });
    room.peers.clear();
    room.control.send(&ToMedia::Admit {
        call: room.call.clone(),
        seat: 2,
        muted: false,
        screen: false,
    });
    let (n, _) = room
        .control
        .offer_in(&room.call.clone(), 2, by, &mut room.frames);
    assert_ne!(
        n, old_n,
        "the reopened call numbered its offer as the earlier one did"
    );
    let (_late, late_answer) = Peer::answer(2, &old_offer);
    room.control.send(&ToMedia::Answer {
        call: room.call.clone(),
        seat: 2,
        n: old_n,
        sdp: late_answer,
    });
    assert_eq!(room.media.status().seats_connected, 0);
}

#[test]
fn calls_are_capped_and_a_call_id_must_be_short_printable_ascii() {
    use protocol::media::{CallId, FromMedia, SeatLink, MAX_CALLS};
    let media = Media::start(ORPHAN);
    let (mut control, _) = media.control();
    for i in 0..5_000 {
        control.send(&ToMedia::Open {
            call: CallId(format!("c{i}")),
            cap: 12,
        });
    }
    for bad in ["", "a b", "x\nforged log line", &"y".repeat(65)] {
        control.send(&ToMedia::Open {
            call: CallId(bad.into()),
            cap: 3,
        });
    }
    let past = CallId(format!("c{MAX_CALLS}"));
    control.send(&ToMedia::Admit {
        call: past.clone(),
        seat: 1,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(10));
    let refused = FromMedia::SeatState {
        call: past,
        seat: 1,
        state: SeatLink::Lost,
    };
    loop {
        match control.next(by) {
            Some(frame) if frame == refused => break,
            Some(_) => {}
            None => panic!("media closed the control connection"),
        }
    }
    assert_eq!(media.status().calls, MAX_CALLS);
    control.send(&ToMedia::Admit {
        call: CallId("c0".into()),
        seat: 1,
        muted: false,
        screen: false,
    });
    control.offer_in(&CallId("c0".into()), 1, by, &mut Vec::new());
}

#[test]
fn a_seat_that_never_connects_is_lost_and_reported() {
    use protocol::media::{CallId, FromMedia, SeatLink};
    let within = Duration::from_millis(400);
    let media = Media::start_with(ORPHAN, within);
    let (mut control, _) = media.control();
    let call = CallId("c".into());
    control.send(&ToMedia::Open {
        call: call.clone(),
        cap: 3,
    });
    control.send(&ToMedia::Admit {
        call: call.clone(),
        seat: 2,
        muted: false,
        screen: false,
    });
    let admitted = Instant::now();
    let by = deadline(Duration::from_secs(5));
    control.offer_in(&call, 2, by, &mut Vec::new());
    let lost = FromMedia::SeatState {
        call,
        seat: 2,
        state: SeatLink::Lost,
    };
    while control.next(by) != Some(lost.clone()) {}
    assert!(
        admitted.elapsed() >= within,
        "lost after {:?}",
        admitted.elapsed()
    );
    assert_eq!(media.status().seats, 0);
}

#[test]
fn a_room_server_that_stops_reading_is_cut_off_both_ways() {
    use protocol::media::{encode_frame, CallId, MEDIA_PROTO};
    use std::io::Write;
    let media = Media::start(ORPHAN);
    let mut stalled =
        std::os::unix::net::UnixStream::connect(media.control_path()).expect("connect");
    stalled
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let call = CallId("c".into());
    let mut write = |msg: &ToMedia| stalled.write_all(&encode_frame(msg).expect("encode"));
    write(&ToMedia::Hello {
        proto: MEDIA_PROTO,
        server_boot: 1,
    })
    .expect("hello");
    write(&ToMedia::Open {
        call: call.clone(),
        cap: 12,
    })
    .expect("open");
    let by = deadline(Duration::from_secs(240));
    while !media.status().controller {
        assert!(Instant::now() < by, "media never took the room-server");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut admits = 0u32;
    while media.status().controller {
        for seat in 1..=12 {
            write(&ToMedia::Admit {
                call: call.clone(),
                seat,
                muted: false,
                screen: false,
            })
            .expect("admit");
        }
        admits += 12;
        assert!(
            Instant::now() < by,
            "media still held a room-server that read nothing after {admits} admits"
        );
    }
    let cut = deadline(Duration::from_secs(5));
    let refused = loop {
        if let Err(e) = write(&ToMedia::Close { call: call.clone() }) {
            break e;
        }
        assert!(
            Instant::now() < cut,
            "media still reads a room-server it cut off"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(
        matches!(
            refused.kind(),
            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
        ),
        "{refused:?}"
    );
}

#[test]
fn control_garbage_closes_that_connection_only() {
    use std::io::Write;
    let media = Media::start(ORPHAN);
    let mut rng = fastrand::Rng::with_seed(3);
    for round in 0..20 {
        let mut stream =
            std::os::unix::net::UnixStream::connect(media.control_path()).expect("connect");
        let len = rng.usize(1..2000);
        let bytes: Vec<u8> = (0..len).map(|_| rng.u8(..)).collect();
        stream.write_all(&bytes).expect("write");
        stream
            .shutdown(std::net::Shutdown::Write)
            .expect("shutdown");
        let mut rest = Vec::new();
        match std::io::Read::read_to_end(&mut stream, &mut rest) {
            Ok(_) => assert!(rest.is_empty(), "round {round}: media answered garbage"),
            Err(e) => assert_eq!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset,
                "round {round}"
            ),
        }
    }
    let (mut control, _) = media.control();
    let truncated = protocol::media::encode_frame(&ToMedia::Open {
        call: protocol::media::CallId("c".into()),
        cap: 3,
    })
    .expect("encode");
    control.write_raw(&truncated[..truncated.len() / 2]);
    control.close();
    let by = deadline(Duration::from_secs(5));
    let (mut again, _) = media.control_when_free();
    assert!(Instant::now() < by);
    assert_eq!(media.status().calls, 0, "half a frame was acted on");
    again.send(&ToMedia::Open {
        call: protocol::media::CallId("c".into()),
        cap: 3,
    });
    again.send(&ToMedia::Admit {
        call: protocol::media::CallId("c".into()),
        seat: 1,
        muted: false,
        screen: false,
    });
    again.offer_in(&protocol::media::CallId("c".into()), 1, by, &mut Vec::new());
}

#[test]
fn a_frame_at_the_size_limit_is_taken_and_one_byte_more_ends_the_connection() {
    use protocol::media::{CallId, MAX_CONTROL_FRAME_BYTES};
    let media = Media::start(ORPHAN);
    let (mut control, _) = media.control();
    let call = CallId("c".into());
    let empty = protocol::media::encode_frame(&ToMedia::Answer {
        call: call.clone(),
        seat: 1,
        n: 1,
        sdp: String::new(),
    })
    .expect("encode");
    let sdp = "s".repeat(MAX_CONTROL_FRAME_BYTES - (empty.len() - 4));
    let at_limit = ToMedia::Answer {
        call: call.clone(),
        seat: 1,
        n: 1,
        sdp,
    };
    assert_eq!(
        protocol::media::encode_frame(&at_limit)
            .expect("encode")
            .len()
            - 4,
        MAX_CONTROL_FRAME_BYTES
    );
    control.send(&at_limit);
    for (unknown, seat) in [("nope", 1), ("c", 9)] {
        let other = CallId(unknown.into());
        control.send(&ToMedia::Muted {
            call: other.clone(),
            seat,
            muted: true,
        });
        control.send(&ToMedia::Drop {
            call: other.clone(),
            seat,
        });
        control.send(&ToMedia::Close { call: other });
    }
    control.send(&ToMedia::Open {
        call: call.clone(),
        cap: 3,
    });
    control.send(&ToMedia::Admit {
        call: call.clone(),
        seat: 1,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(5));
    control.offer_in(&call, 1, by, &mut Vec::new());
    let mut header = ((MAX_CONTROL_FRAME_BYTES + 1) as u32)
        .to_be_bytes()
        .to_vec();
    header.extend_from_slice(b"{}");
    control.write_raw(&header);
    while control.next(by).is_some() {}
}

#[test]
fn an_admit_storm_on_one_seat_does_not_hold_up_the_call() {
    let mut room = Room::open(3, 4, ORPHAN);
    let start = Instant::now();
    room.run_until("the call talks", Duration::from_secs(5), |r| {
        r.all_hear_all(start, 10)
    });
    let storm = Instant::now();
    for _ in 0..300 {
        room.control.send(&ToMedia::Admit {
            call: room.call.clone(),
            seat: 4,
            muted: false,
            screen: false,
        });
    }
    let offers = |r: &Room| {
        r.frames
            .iter()
            .filter(|f| matches!(f, protocol::media::FromMedia::Offer { seat: 4, .. }))
            .count()
    };
    room.run_until("300 offers for seat 4", Duration::from_secs(60), |r| {
        offers(r) == 300
    });
    let calm = Instant::now();
    room.run_until("the call talks on", Duration::from_secs(5), |r| {
        r.all_hear_all(calm, 10)
    });
    let numbers: Vec<u32> = room
        .frames
        .iter()
        .filter_map(|f| match f {
            protocol::media::FromMedia::Offer { seat: 4, n, .. } => Some(*n),
            _ => None,
        })
        .collect();
    assert!(
        numbers.windows(2).all(|w| w[1] > w[0]),
        "offer numbers went back"
    );
    let heard: Vec<Instant> = room
        .peer(2)
        .heard
        .iter()
        .filter(|h| h.from == 3 && h.at >= storm)
        .map(|h| h.at)
        .collect();
    let gap = heard
        .windows(2)
        .map(|w| w[1] - w[0])
        .max()
        .expect("heard during the storm");
    eprintln!(
        "300 admits took {:?}; seat 2's longest gap hearing seat 3 was {gap:?}",
        calm - storm
    );
    // Each admit builds an Rtc on the one thread, and tokio lets the sound in after 128 of
    // them: under half the storm, whatever the machine. Held up, the gap is the whole storm.
    assert!(
        gap < (calm - storm) * 3 / 4,
        "the storm held the call up for {gap:?}"
    );
    let status = room.media.status();
    assert_eq!(
        (status.seats, status.seats_connected, status.panics),
        (4, 3, 0)
    );
}

#[test]
fn a_call_left_empty_is_closed_and_counted() {
    use protocol::media::CallId;
    let empty = Duration::from_millis(400);
    let media = Media::start_timed(ORPHAN, crate::CONNECT_WITHIN, empty);
    let (mut control, _) = media.control();
    let (never, left) = (CallId("never".into()), CallId("left".into()));
    control.send(&ToMedia::Open {
        call: never.clone(),
        cap: 3,
    });
    let opened = Instant::now();
    control.send(&ToMedia::Open {
        call: left.clone(),
        cap: 3,
    });
    control.send(&ToMedia::Admit {
        call: left.clone(),
        seat: 1,
        muted: false,
        screen: false,
    });
    let by = deadline(Duration::from_secs(5));
    control.offer_in(&left, 1, by, &mut Vec::new());
    let wait = |calls: usize, closed: u64| {
        let by = deadline(Duration::from_secs(5));
        while (media.status().calls, media.status().empty_calls_closed) != (calls, closed) {
            assert!(Instant::now() < by, "{:?}", media.status());
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(1, 1);
    assert!(
        opened.elapsed() >= empty,
        "the unused call was closed after {:?}",
        opened.elapsed()
    );
    control.send(&ToMedia::Drop {
        call: left.clone(),
        seat: 1,
    });
    let dropped = Instant::now();
    wait(0, 2);
    assert!(
        dropped.elapsed() >= empty,
        "the emptied call was closed after {:?}",
        dropped.elapsed()
    );
}
