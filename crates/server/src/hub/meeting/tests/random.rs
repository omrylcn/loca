//! The meeting book against an independent model under random sequences: joins, returns, other pages and replacements, leaves, closing pages, lost sockets, media connecting and losing seats, mutes, evictions, ends, restarts with seats held and taken back, and time passing past every hold.
//!
//! The model is built only from the rules as the contract states them and
//! from what the book answers (refusals, `meeting_left`, rosters, ended
//! meetings); never from the book's own state. After every step each
//! meeting's roster must equal the model's, seat numbers and states
//! included. What media holds is followed from the book's own messages to
//! it alone: it never holds a seat the book does not, and no meeting is
//! left with no seat and nothing held. Seeded and reproducible: a failure
//! names its seed and last steps (`LOCA_MEETING_SEED=<n>` runs one seed).
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use protocol::audio::{AudioServerFrame, MeetingSeatState};
use protocol::media::{CallId, CallSeats, SeatLink, SeatSummary, ToMedia};

use super::super::book::{
    Book, CAP, GRACE_LOST_MS, GRACE_RESTART_MS, GRACE_UNLOAD_MS, JOINS_PER_MINUTE, JOIN_WINDOW_MS,
    LOST_MEMO_MS, MEDIA_HOLD_MS,
};
use super::super::types::{Adopted, Claim, Effect, Now, Outcome, Refusal};
use super::{call, offer_sdp, request, T0};

const ROOMS: [&str; 2] = ["desk", "loft"];
const PEOPLE: usize = 16;
const STEPS: usize = 4_000;
const SEEDS: [u64; 5] = [1, 2, 3, 0x00C0_FFEE, 20_261_220];

/// splitmix64: small, and the same sequence on every platform and version.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MLink {
    Up,
    Down(u64),
}

#[derive(Clone, Debug)]
struct MSeat {
    principal: String,
    conn: String,
    socket: Option<u64>,
    /// While away: since when, and the grace once media is gone too.
    away: Option<(u64, u64)>,
    link: MLink,
    muted: bool,
    /// The server's own admits since the link was last up, and the last.
    failures: u8,
    readmitted: Option<u64>,
    /// Someone stopped its screen, and it has not shared since.
    stopped: bool,
}

/// A seat media held through a restart, for the person and page it was.
#[derive(Clone, Debug)]
struct MGhost {
    principal: String,
    conn: String,
    connected: bool,
    muted: bool,
    until: u64,
}

#[derive(Default, Debug)]
struct MMeeting {
    seats: BTreeMap<u8, MSeat>,
    ghosts: BTreeMap<u8, MGhost>,
    evicted: BTreeSet<String>,
    peak: usize,
}

impl MMeeting {
    fn held(&self) -> usize {
        self.seats.len() + self.ghosts.len()
    }

    fn free_seat(&self) -> u8 {
        (1..=CAP)
            .find(|n| !self.seats.contains_key(n) && !self.ghosts.contains_key(n))
            .expect("a free seat")
    }
}

/// How a join the model expects to hold is made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    /// A new seat, or the same one again for a person seated there.
    Plain,
    /// A held seat taken back with its key: its own number, a return (no
    /// loca seat asked, not counted in the join rate).
    TakeBack(u8),
}

/// What media holds, per call: each seat's connection and mute.
type Held = BTreeMap<CallId, BTreeMap<u8, (bool, bool)>>;

/// What the book should be, by the contract's rules.
#[derive(Default)]
struct Model {
    meetings: BTreeMap<String, MMeeting>,
    joins: HashMap<String, VecDeque<u64>>,
    lost: HashMap<(String, String, String), u64>,
}

impl Model {
    fn find(&self, principal: &str) -> Option<(String, u8)> {
        self.meetings.iter().find_map(|(room, meeting)| {
            meeting
                .seats
                .iter()
                .find(|(_, seat)| seat.principal == principal)
                .map(|(number, _)| (room.clone(), *number))
        })
    }

    fn by_socket(&self, socket: u64) -> Option<(String, u8)> {
        self.meetings.iter().find_map(|(room, meeting)| {
            meeting
                .seats
                .iter()
                .find(|(_, seat)| seat.socket == Some(socket))
                .map(|(number, _)| (room.clone(), *number))
        })
    }

    /// A seat goes; the meeting ends with its last. Returns whether it ended.
    fn remove(&mut self, room: &str, number: u8, lost: Option<u64>) -> bool {
        let meeting = self.meetings.get_mut(room).expect("meeting");
        let seat = meeting.seats.remove(&number).expect("seat");
        if let Some(until) = lost {
            self.lost
                .insert((room.to_string(), seat.principal, seat.conn), until);
        }
        if meeting.held() == 0 {
            self.meetings.remove(room);
            return true;
        }
        false
    }

    fn expired(seat: &MSeat, mono: u64) -> bool {
        let Some((since, grace)) = seat.away else {
            return false;
        };
        match seat.link {
            MLink::Up => mono >= since + MEDIA_HOLD_MS,
            MLink::Down(down) => mono >= since.max(down) + grace,
        }
    }
}

