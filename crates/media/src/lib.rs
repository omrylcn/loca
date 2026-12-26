//! loca-media: carries a meeting's audio, and one shared screen, between browsers. It forwards each seat's
//! RTP, as it is, to the others and never decodes, mixes, records or transcribes it.
//!
//! Every seat exists only because room-server admitted it on the control socket; media knows a call id and
//! seat numbers, never a loca or a person. One task on one thread owns every call (see `engine`). A call
//! room-server tapped is also copied, as it is, to the transcriber's socket (see `tap`).
mod call;
mod commands;
mod control;
mod demux;
mod engine;
mod ingress;
mod lag;
mod lane;
mod net;
mod seat;
mod slot;
pub mod status;
mod tap;
mod tcp;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;
mod wakes;

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::time::Duration;

pub use status::Status;

/// How long media keeps forwarding without room-server before it closes every call (the orphan rule):
/// without control it cannot apply a ban or the end of a session.
pub const ORPHAN_AFTER: Duration = Duration::from_secs(300);
/// How long an admitted seat may take to connect: a browser answers and connects within seconds, so a
/// seat still not connected after this is lost and reported, not held for ever.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(30);
/// The largest datagram media takes, over UDP or in one ICE-TCP frame: ICE, DTLS and SRTP stay under the
/// path MTU. A UDP datagram larger than this is cut; a TCP frame larger than this ends its connection.
pub(crate) const DATAGRAM_BYTES: usize = 2048;
/// Events waiting for the media loop, per channel (room-server and status; ICE-TCP); a reader past this
/// waits for the loop.
const EVENT_QUEUE: usize = 4096;

pub struct Settings {
    /// The address browsers reach the media port on; every offer advertises it.
    pub public_ip: IpAddr,
    pub orphan_after: Duration,
    /// How long an admitted seat may take to connect before media reports it lost ([`CONNECT_WITHIN`]).
    pub connect_within: Duration,
    /// How long a call may hold no seat before media closes it (`protocol::media::EMPTY_CALL_SECS`).
    pub empty_call_for: Duration,
}

/// The sockets media serves, bound by the caller: one UDP socket and one TCP listener on the same port
/// (ICE over UDP and ICE-TCP), the control socket, the status socket and, when transcripts are set up,
/// the tap socket.
pub struct Sockets {
    pub udp: std::net::UdpSocket,
    pub tcp: std::net::TcpListener,
    pub control: UnixListener,
    pub status: UnixListener,
    pub tap: Option<UnixListener>,
}

/// Serves until `shutdown` resolves. Must run inside a tokio runtime; the media loop is one task.
pub async fn run(
    settings: Settings,
    sockets: Sockets,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    str0m::crypto::from_feature_flags().install_process_default();
    let port = sockets.udp.local_addr()?.port();
    sockets.udp.set_nonblocking(true)?;
    sockets.tcp.set_nonblocking(true)?;
    sockets.control.set_nonblocking(true)?;
    sockets.status.set_nonblocking(true)?;
    let tap = match sockets.tap {
        Some(tap) => {
            tap.set_nonblocking(true)?;
            Some(tokio::net::UnixListener::from_std(tap)?)
        }
        None => None,
    };
    let udp = Arc::new(tokio::net::UdpSocket::from_std(sockets.udp)?);
    let tcp = tokio::net::TcpListener::from_std(sockets.tcp)?;
    let control = tokio::net::UnixListener::from_std(sockets.control)?;
    let status = tokio::net::UnixListener::from_std(sockets.status)?;
    let (events, queue) = tokio::sync::mpsc::channel(EVENT_QUEUE);
    let (tcp_events, tcp_queue) = tokio::sync::mpsc::channel(EVENT_QUEUE);
    let mut tasks = vec![
        tokio::spawn(tcp::accept(tcp, tcp_events)),
        tokio::spawn(control::accept(control, events.clone())),
    ];
    if let Some(tap) = tap {
        tasks.push(tokio::spawn(tap::accept(tap, events.clone())));
    }
    tasks.push(tokio::spawn(status::serve(status, events)));
    let net = net::Net::new(udp.clone(), SocketAddr::new(settings.public_ip, port));
    engine::Engine::new(net, &settings)
        .run(udp, queue, tcp_queue, shutdown)
        .await;
    for task in tasks {
        task.abort();
    }
    Ok(())
}
