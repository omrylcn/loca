//! Calling a person into a Meeting through a real Hub: who may be called, the ring, the answer, every end, and what is left behind.
use std::collections::BTreeMap;
use std::sync::Arc;

use protocol::audio::{AudioClientFrame, AudioServerFrame, RING_TIMEOUT_MS};
use protocol::{ModAction, SenderType};
use serde_json::Value;
use tokio::sync::mpsc;

use super::super::ring::{DECLINED_MS, LIST_EVERY_MS, RINGS_PER_MEETING, TAKEN_MS, TRIES_AT_ONE};
use super::super::types::JoinRequest;
use super::hub::{hub, media_up, seat_in_loca, socket, sweep, Media, ROOT};
use crate::hub::{ExtensionEdit, Hub, InviteError, RecoverMutex, RequestAuthority};

struct Person {
    token: String,
    principal: String,
    member: String,
    sockets: Vec<(u64, mpsc::Receiver<AudioServerFrame>)>,
}

/// A Building with one Floor, its loca `atelier` with Meeting on, and
/// people: deniz and kerem hold a seat there, ada is on the Floor without
/// one, lale is in the Building and on no Floor.
struct House {
    hub: Hub,
    media: Media,
    floor: String,
    people: BTreeMap<&'static str, Person>,
    _dir: tempfile::TempDir,
}

const LOCA: &str = "atelier";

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

