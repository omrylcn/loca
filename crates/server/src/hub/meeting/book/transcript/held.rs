//! What scribe holds for one transcribed call as far as room-server can know, and so which protections the roster may call in force.
//!
//! Scribe applies room-server's `listen` and `stop` in the order sent, so
//! between two confirmations it holds what it last confirmed or what one of
//! the asks sent since says. A protection (a seat left out, the call not
//! listened to) is in force only when it holds in every one of those states
//! (MEET-9): only then does the roster say a person is left out, or the
//! transcript paused. When scribe's connection ends it drops every call, so
//! it holds nothing. An ask left unconfirmed for [`CONFIRM_WITHIN_MS`] lets
//! the connection go (`hub/meeting/scribe.rs`); a scribe that stalled may
//! still send what it queued before it sees the end, so after that its
//! state stays as it was, asks pending, until its next `hello` names what it
//! holds (`Book::scribe_down`).
use std::collections::{BTreeSet, VecDeque};

/// How long scribe has to confirm an ask before its connection is let go.
pub(crate) const CONFIRM_WITHIN_MS: u64 = 10_000;

/// What scribe does with one call: `None` listens to nothing; `Some(out)`
/// listens, leaving the seats in `out` out.
pub(crate) type Holding = Option<BTreeSet<u8>>;

/// One call's state at scribe.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    /// What scribe last confirmed.
    confirmed: Holding,
    /// The asks told and not confirmed yet, oldest first: the ask's number,
    /// when it was told (monotonic ms), and what it asks for.
    asked: VecDeque<(u64, u64, Holding)>,
}

impl Held {
    /// Every state scribe may be in now.
    fn possible(&self) -> impl Iterator<Item = &Holding> {
        std::iter::once(&self.confirmed).chain(self.asked.iter().map(|(_, _, holding)| holding))
    }

    /// Nothing of `seat` can reach the engine, whichever of its possible
    /// states scribe is in. A person who holds no seat (`None`) has nothing
    /// to send.
    pub(crate) fn seat_out(&self, seat: Option<u8>) -> bool {
        let Some(seat) = seat else {
            return true;
        };
        self.possible()
            .all(|holding| holding.as_ref().is_none_or(|out| out.contains(&seat)))
    }

    /// Scribe listens to nothing of this call, whichever state it is in.
    pub(crate) fn stopped(&self) -> bool {
        self.possible().all(Option::is_none)
    }

    /// Scribe was told `holding` in the ask numbered `ask`: it waits for
    /// its confirmation.
    pub(crate) fn told(&mut self, ask: u64, now: u64, holding: Holding) {
        self.asked.push_back((ask, now, holding));
    }

    /// Scribe applied `ask` and holds `holding` now: every ask up to it is
    /// applied. An ask this side does not know (not told, or already
    /// confirmed) changes nothing. Returns whether it was known.
    pub(crate) fn confirm(&mut self, ask: u64, holding: Holding) -> bool {
        if !self.asked.iter().any(|(asked, _, _)| *asked == ask) {
            return false;
        }
        while self
            .asked
            .front()
            .is_some_and(|(asked, _, _)| *asked <= ask)
        {
            self.asked.pop_front();
        }
        self.confirmed = holding;
        true
    }

    /// Scribe's state is known whole: after its connection ended (nothing),
    /// or as its `hello` names it.
    pub(crate) fn reset(&mut self, holding: Holding) {
        self.asked.clear();
        self.confirmed = holding;
    }

    /// The oldest unconfirmed ask has waited [`CONFIRM_WITHIN_MS`] by `now`.
    pub(crate) fn overdue(&self, now: u64) -> bool {
        self.asked
            .front()
            .is_some_and(|(_, at, _)| now.saturating_sub(*at) >= CONFIRM_WITHIN_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(seats: &[u8]) -> Holding {
        Some(seats.iter().copied().collect())
    }

    #[test]
    fn a_seat_is_out_only_when_every_state_scribe_may_be_in_leaves_it_out() {
        let mut held = Held::default();
        assert!(held.seat_out(Some(2)) && held.stopped(), "a new call");
        held.told(1, 0, out(&[]));
        held.told(2, 0, out(&[2]));
        assert!(!held.seat_out(Some(2)), "scribe may still be on ask 1");
        assert!(!held.stopped());
        assert!(held.seat_out(None), "no seat, nothing to send");
        assert!(held.confirm(1, out(&[])));
        assert!(!held.seat_out(Some(2)), "ask 2 is not applied yet");
        assert!(!held.confirm(1, out(&[2])), "a confirmation seen twice");
        assert!(held.confirm(2, out(&[2])));
        assert!(held.seat_out(Some(2)) && !held.seat_out(Some(1)));
        // A pause: stopped only once confirmed.
        held.told(3, 5, None);
        assert!(!held.stopped());
        assert!(held.seat_out(Some(2)), "out in both states");
        assert!(held.confirm(3, None));
        assert!(held.stopped());
    }

    #[test]
    fn a_later_confirmation_covers_the_asks_before_it_and_scribe_s_word_wins() {
        let mut held = Held::default();
        held.told(4, 0, out(&[]));
        held.told(5, 0, out(&[3]));
        held.told(6, 0, out(&[3]));
        assert!(held.confirm(5, out(&[3])));
        assert!(held.seat_out(Some(3)), "4 is covered, 6 leaves 3 out too");
        // Scribe could not apply 6 and stopped the call: it says so.
        assert!(held.confirm(6, None));
        assert!(held.stopped());
    }

    #[test]
    fn an_old_ask_is_overdue_until_scribe_s_state_is_known_again() {
        let mut held = Held::default();
        held.told(9, 100, out(&[]));
        assert!(!held.overdue(100 + CONFIRM_WITHIN_MS - 1));
        assert!(held.overdue(100 + CONFIRM_WITHIN_MS));
        held.reset(None);
        assert!(
            !held.overdue(u64::MAX) && held.stopped(),
            "the connection ended"
        );
    }
}
