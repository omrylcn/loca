//! Test-only store faults, per thread: the k-th access fails, its commit fails, its write lands but reports a failure, or it is slow.
//!
//! `Store::conn` asks [`access`] for every connection it takes, so reads
//! and writes are counted alike, one per access (`work::SQLITE`). What can
//! go wrong with one access:
//! - [`Kind::Fails`]: its statements fail (it is handed a connection with
//!   no tables), as a busy or broken store fails them;
//! - [`Kind::CommitFails`]: reads succeed, every commit is turned into a
//!   rollback (a full disk, an I/O error at commit);
//! - [`Kind::Applied`]: the write lands, then the store reports a failure
//!   (an fsync error after the data is durable), at the writes of the audio
//!   paths, which pass their result through [`reported`];
//! - [`Kind::Slow`]: it waits before it runs.
//!
//! With [`trace`] on, every access records where it came from (the store
//! method and the hub function that called it) and whether the `audio`
//! lock was held, so a sweep can show the k-th access of a faulty run is
//! the k-th of the healthy one, and which accesses ran under the lock.
use std::cell::{Cell, RefCell};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::Connection;

use crate::sync::{work, RecoverMutex};

/// What one faulty access does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Fails,
    CommitFails,
    Applied,
    Slow(Duration),
}

/// What a traced site ends with when the audio lock was held then.
pub(crate) const UNDER_AUDIO: &str = " [under the audio lock]";

/// Which access on this thread is faulty next.
#[derive(Clone, Copy)]
enum Plan {
    None,
    At(u64, Kind),
    Rate { state: u64, percent: u64 },
}

thread_local! {
    static PLAN: Cell<Plan> = const { Cell::new(Plan::None) };
    /// The access just taken was `Applied`: the next `reported` fails.
    static REPORT_FAILED: Cell<bool> = const { Cell::new(false) };
    static TRACE: Cell<bool> = const { Cell::new(false) };
    static SITES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The `k`-th store access on this thread from now (1 the next) fails, and
/// only that one.
pub(crate) fn fail_at(k: u64) {
    fault_at(k, Kind::Fails);
}

/// The `k`-th store access on this thread from now goes wrong as `kind`.
pub(crate) fn fault_at(k: u64, kind: Kind) {
    PLAN.with(|plan| plan.set(Plan::At(k.max(1), kind)));
}

/// Each store access on this thread fails with `percent` probability,
/// drawn from `seed` (splitmix64: the same run every time).
pub(crate) fn fail_randomly(seed: u64, percent: u64) {
    PLAN.with(|plan| {
        plan.set(Plan::Rate {
            state: seed,
            percent,
        })
    });
}

/// Store accesses on this thread go right again.
pub(crate) fn heal() {
    PLAN.with(|plan| plan.set(Plan::None));
    REPORT_FAILED.with(|failed| failed.set(false));
}

/// Record (or stop recording) where each access on this thread comes
/// from; `sites` takes what was recorded.
pub(crate) fn trace(on: bool) {
    TRACE.with(|trace| trace.set(on));
    SITES.with(|sites| sites.borrow_mut().clear());
}

pub(crate) fn sites() -> Vec<String> {
    SITES.with(|sites| std::mem::take(&mut *sites.borrow_mut()))
}

/// The connection one store access gets: the real one, prepared for the
/// fault planned for it, or one on which every statement fails.
pub(crate) fn access(real: Option<&Mutex<Connection>>) -> Option<MutexGuard<'_, Connection>> {
    let real = real?;
    work::SQLITE.with(|taken| taken.set(taken.get() + 1));
    if TRACE.with(Cell::get) {
        let mut site = site();
        if crate::hub::audio::lock::held() {
            site.push_str(UNDER_AUDIO);
        }
        SITES.with(|sites| sites.borrow_mut().push(site));
    }
    REPORT_FAILED.with(|failed| failed.set(false));
    let kind = PLAN.with(|plan| match plan.get() {
        Plan::None => None,
        Plan::At(1, kind) => {
            plan.set(Plan::None);
            Some(kind)
        }
        Plan::At(k, kind) => {
            plan.set(Plan::At(k - 1, kind));
            None
        }
        Plan::Rate { state, percent } => {
            let state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            plan.set(Plan::Rate { state, percent });
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % 100 < percent).then_some(Kind::Fails)
        }
    });
    if kind == Some(Kind::Fails) {
        return Some(broken());
    }
    if let Some(Kind::Slow(wait)) = kind {
        std::thread::sleep(wait);
    }
    let mut guard = real.lock_or_recover();
    let refuse = kind == Some(Kind::CommitFails);
    guard
        .commit_hook(Some(move || refuse))
        .expect("a commit hook is set on an open connection");
    REPORT_FAILED.with(|failed| failed.set(kind == Some(Kind::Applied)));
    Some(guard)
}

/// A write's result as the store reports it: under an `Applied` fault, a
/// write that succeeded is reported failed.
pub(crate) fn reported<T>(result: rusqlite::Result<T>) -> rusqlite::Result<T> {
    if result.is_ok() && REPORT_FAILED.with(|failed| failed.replace(false)) {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
            Some("injected: the write landed, the store reported a failure".into()),
        ));
    }
    result
}

/// A connection on which every statement fails (no table exists).
fn broken() -> MutexGuard<'static, Connection> {
    static BROKEN: LazyLock<Mutex<Connection>> =
        LazyLock::new(|| Mutex::new(Connection::open_in_memory().expect("in memory")));
    BROKEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The store method and the hub function that called it, from the stack.
fn site() -> String {
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    let frames: Vec<&str> = trace
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("room_server::") && !line.starts_with("at "))
        .collect();
    let store = frames
        .iter()
        .position(|frame| frame.contains("room_server::store::") && !frame.contains("::conn"));
    let named = |frame: &str| {
        frame
            .split_once(": ")
            .map_or(frame, |(_, name)| name)
            .trim_start_matches("room_server::")
            .to_string()
    };
    match store {
        Some(at) => {
            let caller = frames[at + 1..]
                .iter()
                .find(|frame| !frame.contains("room_server::store::"))
                .map_or(String::new(), |frame| named(frame));
            format!("{} <- {}", named(frames[at]), caller)
        }
        None => "an unnamed access".into(),
    }
}
