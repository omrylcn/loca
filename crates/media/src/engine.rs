//! The media loop: one task on one thread owns every call, the demux and the sockets.
//!
//! It takes datagrams, timer ticks, control frames and TCP events one at a time.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use protocol::media::{CallId, CallSeats, FromMedia, SeatLink, SeatSummary};
use str0m::net::{Protocol, Receive};
use str0m::Input;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

use crate::call::{Call, Counts, Outcome};
use crate::control::{Controller, Hello};
use crate::demux::{Demux, SeatKey};
use crate::lag::LagMeter;
use crate::net::Net;
use crate::seat::SeatFault;
use crate::status::Status;
use crate::tap::TapOut;
use crate::tcp::TcpEvent;
use crate::wakes::Wakes;
use crate::DATAGRAM_BYTES;

/// How often unclaimed ICE-TCP connections are looked at.
const HOUSEKEEPING_EVERY: Duration = Duration::from_secs(1);

pub(crate) enum Event {
    Hello(Hello),
    Control {
        link: u64,
        msg: protocol::media::ToMedia,
    },
    ControlGone {
        link: u64,
        why: String,
    },
    Status(oneshot::Sender<Status>),
    /// A tap reader connected; its queue.
    TapReader(mpsc::Sender<Vec<u8>>),
}

/// What the media port brought: a UDP datagram, or an event of an ICE-TCP connection.
enum Data {
    Udp(std::io::Result<(usize, std::net::SocketAddr)>),
    Tcp(TcpEvent),
}

pub(crate) struct Engine {
    pub(crate) calls: HashMap<CallId, Call>,
    /// Each call by when it next needs a tick.
    wakes: Wakes,
    /// When unclaimed ICE-TCP connections are next looked at.
    housekeeping: Instant,
    /// How long an admitted seat may take to connect before it is lost.
    connect_within: Duration,
    /// How long a call may hold no seat before it is closed.
    empty_call_for: Duration,
    empty_calls_closed: u64,
    lag: LagMeter,
    /// Offers made since start: the next offer's `n`, unique across every call and seat, so an answer
    /// to an offer of an earlier call of the same id can never match.
    pub(crate) offers: u32,
    pub(crate) demux: Demux,
    pub(crate) net: Net,
    pub(crate) control: Controller,
    pub(crate) counts: Counts,
    pub(crate) tap: TapOut,
    pub(crate) media_boot: u64,
    discarded: u64,
    tcp_refused: u64,
    panics: u64,
    receive_errors: u64,
    started: Instant,
}

impl Engine {
    pub(crate) fn new(net: Net, settings: &crate::Settings) -> Self {
        let media_boot = fastrand::u64(..);
        Engine {
            calls: HashMap::new(),
            wakes: Wakes::default(),
            housekeeping: Instant::now(),
            connect_within: settings.connect_within,
            empty_call_for: settings.empty_call_for,
            empty_calls_closed: 0,
            lag: LagMeter::new(Instant::now()),
            offers: 0,
            demux: Demux::default(),
            net,
            control: Controller::new(settings.orphan_after),
            counts: Counts::default(),
            tap: TapOut::new(media_boot),
            media_boot,
            discarded: 0,
            tcp_refused: 0,
            panics: 0,
            receive_errors: 0,
            started: Instant::now(),
        }
    }

    /// Runs until `shutdown` resolves or every event sender is gone. Room-server's word (and the status
    /// socket) is taken before anything strangers send, and a due timer before more data, so neither a
    /// flood on the media port nor a backlog of TCP frames delays a `drop` or a `muted`.
    pub(crate) async fn run(
        mut self,
        udp: Arc<UdpSocket>,
        mut events: mpsc::Receiver<Event>,
        mut tcp: mpsc::Receiver<TcpEvent>,
        shutdown: impl std::future::Future<Output = ()>,
    ) {
        let mut buf = vec![0u8; DATAGRAM_BYTES];
        tokio::pin!(shutdown);
        loop {
            let wake = self.next_wake();
            tokio::select! {
                biased;
                _ = &mut shutdown => return,
                event = events.recv() => match event {
                    Some(event) => self.event(event, Instant::now()),
                    None => return,
                },
                _ = tokio::time::sleep_until(wake.into()) => {}
                data = next_data(&udp, &mut buf, &mut tcp) => match data {
                    Some(Data::Udp(Ok((len, src)))) => {
                        self.datagram(Protocol::Udp, src, &buf[..len], Instant::now())
                    }
                    Some(Data::Udp(Err(e))) => self.receive_error(e),
                    Some(Data::Tcp(event)) => self.tcp_event(event),
                    None => return,
                },
            }
            let now = Instant::now();
            if now >= wake {
                self.lag.record(wake, now);
                self.tick(now);
            }
        }
    }

    fn next_wake(&self) -> Instant {
        let calls = self.wakes.next().into_iter();
        calls
            .chain(self.control.orphan_at())
            .fold(self.housekeeping, Instant::min)
    }