struct World {
    rng: Rng,
    book: Book,
    model: Model,
    mono: u64,
    next_socket: u64,
    next_page: u64,
    /// Each person's current page (conn) and its socket.
    pages: Vec<(String, Option<u64>)>,
    log: VecDeque<String>,
    ends: usize,
    media: Held,
    /// Whose screen media forwards in each call.
    shown: HashMap<CallId, u8>,
    /// How many times a share was taken, and how many times it was refused.
    shares: (usize, usize),
    /// How many screens someone stopped while their page was away, and how many returns were told of a stop.
    stops: (usize, usize),
    restarts: usize,
    taken_back: usize,
}

fn person(index: usize) -> String {
    format!("p{index}")
}

impl World {
    fn new(seed: u64) -> Self {
        let mut world = Self {
            rng: Rng(seed),
            book: Book::default(),
            model: Model::default(),
            mono: 1_000_000,
            next_socket: 1,
            next_page: 0,
            pages: Vec::new(),
            log: VecDeque::new(),
            ends: 0,
            media: Held::new(),
            shown: HashMap::new(),
            shares: (0, 0),
            stops: (0, 0),
            restarts: 0,
            taken_back: 0,
        };
        world.book.screens = true;
        for _ in 0..PEOPLE {
            let page = world.page();
            world.pages.push((page, None));
        }
        world
    }

    fn now(&self) -> Now {
        Now {
            mono: self.mono,
            wall: T0 + self.mono,
        }
    }

    fn page(&mut self) -> String {
        self.next_page += 1;
        format!("page-{}", self.next_page)
    }

    fn note(&mut self, step: String) {
        if self.log.len() == 40 {
            self.log.pop_front();
        }
        self.log.push_back(step);
    }

    /// Count the meetings the book ended, and follow what it told media.
    fn took(&mut self, out: &Outcome) {
        self.ends += out.ended.len();
        for effect in &out.effects {
            let Effect::Media(message) = effect else {
                continue;
            };
            match message {
                ToMedia::Open { call, .. } => {
                    self.media.entry(call.clone()).or_default();
                }
                ToMedia::Admit {
                    call, seat, muted, ..
                } => {
                    let held = self
                        .media
                        .get_mut(call)
                        .expect("admitted into an open call");
                    held.insert(*seat, (false, *muted));
                    self.unshown(call, *seat);
                }
                ToMedia::Muted { call, seat, muted } => {
                    if let Some(held) = self.media.get_mut(call).and_then(|c| c.get_mut(seat)) {
                        held.1 = *muted;
                    }
                }
                ToMedia::Drop { call, seat } => {
                    if let Some(held) = self.media.get_mut(call) {
                        held.remove(seat);
                    }
                    self.unshown(call, *seat);
                }
                ToMedia::Screen { call, seat } => {
                    self.shown.remove(call);
                    if let Some(seat) = seat {
                        self.shown.insert(call.clone(), *seat);
                    }
                }
                ToMedia::Close { call } => {
                    self.media.remove(call);
                    self.shown.remove(call);
                }
                _ => {}
            }
        }
    }

    /// The name goes with its seat in media.
    fn unshown(&mut self, call: &CallId, seat: u8) {
        if self.shown.get(call) == Some(&seat) {
            self.shown.remove(call);
        }
    }

    fn step(&mut self) {
        let who = self.rng.below(PEOPLE as u64) as usize;
        let room = ROOMS[self.rng.below(ROOMS.len() as u64) as usize];
        match self.rng.below(100) {
            0..=29 => self.join(who, room),
            30..=37 => self.leave(who, false),
            38..=42 => self.leave(who, true),
            43..=52 => self.lose_socket(who),
            53..=57 => self.new_page(who),
            58..=67 => self.media(who),
            68..=72 => self.mute(who),
            73..=75 => self.evict(who),
            76 => self.end(room),
            77 => self.restart(),
            78..=81 => self.media_on_held(room),
            82..=90 => self.share(who),
            91..=92 => self.stop_screen(room),
            _ => self.pass_time(),
        }
    }

