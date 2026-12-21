//! A seat's ingress budget: the packets and bytes per second media forwards from it, and the largest
//! payload.
//!
//! A modified client cannot spend the one thread or the others' downlink.
//!
//! The rates leave room for Opus at its top bitrate with 10 ms packets, and for a burst after a stall.
use std::time::Instant;

/// Opus sends at most 100 packets a second (10 ms frames); one fifth more for retransmitted bunches.
pub(crate) const PACKETS_PER_SEC: f64 = 120.0;
pub(crate) const PACKET_BURST: f64 = 60.0;
/// Opus tops out at 510 kbit/s, about 64 KB a second of payload.
pub(crate) const BYTES_PER_SEC: f64 = 80_000.0;
pub(crate) const BYTE_BURST: f64 = 32_000.0;
/// One Opus frame is at most 1,275 bytes; more is not audio. This cap also keeps a forwarded packet
/// (payload, RTP header, SRTP tag) inside str0m's 2,000-byte send buffer: raising it past about 1,950
/// would let a sender's payload overrun a receiver's buffer.
pub(crate) const MAX_PAYLOAD: usize = 1_500;

pub(crate) struct Ingress {
    packets: f64,
    bytes: f64,
    last: Instant,
}

impl Ingress {
    pub(crate) fn new(now: Instant) -> Self {
        Ingress {
            packets: PACKET_BURST,
            bytes: BYTE_BURST,
            last: now,
        }
    }

    /// Whether a payload of `len` bytes arriving at `now` is within the budget; it is spent if so.
    pub(crate) fn take(&mut self, len: usize, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = self.last.max(now);
        self.packets = (self.packets + elapsed * PACKETS_PER_SEC).min(PACKET_BURST);
        self.bytes = (self.bytes + elapsed * BYTES_PER_SEC).min(BYTE_BURST);
        if len > MAX_PAYLOAD || self.packets < 1.0 || self.bytes < len as f64 {
            return false;
        }
        self.packets -= 1.0;
        self.bytes -= len as f64;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_burst_then_the_rate() {
        let t0 = Instant::now();
        let mut ingress = Ingress::new(t0);
        let burst = (0..1000).filter(|_| ingress.take(60, t0)).count();
        assert_eq!(burst, PACKET_BURST as usize);
        let one_second = (1..=1000)
            .filter(|i| ingress.take(60, t0 + Duration::from_millis(*i)))
            .count();
        assert_eq!(one_second, PACKETS_PER_SEC as usize);
    }

    #[test]
    fn bytes_and_size_are_bounded_too() {
        let t0 = Instant::now();
        let mut ingress = Ingress::new(t0);
        assert!(!ingress.take(MAX_PAYLOAD + 1, t0));
        assert!(ingress.take(MAX_PAYLOAD, t0));
        let big = (0..100).filter(|_| ingress.take(MAX_PAYLOAD, t0)).count();
        assert!(big < (BYTE_BURST as usize) / MAX_PAYLOAD);
    }
}
