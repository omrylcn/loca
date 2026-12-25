//! An option added to an open poll by whoever may vote in it: one each, at the end of the list, with one quiet line in the loca.
//!
//! Every poll takes them, up to `POLL_OPTIONS_MAX` options in all. Appended
//! only, so a ballot's indexes keep naming what they chose. The line is from
//! `loca`, an `announce` with no target replying to the poll: it addresses
//! nobody and wakes no agent (`overview_hears` leaves it out too).

use protocol::{poll_option_added_text, AddPollOption, PollView, ServerFrame, POLL_OPTIONS_MAX};

use super::{view, PollCaller, PollReject};
use crate::hub::{Hub, PostRank};
use crate::store::messages::polls::{OptionAdded, StoredPoll};
use crate::sync::RecoverMutex;

impl Hub {
    /// Add `asked` as the last option of poll `id` in `room`, as `caller`:
    /// the poll, the option's adder and its line in one commit; then the
    /// line and the poll's new state to the loca.
    pub fn add_poll_option(
        &self,
        room: &str,
        id: u64,
        caller: &PollCaller,
        asked: &AddPollOption,
    ) -> Result<PollView, PollReject> {
        self.poll_place(room)?;
        let text = asked.checked().map_err(PollReject::Invalid)?;
        // Read by people and agents' models, and repeated in the server's own
        // lines: one line, nothing unseen, as at opening.
        if text.chars().any(crate::hub::identity::hidden_or_breaking) {
            return Err(PollReject::Invalid(
                "an option of a poll is one line, with no hidden characters",
            ));
        }
        self.post_check(room, caller.principal())
            .map_err(PollReject::Refused)?;
        self.poll_words_wait(room, caller)
            .map_err(|refused| match refused {
                PollReject::Waits => PollReject::AddWaits,
                other => other,
            })?;
        let now = (self.now_ms)();
        let check = |stored: &StoredPoll| {
            if view::closed_at(&stored.record, now).is_some() {
                return Err(PollReject::Closed);
            }
            if stored
                .added
                .iter()
                .any(|added| added.adder_key == caller.scope.key)
            {
                return Err(PollReject::AddedAlready);
            }
            if stored.record.options.len() >= POLL_OPTIONS_MAX {
                return Err(PollReject::Full);
            }
            let folded = text.to_lowercase();
            if stored
                .record
                .options
                .iter()
                .any(|kept| kept.to_lowercase() == folded)
            {
                return Err(PollReject::Invalid("this poll has that option already"));
            }
            Ok(())
        };
        // Held from the loca's own refusals until the frame is sent, as a
        // ballot's: frames leave in the order of the writes.
        let mut rooms = self.rooms.lock_or_recover();
        let r = Self::room_mut(&mut rooms, room, &self.default_settings);
        Self::room_refusal(r, &caller.name, None, caller.rank()).map_err(PollReject::Refused)?;
        // A line in the loca: it counts in the rate window as opening does.
        let counted = caller.rank() == PostRank::Member && r.settings.rate_limit > 0;
        if counted {
            r.rate_refusal(&caller.name, now)
                .map_err(PollReject::Refused)?;
        }
        let last = r.last_msg_ms;
        let line = |stored: &StoredPoll, index: u32| {
            // Its words name nobody: an `@` in them calls no one.
            let option = stored.record.options[index as usize].replace('@', "＠");
            let mut msg = self.loca_line(
                room,
                None,
                poll_option_added_text(index as usize + 1, &option),
            );
            msg.reply_to = Some(stored.record.id);
            msg.ts = self.next_condition_generation(now, last);
            msg
        };
        let added = OptionAdded {
            adder_key: &caller.scope.key,
            adder: &caller.name,
            text: &text,
            at: now,
        };
        let done = self
            .store
            .add_poll_option(room, id, &added, check, line)
            .map_err(|_| PollReject::Storage)?
            .ok_or(PollReject::NotFound)?;
        let (stored, msg) = match done {
            Ok(done) => done,
            Err(PollReject::Closed) => {
                // Its time passed and the sweep has not closed it yet.
                drop(rooms);
                self.finish_poll(room, id, None)?;
                return Err(PollReject::Closed);
            }
            Err(refused) => return Err(refused),
        };
        r.last_msg_ms = msg.ts;
        if counted {
            r.rate_note(&caller.name, now);
        }
        Self::show_poll_line(r, msg);
        let _ = r.tx.send(ServerFrame::Poll {
            poll: view::public(&stored, now),
        });
        drop(rooms);
        Ok(view::for_reader(&stored, &caller.scope.key, now))
    }
}
