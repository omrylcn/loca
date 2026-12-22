//! The status socket behind `--status` and `--health`: counts only, never a call id, a name or a word said.
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::net::UnixListener;
use tokio::sync::mpsc;

use crate::engine::Event;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub uptime_secs: u64,
    /// Room-server is connected.
    pub controller: bool,
    /// Media's tap is connected.
    pub tap: bool,
    /// `up`, `busy` or `down`.
    pub stt: String,
    /// Calls listened to, and seats being decoded in them.
    pub calls: usize,
    pub seats: usize,
    /// Packets that came on the tap, and those of calls scribe was not listening to.
    pub packets: u64,
    pub unlistened_packets: u64,
    /// Packets that came after their turn, frames rebuilt from FEC, concealed or filled with silence,
    /// and packets that did not decode.
    pub late_packets: u64,
    pub fec_frames: u64,
    pub concealed_frames: u64,
    pub silence_fills: u64,
    pub decode_errors: u64,
    /// Voice frames ignored as another seat's echo.
    pub echo_frames: u64,
    /// Utterances cut, lines sent, answers with no text, and gaps by reason.
    pub utterances: u64,
    pub said: u64,
    pub empty: u64,
    pub gaps_busy: u64,
    pub gaps_down: u64,
    pub gaps_refused: u64,
    pub gaps_media: u64,
    /// Utterances dropped unsent: a stop, a seat left out, room-server gone.
    pub dropped: u64,
    /// Utterances waiting, and requests at the endpoint now.
    pub queued: usize,
    pub in_flight: usize,
    /// Audio held in memory now, open utterances and the queue, in bytes.
    pub audio_bytes: usize,
    /// Open utterances cut early because audio held reached its bound.
    pub budget_cuts: u64,
}

/// Answers every connection to the status socket with one JSON line of counts.
pub(crate) async fn serve(listener: UnixListener, events: mpsc::Sender<Event>) {
    loca_sidecar::serve_status("loca-scribe", listener, events, Event::Status).await
}

/// Reads the counts of the scribe process whose status socket is `path`.
pub fn query(path: &Path) -> Result<Status, String> {
    loca_sidecar::query_status(path)
}