impl House {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub(&dir);
        let master = hub.resolve_authority(Some(ROOT), None);
        let floor = hub.create_group("workshop", &master).unwrap().id;
        hub.create_loca_in(LOCA, &master, Some(vec!["meeting".into()]), Some(&floor))
            .unwrap();
        let media = media_up(&hub, Vec::new());
        let mut house = House {
            hub,
            media,
            floor,
            people: BTreeMap::new(),
            _dir: dir,
        };
        for name in ["deniz", "kerem", "ada", "lale"] {
            house.person(name, name != "lale");
        }
        house.invite("deniz", LOCA);
        house.invite("kerem", LOCA);
        house
    }

    /// deniz in the meeting, nothing queued.
    fn running() -> Self {
        let mut house = House::new();
        house.join("deniz", LOCA);
        house.quiet();
        house
    }

    fn master(&self) -> RequestAuthority {
        self.hub.resolve_authority(Some(ROOT), None)
    }

    fn person(&mut self, name: &'static str, on_floor: bool) {
        let (member, key) = self.hub.admit_member_once(name, "user", "master").unwrap();
        let token = session(&self.hub, name, key.as_deref());
        let principal = member.principal_id.clone().unwrap();
        if on_floor {
            self.hub
                .add_group_member(&self.floor, &principal, &self.master())
                .unwrap();
        }
        let device = socket(&self.hub, &token);
        let person = Person {
            token,
            principal,
            member: member.id,
            sockets: vec![device],
        };
        self.people.insert(name, person);
    }

    /// Someone who signs in with a rank's key: the Master, or a Smaster.
    fn rank(&mut self, name: &'static str, key: &str) -> String {
        let token = session(&self.hub, name, Some(key));
        let identity = self.hub.session_identity(Some(&token)).unwrap();
        let principal = identity.principal_id.unwrap();
        let person = Person {
            sockets: vec![socket(&self.hub, &token)],
            principal: principal.clone(),
            member: String::new(),
            token,
        };
        self.people.insert(name, person);
        principal
    }

    fn invite(&self, name: &str, room: &str) {
        self.hub
            .invite_member_to_room(&self.people[name].member, room, "master")
            .unwrap();
    }

    fn join(&mut self, name: &str, room: &str) {
        seat_in_loca(&self.hub, room, &self.people[name].token);
        self.send(name, super::hub::join(room));
        self.media.pump(&self.hub);
        assert_eq!(self.sits(name).as_deref(), Some(room), "{name} joins");
    }

    fn sits(&self, name: &str) -> Option<String> {
        let audio = self.hub.audio.lock_or_recover();
        let room = audio.meeting.book.room_of(&self.people[name].principal);
        room.map(str::to_string)
    }

    fn send(&self, name: &str, frame: AudioClientFrame) {
        self.send_from(name, 0, frame);
    }

    fn send_from(&self, name: &str, device: usize, frame: AudioClientFrame) {
        self.hub
            .audio_frame(self.people[name].sockets[device].0, frame);
    }

    fn call(&self, from: &str, whom: &str) {
        self.call_id(from, &self.people[whom].principal.clone());
    }

    fn call_id(&self, from: &str, principal: &str) {
        self.send(
            from,
            AudioClientFrame::MeetingCall {
                room: LOCA.into(),
                principal: principal.into(),
            },
        );
    }

    /// The frames of a call that reached one device, as sent.
    fn heard_at(&mut self, name: &str, device: usize) -> Vec<Value> {
        let rx = &mut self.people.get_mut(name).unwrap().sockets[device].1;
        let mut frames = Vec::new();
        while let Ok(frame) = rx.try_recv() {
            let frame = serde_json::to_value(&frame).unwrap();
            let kind = frame["t"].as_str().unwrap();
            let ours = ["meeting_call", "meeting_ring", "meeting_error"];
            if ours.iter().any(|start| kind.starts_with(start)) {
                frames.push(frame);
            }
        }
        frames
    }

    fn heard(&mut self, name: &str) -> Vec<Value> {
        self.heard_at(name, 0)
    }

    fn quiet(&mut self) {
        for person in self.people.values_mut() {
            for (_, rx) in &mut person.sockets {
                while rx.try_recv().is_ok() {}
            }
        }
    }

    /// deniz calls `whom`, who is rung: the ring's id.
    fn ringing(&mut self, whom: &str) -> String {
        self.call("deniz", whom);
        self.ring_of(whom)
    }

    fn ring_of(&mut self, whom: &str) -> String {
        let heard = self.heard(whom);
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0]["t"], "meeting_ring");
        heard[0]["ring"].as_str().unwrap().to_string()
    }

    fn accept(&self, name: &str, ring: &str) {
        self.send(
            name,
            AudioClientFrame::MeetingCallAccept { ring: ring.into() },
        );
    }

    fn decline(&self, name: &str, ring: &str) {
        self.send(
            name,
            AudioClientFrame::MeetingCallDecline { ring: ring.into() },
        );
    }

    /// The last state the caller was told of a call.
    fn state(&mut self, caller: &str) -> Option<String> {
        self.heard(caller)
            .iter()
            .rev()
            .find(|frame| frame["t"] == "meeting_call_state")
            .map(|frame| frame["state"].as_str().unwrap().to_string())
    }

    fn refused(&mut self, caller: &str) -> Option<String> {
        self.heard(caller)
            .iter()
            .find(|frame| frame["t"] == "meeting_error")
            .map(|frame| frame["code"].as_str().unwrap().to_string())
    }

    fn pass(&self, ms: u64) {
        self.hub.audio.lock_or_recover().meeting.skew += ms;
    }

    fn sweep(&mut self) {
        sweep(&self.hub);
        self.media.pump(&self.hub);
    }

    /// Whether they hold an invite of the loca, in memory and stored.
    fn seated(&self, name: &str) -> bool {
        let member = &self.people[name].member;
        let live = self.hub.has_active_invite(LOCA, member);
        let stored = self
            .hub
            .store
            .load_invites()
            .unwrap()
            .iter()
            .any(|invite| invite.room == LOCA && invite.member_id == *member);
        assert_eq!(live, stored, "memory and the store say the same");
        live
    }

    fn lines(&self) -> Vec<String> {
        let live: Vec<String> = self.hub.rooms.lock_or_recover()[LOCA]
            .history
            .iter()
            .map(|line| line.text.clone())
            .collect();
        live
    }

    fn rings(&self) -> usize {
        self.hub.audio.lock_or_recover().meeting.rings.all().count()
    }

    /// Nothing of a call to `name` is left: no ring, no seat, no line.
    fn nothing_left(&self, name: &str) {
        assert_eq!(self.rings(), 0, "no ring");
        assert!(!self.seated(name), "no seat");
        assert!(
            !self.lines().iter().any(|line| line.contains("called in")),
            "no line: {:?}",
            self.lines()
        );
    }

    /// The meeting's seats up to `count`, taken by people of no account:
    /// they stay until the next sweep.
    fn fill(&self, count: usize) {
        let mut audio = self.hub.audio.lock_or_recover();
        let now = audio.meeting.now(self.hub.now());
        let call = audio.meeting.book.meetings[LOCA].call.clone();
        for i in audio.meeting.book.held_in(LOCA)..count {
            let who = format!("guest-{i}");
            let request = JoinRequest {
                room: LOCA,
                principal: &who,
                name: &who,
                conn: &who,
                socket: 90_000 + i as u64,
                replace: false,
                rank: 0,
                call: call.clone(),
                claim: None,
                screen: false,
            };
            assert!(audio.meeting.book.join(now, &request).is_ok());
        }
    }

    /// Run `step` after a frame's reads, before it takes the lock.
    fn between(&self, step: impl Fn(&Hub) + Send + Sync + 'static) {
        let hub = self.hub.clone();
        let done = std::sync::atomic::AtomicBool::new(false);
        self.hub.audio.lock_or_recover().meeting.ask_hook = Some(Arc::new(move || {
            if !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
                step(&hub);
            }
        }));
    }
}

fn list(house: &mut House, caller: &str) -> Value {
    house.send(
        caller,
        AudioClientFrame::MeetingCallable { room: LOCA.into() },
    );
    let heard = house.heard(caller);
    assert_eq!(heard.len(), 1, "{heard:?}");
    heard[0].clone()
}

fn names(list: &Value) -> Vec<(String, bool)> {
    let people = list["people"].as_array().expect("a list");
    people
        .iter()
        .map(|p| {
            let name = p["name"].as_str().unwrap().to_string();
            (name, p["seated"].as_bool().unwrap())
        })
        .collect()
}

#[test]
fn the_list_names_the_seated_first_then_the_floor_and_nobody_else() {
    let mut house = House::running();
    house.person("berk", true);
    let master = house.master();
    let (agent, _) = house
        .hub
        .admit_member_once("robo", "agent", "master")
        .unwrap();
    house
        .hub
        .add_group_member(&house.floor, &agent.principal_id.unwrap(), &master)
        .unwrap();
    let shown = list(&mut house, "deniz");
    assert_eq!(
        names(&shown),
        [
            ("kerem".to_string(), true),
            ("ada".to_string(), false),
            ("berk".to_string(), false)
        ]
    );
    assert_eq!(shown["seats_full"], false);
    // Someone who came in is no longer to be called.
    house.join("kerem", LOCA);
    house.quiet();
    house.pass(2_000);
    let shown = list(&mut house, "deniz");
    assert!(!names(&shown).iter().any(|(name, _)| name == "kerem"));
    // The list costs a read of everyone: once a second at most.
    house.send(
        "deniz",
        AudioClientFrame::MeetingCallable { room: LOCA.into() },
    );
    assert_eq!(house.refused("deniz").as_deref(), Some("rate"));
}

