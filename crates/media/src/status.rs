//! The status socket behind `--status` and `--health`: counts only.
//!
//! Never a call id, a seat's address or anything that names a loca or a person.
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixListener;
use tokio::sync::{mpsc, oneshot};

use crate::engine::Event;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub uptime_secs: u64,
    /// How late, at worst over about the last minute, the loop reached a due timer. A few ms is normal;
    /// tens of ms that stay mean the one core no longer keeps up.
    pub loop_lag_ms: u64,
    pub controller: bool,
    pub calls: usize,
    pub seats: usize,
    pub seats_connected: usize,
    pub tcp_connections: usize,
    /// ICE-TCP connections closed as they opened, past the cap of unclaimed ones.
    pub tcp_refused: u64,
    /// Calls media closed because they held no seat for `EMPTY_CALL_SECS`: room-server's leaks.
    pub empty_calls_closed: u64,
    /// Addresses media has learned for seats, over every seat.
    pub routes: usize,
    /// Datagrams no admitted seat claimed (an unknown ICE ufrag, or an address no seat holds).
    pub discarded: u64,
    /// Packets of a self-muted seat that were not forwarded.
    pub muted_drops: u64,
    /// Packets over a seat's ingress budget (rate, bytes or size) that were not forwarded.
    pub ingress_drops: u64,
    /// Seats ended by a panic caught in their handling.
    pub panics: u64,
    /// Packets the network refused (a full socket buffer or TCP queue).
    pub send_failures: u64,
    pub receive_errors: u64,
    /// Packets not written to a slot: the browser's answer refused that line, or the packet came after a
    /// handover yet was older than its sender's first packet on the slot.
    pub slot_misses: u64,
}

/// Answers every connection to the status socket with one JSON line of counts.
pub(crate) async fn serve(listener: UnixListener, events: mpsc::Sender<Event>) {
    loop {
        let mut stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                eprintln!("loca-media: status accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let (reply, counts) = oneshot::channel();
        if events.send(Event::Status(reply)).await.is_err() {
            return;
        }
        let Ok(status) = counts.await else { return };
        let mut line = match serde_json::to_vec(&status) {
            Ok(line) => line,
            Err(e) => {
                eprintln!("loca-media: status could not be written: {e}");
                continue;
            }
        };
        line.push(b'\n');
        if let Err(e) = stream.write_all(&line).await {
            eprintln!("loca-media: status reader left: {e}");
        }
    }
}

/// Reads the counts of the media process whose status socket is `path`.
pub fn query(path: &Path) -> Result<Status, String> {
    let mut stream = UnixStream::connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    stream
        .read_to_string(&mut line)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(line.trim()).map_err(|e| format!("{}: not a status: {e}", path.display()))
}