    fn join(&mut self, who: usize, room: &str) {
        let principal = person(who);
        let (conn, old_socket) = self.pages[who].clone();
        let replace = self.rng.chance(50);
        let socket = match old_socket {
            Some(socket) if self.rng.chance(70) => socket,
            _ => {
                self.next_socket += 1;
                self.next_socket
            }
        };
        self.note(format!(
            "join {principal} {room} {conn} socket {socket} replace {replace}"
        ));
        let claim = self.claim_for(&principal, room);
        if let Some(claim) = &claim {
            self.note(format!("  claiming held seat {}", claim.seat));
        }
        let now = self.now();
        let expected = self.predict_join(&principal, room, &conn, replace, claim.as_ref());
        let listed = self.book.room_of(&principal) == Some(room);
        if !listed
            && self
                .book
                .returning_lost(now, room, &principal, &conn)
                .is_some()
        {
            assert_eq!(expected, Err(Some("lost")), "{principal} hears lost");
            self.model
                .lost
                .remove(&(room.to_string(), principal.clone(), conn));
            return;
        }
        self.note(format!("  expected {expected:?}"));
        let mut join = request(room, &principal, &conn, socket);
        join.replace = replace;
        join.screen = true;
        join.call = call(room);
        join.claim = claim.clone();
        let answer = self.book.join(now, &join);
        match (&expected, &answer) {
            (Ok(way), Ok(out)) => {
                self.took(out);
                self.pages[who].1 = Some(socket);
                match *way {
                    Way::TakeBack(seat) => {
                        let claim = claim.as_ref().expect("a claim");
                        self.apply_take_back(&principal, room, &conn, socket, seat, claim, out);
                    }
                    Way::Plain => self.apply_join(&principal, room, &conn, socket, out),
                }
            }
            (Err(None), Err(_)) | (Err(Some(_)), Err(_)) => {
                let code = answer.as_ref().err().map(|r| r.code());
                assert_eq!(expected.err().flatten(), code, "{principal} joining {room}");
                if let Some(claim) = &claim {
                    // A refused claim leaves the held seat where it was.
                    let ghost_there = self
                        .model
                        .meetings
                        .get(room)
                        .is_some_and(|m| m.ghosts.contains_key(&claim.seat));
                    let book_has = self
                        .book
                        .meetings
                        .get(room)
                        .is_some_and(|m| m.ghosts.contains_key(&claim.seat));
                    assert_eq!(ghost_there, book_has, "held seat {} kept", claim.seat);
                }
            }
            _ => panic!(
                "{principal} joining {room}: expected {expected:?}, the book answered {:?}",
                answer.as_ref().err()
            ),
        }
    }

    /// The person's counted joins in the last minute.
    fn recent(&self, principal: &str) -> usize {
        self.model.joins.get(principal).map_or(0, |times| {
            times
                .iter()
                .filter(|at| self.mono.saturating_sub(**at) < JOIN_WINDOW_MS)
                .count()
        })
    }

    /// A held seat's key, as only the page it was given to could keep it:
    /// mostly the person's own (proven only from that same page), sometimes
    /// another's.
    fn claim_for(&mut self, principal: &str, room: &str) -> Option<Claim> {
        let meeting = self.model.meetings.get(room)?;
        if meeting.ghosts.is_empty() || meeting.seats.values().any(|s| s.principal == principal) {
            return None;
        }
        let own = meeting
            .ghosts
            .iter()
            .find(|(_, ghost)| ghost.principal == principal)
            .map(|(seat, _)| *seat);
        let any: Vec<u8> = meeting.ghosts.keys().copied().collect();
        let seat = match own {
            Some(seat) if self.rng.chance(80) => seat,
            _ if self.rng.chance(30) => any[self.rng.below(any.len() as u64) as usize],
            _ => return None,
        };
        let ghost = &meeting.ghosts[&seat];
        let key = self
            .book
            .key
            .seat_key(&call(room), seat, &ghost.principal, &ghost.conn);
        Some(Claim {
            seat,
            key,
            muted: self.rng.chance(30),
            hand: self.rng.chance(30),
        })
    }

