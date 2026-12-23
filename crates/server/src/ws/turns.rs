//! A session's side of its turn detector: the time it tells it, the wake-up
//! it asks for, delivering the turn it closes.

use super::send_turn;
use crate::turn::{self, TurnDetector};
use crate::{Hub, SenderType, WsMessage};

/// A message as the turn detector sees it. One said by voice
/// (`Message::voice`) is complete: it closes its turn at once, with any typed
/// words still pending in it. So is a person's question in a Meeting
/// (`Message::meeting`, PROTO-12), but only for the agent it names.
fn turn_fragment(message: protocol::Message, me: &str) -> turn::Fragment<protocol::Message> {
    turn::Fragment {
        sender: message.sender.clone(),
        origin: match message.sender_type {
            _ if message.sender == me => turn::Origin::Myself,
            SenderType::User => turn::Origin::Person,
            SenderType::Agent => turn::Origin::Agent,
        },
        announcement: message.kind == protocol::MessageKind::Announce,
        complete: message.voice
            || message.meeting.is_some() && message.target.as_deref() == Some(me),
        message,
    }
}

/// The session's side of the turn detector: the clock it is told (milliseconds
/// since the session began), the instant it asked to be told again, and the
/// turns it closes, delivered down the socket.
pub(super) struct SessionTurns {
    detector: turn::QuietWindow<protocol::Message>,
    origin: tokio::time::Instant,
    wake: Option<tokio::time::Instant>,
}

impl SessionTurns {
    pub(super) fn new(limits: turn::TurnLimits) -> Self {
        Self {
            detector: turn::QuietWindow::new(limits),
            origin: tokio::time::Instant::now(),
            wake: None,
        }
    }

    fn now(&self) -> turn::Millis {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Resolves at the instant the detector asked for; never without one.
    pub(super) async fn sleep(&self) {
        match self.wake {
            Some(at) => tokio::time::sleep_until(at).await,
            None => std::future::pending::<()>().await,
        }
    }

    /// `/stop`: drop the pending turn.
    pub(super) fn discard(&mut self) {
        self.detector.discard();
        self.wake = None;
    }

    pub(super) async fn fragment<S>(
        &mut self,
        hub: &Hub,
        room: &str,
        sink: &mut S,
        message: protocol::Message,
        me: &str,
    ) -> Result<(), ()>
    where
        S: futures_util::Sink<WsMessage> + Unpin,
    {
        let verdict = self
            .detector
            .fragment(self.now(), turn_fragment(message, me));
        self.follow(hub, room, sink, verdict).await
    }

    pub(super) async fn typing<S>(
        &mut self,
        hub: &Hub,
        room: &str,
        sink: &mut S,
        who: &str,
        on: bool,
    ) -> Result<(), ()>
    where
        S: futures_util::Sink<WsMessage> + Unpin,
    {
        let verdict = self.detector.typing(self.now(), who, on);
        self.follow(hub, room, sink, verdict).await
    }

    /// The wake-up arrived.
    pub(super) async fn tick<S>(&mut self, hub: &Hub, room: &str, sink: &mut S) -> Result<(), ()>
    where
        S: futures_util::Sink<WsMessage> + Unpin,
    {
        let verdict = self.detector.timer(self.now());
        self.follow(hub, room, sink, verdict).await
    }

    /// Do what the detector answered: deliver each closed turn, then remember
    /// when to tell it the time.
    async fn follow<S>(
        &mut self,
        hub: &Hub,
        room: &str,
        sink: &mut S,
        mut verdict: turn::Verdict<protocol::Message>,
    ) -> Result<(), ()>
    where
        S: futures_util::Sink<WsMessage> + Unpin,
    {
        self.wake = None;
        loop {
            match verdict {
                turn::Verdict::Deliver(messages) => {
                    send_turn(hub, room, sink, messages).await?;
                    verdict = self.detector.timer(self.now());
                }
                turn::Verdict::WaitUntil(at) => {
                    self.wake = Some(self.origin + std::time::Duration::from_millis(at));
                    return Ok(());
                }
                turn::Verdict::Idle => return Ok(()),
            }
        }
    }
}

/// The loca's turn settings for one socket. Explicit query values are a
/// per-runtime compatibility/tuning override; hostile values are clamped to a
/// small range.
pub(super) fn turn_limits(
    query: &std::collections::HashMap<String, String>,
    loca: &protocol::RoomSettings,
) -> turn::TurnLimits {
    let quiet_ms = query
        .get("turn_idle_ms")
        .or_else(|| query.get("turn_wait_ms"))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(loca.turn_idle_ms.into())
        .clamp(100, 30_000);
    turn::TurnLimits {
        max_messages: query
            .get("turn_max")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(loca.turn_max_messages as usize)
            .clamp(1, 16),
        quiet_ms,
        // A server default, not a loca setting.
        agent_quiet_ms: std::env::var("TURN_IDLE_AGENT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(5_000)
            .clamp(100, 30_000),
        max_wait_ms: query
            .get("turn_max_wait_ms")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(loca.turn_max_wait_ms.into())
            .clamp(quiet_ms, 60_000),
    }
}
