//! The fault table: every audio path set up for real, run with each store access failing in turn (four ways), against everything it can change or send.
//!
//! A `Table` is a Building with invitations and the coworker rules on, a
//! loca `hall` with Meeting on and three people seated through the real
//! channel, the Master seated in the loca, and a Birebir between `gul` and
//! `hale` in the state a path needs (`Setup`). Each path runs once healthy,
//! which counts its store accesses N, records where each came from (the
//! store method and its hub caller) and gives what it should leave; then,
//! for k = 1..=N and each fault kind, on a table of its own with the k-th
//! access faulty. The sockets and calls are visited in order, so the k-th
//! access of a faulty run is the k-th of the healthy one: the sweep checks
//! it, and so knows every access site failed once.
//!
//! The rule for one faulty access:
//! - what the table holds afterwards (`State`: who sits where, muted, with
//!   which state, rank and hand; the seats held for nobody; the evictions
//!   in memory, their mark and their rows; each call's sides, answer,
//!   connection and hold; who is busy; the sockets; every line) is what it
//!   held before, or what the healthy run left, or (a state kept on purpose
//!   until the store answers) what the healthy run left once the sweeps
//!   have made one healthy pass;
//! - what it sent (`Sent`: every frame to every person by kind and code,
//!   every message to media) is part of what the healthy run sent, plus a
//!   refusal that says "try again" (`unavailable`, `retry`); nothing at
//!   all is sent to media when nothing changed;
//! - a healthy try afterwards leaves what the healthy run left.
//!
//! A path whose own line's write fails may lose only that line, and must
//! say so with its own words (`Path::own_line`).
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use protocol::audio::{AudioClientFrame, AudioServerFrame};
use protocol::media::{CallSeats, SeatSummary, ToMedia};
use tokio::sync::mpsc;

use super::super::book::Book;
use super::super::callid::CallKey;
use crate::hub::{Hub, RecoverMutex, SenderType};
use crate::store::Store;
use crate::sync::fault::{self, Kind};

pub(super) const ROOT: &str = "faults-root";
pub(super) const SEATED: [&str; 3] = ["ayse", "can", "eda"];

/// What the table is like before the path runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Setup {
    /// No Birebir call.
    NoCall,
    /// gul has rung hale; nobody answered yet.
    Ringing,
    /// A Birebir call between gul and hale, answered.
    Call,
    /// The call answered and connected on both sides.
    Connected,
    /// The call connected, then gul's page went away: the call is held for
    /// gul's next page, whose socket (`gul-again`) is open.
    Held,
    /// can has raised a hand.
    Hand,
    /// The meeting has lasted a minute (an end leaves a line).
    Old,
    /// The meeting has lasted a minute and only ayse is left in it.
    LastSeat,
    /// The server restarted: media holds the meeting's seats for nobody
    /// known; nobody is seated.
    Restarted,
    /// The server restarted and media has not said `hello` yet; eda was
    /// evicted before, and a row of a call that is gone is left over.
    BeforeHello,
    /// ela is in the Building and has no seat in the loca.
    Outside,
    /// ayse calls ela, who has no seat, into the meeting; it rings.
    CalledIn,
}

pub(super) struct Person {
    pub(super) token: String,
    pub(super) principal: String,
    pub(super) socket: u64,
    pub(super) rx: mpsc::Receiver<AudioServerFrame>,
    pub(super) key: Option<String>,
}

pub(super) struct Table {
    pub(super) hub: Hub,
    _dir: tempfile::TempDir,
    media: mpsc::Receiver<ToMedia>,
    media_sent: Vec<String>,
    pub(super) people: BTreeMap<&'static str, Person>,
    pub(super) dm: String,
    pub(super) call: Option<String>,
    /// gul's key for `rejoin`, from `accepted`.
    pub(super) resume: Option<String>,
    /// What media holds, for the `hello` of `BeforeHello`.
    pending_hello: Option<Vec<CallSeats>>,
    /// ayse's call to ela, from `meeting_ring`.
    pub(super) ring: Option<String>,
    /// Answers a path got that are not frames (`audio_register`).
    pub(super) noted: Vec<(String, String)>,
}

