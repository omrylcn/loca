//! Where every seat's output goes: the UDP socket and the ICE-TCP connections of the media port.
//!
//! A packet that could not be sent is counted.
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::net::Protocol;
use tokio::net::UdpSocket;

use crate::tcp::TcpConns;

/// ICE-TCP packets that may wait for one connection before the shared screen waits for them. The sound
/// queues behind at most these, what the system holds unsent (`tcp::UNSENT`) and what is on its way.
const TCP_ROOM: usize = 8;
/// How long the shared screen stays off the UDP socket after its buffer was full.
const UDP_REST: Duration = Duration::from_millis(5);

pub(crate) struct Net {
    udp: Arc<UdpSocket>,
    /// Until when the UDP socket counts as full.
    udp_full_until: Option<Instant>,
    pub tcp: TcpConns,
    /// The public address and port of the media port: the host candidate every offer carries, and the
    /// `destination` str0m matches incoming packets against, whatever address the socket itself sees.
    pub advertised: SocketAddr,
    pub send_failures: u64,
}

impl Net {
    pub(crate) fn new(udp: Arc<UdpSocket>, advertised: SocketAddr) -> Self {
        Net {
            udp,
            udp_full_until: None,
            tcp: TcpConns::default(),
            advertised,
            send_failures: 0,
        }
    }

    /// Sends one datagram without waiting: a full socket buffer or a full TCP queue drops it, as the
    /// network would, and the drop is counted.
    pub(crate) fn send(&mut self, proto: Protocol, dest: SocketAddr, data: &[u8]) {
        let sent = match proto {
            Protocol::Udp => self.udp_sent(data, dest),
            Protocol::Tcp => self.tcp.send(dest, data),
            _ => false,
        };
        if !sent {
            self.send_failures += 1;
        }
    }

    fn udp_sent(&mut self, data: &[u8], dest: SocketAddr) -> bool {
        match self.udp.try_send_to(data, dest) {
            Ok(_) => true,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::WouldBlock {
                    self.udp_full_until = Some(Instant::now() + UDP_REST);
                }
                false
            }
        }
    }

    /// Whether the shared screen has to wait on this path so the sound gets the room there is.
    pub(crate) fn crowded(&self, proto: Protocol, dest: SocketAddr) -> bool {
        match proto {
            Protocol::Tcp => self.tcp.waiting(&dest) >= TCP_ROOM,
            _ => self
                .udp_full_until
                .is_some_and(|until| Instant::now() < until),
        }
    }
}