#[test]
fn a_person_nobody_may_see_is_refused_as_one_who_does_not_exist() {
    let mut house = House::running();
    let refused = |house: &mut House, principal: &str| {
        house.call_id("deniz", principal);
        let heard = house.heard("deniz");
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0]["code"], "forbidden");
        serde_json::to_string(&heard[0]).unwrap()
    };
    let lale = house.people["lale"].principal.clone();
    let own = house.people["deniz"].principal.clone();
    let outside = refused(&mut house, &lale);
    assert_eq!(outside, refused(&mut house, "pr_nobody"));
    assert_eq!(outside, refused(&mut house, &own));
    assert!(house.heard("lale").is_empty(), "nothing rang");
    assert_eq!(house.rings(), 0);
}

/// The Ground floor has no membership: anyone in the Building, whoever calls.
/// Who is online is not in the list, and the door still keeps out whom it does.
#[test]
fn on_the_ground_floor_a_member_calls_anyone_in_the_building() {
    let mut house = House::new();
    house.invite("deniz", "desk");
    house.join("deniz", "desk");
    house.person("ece", false);
    house.person("mert", false);
    house.person("suna", false);
    for (action, name) in [(ModAction::Ban, "ece"), (ModAction::Mute, "suna")] {
        house
            .hub
            .moderate("desk", action, name, &house.master())
            .unwrap();
    }
    let mert = house.people["mert"].member.clone();
    house.hub.set_member_suspended(&mert, true, "away").unwrap();
    house.quiet();
    let room = || "desk".to_string();
    house.send("deniz", AudioClientFrame::MeetingCallable { room: room() });
    let heard = house.heard("deniz");
    let everyone = ["Master", "ada", "kerem", "lale"].map(|name| (name.to_string(), false));
    assert_eq!(names(&heard[0]), everyone);
    let fields: Vec<&String> = heard[0]["people"][0].as_object().unwrap().keys().collect();
    assert_eq!(fields, ["calling", "name", "principal_id", "seated"]);
    // lale shares no loca and no Floor with deniz.
    let call = |house: &House, name: &str| {
        let principal = house.people[name].principal.clone();
        let room = room();
        house.send("deniz", AudioClientFrame::MeetingCall { room, principal });
    };
    call(&house, "lale");
    assert_eq!(house.state("deniz").as_deref(), Some("ringing"));
    let ring = house.ring_of("lale");
    house.accept("lale", &ring);
    assert_eq!(house.heard("lale")[0]["t"], "meeting_call_accepted");
    for name in ["ece", "mert", "suna"] {
        call(&house, name);
        assert_eq!(house.refused("deniz").as_deref(), Some("forbidden"));
    }
}

#[test]
fn a_ring_reaches_every_device_and_tells_the_locas_name_alone() {
    let mut house = House::running();
    let token = house.people["ada"].token.clone();
    let second = socket(&house.hub, &token);
    house.people.get_mut("ada").unwrap().sockets.push(second);
    house.call("deniz", "ada");
    assert_eq!(house.state("deniz").as_deref(), Some("ringing"));
    let (first, second) = (house.heard_at("ada", 0), house.heard_at("ada", 1));
    assert_eq!(first, second);
    let ring = first[0].as_object().unwrap();
    let mut keys: Vec<&str> = ring.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["caller", "left_ms", "loca", "ring", "t"]);
    assert_eq!(ring["loca"], LOCA);
    assert_eq!(ring["caller"]["name"], "deniz");
    assert_eq!(ring["left_ms"], RING_TIMEOUT_MS);
    assert!(!house.seated("ada"), "a ring gives no seat");
    assert!(house.lines().is_empty());
}

#[test]
fn accepting_gives_the_seat_and_its_line_and_the_way_in() {
    let mut house = House::running();
    let token = house.people["ada"].token.clone();
    let second = socket(&house.hub, &token);
    house.people.get_mut("ada").unwrap().sockets.push(second);
    let ring = house.ringing("ada");
    house.quiet();
    house.accept("ada", &ring);
    let heard = house.heard("ada");
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0]["t"], "meeting_call_accepted");
    assert_eq!(heard[0]["room"], LOCA);
    let other = house.heard_at("ada", 1);
    assert_eq!(other[0]["t"], "meeting_ring_ended");
    assert_eq!(other[0]["reason"], "answered_elsewhere");
    assert_eq!(house.state("deniz").as_deref(), Some("accepted"));
    assert!(house.seated("ada"));
    assert_eq!(
        house.lines(),
        ["Meeting · @ada has a seat, called in by @deniz"]
    );
    let stored = house.hub.store.load_invites().unwrap();
    let invite = stored
        .iter()
        .find(|invite| invite.member_id == house.people["ada"].member)
        .unwrap();
    let issuer = format!("operator:{}", house.people["deniz"].principal);
    assert_eq!(invite.issued_by, issuer);
    // The second device is late: nothing of it is taken.
    house.send_from("ada", 1, AudioClientFrame::MeetingCallAccept { ring });
    assert_eq!(house.heard_at("ada", 1)[0]["reason"], "gone");
    assert_eq!(house.lines().len(), 1);
    house.join("ada", LOCA);
    assert_eq!(house.state("deniz").as_deref(), Some("joined"));
    assert_eq!(house.rings(), 0);
}