thread_local! {
    /// How far this thread's wall clock is ahead of the real one.
    static AHEAD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn clock() -> u64 {
    let real = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis() as u64;
    real + AHEAD.with(std::cell::Cell::get)
}

fn session(hub: &Hub, name: &str, key: Option<&str>) -> String {
    hub.create_session_scoped(
        protocol::CreateSession {
            name: name.into(),
            kind: Some(SenderType::User),
            runtime: None,
            capabilities: vec![],
        },
        None,
        hub.admin_session_grant(key, Hub::ADMIN_SESSION_TTL_MS),
        false,
        None,
    )
    .unwrap()
    .unwrap()
    .session_token
}

pub(super) fn join_frame(conn: &str, seat: Option<u8>, key: Option<String>) -> AudioClientFrame {
    AudioClientFrame::MeetingJoin {
        room: "hall".into(),
        conn: conn.into(),
        replace: false,
        seat,
        key,
        muted: false,
        hand: false,
        rejoin: false,
        screen: false,
    }
}

/// A frame as the rule compares it: its kind, and its code or reason.
fn described(frame: &AudioServerFrame) -> String {
    let wire = serde_json::to_value(frame).expect("a frame serializes");
    let kind = wire["t"].as_str().unwrap_or("?").to_string();
    let said = ["code", "reason", "refused"];
    match said.iter().find_map(|key| wire.get(key)) {
        Some(code) => format!("{kind} {}", code.as_str().unwrap_or("?")),
        None => kind,
    }
}

fn media_described(message: &ToMedia) -> String {
    match message {
        ToMedia::Hello { .. } => "hello".into(),
        ToMedia::Open { .. } => "open".into(),
        ToMedia::Admit { seat, muted, .. } => format!("admit {seat} muted {muted}"),
        ToMedia::Answer { seat, .. } => format!("answer {seat}"),
        ToMedia::Muted { seat, muted, .. } => format!("muted {seat} {muted}"),
        ToMedia::Drop { seat, .. } => format!("drop {seat}"),
        ToMedia::Close { .. } => "close".into(),
        ToMedia::Tap { on, .. } => format!("tap {on}"),
        ToMedia::Screen { seat, .. } => format!("screen {seat:?}"),
    }
}

impl Table {
    pub(super) fn new(setup: Setup) -> Self {
        AHEAD.with(|ahead| ahead.set(0));
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path().join("faults.db").to_str()).unwrap());
        let mut hub = crate::hub::tests::critical_restart_hub(store, ROOT);
        hub.now_ms = clock;
        hub.audio.lock_or_recover().meeting.book.key = CallKey::from_root(ROOT);
        let root = hub.resolve_authority(Some(ROOT), None);
        hub.create_loca("hall", &root, Some(vec!["meeting".into()]))
            .unwrap();
        let (tx, media) = mpsc::channel(4096);
        let adopt = hub.adoptable(&[]);
        hub.media_link_up((7, protocol::media::MEDIA_PROTO), Vec::new(), tx, adopt);
        let mut people = BTreeMap::new();
        let boss = session(&hub, "boss", Some(ROOT));
        let mut names: Vec<&'static str> = SEATED.to_vec();
        names.extend(["gul", "hale"]);
        for name in names {
            let (member, key) = hub.admit_member_once(name, "user", "master").unwrap();
            // Everyone shares the loca's table: a Birebir opens only then.
            hub.invite_member_to_room(&member.id, "hall", "master")
                .unwrap();
            let token = session(&hub, name, key.as_deref());
            people.insert(name, Self::person(&hub, token));
        }
        people.insert("boss", Self::person(&hub, boss));
        if matches!(setup, Setup::Outside | Setup::CalledIn) {
            let (_, key) = hub.admit_member_once("ela", "user", "master").unwrap();
            let token = session(&hub, "ela", key.as_deref());
            // In the Lobby room, where every member sees who is in.
            super::hub::seat_in_loca(&hub, "lobby", &token);
            people.insert("ela", Self::person(&hub, token));
        }
        for name in SEATED.iter().chain(["boss"].iter()) {
            super::hub::seat_in_loca(&hub, "hall", &people[name].token);
        }
        // The coworker rules on, as one click of the Master's turns them.
        hub.apply_building_settings(
            &root,
            crate::hub::SettingsChange {
                rules: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(hub.coworker_rules_on());
        let gul = hub.session_identity(Some(&people["gul"].token)).unwrap();
        let (dm, _) = hub.open_dm(&gul, "hale").unwrap();
        let mut table = Table {
            hub,
            _dir: dir,
            media,
            media_sent: Vec::new(),
            people,
            dm: dm.room,
            call: None,
            resume: None,
            pending_hello: None,
            ring: None,
            noted: Vec::new(),
        };
        for name in SEATED {
            table.send(name, join_frame(&format!("page-{name}"), None, None));
            table.answer_media();
            let key = table.frames(name).into_iter().find_map(|f| match f {
                AudioServerFrame::MeetingJoined { key, .. } => Some(key),
                _ => None,
            });
            table.people.get_mut(name).unwrap().key = key;
        }
        table.birebir(setup);
        match setup {
            Setup::Old | Setup::LastSeat => {
                AHEAD.with(|ahead| ahead.set(60_000));
                if setup == Setup::LastSeat {
                    for name in ["can", "eda"] {
                        table.send(name, leave_frame());
                    }
                }
            }
            Setup::Hand => table.send(
                "can",
                AudioClientFrame::MeetingHand {
                    room: "hall".into(),
                    raised: true,
                },
            ),
            Setup::CalledIn => {
                act(&mut table, "ayse", call_in_frame, "ela");
                table.ring = table.frames("ela").into_iter().find_map(|f| match f {
                    AudioServerFrame::MeetingRing { ring, .. } => Some(ring),
                    _ => None,
                });
                assert!(table.ring.is_some(), "ela is rung");
            }
            Setup::Restarted => table.restart(false),
            Setup::BeforeHello => {
                let eda = table.people["eda"].principal.clone();
                table.send(
                    "boss",
                    AudioClientFrame::MeetingEvict {
                        room: "hall".into(),
                        principal: eda,
                    },
                );
                table
                    .hub
                    .store
                    .add_meeting_eviction("m1-gone", "pr_left_over")
                    .unwrap();
                table.restart(true);
            }
            _ => {}
        }
        table.settle();
        table
    }

    /// The Birebir between gul and hale as `setup` wants it.
    fn birebir(&mut self, setup: Setup) {
        if !matches!(
            setup,
            Setup::Ringing | Setup::Call | Setup::Connected | Setup::Held
        ) {
            return;
        }
        let room = self.dm.clone();
        self.send("gul", AudioClientFrame::Invite { room });
        self.call = self
            .hub
            .audio
            .lock_or_recover()
            .calls
            .keys()
            .next()
            .cloned();
        if setup == Setup::Ringing {
            return;
        }
        let call_id = self.call.clone().unwrap();
        self.send(
            "hale",
            AudioClientFrame::Accept {
                call_id: call_id.clone(),
            },
        );
        self.resume = self.frames("gul").into_iter().find_map(|f| match f {
            AudioServerFrame::Accepted { resume, .. } => Some(resume),
            _ => None,
        });
        if setup == Setup::Call {
            return;
        }
        // Offer, answer, then both sides connected (CALL-2's order).
        let sdp = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n".to_string();
        self.send(
            "gul",
            AudioClientFrame::Offer {
                call_id: call_id.clone(),
                sdp: sdp.clone(),
            },
        );
        self.send(
            "hale",
            AudioClientFrame::Answer {
                call_id: call_id.clone(),
                sdp,
            },
        );
        for name in ["gul", "hale"] {
            self.send(
                name,
                AudioClientFrame::Connected {
                    call_id: call_id.clone(),
                },
            );
        }
        if setup == Setup::Held {
            self.hub.audio_disconnect(self.people["gul"].socket);
            let token = self.people["gul"].token.clone();
            let again = Self::person(&self.hub, token);
            self.people.insert("gul-again", again);
        }
    }

    pub(super) fn person(hub: &Hub, token: String) -> Person {
        let (tx, rx) = mpsc::channel(4096);
        let (socket, principal) = hub.audio_register(token.clone(), tx).unwrap();
        Person {
            token,
            principal,
            socket,
            rx,
            key: None,
        }
    }

    /// room-server restarts over the same store; media keeps every seat
    /// connected. The pages' sockets are the same here: what matters is the
    /// book and the seats held for nobody. With `wait`, media's `hello` is
    /// left for the path.
    fn restart(&mut self, wait: bool) {
        let mut audio = self.hub.audio.lock_or_recover();
        let call = audio.meeting.book.meetings["hall"].call.clone();
        let seats: Vec<SeatSummary> = audio
            .meeting
            .book
            .participants()
            .into_iter()
            .map(|seat| SeatSummary {
                seat: seat.seat,
                connected: true,
                muted: false,
            })
            .collect();
        let key = audio.meeting.book.key.clone();
        audio.meeting.book = Book::default();
        audio.meeting.book.key = key;
        audio.meeting.access.clear();
        audio.meeting.link.reconciled = false;
        drop(audio);
        let calls = vec![CallSeats { call, seats }];
        if wait {
            self.pending_hello = Some(calls);
            return;
        }
        self.hello(calls);
    }

    /// Media says `hello`, holding `calls`.
    fn hello(&mut self, calls: Vec<CallSeats>) {
        let adopt = self.hub.adoptable(&calls);
        let (tx, media) = mpsc::channel(4096);
        self.media = media;
        self.hub
            .media_link_up((8, protocol::media::MEDIA_PROTO), calls, tx, adopt);
    }

    /// The `hello` `BeforeHello` left for the path.
    pub(super) fn pending_hello(&mut self) {
        let calls = self.pending_hello.take().expect("a hello waits");
        self.hello(calls);
    }

    /// Media answers every `admit` with an offer, as media would; what was
    /// sent to it is kept for the rule.
    fn answer_media(&mut self) {
        while let Ok(message) = self.media.try_recv() {
            self.media_sent.push(media_described(&message));
            if let ToMedia::Admit { call, seat, .. } = message {
                let offer = protocol::media::FromMedia::Offer {
                    call,
                    seat,
                    n: 1,
                    sdp: super::offer_sdp(),
                };
                self.hub.media_message(offer).unwrap();
            }
        }
    }

    /// A pass of every sweep, and everything queued taken.
    pub(super) fn settle(&mut self) {
        super::hub::sweep(&self.hub);
        self.answer_media();
        self.media_sent.clear();
        self.noted.clear();
        for person in self.people.values_mut() {
            while person.rx.try_recv().is_ok() {}
        }
    }

    pub(super) fn frames(&mut self, name: &str) -> Vec<AudioServerFrame> {
        let rx = &mut self.people.get_mut(name).unwrap().rx;
        let mut frames = Vec::new();
        while let Ok(frame) = rx.try_recv() {
            frames.push(frame);
        }
        frames
    }

    pub(super) fn send(&self, name: &str, frame: AudioClientFrame) {
        self.hub.audio_frame(self.people[name].socket, frame);
    }

    /// Everything sent since the last look: frames to each person, and
    /// messages to media.
    pub(super) fn sent(&mut self) -> Sent {
        self.answer_media();
        let names: Vec<&'static str> = self.people.keys().copied().collect();
        let mut frames = BTreeMap::new();
        for name in names {
            let seen: Vec<String> = self.frames(name).iter().map(described).collect();
            frames.insert(name.to_string(), seen);
        }
        for (who, what) in std::mem::take(&mut self.noted) {
            frames.entry(who).or_insert_with(Vec::new).push(what);
        }
        Sent {
            frames,
            media: std::mem::take(&mut self.media_sent),
        }
    }

    /// What a failed access must not change, read with the store healthy.
    pub(super) fn state(&mut self) -> State {
        self.answer_media();
        let mut audio = self.hub.audio.lock_or_recover();
        let seated = match audio.meeting.book.roster_frame("hall") {
            Some(AudioServerFrame::MeetingRoster { people, .. }) => people
                .into_iter()
                .map(|p| Seated {
                    name: p.name,
                    seat: p.seat,
                    muted: p.muted,
                    state: format!("{:?}", p.state),
                    rank: p.rank,
                    hand: p.hand_at.is_some(),
                })
                .collect(),
            _ => BTreeSet::new(),
        };
        let meeting = audio.meeting.book.meetings.get("hall");
        let held = meeting.map_or_else(BTreeSet::new, |m| m.ghosts.keys().copied().collect());
        let evicted = meeting.map_or_else(BTreeSet::new, |m| {
            m.evicted
                .iter()
                .map(|principal| self.name_of(principal))
                .collect()
        });
        let evictions_unread = meeting.is_some_and(|m| m.evictions_unread);
        let call_id = meeting.map(|m| m.call.clone());
        let calls = audio
            .calls
            .values()
            .map(|call| {
                format!(
                    "{} -> {} answered {} connected {} away {} ringing {}",
                    call.caller.name,
                    call.callee.name,
                    call.callee_socket.is_some(),
                    call.connected_at.is_some(),
                    call.away.is_some(),
                    call.ringing.len()
                )
            })
            .collect();
        let busy = audio
            .busy
            .keys()
            .map(|principal| self.name_of(principal))
            .collect();
        let sockets = audio.sockets.len();
        let rings = audio
            .meeting
            .rings
            .all()
            .map(|ring| {
                format!(
                    "{} -> {} {:?}",
                    ring.caller.name, ring.callee.name, ring.phase
                )
            })
            .collect();
        drop(audio);
        // In memory and in the store: a restart reads the second.
        let invited = |all: Vec<crate::hub::InviteRecord>| {
            let rows = all.into_iter().filter(|invite| invite.room == "hall");
            rows.map(|invite| invite.name).collect()
        };
        let seats = invited(
            self.hub
                .invites
                .lock_or_recover()
                .values()
                .cloned()
                .collect(),
        );
        let seat_rows = invited(self.hub.store.load_invites().unwrap());
        let mut lines = BTreeMap::new();
        for (room, r) in self.hub.rooms.lock_or_recover().iter() {
            // The Birebir's id is made of its two people's: named, not spelled.
            let room = if *room == self.dm {
                "the Birebir".to_string()
            } else {
                room.clone()
            };
            for message in &r.history {
                *lines
                    .entry((room.clone(), message.text.clone()))
                    .or_insert(0usize) += 1;
            }
        }
        let rows = call_id.map_or(0, |call| {
            self.hub.store.meeting_evictions(&call.0).unwrap().len()
        }) + self.hub.store.meeting_evictions("m1-gone").unwrap().len();
        State {
            seated,
            held,
            evicted,
            evictions_unread,
            rows,
            calls,
            busy,
            sockets,
            lines,
            rings,
            seats,
            seat_rows,
        }
    }

    /// The table's database file, for a test that changes it aside.
    pub(super) fn db(&self) -> std::path::PathBuf {
        self._dir.path().join("faults.db")
    }

    /// A person's name in this table, for a principal id (ids differ from
    /// table to table; names do not).
    fn name_of(&self, principal: &str) -> String {
        self.people
            .iter()
            .find(|(_, person)| person.principal == principal)
            .map_or_else(|| principal.to_string(), |(name, _)| name.to_string())
    }

    /// Time enough passes that no rate or pacing refuses the next try.
    pub(super) fn wait_out_rates(&self) {
        let mut audio = self.hub.audio.lock_or_recover();
        audio.meeting.skew += 3_100;
        audio.meeting.acts.clear();
        audio.meeting.rings.forget_counts();
        audio.invites.clear();
        audio.last_sweep = None;
        audio.last_socket_sweep = None;
    }
}

pub(super) fn leave_frame() -> AudioClientFrame {
    AudioClientFrame::MeetingLeave {
        room: "hall".into(),
        unload: false,
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
pub(super) struct Seated {
    pub(super) name: String,
    pub(super) seat: u8,
    pub(super) muted: bool,
    pub(super) state: String,
    pub(super) rank: u8,
    pub(super) hand: bool,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) struct State {
    pub(super) seated: BTreeSet<Seated>,
    pub(super) held: BTreeSet<u8>,
    pub(super) evicted: BTreeSet<String>,
    pub(super) evictions_unread: bool,
    pub(super) rows: usize,
    pub(super) calls: BTreeSet<String>,
    pub(super) busy: BTreeSet<String>,
    pub(super) sockets: usize,
    pub(super) lines: BTreeMap<(String, String), usize>,
    /// The calls into the meeting: who, whom, and whether it was taken.
    pub(super) rings: BTreeSet<String>,
    /// Who holds an invite to the loca, in memory and in the store.
    pub(super) seats: BTreeSet<String>,
    pub(super) seat_rows: BTreeSet<String>,
}

impl State {
    pub(super) fn line_count(&self) -> usize {
        self.lines.values().sum()
    }

    pub(super) fn seated_names(&self) -> BTreeSet<String> {
        self.seated.iter().map(|s| s.name.clone()).collect()
    }
}

#[derive(Debug, Default)]
pub(super) struct Sent {
    pub(super) frames: BTreeMap<String, Vec<String>>,
    pub(super) media: Vec<String>,
}

pub(super) type Run = fn(&mut Table);

/// One audio path of the table.
pub(super) struct Path {
    pub(super) name: &'static str,
    pub(super) setup: Setup,
    pub(super) run: Run,
    /// What the log says when this path's own line could not be written.
    pub(super) own_line: Option<&'static str>,
}

fn path(name: &'static str, setup: Setup, run: Run) -> Path {
    Path {
        name,
        setup,
        run,
        own_line: None,
    }
}

const CALL_LINE: &str = "could not record a call line";
const MEETING_LINE: &str = "could not record a meeting line";

fn call_in_frame(principal: String) -> AudioClientFrame {
    AudioClientFrame::MeetingCall {
        room: "hall".into(),
        principal,
    }
}

fn act(t: &mut Table, who: &str, frame: fn(String) -> AudioClientFrame, target: &str) {
    let principal = t.people[target].principal.clone();
    t.send(who, frame(principal));
}

pub(super) fn paths() -> Vec<Path> {
    let mut all = vec![
        path("join", Setup::NoCall, |t| {
            t.send("boss", join_frame("page-boss", None, None))
        }),
        path("replace", Setup::NoCall, |t| {
            let token = t.people["ayse"].token.clone();
            let (tx, rx) = mpsc::channel(4096);
            let (socket, principal) = match t.hub.audio_register(token.clone(), tx) {
                Ok(registered) => registered,
                Err(code) => return t.noted.push(("register".into(), format!("error {code}"))),
            };
            let again = Person {
                token,
                principal,
                socket,
                rx,
                key: None,
            };
            t.people.insert("ayse-again", again);
            let mut frame = join_frame("page-ayse-2", None, None);
            if let AudioClientFrame::MeetingJoin { replace, .. } = &mut frame {
                *replace = true;
            }
            t.send("ayse-again", frame);
        }),
        path("take-back", Setup::Restarted, |t| {
            let key = t.people["ayse"].key.clone();
            t.send("ayse", join_frame("page-ayse", Some(1), key));
        }),
        path("leave", Setup::NoCall, |t| t.send("can", leave_frame())),
        path("own mute", Setup::NoCall, |t| {
            t.send(
                "ayse",
                AudioClientFrame::MeetingMute {
                    room: "hall".into(),
                    muted: true,
                },
            )
        }),
        path("raise a hand", Setup::NoCall, |t| {
            t.send(
                "can",
                AudioClientFrame::MeetingHand {
                    room: "hall".into(),
                    raised: true,
                },
            )
        }),
        path("resync", Setup::NoCall, |t| {
            t.send(
                "ayse",
                AudioClientFrame::MeetingResync {
                    room: "hall".into(),
                },
            )
        }),
        path("mute a person", Setup::NoCall, |t| {
            act(
                t,
                "boss",
                |principal| AudioClientFrame::MeetingMutePerson {
                    room: "hall".into(),
                    principal,
                },
                "can",
            )
        }),
        path("stop a screen", Setup::NoCall, |t| {
            act(
                t,
                "boss",
                |principal| AudioClientFrame::MeetingScreenStop {
                    room: "hall".into(),
                    principal,
                },
                "can",
            )
        }),
        path("evict", Setup::NoCall, |t| {
            act(
                t,
                "boss",
                |principal| AudioClientFrame::MeetingEvict {
                    room: "hall".into(),
                    principal,
                },
                "eda",
            )
        }),
        path("mute all", Setup::NoCall, |t| {
            t.send(
                "boss",
                AudioClientFrame::MeetingMuteAll {
                    room: "hall".into(),
                },
            )
        }),
        path("lower a raised hand", Setup::Hand, |t| {
            act(
                t,
                "boss",
                |principal| AudioClientFrame::MeetingHandLower {
                    room: "hall".into(),
                    principal,
                },
                "can",
            )
        }),
        path("end for everyone", Setup::NoCall, |t| {
            t.send(
                "boss",
                AudioClientFrame::MeetingEnd {
                    room: "hall".into(),
                },
            )
        }),
        path("the per-second check", Setup::Call, |t| {
            super::hub::sweep(&t.hub)
        }),
        path(
            "the per-second check, what each socket may see due",
            Setup::NoCall,
            |t| {
                t.hub.audio.lock_or_recover().meeting.skew += 3_000;
                super::hub::sweep(&t.hub)
            },
        ),
        path("the Birebir sweeps", Setup::Connected, |t| {
            {
                let mut audio = t.hub.audio.lock_or_recover();
                audio.last_sweep = None;
                audio.last_socket_sweep = None;
            }
            t.hub.audio_sweep();
        }),
        path("a Birebir frame", Setup::Call, |t| {
            let call_id = t.call.clone().unwrap();
            t.send(
                "gul",
                AudioClientFrame::Mute {
                    call_id,
                    muted: true,
                },
            );
        }),
        path("a Birebir frame delivered", Setup::Call, |t| {
            let call_id = t.call.clone().unwrap();
            let frame = AudioServerFrame::Ended {
                call_id,
                reason: "ended",
            };
            let allowed = t
                .hub
                .audio_delivery_allowed(t.people["hale"].socket, &frame);
            t.noted
                .push(("delivery".into(), format!("delivered {allowed}")));
        }),
        path("invite", Setup::NoCall, |t| {
            let room = t.dm.clone();
            t.send("gul", AudioClientFrame::Invite { room });
        }),
        path("accept", Setup::Ringing, |t| {
            let call_id = t.call.clone().unwrap();
            t.send("hale", AudioClientFrame::Accept { call_id });
        }),
        path("rejoin a held call", Setup::Held, |t| {
            let call_id = t.call.clone().unwrap();
            let resume = t.resume.clone().unwrap();
            t.send("gul-again", AudioClientFrame::Rejoin { call_id, resume });
        }),
        path("list whom one may call in", Setup::Outside, |t| {
            t.send(
                "ayse",
                AudioClientFrame::MeetingCallable {
                    room: "hall".into(),
                },
            )
        }),
        path("call a person in", Setup::Outside, |t| {
            act(t, "ayse", call_in_frame, "ela")
        }),
        path("take a call into the meeting", Setup::CalledIn, |t| {
            let ring = t.ring.clone().unwrap();
            t.send("ela", AudioClientFrame::MeetingCallAccept { ring });
        }),
        path("decline a call into the meeting", Setup::CalledIn, |t| {
            let ring = t.ring.clone().unwrap();
            t.send("ela", AudioClientFrame::MeetingCallDecline { ring });
        }),
        path(
            "the per-second check of a call that rings",
            Setup::CalledIn,
            |t| super::hub::sweep(&t.hub),
        ),
        path("adoption at the first hello", Setup::BeforeHello, |t| {
            t.pending_hello()
        }),
    ];
    all.push(path("register a socket", Setup::NoCall, |t| {
        let token = t.people["can"].token.clone();
        let (tx, rx) = mpsc::channel(64);
        match t.hub.audio_register(token.clone(), tx) {
            Ok((socket, principal)) => {
                let person = Person {
                    token,
                    principal,
                    socket,
                    rx,
                    key: None,
                };
                t.people.insert("can-again", person);
            }
            Err(code) => t.noted.push(("register".into(), format!("error {code}"))),
        }
    }));
    for (name, setup, run) in [
        (
            "decline",
            Setup::Ringing,
            (|t: &mut Table| {
                let call_id = t.call.clone().unwrap();
                t.send("hale", AudioClientFrame::Decline { call_id });
            }) as Run,
        ),
        ("cancel a ringing call", Setup::Ringing, |t| {
            let call_id = t.call.clone().unwrap();
            t.send(
                "gul",
                AudioClientFrame::End {
                    call_id,
                    resume: None,
                },
            );
        }),
        ("end a connected call", Setup::Connected, |t| {
            let call_id = t.call.clone().unwrap();
            t.send(
                "gul",
                AudioClientFrame::End {
                    call_id,
                    resume: None,
                },
            );
        }),
        (
            "end a held call from the page that came back",
            Setup::Held,
            |t| {
                let call_id = t.call.clone().unwrap();
                let resume = t.resume.clone();
                t.send("gul-again", AudioClientFrame::End { call_id, resume });
            },
        ),
    ] {
        let mut with_line = path(name, setup, run);
        with_line.own_line = Some(CALL_LINE);
        all.push(with_line);
    }
    for (name, setup, run) in [
        (
            "end an old meeting for everyone",
            Setup::Old,
            (|t: &mut Table| {
                t.send(
                    "boss",
                    AudioClientFrame::MeetingEnd {
                        room: "hall".into(),
                    },
                )
            }) as Run,
        ),
        (
            "leave the last seat of an old meeting",
            Setup::LastSeat,
            |t| t.send("ayse", leave_frame()),
        ),
    ] {
        let mut with_line = path(name, setup, run);
        with_line.own_line = Some(MEETING_LINE);
        all.push(with_line);
    }
    all
}

pub(super) fn find(name: &str) -> Path {
    paths()
        .into_iter()
        .find(|path| path.name == name)
        .expect("a path")
}

/// The path run healthy on a table of its own: its store accesses (where
/// each came from), what it left and what it sent.
pub(super) struct Healthy {
    pub(super) sites: Vec<String>,
    pub(super) state: State,
    pub(super) sent: Sent,
}

pub(super) fn healthy(path: &Path) -> Healthy {
    let mut table = Table::new(path.setup);
    fault::trace(true);
    (path.run)(&mut table);
    let sites = fault::sites();
    fault::trace(false);
    let sent = table.sent();
    Healthy {
        sites,
        state: table.state(),
        sent,
    }
}

/// For every k, a fresh table of `path`'s, run with its k-th store access
/// failing: `broke` names what it broke (given the state before and after).
/// A panic is what broke when `panics` counts.
pub(super) fn each_fault(
    name: &str,
    panics: bool,
    broke: impl Fn(&State, &State) -> Option<String>,
) -> Vec<String> {
    let path = find(name);
    let reads = healthy(&path).sites.len() as u64;
    let mut found = Vec::new();
    for k in 1..=reads {
        let mut table = Table::new(path.setup);
        let before = table.state();
        fault::fail_at(k);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (path.run)(&mut table)));
        fault::heal();
        if ran.is_err() {
            if panics {
                found.push(format!("{name}, read {k} failing: the server panicked"));
            }
            continue;
        }
        if let Some(what) = broke(&before, &table.state()) {
            found.push(format!("{name}, read {k} failing: {what}"));
        }
    }
    found
}

/// `sent` is part of `healthy`, but for refusals that say "try again".
fn sent_within(sent: &Sent, healthy: &Sent, changed: bool) -> Option<String> {
    let allowed = |frame: &str| {
        [
            "meeting_error unavailable",
            "error unavailable",
            "error retry",
            "meeting_ring unavailable",
        ]
        .contains(&frame)
    };
    for (who, frames) in &sent.frames {
        let mut left: Vec<&String> = healthy
            .frames
            .get(who)
            .map_or(Vec::new(), |f| f.iter().collect());
        for frame in frames {
            if let Some(at) = left.iter().position(|kept| *kept == frame) {
                left.remove(at);
            } else if !allowed(frame) {
                return Some(format!(
                    "{who} was sent `{frame}`, which the healthy run did not send"
                ));
            }
        }
    }
    if !changed && !sent.media.is_empty() {
        return Some(format!(
            "nothing changed, yet media was told {:?}",
            sent.media
        ));
    }
    let mut left: Vec<&String> = healthy.media.iter().collect();
    for message in &sent.media {
        match left.iter().position(|kept| *kept == message) {
            Some(at) => {
                left.remove(at);
            }
            None => {
                return Some(format!(
                    "media was told `{message}`, which the healthy run did not tell it"
                ))
            }
        }
    }
    None
}

/// One faulty access, the k-th, of `kind`: what broke, if anything.
pub(super) fn one_fault(path: &Path, healthy: &Healthy, k: u64, kind: Kind) -> Option<String> {
    let name = path.name;
    let mut table = Table::new(path.setup);
    let before = table.state();
    let log = super::Log::default();
    fault::trace(true);
    fault::fault_at(k, kind);
    let ran = tracing::dispatcher::with_default(&log.dispatch(), || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (path.run)(&mut table)))
    });
    fault::heal();
    let sites = fault::sites();
    fault::trace(false);
    let at = k as usize - 1;
    if sites.get(..=at) != healthy.sites.get(..=at) {
        return Some(format!(
            "{name}, access {k} ({kind:?}): not the healthy run's access {k} ({:?} against {:?})",
            sites.get(at),
            healthy.sites.get(at)
        ));
    }
    if ran.is_err() {
        return Some(format!(
            "{name}, access {k} ({kind:?}): the server panicked"
        ));
    }
    let sent = table.sent();
    let after = table.state();
    // The path's own line could not be written: it is lost, and only it.
    if let Some(words) = path.own_line.filter(|words| log.text().contains(words)) {
        let lost = State {
            lines: healthy.state.lines.clone(),
            ..after.clone()
        };
        let one_less = after.line_count() + 1 == healthy.state.line_count();
        return (lost != healthy.state || !one_less).then(|| {
            format!("{name}, access {k} ({kind:?}) was its own line's write (`{words}`), and more than that line was lost: {after:?}")
        });
    }
    if after != before && after != healthy.state {
        // A state kept on purpose until the store answers (a meeting taken
        // back whose evictions are unread) is put right by the next healthy
        // pass of the sweeps, as nothing else is.
        super::hub::sweep(&table.hub);
        table.answer_media();
        let swept = table.state();
        if swept != healthy.state {
            return Some(format!(
                "{name}, access {k} ({kind:?}): left {after:?}, and after a healthy pass of the sweeps {swept:?}; before {before:?}; healthy {:?}",
                healthy.state
            ));
        }
        return None;
    }
    if let Some(what) = sent_within(&sent, &healthy.sent, after != before) {
        return Some(format!("{name}, access {k} ({kind:?}): {what}"));
    }
    // Done already: nothing to try again.
    if after == healthy.state {
        return None;
    }
    table.wait_out_rates();
    (path.run)(&mut table);
    let again = table.state();
    (again != healthy.state).then(|| {
        format!(
            "{name}, after access {k} ({kind:?}), a healthy try left {again:?}; healthy {:?}",
            healthy.state
        )
    })
}