    /// Puts `call` back in the index at its earliest due timer, after anything touched it.
    pub(crate) fn rewake(&mut self, call: &CallId) {
        let (connect_within, empty_call_for) = (self.connect_within, self.empty_call_for);
        let at = self.calls.get_mut(call).and_then(|c| {
            c.note_seats(Instant::now());
            c.next_wake(connect_within, empty_call_for)
        });
        self.wakes.set(call, at);
    }

    fn receive_error(&mut self, e: std::io::Error) {
        self.receive_errors += 1;
        if self.receive_errors.is_power_of_two() {
            eprintln!(
                "loca-media: UDP receive failed ({} so far): {e}",
                self.receive_errors
            );
        }
    }

    fn event(&mut self, event: Event, now: Instant) {
        match event {
            Event::Hello(hello) => {
                let reply = self.hello_reply();
                let link = hello.link;
                self.control.hello(hello, reply);
                if self.control.is_link(link) {
                    self.tell_pauses(now);
                }
            }
            Event::Control { link, msg } => self.command(link, msg, now),
            Event::ControlGone { link, why } => self.control.gone(link, &why, now),
            Event::Status(reply) => {
                // The status reader may have hung up; it asked for nothing else.
                let _gone = reply.send(self.status());
            }
            Event::TapReader(reader) => self.tap.attach(reader),
        }
    }

    fn tcp_event(&mut self, event: TcpEvent) {
        match event {
            TcpEvent::Open { peer, conn } => {
                if !self.net.tcp.open(peer, conn) {
                    self.tcp_refused += 1;
                }
            }
            TcpEvent::Data { peer, data, at } => self.datagram(Protocol::Tcp, peer, &data, at),
            TcpEvent::Closed { peer, id } => {
                if self.net.tcp.close_if(&peer, id) {
                    self.demux.forget_peer(&(Protocol::Tcp, peer));
                }
            }
        }
    }

    fn hello_reply(&self) -> FromMedia {
        let mut calls: Vec<CallSeats> = self
            .calls
            .iter()
            .map(|(call, c)| CallSeats {
                call: call.clone(),
                seats: c
                    .seats()
                    .map(|(seat, s)| SeatSummary {
                        seat,
                        connected: s.connected,
                        muted: s.muted(),
                    })
                    .collect(),
            })
            .collect();
        calls.sort_by(|a, b| a.call.cmp(&b.call));
        FromMedia::Hello {
            proto: protocol::media::MEDIA_PROTO,
            media_boot: self.media_boot,
            calls,
        }
    }

    fn datagram(
        &mut self,
        proto: Protocol,
        source: std::net::SocketAddr,
        data: &[u8],
        at: Instant,
    ) {
        let Ok(contents) = data.try_into() else {
            self.discarded += 1;
            return;
        };
        let input = Input::Receive(
            at,
            Receive {
                proto,
                source,
                destination: self.net.advertised,
                contents,
            },
        );
        let mut lost = Vec::new();
        let key = self
            .demux
            .route(&self.calls, (proto, source), (data, &input, at), &mut lost);
        for (key, fault) in lost {
            if let Some(call) = self.calls.get_mut(&key.call) {
                call.remove(key.seat);
            }
            self.seat_lost(&key.call, key.seat, fault, at);
            self.rewake(&key.call);
        }
        let Some(SeatKey { call, seat, .. }) = key else {
            self.discarded += 1;
            return;
        };
        if proto == Protocol::Tcp {
            self.net.tcp.claim(source);
        }
        let Some(target) = self.calls.get_mut(&call) else {
            return;
        };
        let out = target.deliver(seat, input, at, &mut self.net, &mut self.counts);
        self.report(&call, out, at);
        self.rewake(&call);
    }

    /// Ticks the calls whose timers are due, then, once a second, the ICE-TCP table; and the orphan
    /// rule.
    fn tick(&mut self, now: Instant) {
        for id in self.wakes.due(now) {
            let Some(call) = self.calls.get_mut(&id) else {
                continue;
            };
            let out = call.tick(now, self.connect_within, &mut self.net, &mut self.counts);
            self.report(&id, out, now);
            self.rewake(&id);
            let empty = self.calls.get(&id).and_then(Call::empty_since);
            if empty
                .is_some_and(|since| now.saturating_duration_since(since) >= self.empty_call_for)
            {
                eprintln!(
                    "loca-media: call {id} held no seat for {:?}: closed",
                    self.empty_call_for
                );
                self.close_call(&id);
                self.empty_calls_closed += 1;
            }
        }
        if now >= self.housekeeping {
            self.net.tcp.close_unclaimed(now);
            self.housekeeping = now + HOUSEKEEPING_EVERY;
        }
        if self.control.orphaned(now) {
            eprintln!(
                "loca-media: room-server gone too long: closing {} call(s)",
                self.calls.len()
            );
            let ids: Vec<CallId> = self.calls.keys().cloned().collect();
            for id in ids {
                self.close_call(&id);
            }
        }
    }

