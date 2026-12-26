//! One call on one media process with a peer for each admitted seat, driven at the pace of real audio.
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use protocol::media::{CallId, FromMedia, ToMedia};

use super::media::unique;
use super::{deadline, Control, Media, Peer, PeerOpts, PACKET_EVERY};

pub(crate) struct Room {
    pub peers: Vec<Peer>,
    pub control: Control,
    /// Frames media sent after the handshake, in order.
    pub frames: Vec<FromMedia>,
    pub call: CallId,
    /// Seats whose peers stay quiet.
    pub silent: Vec<u8>,
    // Dropped last: the peers and the control connection go before media stops.
    pub media: Media,
    next_speak: Instant,
    // Dropped after media: the next room starts only once this one is gone.
    _turn: MutexGuard<'static, ()>,
}

/// One room at a time: rooms are paced like real audio, and rooms run side by side by the test
/// runner's threads starve each other's peers of CPU, which looks like packet loss and loop lag.
static ONE_ROOM_AT_A_TIME: Mutex<()> = Mutex::new(());

fn take_turn() -> MutexGuard<'static, ()> {
    ONE_ROOM_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Room {
    /// Media with one call of `cap` seats and UDP peers on seats `1..=peers`, all connected.
    pub(crate) fn open(peers: u8, cap: u8, orphan_after: Duration) -> Room {
        Room::open_with(
            cap,
            orphan_after,
            (1..=peers).map(|_| PeerOpts::default()).collect(),
        )
    }

    /// Media with one call of `cap` seats and one peer per entry of `peers`, on seats 1, 2, ..., all
    /// connected.
    pub(crate) fn open_with(cap: u8, orphan_after: Duration, peers: Vec<PeerOpts>) -> Room {
        let turn = take_turn();
        Room::open_in_turn(Media::start(orphan_after), cap, peers, turn)
    }

    /// [`Room::open_with`] on a media process already started.
    pub(crate) fn open_on(media: Media, cap: u8, peers: Vec<PeerOpts>) -> Room {
        Room::open_in_turn(media, cap, peers, take_turn())
    }

    fn open_in_turn(
        media: Media,
        cap: u8,
        peers: Vec<PeerOpts>,
        turn: MutexGuard<'static, ()>,
    ) -> Room {
        let (control, _) = media.control();
        let mut room = Room {
            peers: Vec::new(),
            control,
            frames: Vec::new(),
            call: CallId(unique("call")),
            silent: Vec::new(),
            media,
            next_speak: Instant::now(),
            _turn: turn,
        };
        room.control.send(&ToMedia::Open {
            call: room.call.clone(),
            cap,
        });
        for (seat, opts) in (1..).zip(peers) {
            let peer = room.admit_with(seat, opts);
            room.peers.push(peer);
        }
        room.run_until("every seat connected", Duration::from_secs(20), |r| {
            r.peers.iter().all(|p| p.connected)
        });
        room
    }

    /// Admits `seat` and returns a UDP peer that has answered its offer.
    pub(crate) fn admit(&mut self, seat: u8) -> Peer {
        self.admit_with(seat, PeerOpts::default())
    }

    pub(crate) fn admit_with(&mut self, seat: u8, opts: PeerOpts) -> Peer {
        self.control.send(&ToMedia::Admit {
            call: self.call.clone(),
            seat,
            muted: false,
            screen: opts.screen,
        });
        let by = deadline(Duration::from_secs(5));
        let (n, offer) = self
            .control
            .offer_in(&self.call, seat, by, &mut self.frames);
        let (peer, answer) = Peer::answer_with(seat, &offer, self.media.addr(), opts);
        self.control.send(&ToMedia::Answer {
            call: self.call.clone(),
            seat,
            n,
            sdp: answer,
        });
        peer
    }

    /// Takes `seat` away from its peer and gives it to a new one, as a leave and a join do.
    pub(crate) fn replace(&mut self, seat: u8, opts: PeerOpts) {
        self.send(ToMedia::Drop {
            call: self.call.clone(),
            seat,
        });
        self.peers.retain(|p| p.seat != seat);
        let peer = self.admit_with(seat, opts);
        self.peers.push(peer);
    }

    pub(crate) fn send(&mut self, msg: ToMedia) -> Instant {
        self.control.send(&msg);
        Instant::now()
    }

    pub(crate) fn peer(&self, seat: u8) -> &Peer {
        self.peers
            .iter()
            .find(|p| p.seat == seat)
            .expect("a peer on that seat")
    }

    pub(crate) fn peer_mut(&mut self, seat: u8) -> &mut Peer {
        self.peers
            .iter_mut()
            .find(|p| p.seat == seat)
            .expect("a peer on that seat")
    }

    /// Whether every connected peer has heard at least `n` packets from every other one sent after
    /// `after`.
    pub(crate) fn all_hear_all(&self, after: Instant, n: usize) -> bool {
        self.peers.iter().all(|me| {
            self.peers
                .iter()
                .filter(|o| o.seat != me.seat)
                .all(|o| me.heard_from_after(o, after) >= n)
        })
    }

    /// For a failure message: who is connected, and how much each seat heard from each other.
    pub(crate) fn summary(&self) -> String {
        let peers = self.peers.iter().map(|p| {
            let from: Vec<String> = self
                .peers
                .iter()
                .map(|o| format!("{}:{}", o.seat, p.heard_from(o)))
                .collect();
            format!(
                "seat {} connected {} sent {} heard [{}]",
                p.seat,
                p.connected,
                p.sent_at.len(),
                from.join(" ")
            )
        });
        format!(
            "{}; {:?}",
            peers.collect::<Vec<_>>().join("; "),
            self.media.status()
        )
    }

    /// Runs the peers, each speaking every 20 ms, until `done` holds; fails at `within`.
    pub(crate) fn run_until(
        &mut self,
        what: &str,
        within: Duration,
        mut done: impl FnMut(&Room) -> bool,
    ) {
        let by = deadline(within);
        loop {
            self.step();
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < by,
                "not reached within {within:?}: {what}; {}",
                self.summary()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// One round: every peer reads and ticks; every 20 ms every connected, unsilenced peer speaks.
    pub(crate) fn step(&mut self) {
        for peer in &mut self.peers {
            peer.pump();
        }
        if Instant::now() >= self.next_speak {
            self.next_speak = Instant::now() + PACKET_EVERY;
            for peer in self
                .peers
                .iter_mut()
                .filter(|p| p.connected && !self.silent.contains(&p.seat))
            {
                peer.speak();
            }
        }
        while let Some(frame) = self.control.try_next() {
            self.frames.push(frame);
        }
    }
}
