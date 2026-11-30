//! Recovering a mutex that a panicked thread poisoned (`RecoverMutex`): report
//! the call site, keep the value, clear the flag.

use std::sync::{Mutex, MutexGuard};

/// Lock a standard mutex without cascading one worker panic into every later
/// request that touches the same state.
///
/// Rust poisons a mutex when a thread unwinds while holding it. Loca never
/// treats that flag as authorization or persistence state: SQLite transactions
/// roll back while unwinding, and every guarded value remains memory-safe. We
/// therefore report the exact call site, recover the guarded value, and clear
/// the poison flag. This is a deliberate degraded-mode policy; silently
/// converting these locks to a non-poisoning mutex would hide the incident,
/// while `unwrap()` would turn it into a repeatable service-wide panic.
pub(crate) trait RecoverMutex<T: ?Sized> {
    #[track_caller]
    fn lock_or_recover(&self) -> MutexGuard<'_, T>;
}

impl<T: ?Sized> RecoverMutex<T> for Mutex<T> {
    #[track_caller]
    fn lock_or_recover(&self) -> MutexGuard<'_, T> {
        #[cfg(test)]
        work::LOCKS.with(|taken| taken.set(taken.get() + 1));
        match self.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                let caller = std::panic::Location::caller();
                tracing::error!(
                    file = caller.file(),
                    line = caller.line(),
                    "recovering a poisoned state mutex after an earlier panic"
                );
                let guard = poisoned.into_inner();
                self.clear_poison();
                guard
            }
        }
    }
}

/// Test-only tally of the work a request does on this thread: every state
/// mutex taken (`lock_or_recover`) and every SQLite connection taken
/// (`Store::conn`). Two requests that must be indistinguishable by timing
/// (a loca hidden from the caller, an id naming nothing) are compared on it.
/// Per thread, so tests running in parallel do not mix their counts.
#[cfg(test)]
pub(crate) mod work {
    use std::cell::Cell;

    thread_local! {
        pub(crate) static LOCKS: Cell<u64> = const { Cell::new(0) };
        pub(crate) static SQLITE: Cell<u64> = const { Cell::new(0) };
    }

    /// `(mutexes taken, SQLite connections taken)` on this thread since the
    /// last call, and start counting again from zero.
    pub(crate) fn take() -> (u64, u64) {
        (LOCKS.with(|n| n.replace(0)), SQLITE.with(|n| n.replace(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::RecoverMutex;
    use std::sync::{Arc, Mutex};

    #[test]
    fn poisoned_mutex_is_recovered_and_cleared() {
        let value = Arc::new(Mutex::new(7));
        let worker_value = Arc::clone(&value);
        let worker = std::thread::spawn(move || {
            let _guard = worker_value.lock_or_recover();
            panic!("intentional poison for recovery policy test");
        });
        assert!(worker.join().is_err());
        assert!(value.is_poisoned());

        *value.lock_or_recover() = 9;

        assert!(!value.is_poisoned());
        assert_eq!(*value.lock_or_recover(), 9);
    }
}
