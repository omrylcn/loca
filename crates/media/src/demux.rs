//! Which admitted seat a datagram on the media port belongs to: an ICE check by its ufrag, anything else
//! by its source address.
//!
//! The address (the 5-tuple) is learned from a check that passed.
//!
//! Both lookups are one map read, so a stranger's datagram costs the same however many seats are held.
//! A seat holds at most a few addresses; a datagram no seat claims belongs to nobody.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use protocol::media::CallId;
use str0m::net::Protocol;
use str0m::Input;

use crate::call::Call;
use crate::seat::SeatFault;

/// One occupant of one seat: `n` tells a re-admitted seat from the connection it replaced.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SeatKey {
    pub call: CallId,
    pub seat: u8,
    pub n: u32,
}

pub(crate) type Peer = (Protocol, SocketAddr);

/// How long an address must have been silent before another seat may take it: longer than a browser's
/// consent checks (about every 5 s on the pair in use), so an address in use is never taken.
pub(crate) const STALE_AFTER: Duration = Duration::from_secs(30);
/// The most addresses one seat may be reached from: a browser's host, server-reflexive, relayed and TCP
/// candidates, twice over. A new one beyond that replaces the seat's stalest.
pub(crate) const MAX_ADDRESSES_PER_SEAT: usize = 8;

#[derive(Default)]
pub(crate) struct Demux {
    /// Each admitted occupant by the ICE ufrag of its offer.
    ufrags: HashMap<String, SeatKey>,
    routes: HashMap<Peer, Route>,
    per_seat: HashMap<SeatKey, usize>,
}

/// One learned address: whose it is, and when that seat last sent anything from it.
struct Route {
    key: SeatKey,
    last_seen: Instant,
}

/// The local part (before `:`) of the USERNAME of a STUN binding request, if `data` is one.
fn stun_ufrag(data: &[u8]) -> Option<&str> {
    if data.len() < 20 || data[0] >= 2 || data[4..8] != [0x21, 0x12, 0xa4, 0x42] {
        return None;
    }
    let mut at = 20;
    while at + 4 <= data.len() {
        let kind = u16::from_be_bytes([data[at], data[at + 1]]);
        let len = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        let value = data.get(at + 4..at + 4 + len)?;
        if kind == 0x0006 {
            let username = std::str::from_utf8(value).ok()?;
            return username.split(':').next();
        }
        at += 4 + len.div_ceil(4) * 4;
    }
    None
}

/// Whether `key` is a seat's current occupant.
fn is_live(calls: &HashMap<CallId, Call>, key: &SeatKey) -> bool {
    calls
        .get(&key.call)
        .and_then(|c| c.seat(key.seat))
        .is_some_and(|s| s.n == key.n)
}

impl Demux {
    pub(crate) fn admitted(&mut self, ufrag: String, key: SeatKey) {
        self.ufrags.insert(ufrag, key);
    }