    /// Tells a room-server that has just come how every viewer's shared screen stands.
    fn tell_pauses(&mut self, now: Instant) {
        let told = self.calls.iter_mut();
        let told: Vec<_> = told
            .map(|(id, call)| (id.clone(), call.screen_pauses_afresh()))
            .collect();
        for (call, out) in told {
            self.report(&call, out, now);
        }
    }

    /// Tells room-server what a step of `call` changed, and hands the tap what it forwarded.
    pub(crate) fn report(&mut self, call: &CallId, out: Outcome, now: Instant) {
        if !out.copies.is_empty() {
            self.tap.copy(call, out.copies, crate::tap::now_ms());
        }
        for seat in out.connected {
            let msg = FromMedia::SeatState {
                call: call.clone(),
                seat,
                state: SeatLink::Connected,
            };
            self.control.send(msg, now);
        }
        let heeded = self.control.speaks_screen();
        for (seat, paused) in out.paused.into_iter().filter(|_| heeded) {
            let msg = FromMedia::ScreenPaused {
                call: call.clone(),
                seat,
                paused,
            };
            self.control.send(msg, now);
        }
        for (seat, fault) in out.lost {
            self.seat_lost(call, seat, fault, now);
        }
    }

    /// A seat ended on media's side: it is already out of its call; its addresses go and room-server hears.
    pub(crate) fn seat_lost(&mut self, call: &CallId, seat: u8, fault: SeatFault, now: Instant) {
        eprintln!("loca-media: call {call} seat {seat} lost: {fault}");
        if matches!(fault, SeatFault::Panicked) {
            self.panics += 1;
        }
        self.forget_seat(call, seat);
        self.control.send(
            FromMedia::SeatState {
                call: call.clone(),
                seat,
                state: SeatLink::Lost,
            },
            now,
        );
    }

    /// Forgets the addresses of every occupant `call`'s `seat` has had, closing their TCP connections; a
    /// tapped call's reader hears that the occupant left.
    pub(crate) fn forget_seat(&mut self, call: &CallId, seat: u8) {
        let held = self.calls.get(call);
        if held.is_some_and(|c| c.tapped) {
            self.tap.gone(call, seat);
        }
        let current = held.and_then(|c| c.seat(seat)).map(|s| s.n);
        let peers = self
            .demux
            .forget(|k| &k.call == call && k.seat == seat && Some(k.n) != current);
        self.close_peers(peers);
    }

    pub(crate) fn close_call(&mut self, call: &CallId) {
        if self.calls.remove(call).is_some_and(|c| c.tapped) {
            self.tap.closed(call);
        }
        self.wakes.set(call, None);
        let peers = self.demux.forget(|k| &k.call == call);
        self.close_peers(peers);
    }

    fn close_peers(&mut self, peers: Vec<crate::demux::Peer>) {
        for (proto, addr) in peers {
            if proto == Protocol::Tcp {
                self.net.tcp.close(&addr);
            }
        }
    }

    fn status(&mut self) -> Status {
        let loop_lag_ms = self.lag.worst(Instant::now()).as_millis() as u64;
        let seats = || self.calls.values().flat_map(Call::seats);
        Status {
            uptime_secs: self.started.elapsed().as_secs(),
            controller: self.control.connected(),
            calls: self.calls.len(),
            seats: seats().count(),
            seats_connected: seats().filter(|(_, s)| s.connected).count(),
            tcp_connections: self.net.tcp.len(),
            tcp_refused: self.tcp_refused,
            empty_calls_closed: self.empty_calls_closed,
            loop_lag_ms,
            routes: self.demux.len(),
            discarded: self.discarded,
            muted_drops: self.counts.muted_drops,
            ingress_drops: self.counts.ingress_drops,
            panics: self.panics,
            send_failures: self.net.send_failures,
            receive_errors: self.receive_errors,
            slot_misses: self.counts.slot_misses,
            screens: self.calls.values().filter(|c| c.sharer().is_some()).count(),
            screen_drops: self.counts.screen_drops,
            screen_holds: seats()
                .filter_map(|(_, s)| s.screen.as_ref())
                .map(|screen| screen.lane.holds)
                .sum(),
            tapped_calls: self.calls.values().filter(|c| c.tapped).count(),
            tap_clients: usize::from(self.tap.connected()),
            tap_copies: self.tap.copies,
            tap_drops: self.tap.drops,
            tap_refused: self.tap.refused,
        }
    }
}

/// The next thing the media port brings, UDP and ICE-TCP taken fairly; `None` once ICE-TCP has no
/// sender left.
async fn next_data(
    udp: &UdpSocket,
    buf: &mut [u8],
    tcp: &mut mpsc::Receiver<TcpEvent>,
) -> Option<Data> {
    tokio::select! {
        received = udp.recv_from(buf) => Some(Data::Udp(received)),
        event = tcp.recv() => event.map(Data::Tcp),
    }
}
