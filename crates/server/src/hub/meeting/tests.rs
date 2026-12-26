//! Shared fixtures for the meeting book's tests: a clock, joins, and readers for the frames and media messages the book answers with.
use std::collections::BTreeSet;

use protocol::audio::{AudioServerFrame, MeetingSeatState};
use protocol::media::{CallId, ToMedia};

use super::book::Book;
use super::types::{Effect, JoinRequest, Now, Outcome, SocketId};

mod agents;
mod book;
mod calls;
mod fault_table;
mod faults;
mod hub;
mod mark;
mod media;
mod random;
mod screen;
mod stage;
mod stage_hub;
mod transcript;
mod voice;

/// A clock shaped like a real one (milliseconds since the epoch).
pub(super) const T0: u64 = 1_800_000_000_000;

/// The moment `wall`, with the monotonic clock moving with it.
pub(super) fn at(wall: u64) -> Now {
    Now {
        mono: wall - T0 + 1_000_000,
        wall,
    }
}

pub(super) fn call(room: &str) -> CallId {
    CallId(format!("call-{room}"))
}

pub(super) fn request<'a>(
    room: &'a str,
    principal: &'a str,
    conn: &'a str,
    socket: SocketId,
) -> JoinRequest<'a> {
    JoinRequest {
        room,
        principal,
        name: principal,
        conn,
        socket,
        replace: false,
        rank: 0,
        call: call(room),
        claim: None,
        screen: false,
    }
}

/// Join and expect it to hold, answering the admit with an offer and the
/// seat as connected, as a media process would.
pub(super) fn seated(
    book: &mut Book,
    now: Now,
    room: &str,
    principal: &str,
    socket: SocketId,
) -> u8 {
    let out = book
        .join(
            now,
            &request(room, principal, &format!("conn-{principal}"), socket),
        )
        .unwrap_or_else(|refused| panic!("{principal} joins {room}: {refused:?}"));
    let seat = admitted(&out).expect("an admit").1;
    connect(book, now, room, seat);
    seat
}

/// Media's offer and `connected` for a seat.
pub(super) fn connect(book: &mut Book, now: Now, room: &str, seat: u8) {
    book.offer(now, &call(room), seat, 1, offer_sdp());
    book.seat_state(now, &call(room), seat, protocol::media::SeatLink::Connected);
}

/// An offer of one send line and eleven receive slots.
pub(super) fn offer_sdp() -> String {
    let mut sdp = String::from("v=0\r\no=- 1 1 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n");
    for _ in 0..12 {
        sdp.push_str("m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n");
    }
    sdp
}

/// Every frame the outcome sends to `socket`, in order (rosters included).
pub(super) fn frames_to(
    out: &Outcome,
    socket: SocketId,
    audience: &[SocketId],
) -> Vec<AudioServerFrame> {
    out.effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { to, frame } if *to == socket => Some(frame.clone()),
            Effect::Roster { frame, .. } if audience.contains(&socket) => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

/// Every message to media, in order.
pub(super) fn media(out: &Outcome) -> Vec<ToMedia> {
    out.effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Media(message) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// The first `admit` of the outcome: (call, seat, muted).
pub(super) fn admitted(out: &Outcome) -> Option<(CallId, u8, bool)> {
    media(out).into_iter().find_map(|message| match message {
        ToMedia::Admit {
            call, seat, muted, ..
        } => Some((call, seat, muted)),
        _ => None,
    })
}

/// A roster as the tests compare it: (principal, seat, state, muted, muted_by, hand_at).
pub(super) type Person = (
    String,
    u8,
    MeetingSeatState,
    bool,
    Option<String>,
    Option<u64>,
);

/// The last roster of the outcome: its rev and people.
pub(super) fn roster(out: &Outcome) -> Option<(u64, Vec<Person>)> {
    out.effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Roster {
                frame: AudioServerFrame::MeetingRoster { rev, people, .. },
                ..
            } => Some((
                *rev,
                people
                    .iter()
                    .map(|p| {
                        (
                            p.principal_id.clone(),
                            p.seat,
                            p.state,
                            p.muted,
                            p.muted_by.clone(),
                            p.hand_at,
                        )
                    })
                    .collect(),
            )),
            _ => None,
        })
        .next_back()
}

/// The `meeting_left` the outcome sends to `socket`: (reason, by).
pub(super) fn left_to(out: &Outcome, socket: SocketId) -> Option<(&'static str, Option<String>)> {
    out.effects.iter().find_map(|effect| match effect {
        Effect::Send {
            to,
            frame: AudioServerFrame::MeetingLeft { reason, by, .. },
        } if *to == socket => Some((*reason, by.clone())),
        _ => None,
    })
}

/// The rooms the outcome reports as changed.
pub(super) fn changed(out: &Outcome) -> BTreeSet<String> {
    out.changed.clone()
}

/// A log that keeps what is written to it at INFO and above, for a test to
/// read; pass its `Dispatch` to the code whose lines it should hold.
#[derive(Clone, Default)]
pub(super) struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    pub(super) fn dispatch(&self) -> tracing::Dispatch {
        let sink = self.clone();
        tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .with_writer(move || sink.clone())
                .finish(),
        )
    }
    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}
