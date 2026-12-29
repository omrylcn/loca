//! The `audio` lock: each hold is timed, and one over 250 ms is logged, at most once a minute.
//!
//! Calls and Meetings live under this one lock, the hub's outermost. What
//! is done under it must be quick: no store read (MEET-5, DATA-10). The
//! warning measures that bound instead of estimating it.
use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use super::super::Hub;
use super::AudioBook;
use crate::sync::RecoverMutex;

/// A hold longer than this is logged.
pub(crate) const SLOW_HOLD: Duration = Duration::from_millis(250);
/// How often, at most, a slow hold is logged.
const TOLD_EVERY: Duration = Duration::from_secs(60);

/// The book while the lock is held.
pub(crate) struct AudioGuard<'a> {
    book: MutexGuard<'a, AudioBook>,
    since: Instant,
    at: &'static Location<'static>,
}

#[cfg(test)]
thread_local! {
    /// How many audio locks this thread holds through `audio_lock` now.
    static HELD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// This thread holds the audio lock now (`fault.rs` records it).
#[cfg(test)]
pub(crate) fn held() -> bool {
    HELD.with(|held| held.get() > 0)
}

impl Hub {
    /// The `audio` lock, timed. Every server path takes it here.
    #[track_caller]
    pub(crate) fn audio_lock(&self) -> AudioGuard<'_> {
        let book = self.audio.lock_or_recover();
        #[cfg(test)]
        HELD.with(|held| held.set(held.get() + 1));
        AudioGuard {
            book,
            since: Instant::now(),
            at: Location::caller(),
        }
    }
}

impl Deref for AudioGuard<'_> {
    type Target = AudioBook;
    fn deref(&self) -> &AudioBook {
        &self.book
    }
}

impl DerefMut for AudioGuard<'_> {
    fn deref_mut(&mut self) -> &mut AudioBook {
        &mut self.book
    }
}

impl Drop for AudioGuard<'_> {
    fn drop(&mut self) {
        #[cfg(test)]
        HELD.with(|held| held.set(held.get().saturating_sub(1)));
        let held = self.since.elapsed();
        if held <= SLOW_HOLD {
            return;
        }
        let now = Instant::now();
        let due = self
            .book
            .slow_hold_told
            .is_none_or(|told| now.duration_since(told) >= TOLD_EVERY);
        if due {
            self.book.slow_hold_told = Some(now);
            tracing::warn!(
                held_ms = held.as_millis() as u64,
                at = %self.at,
                "the audio lock was held over 250 ms: calls and Meetings waited behind it"
            );
        }
    }
}
