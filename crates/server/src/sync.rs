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

/// Test-only store faults (`fault.rs`), asked by `Store::conn`.
#[cfg(test)]
#[path = "fault.rs"]
pub(crate) mod fault;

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

    /// The injector fails exactly the k-th store access, then none; a seed
    /// fails the same accesses every run.
    #[test]
    fn a_store_fault_fails_exactly_the_access_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path().join("f.db").to_str()).unwrap();
        let read = || store.meeting_evictions("m1-x").is_ok();
        super::fault::fail_at(2);
        assert_eq!([read(), read(), read()], [true, false, true]);
        let run = |seed| {
            super::fault::fail_randomly(seed, 50);
            let seen: Vec<bool> = (0..32).map(|_| read()).collect();
            super::fault::heal();
            seen
        };
        assert_eq!(run(7), run(7));
        assert!(run(7).contains(&false) && run(7).contains(&true));
        assert!(read());
        // A commit that fails leaves nothing; a write that lands but is
        // reported failed leaves its row.
        use super::fault::{fault_at, Kind};
        store.add_meeting_eviction("m1-x", "pr_a").unwrap();
        fault_at(1, Kind::CommitFails);
        assert!(store.keep_meeting_evictions_of(&[]).is_err());
        assert_eq!(
            store.meeting_evictions("m1-x").unwrap(),
            vec!["pr_a".to_string()]
        );
        fault_at(1, Kind::Applied);
        assert!(store.add_meeting_eviction("m1-x", "pr_b").is_err());
        assert_eq!(store.meeting_evictions("m1-x").unwrap().len(), 2);
    }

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