/// The Floor's door already shows them the meeting: answering keeps it shown.
#[test]
fn accepting_does_not_take_the_meeting_from_the_page_that_shows_it() {
    let mut house = House::running();
    house.sweep();
    let ring = house.ringing("ada");
    house.sweep();
    let shown = |house: &mut House| {
        let rx = &mut house.people.get_mut("ada").unwrap().sockets[0].1;
        let mut last = None;
        while let Ok(frame) = rx.try_recv() {
            let frame = serde_json::to_value(&frame).unwrap();
            if frame["t"] == "meetings" {
                last = Some(frame["rooms"].as_array().unwrap().len());
            }
        }
        last
    };
    shown(&mut house);
    house.accept("ada", &ring);
    house
        .hub
        .send_meeting_summaries(&mut house.hub.audio_lock(), None);
    assert_ne!(shown(&mut house), Some(0));
}

#[test]
fn someone_with_a_seat_is_called_without_a_new_one_or_a_line() {
    let mut house = House::running();
    let before = house.hub.store.load_invites().unwrap().len();
    let ring = house.ringing("kerem");
    house.accept("kerem", &ring);
    assert_eq!(house.heard("kerem")[0]["t"], "meeting_call_accepted");
    assert_eq!(house.hub.store.load_invites().unwrap().len(), before);
    assert!(house.lines().is_empty());
    house.join("kerem", LOCA);
}

#[test]
fn a_decline_leaves_nothing_and_holds_for_a_while() {
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.quiet();
    house.decline("ada", &ring);
    assert_eq!(house.heard("ada")[0]["reason"], "declined");
    assert_eq!(house.state("deniz").as_deref(), Some("declined"));
    house.nothing_left("ada");
    // Again at once, by anyone of this meeting: declined, and nothing rings.
    house.join("kerem", LOCA);
    house.quiet();
    for caller in ["deniz", "kerem"] {
        house.call(caller, "ada");
        assert_eq!(house.state(caller).as_deref(), Some("declined"));
    }
    assert!(house.heard("ada").is_empty());
    house.pass(DECLINED_MS);
    house.ringing("ada");
}

/// Ending the meeting and starting it again is no way around a decline.
#[test]
fn a_decline_holds_in_the_locas_next_meeting() {
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.decline("ada", &ring);
    let room = LOCA.to_string();
    let unload = false;
    house.send("deniz", AudioClientFrame::MeetingLeave { room, unload });
    house.join("deniz", LOCA);
    house.quiet();
    house.call("deniz", "ada");
    assert_eq!(house.state("deniz").as_deref(), Some("declined"));
    assert!(house.heard("ada").is_empty());
}

/// The end of a ring can be lost with a channel that dropped: the page's
/// Cancel is answered all the same, and the list says who rings.
#[test]
fn a_cancel_that_finds_no_ring_is_answered_and_the_list_says_who_rings() {
    let mut house = House::running();
    let principal = house.people["ada"].principal.clone();
    let cancel = |house: &House, principal: &str| {
        let (room, principal) = (LOCA.into(), principal.into());
        house.send(
            "deniz",
            AudioClientFrame::MeetingCallCancel { room, principal },
        );
    };
    cancel(&house, &principal);
    let heard = house.heard("deniz");
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0]["state"], "cancelled");
    assert_eq!(heard[0]["principal"], principal.as_str());
    cancel(&house, "<b>no id</b>");
    assert!(house.heard("deniz").is_empty());
    let calling = |house: &mut House| {
        let people = list(house, "deniz")["people"].clone();
        let ada = people.as_array().unwrap().iter();
        let ada = ada.filter(|p| p["name"] == "ada").map(|p| &p["calling"]);
        ada.map(|calling| calling == true).collect::<Vec<bool>>()
    };
    let ring = house.ringing("ada");
    house.quiet();
    assert_eq!(calling(&mut house), [true]);
    house.accept("ada", &ring);
    house.quiet();
    // On their way: nothing rings, and a late Cancel takes nothing back.
    house.pass(LIST_EVERY_MS);
    assert_eq!(calling(&mut house), [false]);
    cancel(&house, &principal);
    assert!(house.heard("deniz").is_empty());
    assert_eq!(house.rings(), 1);
}

/// What ends a ring that nobody answered: what is done, what the person
/// called hears, and what the caller hears.
type Ends = (
    &'static str,
    fn(&mut House),
    &'static str,
    Option<&'static str>,
);

