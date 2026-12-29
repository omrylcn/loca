//! The store's connection while one access holds it: timed, and a hold over a second is logged with the place that took it.
//!
//! Everything that asks the store waits behind this one hold, and mostly
//! what waits holds `rooms` itself. The line says which access it was.
use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use rusqlite::Connection;

/// A hold longer than this is logged.
const SLOW: Duration = Duration::from_secs(1);

pub(crate) struct Held<'a> {
    conn: MutexGuard<'a, Connection>,
    since: Instant,
    at: &'static Location<'static>,
}

impl<'a> Held<'a> {
    #[track_caller]
    pub(super) fn new(conn: MutexGuard<'a, Connection>) -> Self {
        Self {
            conn,
            since: Instant::now(),
            at: Location::caller(),
        }
    }
}

impl Deref for Held<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.conn
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let held = self.since.elapsed();
        if held > SLOW {
            tracing::warn!(
                held_ms = held.as_millis() as u64,
                at = %self.at,
                "the store was held over a second: whatever asked it waited"
            );
        }
    }
}