    /// The seat `data` from `peer` belongs to. A check is routed by its ufrag and must pass that seat's
    /// integrity check; its address is then learned ([`Demux::learn`]). Anything else is routed only by
    /// an address already learned, which it keeps fresh. A seat that failed while being asked is added
    /// to `lost`.
    pub(crate) fn route(
        &mut self,
        calls: &HashMap<CallId, Call>,
        peer: Peer,
        packet: (&[u8], &Input, Instant),
        lost: &mut Vec<(SeatKey, SeatFault)>,
    ) -> Option<SeatKey> {
        let (data, input, at) = packet;
        let Some(ufrag) = stun_ufrag(data) else {
            let route = self.routes.get_mut(&peer)?;
            route.last_seen = route.last_seen.max(at);
            return Some(route.key.clone());
        };
        let key = self.ufrags.get(ufrag)?.clone();
        let seat = calls.get(&key.call)?.seat(key.seat)?;
        match seat.accepts(input) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(fault) => {
                lost.push((key, fault));
                return None;
            }
        }
        self.learn(peer, key.clone(), at, |held| is_live(calls, held))
            .then_some(key)
    }

    /// Learns that `peer` is `key`'s address, as of `now`; `false` when it may not be.
    ///
    /// An address another live seat has used within [`STALE_AFTER`] is not moved: a check for another
    /// seat from it is a spoofed source. One that seat stopped using longer ago (a relay port released,
    /// a carrier NAT port handed on) moves to its new holder. A seat at [`MAX_ADDRESSES_PER_SEAT`]
    /// gives up its stalest address for the new one, so a phone changing networks keeps its seat.
    fn learn(
        &mut self,
        peer: Peer,
        key: SeatKey,
        now: Instant,
        live: impl Fn(&SeatKey) -> bool,
    ) -> bool {
        if let Some(route) = self.routes.get_mut(&peer) {
            if route.key == key {
                route.last_seen = route.last_seen.max(now);
                return true;
            }
            if live(&route.key) && now.saturating_duration_since(route.last_seen) < STALE_AFTER {
                return false;
            }
        }
        self.forget_peer(&peer);
        if self.per_seat.get(&key).copied().unwrap_or(0) >= MAX_ADDRESSES_PER_SEAT {
            let stalest = self
                .routes
                .iter()
                .filter(|(_, route)| route.key == key)
                .min_by_key(|(_, route)| route.last_seen)
                .map(|(peer, _)| *peer);
            if let Some(stalest) = stalest {
                self.forget_peer(&stalest);
            }
        }
        *self.per_seat.entry(key.clone()).or_default() += 1;
        self.routes.insert(
            peer,
            Route {
                key,
                last_seen: now,
            },
        );
        true
    }

    /// Forgets every occupant `gone` names: its ufrag and its addresses, which are returned.
    pub(crate) fn forget(&mut self, gone: impl Fn(&SeatKey) -> bool) -> Vec<Peer> {
        self.ufrags.retain(|_, key| !gone(key));
        let peers: Vec<Peer> = self
            .routes
            .iter()
            .filter(|(_, route)| gone(&route.key))
            .map(|(peer, _)| *peer)
            .collect();
        for peer in &peers {
            self.forget_peer(peer);
        }
        peers
    }

    pub(crate) fn forget_peer(&mut self, peer: &Peer) {
        let Some(Route { key, .. }) = self.routes.remove(peer) else {
            return;
        };
        if let Some(learned) = self.per_seat.get_mut(&key) {
            *learned -= 1;
            if *learned == 0 {
                self.per_seat.remove(&key);
            }
        }
    }

    /// How many addresses are learned, over every seat.
    pub(crate) fn len(&self) -> usize {
        self.routes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::stun_ufrag;

    fn binding(attrs: &[(u16, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, value) in attrs {
            body.extend_from_slice(&kind.to_be_bytes());
            body.extend_from_slice(&(value.len() as u16).to_be_bytes());
            body.extend_from_slice(value);
            body.resize(body.len().div_ceil(4) * 4, 0);
        }
        let mut msg = vec![0, 1];
        msg.extend_from_slice(&(body.len() as u16).to_be_bytes());
        msg.extend_from_slice(&[0x21, 0x12, 0xa4, 0x42]);
        msg.extend_from_slice(&[7; 12]);
        msg.extend_from_slice(&body);
        msg
    }

    #[test]
    fn the_ufrag_is_read_from_a_binding_request_and_nothing_else() {
        let check = binding(&[(0x0024, &[0, 0, 0, 1]), (0x0006, b"abcd:wxyz")]);
        assert_eq!(stun_ufrag(&check), Some("abcd"));
        assert_eq!(stun_ufrag(&binding(&[(0x0024, &[0, 0, 0, 1])])), None);
        let mut cut = check.clone();
        cut.truncate(30);
        assert_eq!(stun_ufrag(&cut), None);
        let mut rtp = check;
        rtp[0] = 0x80;
        assert_eq!(stun_ufrag(&rtp), None);
        assert_eq!(stun_ufrag(&[0; 8]), None);
    }

    fn key(seat: u8) -> super::SeatKey {
        super::SeatKey {
            call: protocol::media::CallId("c".into()),
            seat,
            n: u32::from(seat),
        }
    }

    fn peer(port: u16) -> super::Peer {
        (
            str0m::net::Protocol::Udp,
            std::net::SocketAddr::from(([10, 0, 0, 1], port)),
        )
    }

    #[test]
    fn an_address_in_use_stays_with_its_seat_and_a_stale_one_moves() {
        use std::time::{Duration, Instant};
        let mut demux = super::Demux::default();
        let t0 = Instant::now();
        assert!(demux.learn(peer(1), key(1), t0, |_| true));
        let soon = t0 + super::STALE_AFTER - Duration::from_secs(1);
        assert!(
            !demux.learn(peer(1), key(2), soon, |_| true),
            "an address in use moved"
        );
        assert_eq!(demux.routes[&peer(1)].key, key(1));
        let later = t0 + super::STALE_AFTER + Duration::from_secs(1);
        assert!(
            demux.learn(peer(1), key(2), later, |_| true),
            "a stale address did not move"
        );
        assert_eq!(demux.routes[&peer(1)].key, key(2));
        assert_eq!(demux.per_seat.get(&key(1)), None);
    }

    #[test]
    fn at_the_cap_a_seat_gives_up_its_stalest_address() {
        use std::time::{Duration, Instant};
        let mut demux = super::Demux::default();
        let t0 = Instant::now();
        for port in 0..super::MAX_ADDRESSES_PER_SEAT as u16 {
            assert!(demux.learn(
                peer(port),
                key(1),
                t0 + Duration::from_secs(u64::from(port)),
                |_| true
            ));
        }
        let now = t0 + Duration::from_secs(60);
        assert!(
            demux.learn(peer(999), key(1), now, |_| true),
            "a new address was refused at the cap"
        );
        assert!(
            !demux.routes.contains_key(&peer(0)),
            "the stalest address was kept"
        );
        assert_eq!(demux.per_seat[&key(1)], super::MAX_ADDRESSES_PER_SEAT);
    }
}
