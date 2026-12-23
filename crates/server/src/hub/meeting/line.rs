//! The one line a meeting leaves in its loca when its last seat goes: `Meeting · N people · M min`, written by the server, waking nobody.
//!
//! It is a `call` line (CALL-3): the server's record, not speech. It
//! addresses nobody, so no agent is woken and nobody is rung; it takes no
//! reply and no reaction, is left out of search, and does not move the
//! loca's time of the last word. No names, only that people met here, how
//! many and for how long. A meeting that had a transcript always leaves it,
//! whatever its length or size (D11), and the line carries the meeting's
//! `started_at` (`Message.meeting`), which opens its text.
use protocol::audio::meeting::{is_meeting_line_text, meeting_line_text};
use protocol::{Message, MessageKind, ServerFrame};

use super::super::super::{Hub, RecoverMutex, HISTORY_LIMIT};
use super::types::Ended;

/// Shorter meetings, or meetings never held by two, leave no line.
pub(crate) const SHORTEST_MS: u64 = 30_000;

/// The line's text; `None` for a meeting too short or too small, unless
/// it had a transcript.
pub(crate) fn end_line(ended: &Ended) -> Option<String> {
    let lasted = ended.ended_at.saturating_sub(ended.started_at);
    if !ended.transcribed && (ended.peak < 2 || lasted < SHORTEST_MS) {
        return None;
    }
    Some(meeting_line_text(ended.peak as u32, lasted / 60_000))
}

impl Hub {
    /// Write each ended meeting's line in its loca, if the loca is still
    /// there and open. Taken under the `audio` lock, which is outermost;
    /// `rooms` and the store are taken under it.
    pub(in crate::hub) fn write_meeting_lines(&self, ended: Vec<Ended>) {
        for meeting in ended {
            let Some(text) = end_line(&meeting) else {
                continue;
            };
            if !self.is_writable(&meeting.room) {
                continue;
            }
            let mut rooms = self.rooms.lock_or_recover();
            let Some(r) = rooms.get_mut(&meeting.room) else {
                continue;
            };
            let mut msg: Message = self.loca_line(&meeting.room, None, text);
            msg.kind = MessageKind::Call;
            msg.meeting = meeting.transcribed.then_some(meeting.started_at);
            msg.ts = self.next_condition_generation(self.now(), r.last_msg_ms);
            // Durable before it is shown, as every message is.
            if let Err(error) = self.store.insert_server_record(&msg) {
                tracing::error!(%error, room = %meeting.room, "could not record a meeting line");
                continue;
            }
            r.history.push(msg.clone());
            if r.history.len() > HISTORY_LIMIT {
                let overflow = r.history.len() - HISTORY_LIMIT;
                r.history.drain(0..overflow);
            }
            let _ = r.tx.send(ServerFrame::Msg { message: msg });
        }
    }

    /// The meeting of `room` that started at `started_at` has already left
    /// its line: a restart that finds its call in media closes it instead
    /// of taking it back. A store that cannot answer counts as not ended.
    pub(in crate::hub) fn meeting_line_written(&self, room: &str, started_at: u64) -> bool {
        match self.store.call_lines_since(room, started_at) {
            Ok(texts) => texts.iter().any(|text| is_meeting_line_text(text)),
            Err(error) => {
                tracing::error!(%error, room, "could not read a loca's meeting lines");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(lasted: u64, peak: usize) -> Ended {
        Ended {
            room: "desk".into(),
            started_at: 1_000,
            ended_at: 1_000 + lasted,
            peak,
            transcribed: false,
        }
    }

    #[test]
    fn the_line_says_people_then_whole_minutes() {
        assert_eq!(end_line(&ended(29_999, 4)), None, "under 30 s");
        assert_eq!(end_line(&ended(10 * 60_000, 1)), None, "one person");
        assert_eq!(
            end_line(&ended(30_000, 2)).as_deref(),
            Some("Meeting · 2 people · 1 min")
        );
        assert_eq!(
            end_line(&ended(119_999, 3)).as_deref(),
            Some("Meeting · 3 people · 1 min")
        );
        assert_eq!(
            end_line(&ended(14 * 60_000 + 59_000, 12)).as_deref(),
            Some("Meeting · 12 people · 14 min")
        );
        assert_eq!(
            end_line(&ended(75 * 60_000, 5)).as_deref(),
            Some("Meeting · 5 people · 75 min")
        );
        let backwards = Ended {
            ended_at: 0,
            ..ended(0, 3)
        };
        assert_eq!(end_line(&backwards), None, "a clock that stepped back");
    }

    #[test]
    fn a_transcribed_meeting_always_leaves_its_line() {
        let short = Ended {
            transcribed: true,
            ..ended(5_000, 1)
        };
        assert_eq!(
            end_line(&short).as_deref(),
            Some("Meeting · 1 person · 1 min")
        );
    }
}
