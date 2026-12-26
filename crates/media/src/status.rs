//! The status socket behind `--status` and `--health`: counts only.
//!
//! Never a call id, a seat's address or anything that names a loca or a person.
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::net::UnixListener;
use tokio::sync::mpsc;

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
    /// Calls carrying a shared screen.
    pub screens: usize,
    /// Video packets that were not forwarded: from a seat room-server did not name, or over the sharer's
    /// budget.
    pub screen_drops: u64,
    /// Times the screen was held back from a viewer whose path was full, over the seats held now.
    pub screen_holds: u64,
    /// Calls room-server tapped for the transcriber.
    pub tapped_calls: usize,
    /// Tap readers connected now: 0 or 1.
    pub tap_clients: usize,
    /// Packets copied to the tap reader.
    pub tap_copies: u64,
    /// Packets of tapped calls not copied: the reader's queue was full, or no reader was connected.
    pub tap_drops: u64,
    /// Tap readers turned away because another was connected.
    pub tap_refused: u64,
}

/// Answers every connection to the status socket with one JSON line of counts.
pub(crate) async fn serve(listener: UnixListener, events: mpsc::Sender<Event>) {
    loca_sidecar::serve_status("loca-media", listener, events, Event::Status).await
}

/// Reads the counts of the media process whose status socket is `path`.
pub fn query(path: &Path) -> Result<Status, String> {
    loca_sidecar::query_status(path)
}