    /// How the join holds, else the refusal's code (`lost`: told so).
    fn predict_join(
        &self,
        principal: &str,
        room: &str,
        conn: &str,
        replace: bool,
        claim: Option<&Claim>,
    ) -> Result<Way, Option<&'static str>> {
        if let Some((there, number)) = self.model.find(principal) {
            if there == room {
                let seat = &self.model.meetings[room].seats[&number];
                if seat.conn != conn && seat.socket.is_some() && !replace {
                    return Err(Some(Refusal::Elsewhere.code()));
                }
                // Another page, or a connection made anew, counts in the rate.
                if (seat.conn != conn || seat.link != MLink::Up)
                    && self.recent(principal) >= JOINS_PER_MINUTE
                {
                    return Err(Some(Refusal::Rate.code()));
                }
                return Ok(Way::Plain);
            }
        }
        if let Some(until) =
            self.model
                .lost
                .get(&(room.to_string(), principal.to_string(), conn.to_string()))
        {
            if self.mono < *until {
                return Err(Some("lost"));
            }
        }
        let busy = self.model.find(principal).is_some_and(|(there, number)| {
            self.model.meetings[&there].seats[&number].socket.is_some()
        });
        let proven = claim.and_then(|claim| {
            let ghost = self.model.meetings.get(room)?.ghosts.get(&claim.seat)?;
            (ghost.principal == principal && ghost.conn == conn).then_some(claim.seat)
        });
        if let Some(seat) = proven {
            if self.model.meetings[room].evicted.contains(principal) {
                return Err(Some(Refusal::Forbidden.code()));
            }
            if busy {
                return Err(Some(Refusal::Busy.code()));
            }
            return Ok(Way::TakeBack(seat));
        }
        if busy {
            return Err(Some(Refusal::Busy.code()));
        }
        if let Some(meeting) = self.model.meetings.get(room) {
            if meeting.evicted.contains(principal) {
                return Err(Some(Refusal::Forbidden.code()));
            }
            if meeting.held() >= usize::from(CAP) {
                return Err(Some(Refusal::Full.code()));
            }
        }
        let recent = self.model.joins.get(principal).map_or(0, |times| {
            times
                .iter()
                .filter(|at| self.mono.saturating_sub(**at) < JOIN_WINDOW_MS)
                .count()
        });
        if recent >= JOINS_PER_MINUTE {
            return Err(Some(Refusal::Rate.code()));
        }
        Ok(Way::Plain)
    }

    /// A held seat taken back, the mute kept: still connected, no new
    /// connection; its sound gone, media admits the same seat again. A seat
    /// the person still held away elsewhere goes, as for a new seat.
    #[allow(clippy::too_many_arguments)]
    fn apply_take_back(
        &mut self,
        principal: &str,
        room: &str,
        conn: &str,
        socket: u64,
        seat: u8,
        claim: &Claim,
        out: &Outcome,
    ) {
        let mono = self.mono;
        self.taken_back += 1;
        if let Some((there, number)) = self.model.find(principal) {
            let ended = self.model.remove(&there, number, Some(mono + LOST_MEMO_MS));
            assert_eq!(
                out.ended.iter().any(|e| e.room == there),
                ended,
                "{there} ends with its last seat"
            );
        }
        let meeting = self.model.meetings.get_mut(room).unwrap();
        let ghost = meeting.ghosts.remove(&seat).expect("held");
        meeting.seats.insert(
            seat,
            MSeat {
                principal: principal.to_string(),
                conn: conn.to_string(),
                socket: Some(socket),
                away: None,
                link: if ghost.connected {
                    MLink::Up
                } else {
                    MLink::Down(mono)
                },
                muted: claim.muted || ghost.muted,
                failures: 0,
                readmitted: None,
                stopped: false,
            },
        );
        meeting.peak = meeting.peak.max(meeting.seats.len());
        let joined = out.effects.iter().any(|e| {
            matches!(e, Effect::Send { to, frame: AudioServerFrame::MeetingJoined { seat: s, .. } } if *to == socket && *s == seat)
        });
        assert!(joined, "{principal} is told seat {seat} again");
        let admitted = out
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Media(ToMedia::Admit { seat: s, .. }) if *s == seat));
        assert_eq!(
            admitted, !ghost.connected,
            "admitted again only when its sound was gone"
        );
    }

    fn apply_join(&mut self, principal: &str, room: &str, conn: &str, socket: u64, out: &Outcome) {
        let mono = self.mono;
        let stopped = self.model.find(principal).is_some_and(|(there, number)| {
            let seat = &self.model.meetings[&there].seats[&number];
            there == room && seat.conn == conn && seat.stopped
        });
        assert_eq!(told_stopped(out, socket), stopped, "{principal} returns");
        self.stops.1 += usize::from(stopped);
        if let Some((there, number)) = self.model.find(principal) {
            if there == room {
                let seat = self
                    .model
                    .meetings
                    .get_mut(room)
                    .unwrap()
                    .seats
                    .get_mut(&number)
                    .unwrap();
                if seat.conn != conn || seat.link != MLink::Up {
                    let times = self.model.joins.entry(principal.to_string()).or_default();
                    times.retain(|at| mono.saturating_sub(*at) < JOIN_WINDOW_MS);
                    times.push_back(mono);
                }
                let seat = self
                    .model
                    .meetings
                    .get_mut(room)
                    .unwrap()
                    .seats
                    .get_mut(&number)
                    .unwrap();
                if let Some(old) = seat.socket {
                    if seat.conn != conn || old != socket {
                        assert_eq!(left_to(out, old), Some("replaced"));
                    }
                }
                if seat.conn != conn {
                    seat.conn = conn.to_string();
                    seat.failures = 0;
                    seat.muted = false;
                    seat.stopped = false;
                    seat.link = MLink::Down(mono);
                }
                seat.socket = Some(socket);
                seat.away = None;
                if seat.link != MLink::Up {
                    seat.link = MLink::Down(mono);
                }
                return;
            }
            let ended = self.model.remove(&there, number, Some(mono + LOST_MEMO_MS));
            assert_eq!(
                out.ended.iter().any(|e| e.room == there),
                ended,
                "{there} ends with its last seat"
            );
        }
        let meeting = self.model.meetings.entry(room.to_string()).or_default();
        let number = meeting.free_seat();
        meeting.seats.insert(
            number,
            MSeat {
                principal: principal.to_string(),
                conn: conn.to_string(),
                socket: Some(socket),
                away: None,
                link: MLink::Down(mono),
                muted: false,
                failures: 0,
                readmitted: None,
                stopped: false,
            },
        );
        meeting.peak = meeting.peak.max(meeting.seats.len());
        let times = self.model.joins.entry(principal.to_string()).or_default();
        times.retain(|at| mono.saturating_sub(*at) < JOIN_WINDOW_MS);
        times.push_back(mono);
        self.model
            .lost
            .remove(&(room.to_string(), principal.to_string(), conn.to_string()));
        let joined = out.effects.iter().any(|e| {
            matches!(e, Effect::Send { to, frame: AudioServerFrame::MeetingJoined { seat, .. } } if *to == socket && *seat == number)
        });
        assert!(
            joined,
            "{principal} is told seat {number}, the model holding {:?} and {:?} there; told {:?}",
            meeting.seats.keys().collect::<Vec<_>>(),
            meeting.ghosts.keys().collect::<Vec<_>>(),
            out.effects
                .iter()
                .filter_map(|e| match e {
                    Effect::Send {
                        to,
                        frame: AudioServerFrame::MeetingJoined { seat, .. },
                    } => Some((*to, *seat)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
    }

    fn leave(&mut self, who: usize, unload: bool) {
        let Some(socket) = self.pages[who].1 else {
            return;
        };
        self.note(format!("leave {} unload {unload}", person(who)));
        let found = self.model.by_socket(socket);
        let room = found
            .as_ref()
            .map_or("desk".to_string(), |(room, _)| room.clone());
        let answer = self.book.leave(self.now(), socket, &room, unload);
        let Some((room, number)) = found else {
            assert_eq!(answer.err(), Some(Refusal::NotSeated));
            return;
        };
        let out = answer.expect("a seated socket leaves");
        self.took(&out);
        if unload {
            let seat = self
                .model
                .meetings
                .get_mut(&room)
                .unwrap()
                .seats
                .get_mut(&number)
                .unwrap();
            seat.socket = None;
            seat.away = Some((self.mono, GRACE_UNLOAD_MS));
        } else {
            assert_eq!(left_to(&out, socket), Some("left"));
            let ended = self.model.remove(&room, number, None);
            assert_eq!(!out.ended.is_empty(), ended);
            self.pages[who].1 = None;
        }
    }

    fn lose_socket(&mut self, who: usize) {
        let Some(socket) = self.pages[who].1.take() else {
            return;
        };
        self.note(format!("socket of {} lost", person(who)));
        let out = self.book.socket_lost(self.now(), socket);
        self.took(&out);
        if let Some((room, number)) = self.model.by_socket(socket) {
            let seat = self
                .model
                .meetings
                .get_mut(&room)
                .unwrap()
                .seats
                .get_mut(&number)
                .unwrap();
            seat.socket = None;
            seat.away = Some((self.mono, GRACE_LOST_MS));
        }
    }

    fn new_page(&mut self, who: usize) {
        if let Some(socket) = self.pages[who].1 {
            if self.rng.chance(50) {
                self.lose_socket(who);
                let _ = socket;
            }
        }
        let page = self.page();
        self.note(format!("{} loads a new page {page}", person(who)));
        self.pages[who].0 = page;
    }

    fn media(&mut self, who: usize) {
        let Some((room, number)) = self.model.find(&person(who)) else {
            return;
        };
        let now = self.now();
        let up = self.rng.chance(60);
        let holds = self
            .media
            .get(&call(&room))
            .is_some_and(|held| held.contains_key(&number));
        if !holds {
            return;
        }
        self.note(format!(
            "media says seat {number} of {room} is {}",
            if up { "connected" } else { "lost" }
        ));
        if up {
            self.media
                .get_mut(&call(&room))
                .unwrap()
                .get_mut(&number)
                .unwrap()
                .0 = true;
            self.book.offer(now, &call(&room), number, 1, offer_sdp());
            let out = self
                .book
                .seat_state(now, &call(&room), number, SeatLink::Connected);
            self.took(&out);
            self.model
                .meetings
                .get_mut(&room)
                .unwrap()
                .seats
                .get_mut(&number)
                .map(|seat| {
                    seat.link = MLink::Up;
                    seat.failures = 0;
                })
                .unwrap();
        } else {
            // Media lets go of a seat it reports lost.
            self.media.get_mut(&call(&room)).unwrap().remove(&number);
            self.unshown(&call(&room), number);
            let out = self
                .book
                .seat_state(now, &call(&room), number, SeatLink::Lost);
            self.took(&out);
            let seat = &self.model.meetings[&room].seats[&number];
            // A connection the server already admitted again three times,
            // its page here: the seat goes, the page told `lost` (no memo:
            // it was told).
            if seat.failures >= 3 && seat.socket.is_some() {
                let socket = seat.socket;
                let ended = self.model.remove(&room, number, None);
                assert_eq!(socket.and_then(|s| left_to(&out, s)), Some("lost"));
                assert_eq!(!out.ended.is_empty(), ended);
                return;
            }
            let mono = self.mono;
            let seat = self
                .model
                .meetings
                .get_mut(&room)
                .unwrap()
                .seats
                .get_mut(&number)
                .unwrap();
            seat.link = MLink::Down(mono);
            let due = seat
                .readmitted
                .is_none_or(|at| mono.saturating_sub(at) >= 3_000);
            if seat.socket.is_some() && due {
                seat.readmitted = Some(mono);
                seat.failures += 1;
            }
        }
    }

    fn mute(&mut self, who: usize) {
        let Some(socket) = self.pages[who].1 else {
            return;
        };
        let muted = self.rng.chance(50);
        self.note(format!("{} mute {muted}", person(who)));
        let found = self.model.by_socket(socket);
        let room = found
            .as_ref()
            .map_or("desk".to_string(), |(room, _)| room.clone());
        let answer = self.book.mute(socket, &room, muted);
        match found {
            Some((room, number)) => {
                answer.expect("a seated socket mutes");
                self.model
                    .meetings
                    .get_mut(&room)
                    .unwrap()
                    .seats
                    .get_mut(&number)
                    .unwrap()
                    .muted = muted;
            }
            None => assert_eq!(answer.err(), Some(Refusal::NotSeated)),
        }
    }

    /// Someone presses Share screen, or stops: the book's one sharer decides the answer.
    fn share(&mut self, who: usize) {
        let Some(socket) = self.pages[who].1 else {
            return;
        };
        let on = self.rng.chance(80);
        self.note(format!("{} share {on}", person(who)));
        let Some((room, number)) = self.model.by_socket(socket) else {
            let answer = self.book.share(socket, "desk", on);
            assert_eq!(answer.err(), Some(Refusal::NotSeated));
            return;
        };
        let me = person(who);
        let told = self.told_sharer(&room);
        let answer = self.book.share(socket, &room, on);
        if on && told.as_ref().is_some_and(|sharer| *sharer != me) {
            assert_eq!(answer.err(), Some(Refusal::Sharing));
            self.shares.1 += 1;
            return;
        }
        self.took(&answer.expect("the one screen is free"));
        let told = self.told_sharer(&room);
        if on {
            assert_eq!(told, Some(me), "seat {number} shares");
            let meeting = self.model.meetings.get_mut(&room).expect("a meeting");
            meeting.seats.get_mut(&number).expect("a seat").stopped = false;
            self.shares.0 += 1;
        } else {
            assert_ne!(told, Some(me), "seat {number} stopped");
        }
    }

    /// Someone who may stops the screen that is on, or presses for one who shares none.
    fn stop_screen(&mut self, room: &str) {
        let who = self.rng.below(PEOPLE as u64) as usize;
        let sharer = self.told_sharer(room);
        let target = sharer.clone().unwrap_or_else(|| person(who));
        self.note(format!("stop the screen of {target} in {room}"));
        let answer = self.book.stop_screen(room, &target, "operator");
        let found = self.model.find(&target).filter(|(there, _)| there == room);
        let (Some(out), Some((_, number))) = (&answer, &found) else {
            assert_eq!(answer.is_some(), found.is_some(), "{target} seated");
            return;
        };
        self.took(out);
        if sharer.is_none() {
            assert!(out.effects.is_empty(), "{target} shared nothing");
            return;
        }
        assert_eq!(self.told_sharer(room), None);
        let meeting = self.model.meetings.get_mut(room).expect("a meeting");
        let seat = meeting.seats.get_mut(number).expect("a seat");
        seat.stopped = true;
        match seat.socket {
            Some(socket) => assert!(told_stopped(out, socket)),
            None => self.stops.0 += 1,
        }
    }

    /// Whose screen the roster names.
    fn told_sharer(&mut self, room: &str) -> Option<String> {
        match self.book.roster_frame(room) {
            Some(AudioServerFrame::MeetingRoster { screen, .. }) => screen,
            _ => None,
        }
    }

    fn evict(&mut self, who: usize) {
        let Some((room, number)) = self.model.find(&person(who)) else {
            return;
        };
        self.note(format!("evict {} from {room}", person(who)));
        let socket = self.model.meetings[&room].seats[&number].socket;
        let out = self
            .book
            .evict(self.now(), &room, &person(who), "operator")
            .expect("seated");
        self.took(&out);
        if let Some(socket) = socket {
            assert_eq!(left_to(&out, socket), Some("evicted"));
        }
        let meeting = self.model.meetings.get_mut(&room).unwrap();
        meeting.evicted.insert(person(who));
        let ended = self.model.remove(&room, number, None);
        assert_eq!(!out.ended.is_empty(), ended);
    }

    fn end(&mut self, room: &str) {
        self.note(format!("end {room}"));
        let out = self.book.end(self.now(), room, Some("operator"));
        match self.model.meetings.remove(room) {
            Some(meeting) => {
                let out = out.expect("a running meeting ends");
                self.took(&out);
                assert_eq!(out.ended.len(), 1);
                assert_eq!(out.ended[0].peak, meeting.peak, "the peak of {room}");
                for seat in meeting.seats.values() {
                    if let Some(socket) = seat.socket {
                        assert_eq!(left_to(&out, socket), Some("ended"));
                    }
                }
            }
            None => assert!(out.is_none()),
        }
    }

    fn pass_time(&mut self) {
        let step = match self.rng.below(10) {
            0 => MEDIA_HOLD_MS,
            1 => GRACE_LOST_MS,
            2 => GRACE_UNLOAD_MS,
            3 => LOST_MEMO_MS,
            _ => self.rng.below(4_000),
        };
        self.mono += step;
        self.note(format!("time passes {step} ms"));
        let out = self.book.tick(self.now());
        self.took(&out);
        let mono = self.mono;
        self.model.lost.retain(|_, until| *until > mono);
        let expired: Vec<(String, u8)> = self
            .model
            .meetings
            .iter()
            .flat_map(|(room, meeting)| {
                meeting
                    .seats
                    .iter()
                    .filter(|(_, seat)| Model::expired(seat, mono))
                    .map(move |(number, _)| (room.clone(), *number))
            })
            .collect();
        for (room, number) in expired {
            if self.model.meetings.contains_key(&room) {
                self.model.remove(&room, number, Some(mono + LOST_MEMO_MS));
            }
        }
        for meeting in self.model.meetings.values_mut() {
            meeting.ghosts.retain(|_, ghost| ghost.until > mono);
        }
        self.model.meetings.retain(|_, meeting| meeting.held() > 0);
    }

    /// This server restarts; media keeps what it holds. Every page's socket
    /// is gone, and each call media holds is taken back as seats held for
    /// the people they were.
    fn restart(&mut self) {
        self.note("the server restarts".to_string());
        self.restarts += 1;
        let key = self.book.key.clone();
        self.book = Book::default();
        self.book.key = key;
        self.book.screens = true;
        let mono = self.mono;
        let mut adopt: HashMap<CallId, Adopted> = HashMap::new();
        let mut held = Vec::new();
        let mut meetings = BTreeMap::new();
        for (room, meeting) in std::mem::take(&mut self.model.meetings) {
            let call = call(&room);
            let in_media = self.media.get(&call).cloned().unwrap_or_default();
            let mut ghosts = BTreeMap::new();
            for (seat, (connected, muted)) in &in_media {
                let (principal, conn) = match (meeting.seats.get(seat), meeting.ghosts.get(seat)) {
                    (Some(s), _) => (s.principal.clone(), s.conn.clone()),
                    (None, Some(g)) => (g.principal.clone(), g.conn.clone()),
                    (None, None) => panic!("media holds seat {seat} of {room} the book never had"),
                };
                ghosts.insert(
                    *seat,
                    MGhost {
                        principal,
                        conn,
                        connected: *connected,
                        muted: *muted,
                        until: mono + GRACE_RESTART_MS,
                    },
                );
            }
            adopt.insert(
                call.clone(),
                Adopted {
                    room: room.clone(),
                    started_at: T0,
                    started_by_rank: 1,
                    evicted: meeting.evicted.clone(),
                    evictions_unread: false,
                    transcribed: false,
                },
            );
            held.push(CallSeats {
                call,
                seats: in_media
                    .iter()
                    .map(|(seat, (connected, muted))| SeatSummary {
                        seat: *seat,
                        connected: *connected,
                        muted: *muted,
                    })
                    .collect(),
            });
            if !ghosts.is_empty() {
                let peak = ghosts.len();
                meetings.insert(
                    room,
                    MMeeting {
                        seats: BTreeMap::new(),
                        ghosts,
                        evicted: meeting.evicted,
                        peak,
                    },
                );
            }
        }
        self.model.meetings = meetings;
        self.model.lost.clear();
        self.model.joins.clear();
        for page in &mut self.pages {
            page.1 = None;
        }
        let out = self.book.reconcile(self.now(), held, &adopt);
        self.took(&out);
    }

    /// Media reports on a seat it holds for nobody known: connected, or let go.
    fn media_on_held(&mut self, room: &str) {
        let Some(meeting) = self.model.meetings.get(room) else {
            return;
        };
        let seats: Vec<u8> = meeting.ghosts.keys().copied().collect();
        if seats.is_empty() {
            return;
        }
        let seat = seats[self.rng.below(seats.len() as u64) as usize];
        let up = self.rng.chance(50);
        self.note(format!(
            "media says held seat {seat} of {room} is {}",
            if up { "connected" } else { "lost" }
        ));
        let state = if up {
            SeatLink::Connected
        } else {
            SeatLink::Lost
        };
        let held = self
            .media
            .get_mut(&call(room))
            .expect("media holds the call");
        if up {
            held.get_mut(&seat).expect("media holds the seat").0 = true;
        } else {
            held.remove(&seat);
            self.unshown(&call(room), seat);
        }
        let out = self.book.seat_state(self.now(), &call(room), seat, state);
        self.took(&out);
        let meeting = self.model.meetings.get_mut(room).unwrap();
        if up {
            meeting.ghosts.get_mut(&seat).unwrap().connected = true;
        } else {
            meeting.ghosts.remove(&seat);
            if meeting.held() == 0 {
                self.model.meetings.remove(room);
                assert_eq!(out.ended.len(), 1, "{room} ends with the last seat held");
            }
        }
    }

    /// Every meeting's roster equals the model's: who, which seat, state,
    /// mute, and the seats held for nobody known; media shows the screen of the
    /// book's sharer, who is seated; media holds no seat the
    /// book does not; no meeting is left with no seat and nothing held.
    fn check(&mut self) {
        for (room, meeting) in &self.book.meetings {
            assert!(
                !meeting.seats.is_empty() || !meeting.ghosts.is_empty(),
                "{room} is listed with no seat and nothing held"
            );
            let held: Vec<u8> = meeting.ghosts.keys().copied().collect();
            let want: Vec<u8> = self
                .model
                .meetings
                .get(room)
                .map_or(Vec::new(), |m| m.ghosts.keys().copied().collect());
            assert_eq!(held, want, "the seats held for nobody in {room}");
        }
        for (room, meeting) in &self.book.meetings {
            let shown = self.shown.get(&meeting.call).copied();
            let in_media = |seat: &u8| {
                self.media
                    .get(&meeting.call)
                    .is_some_and(|seats| seats.contains_key(seat))
            };
            assert_eq!(
                shown.filter(in_media),
                meeting.sharer.filter(in_media),
                "whose screen media shows in {room}"
            );
            let seated = meeting
                .sharer
                .is_none_or(|n| meeting.seats.iter().any(|s| s.seat == n));
            assert!(seated, "the sharer of {room} is seated");
        }
        for (held_call, seats) in &self.media {
            let meeting = self.book.meetings.values().find(|m| &m.call == held_call);
            let Some(meeting) = meeting else {
                panic!("media holds {held_call:?}, which the book does not");
            };
            for seat in seats.keys() {
                assert!(
                    meeting.seats.iter().any(|s| s.seat == *seat)
                        || meeting.ghosts.contains_key(seat),
                    "media holds seat {seat} of {held_call:?}, which the book does not"
                );
            }
        }
        let rooms: BTreeSet<String> = self.book.summaries().into_iter().map(|s| s.room).collect();
        let modelled: BTreeSet<String> = self.model.meetings.keys().cloned().collect();
        assert_eq!(rooms, modelled, "which locas have a meeting");
        for room in rooms {
            let Some(AudioServerFrame::MeetingRoster { people, .. }) =
                self.book.roster_frame(&room)
            else {
                panic!("no roster for {room}");
            };
            let got: Vec<(String, u8, MeetingSeatState, bool)> = people
                .into_iter()
                .map(|p| (p.principal_id, p.seat, p.state, p.muted))
                .collect();
            let want: Vec<(String, u8, MeetingSeatState, bool)> = self.model.meetings[&room]
                .seats
                .iter()
                .map(|(number, seat)| {
                    let state = match (seat.socket, seat.link) {
                        (None, _) => MeetingSeatState::Away,
                        (Some(_), MLink::Up) => MeetingSeatState::Connected,
                        (Some(_), MLink::Down(_)) => MeetingSeatState::Connecting,
                    };
                    (seat.principal.clone(), *number, state, seat.muted)
                })
                .collect();
            assert_eq!(got, want, "the roster of {room}");
        }
    }
}

fn left_to(out: &Outcome, socket: u64) -> Option<&'static str> {
    out.effects.iter().find_map(|effect| match effect {
        Effect::Send {
            to,
            frame: AudioServerFrame::MeetingLeft { reason, .. },
        } if *to == socket => Some(*reason),
        _ => None,
    })
}

/// The socket is told that someone stopped its screen, and before it is told its seat.
fn told_stopped(out: &Outcome, socket: u64) -> bool {
    let told = out.effects.iter().filter_map(|effect| match effect {
        Effect::Send { to, frame } if *to == socket => Some(frame),
        _ => None,
    });
    let first = told.into_iter().find(|frame| {
        matches!(
            frame,
            AudioServerFrame::MeetingJoined { .. } | AudioServerFrame::MeetingScreenStopped { .. }
        )
    });
    matches!(first, Some(AudioServerFrame::MeetingScreenStopped { .. }))
}

/// The world after every step of a seed.
fn run(seed: u64) -> World {
    let mut world = World::new(seed);
    for _ in 0..STEPS {
        let before = world.ends;
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            world.step();
            world.check();
        }));
        if let Err(panic) = step {
            let steps: Vec<String> = world.log.iter().cloned().collect();
            eprintln!("seed {seed}, last steps:\n{}", steps.join("\n"));
            std::panic::resume_unwind(panic);
        }
        assert!(world.ends >= before);
    }
    world
}

#[test]
fn the_book_follows_the_model_under_random_sequences() {
    let seeds: Vec<u64> = match std::env::var("LOCA_MEETING_SEED") {
        Ok(seed) => vec![seed.parse().expect("LOCA_MEETING_SEED is a number")],
        Err(_) => SEEDS.to_vec(),
    };
    let several = seeds.len() > 1;
    let (mut stopped_away, mut told_back) = (0, 0);
    for seed in seeds {
        let World {
            ends,
            restarts,
            taken_back,
            shares: (shared, refused),
            stops,
            ..
        } = run(seed);
        stopped_away += stops.0;
        told_back += stops.1;
        assert!(
            ends > 10,
            "seed {seed}: the run should end meetings, it ended {ends}"
        );
        assert!(
            restarts > 10 && taken_back > 0,
            "seed {seed}: the run should restart and take seats back ({restarts}, {taken_back})"
        );
        assert!(
            shared > 10 && refused > 10,
            "seed {seed}: the run should share and refuse a second screen ({shared}, {refused})"
        );
    }
    assert!(
        !several || (stopped_away >= 5 && told_back >= 5),
        "the runs should stop screens of pages that are away ({stopped_away}, {told_back})"
    );
}