#[test]
fn every_end_of_a_ring_leaves_no_seat_and_no_line() {
    let ends: Vec<Ends> = vec![
        (
            "nobody answers",
            |house| house.pass(RING_TIMEOUT_MS),
            "timeout",
            Some("no_answer"),
        ),
        (
            "the caller cancels",
            |house| {
                let principal = house.people["ada"].principal.clone();
                let room = LOCA.into();
                house.send(
                    "deniz",
                    AudioClientFrame::MeetingCallCancel { room, principal },
                );
            },
            "cancelled",
            Some("cancelled"),
        ),
        (
            "the caller leaves",
            |house| {
                let room = LOCA.into();
                house.send(
                    "deniz",
                    AudioClientFrame::MeetingLeave {
                        room,
                        unload: false,
                    },
                );
            },
            "cancelled",
            None,
        ),
        (
            "the meeting ends",
            |house| {
                let mut audio = house.hub.audio.lock_or_recover();
                let now = audio.meeting.now(house.hub.now());
                let out = audio.meeting.book.end(now, LOCA, None).unwrap();
                house.hub.meeting_deliver(&mut audio, out);
            },
            "ended",
            None,
        ),
        (
            "the switch goes off",
            |house| {
                house
                    .hub
                    .edit_extensions(
                        LOCA,
                        ExtensionEdit::Remove("meeting"),
                        "master",
                        SenderType::User,
                    )
                    .unwrap();
            },
            "unavailable",
            Some("no_answer"),
        ),
        (
            "they leave the Floor",
            |house| {
                let ada = house.people["ada"].principal.clone();
                house
                    .hub
                    .remove_group_member(&house.floor, &ada, &house.master())
                    .unwrap();
            },
            "unavailable",
            Some("no_answer"),
        ),
        (
            "they are banned from the loca",
            |house| {
                house
                    .hub
                    .moderate(LOCA, ModAction::Ban, "ada", &house.master())
                    .unwrap();
            },
            "unavailable",
            Some("no_answer"),
        ),
        (
            "they are suspended from the Building",
            |house| {
                let member = house.people["ada"].member.clone();
                house
                    .hub
                    .set_member_suspended(&member, true, "away")
                    .unwrap();
            },
            "unavailable",
            Some("no_answer"),
        ),
        (
            "the loca closes",
            |house| {
                let mut rooms = house.hub.rooms.lock_or_recover();
                rooms.get_mut(LOCA).unwrap().settings.archived = true;
            },
            "unavailable",
            Some("no_answer"),
        ),
    ];
    for (what, end, reason, state) in ends {
        let mut house = House::running();
        // kerem keeps the meeting on when deniz leaves it.
        house.join("kerem", LOCA);
        house.quiet();
        house.ringing("ada");
        house.quiet();
        end(&mut house);
        house.sweep();
        let heard = house.heard("ada");
        assert_eq!(heard.len(), 1, "{what}: {heard:?}");
        assert_eq!(heard[0]["t"], "meeting_ring_ended", "{what}");
        assert_eq!(heard[0]["reason"], reason, "{what}");
        assert_eq!(house.state("deniz").as_deref(), state, "{what}");
        house.nothing_left("ada");
    }
}

#[test]
fn a_suspended_person_and_one_with_no_device_open_do_not_ring() {
    let mut house = House::running();
    let ada = house.people["ada"].member.clone();
    house.ringing("ada");
    house.hub.set_member_suspended(&ada, true, "away").unwrap();
    house.hub.audio.lock_or_recover().last_sweep = None;
    house.hub.audio.lock_or_recover().last_socket_sweep = None;
    house.hub.audio_sweep();
    house.nothing_left("ada");
    house.quiet();
    house.call("deniz", "ada");
    assert_eq!(house.refused("deniz").as_deref(), Some("forbidden"));
    // kerem's last page goes while it rings, then there is none to ring.
    house.ringing("kerem");
    house.quiet();
    let device = house.people["kerem"].sockets[0].0;
    house.hub.audio_disconnect(device);
    assert_eq!(house.state("deniz").as_deref(), Some("away"));
    house.call("deniz", "kerem");
    assert_eq!(house.state("deniz").as_deref(), Some("away"));
    assert_eq!(house.rings(), 0);
}

#[test]
fn a_right_lost_between_the_accepts_reads_and_its_seat_gives_none() {
    /// With the Hub, the Floor and ada's principal.
    type Step = fn(&Hub, &str, &str);
    let steps: Vec<(&str, Step, &str)> = vec![
        (
            "a ban",
            |hub, _, _| {
                let master = hub.resolve_authority(Some(ROOT), None);
                hub.moderate(LOCA, ModAction::Ban, "ada", &master).unwrap();
            },
            "unavailable",
        ),
        (
            "out of the Floor",
            |hub, floor, ada| {
                let master = hub.resolve_authority(Some(ROOT), None);
                hub.remove_group_member(floor, ada, &master).unwrap();
            },
            "unavailable",
        ),
        (
            "the switch off",
            |hub, _, _| {
                let off = ExtensionEdit::Remove("meeting");
                hub.edit_extensions(LOCA, off, "master", SenderType::User)
                    .unwrap();
            },
            "unavailable",
        ),
    ];
    for (what, step, reason) in steps {
        let mut house = House::running();
        let ring = house.ringing("ada");
        house.quiet();
        let (floor, ada) = (house.floor.clone(), house.people["ada"].principal.clone());
        house.between(move |hub| step(hub, &floor, &ada));
        house.accept("ada", &ring);
        let heard = house.heard("ada");
        assert_eq!(heard.len(), 1, "{what}: {heard:?}");
        assert_eq!(heard[0]["t"], "meeting_ring_ended", "{what}");
        assert_eq!(heard[0]["reason"], reason, "{what}");
        house.nothing_left("ada");
    }
}

