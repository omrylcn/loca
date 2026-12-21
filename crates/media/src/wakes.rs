//! When each call next needs the loop: calls indexed by their earliest due timer.
//!
//! A tick touches only the calls with something due, however many calls and seats are held.
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use protocol::media::CallId;

#[derive(Default)]
pub(crate) struct Wakes {
    by_time: BTreeSet<(Instant, CallId)>,
    of: HashMap<CallId, Instant>,
}

impl Wakes {
    /// Sets when `call` next needs a tick; `None` when it needs none (no seats, or the call is gone).
    pub(crate) fn set(&mut self, call: &CallId, at: Option<Instant>) {
        if let Some(old) = self.of.remove(call) {
            self.by_time.remove(&(old, call.clone()));
        }
        if let Some(at) = at {
            self.of.insert(call.clone(), at);
            self.by_time.insert((at, call.clone()));
        }
    }

    pub(crate) fn next(&self) -> Option<Instant> {
        self.by_time.first().map(|(at, _)| *at)
    }

    /// The calls due at `now`, taken out of the index; each is put back by `set` once ticked.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<CallId> {
        let mut due = Vec::new();
        while let Some((at, call)) = self.by_time.first().cloned() {
            if at > now {
                break;
            }
            self.by_time.remove(&(at, call.clone()));
            self.of.remove(&call);
            due.push(call);
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_due_calls_come_out_and_a_new_time_replaces_the_old() {
        let t0 = Instant::now();
        let mut wakes = Wakes::default();
        let (a, b, c) = (CallId("a".into()), CallId("b".into()), CallId("c".into()));
        wakes.set(&a, Some(t0 + Duration::from_millis(10)));
        wakes.set(&b, Some(t0 + Duration::from_millis(50)));
        wakes.set(&c, Some(t0 + Duration::from_millis(5)));
        wakes.set(&c, Some(t0 + Duration::from_millis(90)));
        assert_eq!(wakes.next(), Some(t0 + Duration::from_millis(10)));
        assert_eq!(wakes.due(t0 + Duration::from_millis(60)), vec![a, b]);
        assert_eq!(wakes.next(), Some(t0 + Duration::from_millis(90)));
        wakes.set(&c, None);
        assert_eq!(wakes.next(), None);
    }
}