/// The sweep of every path, every access and every kind: what broke.
pub(super) fn sweep(kinds: &[Kind]) -> (usize, usize, BTreeSet<String>, Vec<String>) {
    let mut faults = 0;
    let mut paths_run = 0;
    let mut sites = BTreeSet::new();
    let mut broke = Vec::new();
    for path in paths() {
        paths_run += 1;
        let healthy = healthy(&path);
        sites.extend(healthy.sites.iter().cloned());
        for k in 1..=healthy.sites.len() as u64 {
            for kind in kinds {
                faults += 1;
                broke.extend(one_fault(&path, &healthy, k, *kind));
            }
        }
        eprintln!("{}: {} store accesses", path.name, healthy.sites.len());
    }
    (paths_run, faults, sites, broke)
}

/// The kinds every access is swept with.
pub(super) const KINDS: [Kind; 3] = [Kind::Fails, Kind::CommitFails, Kind::Applied];

#[test]
fn one_faulty_store_access_never_puts_anyone_out_on_any_audio_path() {
    let (paths_run, faults, sites, broke) = sweep(&KINDS);
    eprintln!(
        "{paths_run} paths, {} distinct access sites, {faults} single faults ({} kinds), {} broke the rule",
        sites.len(),
        KINDS.len(),
        broke.len()
    );
    for site in &sites {
        eprintln!("site: {site}");
    }
    assert!(broke.is_empty(), "{}", broke.join("\n"));
}