/// The mint asks the door again under the lock a ban takes: one that landed
/// after the accept's last check leaves no seat behind.
#[test]
fn a_seat_said_in_the_loca_is_not_minted_for_someone_banned_meanwhile() {
    for action in [ModAction::Ban, ModAction::Mute] {
        let house = House::running();
        let member = house
            .hub
            .member_by_id(&house.people["ada"].member)
            .expect("ada is a member");
        house
            .hub
            .moderate(LOCA, action, "ada", &house.master())
            .unwrap();
        let line = Some("a line".to_string());
        let minted = house.hub.mint_seat(&member, LOCA, "master", line);
        assert_eq!(minted.err(), Some(InviteError::NotInGroup));
        assert!(!house.seated("ada"));
        assert!(house.lines().is_empty());
    }
}

#[test]
fn an_accept_that_meets_the_callers_leave_or_the_other_devices_no_gives_nothing() {
    // The caller leaves between the reads and the lock.
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.quiet();
    let deniz = house.people["deniz"].sockets[0].0;
    house.between(move |hub| {
        hub.audio_frame(
            deniz,
            AudioClientFrame::MeetingLeave {
                room: LOCA.into(),
                unload: false,
            },
        );
    });
    house.accept("ada", &ring);
    let reasons: Vec<Value> = house
        .heard("ada")
        .iter()
        .map(|frame| frame["reason"].clone())
        .collect();
    assert_eq!(
        reasons,
        ["ended", "gone"],
        "told once, then the late answer"
    );
    house.nothing_left("ada");
    // Their other device declines in between.
    let mut house = House::running();
    let token = house.people["ada"].token.clone();
    let second = socket(&house.hub, &token);
    let other = second.0;
    house.people.get_mut("ada").unwrap().sockets.push(second);
    let ring = house.ringing("ada");
    house.quiet();
    let said = ring.clone();
    house.between(move |hub| {
        hub.audio_frame(
            other,
            AudioClientFrame::MeetingCallDecline { ring: said.clone() },
        );
    });
    house.accept("ada", &ring);
    assert_eq!(house.state("deniz").as_deref(), Some("declined"));
    house.nothing_left("ada");
}

#[test]
fn full_is_said_before_ringing_and_again_at_the_accept() {
    let mut house = House::running();
    house.fill(12);
    house.call("deniz", "ada");
    assert_eq!(house.refused("deniz").as_deref(), Some("full"));
    assert!(house.heard("ada").is_empty());
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.quiet();
    house.fill(12);
    house.accept("ada", &ring);
    assert_eq!(house.heard("ada")[0]["reason"], "full");
    assert_eq!(house.state("deniz").as_deref(), Some("full"));
    house.nothing_left("ada");
}

#[test]
fn the_place_of_someone_who_accepted_is_held_until_their_page_comes() {
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.accept("ada", &ring);
    house.fill(11);
    house.quiet();
    // The twelfth place is ada's.
    seat_in_loca(&house.hub, LOCA, &house.people["kerem"].token);
    house.send("kerem", super::hub::join(LOCA));
    assert_eq!(house.refused("kerem").as_deref(), Some("full"));
    house.join("ada", LOCA);
    // A page that never comes holds it for a while only; the seat stays.
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.accept("ada", &ring);
    house.fill(11);
    house.quiet();
    house.pass(TAKEN_MS);
    house.join("kerem", LOCA);
    assert!(house.seated("ada"));
}

#[test]
fn a_loca_with_no_free_seat_calls_only_those_who_have_one() {
    let mut house = House::running();
    {
        let mut rooms = house.hub.rooms.lock_or_recover();
        rooms.get_mut(LOCA).unwrap().settings.seats = Some(2);
    }
    assert_eq!(house.hub.room_capacity(LOCA), 2);
    let shown = list(&mut house, "deniz");
    assert_eq!(names(&shown), [("kerem".to_string(), true)]);
    assert_eq!(shown["seats_full"], true);
    house.call("deniz", "ada");
    assert_eq!(house.refused("deniz").as_deref(), Some("no_seat"));
    house.ringing("kerem");
}

#[test]
fn someone_in_a_call_in_another_meeting_or_already_rung_is_busy() {
    let mut house = House::running();
    // Rung by kerem already: deniz's call is a second caller's.
    house.join("kerem", LOCA);
    house.quiet();
    house.call("kerem", "ada");
    house.ring_of("ada");
    house.call("deniz", "ada");
    assert_eq!(house.state("deniz").as_deref(), Some("busy"));
    assert!(house.heard("ada").is_empty(), "one ring at a time");
    assert_eq!(house.rings(), 1);
    // In another meeting.
    let mut house = House::running();
    house.invite("ada", "desk");
    house.join("ada", "desk");
    house.quiet();
    house.call("deniz", "ada");
    assert_eq!(house.state("deniz").as_deref(), Some("busy"));
    // In a Birebir call, still ringing.
    let mut house = House::running();
    house.invite("kerem", "desk");
    house.invite("ada", "desk");
    let kerem = house
        .hub
        .session_identity(Some(&house.people["kerem"].token))
        .unwrap();
    let (dm, _) = house.hub.open_dm(&kerem, "ada").unwrap();
    house.send("kerem", AudioClientFrame::Invite { room: dm.room });
    house.quiet();
    house.call("deniz", "ada");
    assert_eq!(house.state("deniz").as_deref(), Some("busy"));
    assert_eq!(house.rings(), 0);
}

