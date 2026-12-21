//! The join rate: a person's new seats, other pages and connections made anew in the last minute, counted and refused past four.
use std::collections::{HashMap, VecDeque};

use super::{Now, Refusal};

/// New seats per person per minute, against a page that joins and leaves in
/// a loop.
pub(crate) const JOINS_PER_MINUTE: usize = 4;
pub(crate) const JOIN_WINDOW_MS: u64 = 60_000;

/// A person's new seats and connections made anew in the last minute.
pub(super) fn recent_joins(
    joins: &HashMap<String, VecDeque<u64>>,
    principal: &str,
    now: Now,
) -> usize {
    joins.get(principal).map_or(0, |times| {
        times
            .iter()
            .filter(|at| now.mono.saturating_sub(**at) < JOIN_WINDOW_MS)
            .count()
    })
}

/// Count one, or refuse it past [`JOINS_PER_MINUTE`].
pub(super) fn count_join(
    joins: &mut HashMap<String, VecDeque<u64>>,
    principal: &str,
    now: Now,
) -> Result<(), Refusal> {
    if recent_joins(joins, principal, now) >= JOINS_PER_MINUTE {
        return Err(Refusal::Rate);
    }
    note_join(joins, principal, now);
    Ok(())
}

/// Count one join already decided.
pub(super) fn note_join(joins: &mut HashMap<String, VecDeque<u64>>, principal: &str, now: Now) {
    let times = joins.entry(principal.to_string()).or_default();
    times.retain(|at| now.mono.saturating_sub(*at) < JOIN_WINDOW_MS);
    times.push_back(now.mono);
}
