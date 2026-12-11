//! A per-caller sliding-window rate limit for routes whose work is a load: so many calls per caller in a window.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// At most `burst` calls by one caller in any `window`. Kept in memory: a
/// restart forgets it, which is fine for a guard against a runaway client.
pub(crate) struct RateWindow {
    burst: usize,
    window: Duration,
    recent: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl RateWindow {
    pub(crate) const fn new(burst: usize, window: Duration) -> Self {
        Self {
            burst,
            window,
            recent: OnceLock::new(),
        }
    }

    /// Seconds to wait when `key` has used its calls, else `None` (and the
    /// call is counted).
    pub(crate) fn wait(&self, key: String) -> Option<u64> {
        let now = Instant::now();
        let mut recent = self
            .recent
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        recent.retain(|_, times| {
            while times
                .front()
                .is_some_and(|t| now.duration_since(*t) >= self.window)
            {
                times.pop_front();
            }
            !times.is_empty()
        });
        let times = recent.entry(key).or_default();
        if times.len() >= self.burst {
            let oldest = *times.front()?;
            let wait = self.window.saturating_sub(now.duration_since(oldest));
            return Some(wait.as_secs().max(1));
        }
        times.push_back(now);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_caller_has_its_own_burst_and_waits_for_the_window() {
        let window = RateWindow::new(2, Duration::from_millis(300));
        assert_eq!(window.wait("ada".into()), None);
        assert_eq!(window.wait("ada".into()), None);
        let wait = window.wait("ada".into()).expect("the third call waits");
        assert!(wait >= 1, "a wait is at least a second: {wait}");
        assert_eq!(window.wait("bo".into()), None, "another caller is not held");
        std::thread::sleep(Duration::from_millis(350));
        assert_eq!(window.wait("ada".into()), None, "the window has passed");
    }
}