/// Many seeded runs of the per-second check and the Birebir sweeps with
/// one access in five failing, then a healthy pass: the table is as before.
#[test]
fn a_flaky_store_puts_nobody_out_over_many_passes() {
    let mut table = Table::new(Setup::Call);
    let before = table.state();
    for seed in 0..40 {
        fault::fail_randomly(seed, 20);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::hub::sweep(&table.hub);
            table.wait_out_rates();
            table.hub.audio_sweep();
        }));
        fault::heal();
        assert!(ran.is_ok(), "seed {seed}: the server panicked");
        assert_eq!(table.state(), before, "seed {seed}");
    }
}

/// A slow store: one read of the per-second check takes six seconds (more
/// than media's five to offer), while a page joins and media offers from
/// other threads. Nobody is put out and the joining seat is not given up
/// as `lost`: the slow read holds no lock the join and the offer need.
#[test]
fn a_slow_read_puts_nobody_out_and_no_seat_is_lost() {
    let mut table = Table::new(Setup::NoCall);
    let before = table.state();
    let sweeping = table.hub.clone();
    let slow = std::thread::spawn(move || {
        fault::fault_at(1, Kind::Slow(Duration::from_secs(6)));
        super::hub::sweep(&sweeping);
        fault::heal();
    });
    std::thread::sleep(Duration::from_millis(200));
    let started = std::time::Instant::now();
    table.send("boss", join_frame("page-boss", None, None));
    table.answer_media();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the join waited {:?} on the slow read",
        started.elapsed()
    );
    slow.join().unwrap();
    super::hub::sweep(&table.hub);
    table.answer_media();
    let after = table.state();
    assert!(after.seated_names().is_superset(&before.seated_names()));
    assert!(
        after.seated_names().contains("Master"),
        "the joining seat stays: {after:?}"
    );
    assert!(
        !table
            .frames("boss")
            .iter()
            .any(|f| matches!(f, AudioServerFrame::MeetingLeft { .. })),
        "never told lost"
    );
}

