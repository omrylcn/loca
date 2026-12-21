//! Where every seat's output goes: the UDP socket and the ICE-TCP connections of the media port.
//!
//! A packet that could not be sent is counted.
use std::net::SocketAddr;
use std::sync::Arc;

use str0m::net::Protocol;
use tokio::net::UdpSocket;

use crate::tcp::TcpConns;

pub(crate) struct Net {
    udp: Arc<UdpSocket>,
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
            tcp: TcpConns::default(),
            advertised,
            send_failures: 0,
        }
    }

    /// Sends one datagram without waiting: a full socket buffer or a full TCP queue drops it, as the
    /// network would, and the drop is counted.
    pub(crate) fn send(&mut self, proto: Protocol, dest: SocketAddr, data: &[u8]) {
        let sent = match proto {
            Protocol::Udp => self.udp.try_send_to(data, dest).is_ok(),
            Protocol::Tcp => self.tcp.send(dest, data),
            _ => false,
        };
        if !sent {
            self.send_failures += 1;
        }
    }
}
