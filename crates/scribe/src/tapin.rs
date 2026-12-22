//! Scribe's end of media's tap socket: connect, check media's `hello`, hand every frame to the engine, reconnect.
//!
//! Scribe never writes to the tap. A connection that fails, or whose `hello` names a version scribe does
//! not speak, is tried again after a back-off from 0.2 s doubling to 5 s; the engine hears when the tap
//! comes up and goes down, so it can report the gap.
use std::path::PathBuf;
use std::time::Duration;

use protocol::media::tap::{tap_body_len, TapFrame, TAP_PROTO};
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::engine::Event;

const FIRST_WAIT: Duration = Duration::from_millis(200);
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// Keeps a connection to media's tap for as long as the engine runs.
pub(crate) async fn connect(path: PathBuf, events: mpsc::Sender<Event>) {
    let mut wait = FIRST_WAIT;
    let mut told = false;
    loop {
        match UnixStream::connect(&path).await {
            Ok(stream) => {
                told = false;
                match read(stream, &events).await {
                    Read::EngineGone => return,
                    Read::WasUp => wait = FIRST_WAIT,
                    Read::NeverUp => {}
                }
            }
            Err(e) => {
                if !told {
                    eprintln!(
                        "loca-scribe: tap {} not reachable ({e}); trying again",
                        path.display()
                    );
                    told = true;
                }
            }
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

enum Read {
    EngineGone,
    WasUp,
    NeverUp,
}

async fn read(mut stream: UnixStream, events: &mpsc::Sender<Event>) -> Read {
    match next(&mut stream).await {
        Ok(TapFrame::Hello { proto, media_boot }) if proto == TAP_PROTO => {
            eprintln!("loca-scribe: tap connected (media boot {media_boot})");
            if events.send(Event::TapUp { media_boot }).await.is_err() {
                return Read::EngineGone;
            }
        }
        Ok(TapFrame::Hello { proto, .. }) => {
            eprintln!("loca-scribe: tap speaks version {proto}, scribe {TAP_PROTO}; closed");
            return Read::NeverUp;
        }
        Ok(_) => {
            eprintln!("loca-scribe: the tap's first frame was not hello; closed");
            return Read::NeverUp;
        }
        Err(why) => {
            eprintln!("loca-scribe: tap closed before hello: {why}");
            return Read::NeverUp;
        }
    }
    let why = loop {
        match next(&mut stream).await {
            Ok(frame) => {
                if events.send(Event::Tap(frame)).await.is_err() {
                    return Read::EngineGone;
                }
            }
            Err(why) => break why,
        }
    };
    eprintln!("loca-scribe: tap lost: {why}");
    if events.send(Event::TapDown).await.is_err() {
        return Read::EngineGone;
    }
    Read::WasUp
}

async fn next(stream: &mut UnixStream) -> Result<TapFrame, String> {
    let mut header = [0u8; 4];
    stream
        .read_exact(&mut header)
        .await
        .map_err(|e| format!("read: {e}"))?;
    let len = tap_body_len(header).map_err(|e| e.to_string())?;
    let mut body = vec![0u8; len];
    stream
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("read: {e}"))?;
    TapFrame::decode(&body).map_err(|e| e.to_string())
}