/// The store methods that may run under the `audio` lock (DATA-10): writes
/// that read nothing first, durable before what they record is shown.
const WRITES_UNDER_THE_LOCK: [&str; 9] = [
    "store::messages::meeting::<impl room_server::store::Store>::add_meeting_eviction",
    "store::messages::meeting::<impl room_server::store::Store>::forget_meeting_eviction",
    "store::messages::meeting::<impl room_server::store::Store>::forget_meeting_evictions",
    "store::messages::meeting::<impl room_server::store::Store>::keep_meeting_evictions_of",
    "store::messages::<impl room_server::store::Store>::insert_server_record",
    "store::messages::<impl room_server::store::Store>::insert_server_record_among",
    // A transcript's event line (MEET-9): one INSERT that reads nothing.
    "store::messages::meeting_text::<impl room_server::store::Store>::insert_meeting_line",
    // The seat an accepted call gives and its line, one transaction (MEET-11):
    // it asks by key whether the member is suspended and the loca sealed.
    "store::seats::<impl room_server::store::Store>::issue_invite_with",
    "store::seats::<impl room_server::store::Store>::forget_seat_said",
];

/// Review 5, S3 (MEET-5 and DATA-10 for the whole audio channel): on every
/// path of the table, the store is read only without the `audio` lock;
/// under it run only the writes above.
#[test]
fn no_audio_path_reads_the_store_under_the_audio_lock() {
    let mut found = BTreeSet::new();
    for path in paths() {
        for site in healthy(&path).sites {
            let Some(site) = site.strip_suffix(fault::UNDER_AUDIO) else {
                continue;
            };
            let method = site.split(" <- ").next().unwrap_or(site);
            if !WRITES_UNDER_THE_LOCK.contains(&method) {
                found.insert(format!("{}: {site}", path.name));
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} read under the lock:\n{}",
        found.len(),
        found.into_iter().collect::<Vec<_>>().join("\n")
    );
}