#[test]
fn a_person_being_called_into_a_meeting_is_busy_for_a_birebir_call() {
    let mut house = House::running();
    house.invite("ada", "desk");
    house.invite("kerem", "desk");
    house.ringing("ada");
    let kerem = house
        .hub
        .session_identity(Some(&house.people["kerem"].token))
        .unwrap();
    let (dm, _) = house.hub.open_dm(&kerem, "ada").unwrap();
    house.send("kerem", AudioClientFrame::Invite { room: dm.room });
    let (_, rx) = &mut house.people.get_mut("kerem").unwrap().sockets[0];
    let mut told = Vec::new();
    while let Ok(frame) = rx.try_recv() {
        told.push(frame);
    }
    assert!(told
        .iter()
        .any(|frame| matches!(frame, AudioServerFrame::Error { code: "busy", .. })));
    assert!(house.heard("ada").is_empty());
}

/// The one being called presses a phone themselves: refused, and the person
/// they meant reads no missed call, as nothing rang there.
#[test]
fn a_person_being_called_into_a_meeting_places_no_call_and_leaves_no_line() {
    let mut house = House::running();
    house.invite("ada", "desk");
    house.invite("kerem", "desk");
    let ada = house
        .hub
        .session_identity(Some(&house.people["ada"].token))
        .unwrap();
    let (dm, _) = house.hub.open_dm(&ada, "kerem").unwrap();
    let ring = house.ringing("ada");
    let refused = |house: &mut House| {
        house.quiet();
        let room = dm.room.clone();
        house.send("ada", AudioClientFrame::Invite { room });
        let (_, rx) = &mut house.people.get_mut("ada").unwrap().sockets[0];
        let frame = rx.try_recv().expect("an answer");
        assert!(matches!(
            frame,
            AudioServerFrame::Error { code: "busy", .. }
        ));
        let rooms = house.hub.rooms.lock_or_recover();
        assert!(rooms.get(&dm.room).is_none_or(|r| r.history.is_empty()));
    };
    refused(&mut house);
    house.accept("ada", &ring);
    house.hub.audio_lock().invites.clear();
    refused(&mut house);
}

#[test]
fn a_meeting_rings_so_many_at_a_time_and_a_caller_tries_so_often() {
    let mut house = House::running();
    let more: [&'static str; 5] = ["berk", "cem", "ece", "filiz", "gul"];
    for name in more {
        house.person(name, true);
    }
    for name in &more[..RINGS_PER_MEETING] {
        house.call("deniz", name);
        assert_eq!(house.state("deniz").as_deref(), Some("ringing"));
    }
    house.call("deniz", more[RINGS_PER_MEETING]);
    assert_eq!(house.refused("deniz").as_deref(), Some("too_many"));
    assert!(house.heard(more[RINGS_PER_MEETING]).is_empty());
    let mut house = House::running();
    for _ in 0..TRIES_AT_ONE {
        house.call("deniz", "ada");
    }
    house.quiet();
    house.call("deniz", "ada");
    assert_eq!(house.refused("deniz").as_deref(), Some("rate"));
}

#[test]
fn only_someone_in_the_meeting_calls_and_only_the_person_called_answers() {
    let mut house = House::running();
    // Seated in the loca, not in the meeting; and in no loca at all.
    seat_in_loca(&house.hub, LOCA, &house.people["kerem"].token);
    for outsider in ["kerem", "lale"] {
        house.call(outsider, "ada");
        assert_eq!(house.refused(outsider).as_deref(), Some("not_seated"));
        house.send(
            outsider,
            AudioClientFrame::MeetingCallable { room: LOCA.into() },
        );
        assert_eq!(house.refused(outsider).as_deref(), Some("not_seated"));
    }
    let ring = house.ringing("ada");
    house.quiet();
    // Another person with the ring's id.
    house.accept("kerem", &ring);
    house.decline("lale", &ring);
    assert_eq!(house.heard("kerem")[0]["reason"], "gone");
    let principal = house.people["ada"].principal.clone();
    house.join("kerem", LOCA);
    house.send(
        "kerem",
        AudioClientFrame::MeetingCallCancel {
            room: LOCA.into(),
            principal,
        },
    );
    assert_eq!(house.rings(), 1, "another's ring is not theirs to stop");
    assert!(house.heard("ada").is_empty());
}

#[test]
fn someone_removed_from_this_meeting_is_not_called_back_into_it() {
    let mut house = House::running();
    house.join("kerem", LOCA);
    {
        let mut audio = house.hub.audio.lock_or_recover();
        let now = audio.meeting.now(house.hub.now());
        let kerem = house.people["kerem"].principal.clone();
        let out = house
            .hub
            .meeting_evict(&mut audio, now, LOCA, &kerem, "master")
            .map_err(|refusal| refusal.code())
            .unwrap();
        house.hub.meeting_deliver(&mut audio, out);
    }
    house.quiet();
    assert_eq!(
        names(&list(&mut house, "deniz")),
        [("ada".to_string(), false)]
    );
    house.call("deniz", "kerem");
    assert_eq!(house.refused("deniz").as_deref(), Some("forbidden"));
}

#[test]
fn nothing_of_calling_answers_where_the_switch_is_off() {
    let mut house = House::running();
    let summary = |house: &House| {
        let mut audio = house.hub.audio.lock_or_recover();
        audio.meeting.view.due = true;
        drop(audio);
        sweep(&house.hub);
    };
    let calls = |house: &mut House| {
        let rx = &mut house.people.get_mut("deniz").unwrap().sockets[0].1;
        let mut last = None;
        while let Ok(frame) = rx.try_recv() {
            if let AudioServerFrame::Meetings { rooms } = frame {
                last = rooms.first().map(|room| room.calls);
            }
        }
        last
    };
    summary(&house);
    assert_eq!(calls(&mut house), Some(true));
    let off = ExtensionEdit::Remove("meeting");
    house
        .hub
        .edit_extensions(LOCA, off, "master", SenderType::User)
        .unwrap();
    house.pass(3_000);
    summary(&house);
    assert_eq!(calls(&mut house), Some(false), "the page hides its key");
    house.call("deniz", "ada");
    assert_eq!(house.refused("deniz").as_deref(), Some("off"));
    house.send(
        "deniz",
        AudioClientFrame::MeetingCallable { room: LOCA.into() },
    );
    assert_eq!(house.refused("deniz").as_deref(), Some("off"));
}

#[test]
fn an_answer_to_a_ring_from_before_a_restart_is_gone_and_gives_nothing() {
    let mut house = House::running();
    let ring = house.ringing("ada");
    house.quiet();
    house.hub.audio.lock_or_recover().meeting.rings = Default::default();
    house.accept("ada", &ring);
    let heard = house.heard("ada");
    assert_eq!(heard[0]["reason"], "gone");
    house.nothing_left("ada");
    // An id this server never makes is not repeated back.
    house.accept("ada", "<b>x</b>");
    assert!(house.heard("ada").is_empty());
}

#[test]
fn a_page_confined_to_another_loca_does_not_ring() {
    let mut house = House::running();
    let hash = crate::store::secret_hash(&house.people["ada"].token);
    let bind = |loca: Option<&str>| {
        let mut sessions = house.hub.sessions.lock_or_recover();
        sessions.get_mut(&hash).unwrap().loca = loca.map(str::to_string);
    };
    bind(Some("desk"));
    house.call("deniz", "ada");
    bind(Some(LOCA));
    house.call("deniz", "ada");
    let states: Vec<Value> = house
        .heard("deniz")
        .iter()
        .map(|frame| frame["state"].clone())
        .collect();
    assert_eq!(states, ["away", "ringing"]);
}

#[test]
fn the_master_is_called_by_rank_on_their_seat_and_no_seat_is_given() {
    let mut house = House::new();
    house.invite("deniz", "desk");
    house.join("deniz", "desk");
    let principal = house.rank("boss", ROOT);
    seat_in_loca(&house.hub, "lobby", &house.people["boss"].token);
    house.quiet();
    let before = house.hub.store.load_invites().unwrap().len();
    house.send(
        "deniz",
        AudioClientFrame::MeetingCall {
            room: "desk".into(),
            principal,
        },
    );
    let ring = house.ring_of("boss");
    house.accept("boss", &ring);
    assert_eq!(house.heard("boss")[0]["t"], "meeting_call_accepted");
    assert_eq!(house.hub.store.load_invites().unwrap().len(), before);
    house.join("boss", "desk");
    // A loca of a Floor they are not on, with no seat of theirs there.
    let mut house = House::running();
    let token = super::hub::master_session(&house.hub);
    let identity = house.hub.session_identity(Some(&token)).unwrap();
    seat_in_loca(&house.hub, "lobby", &token);
    house.call_id("deniz", &identity.principal_id.unwrap());
    assert_eq!(house.refused("deniz").as_deref(), Some("forbidden"));
}

#[test]
fn an_agent_is_never_called_by_its_id_and_care_calls_only_the_ranks() {
    let mut house = House::running();
    let (agent, _) = house
        .hub
        .admit_member_once("robo", "agent", "master")
        .unwrap();
    let agent = agent.principal_id.unwrap();
    house
        .hub
        .add_group_member(&house.floor, &agent, &house.master())
        .unwrap();
    house.call_id("deniz", &agent);
    assert_eq!(house.refused("deniz").as_deref(), Some("forbidden"));
    // Care, the ranks' own room.
    house.rank("boss", ROOT);
    let key = house.hub.add_smaster("mira").unwrap();
    house.rank("mira", &key);
    house
        .hub
        .edit_extensions(
            "iye",
            ExtensionEdit::Add("meeting"),
            "master",
            SenderType::User,
        )
        .unwrap();
    house.join("boss", "iye");
    house.quiet();
    house.send(
        "boss",
        AudioClientFrame::MeetingCallable { room: "iye".into() },
    );
    assert_eq!(
        names(&house.heard("boss")[0]),
        [("mira".to_string(), false)]
    );
    let principal = house.people["ada"].principal.clone();
    house.send(
        "boss",
        AudioClientFrame::MeetingCall {
            room: "iye".into(),
            principal,
        },
    );
    assert_eq!(house.refused("boss").as_deref(), Some("forbidden"));
    assert!(house.heard("ada").is_empty());
}
