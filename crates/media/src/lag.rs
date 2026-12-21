//! How late the media loop runs against its due timers: the worst lag over about the last minute.
//!
//! An operator sees in `--status` when one core stops keeping up.
use std::time::{Duration, Instant};

/// The span the worst lag is kept for; the report covers the current span and the one before it.
const SPAN: Duration = Duration::from_secs(60);

pub(crate) struct LagMeter {
    span_start: Instant,
    current: Duration,
    previous: Duration,
}

impl LagMeter {
    pub(crate) fn new(now: Instant) -> Self {
        LagMeter {
            span_start: now,
            current: Duration::ZERO,
            previous: Duration::ZERO,
        }
    }

    fn roll(&mut self, now: Instant) {
        let since = now.saturating_duration_since(self.span_start);
        if since >= SPAN * 2 {
            (self.previous, self.current) = (Duration::ZERO, Duration::ZERO);
            self.span_start = now;
        } else if since >= SPAN {
            self.previous = self.current;
            self.current = Duration::ZERO;
            self.span_start += SPAN;
        }
    }

    /// Notes that the loop reached a timer due at `due` only at `now`.
    pub(crate) fn record(&mut self, due: Instant, now: Instant) {
        self.roll(now);
        self.current = self.current.max(now.saturating_duration_since(due));
    }

    /// The worst lag of the last one to two minutes.
    pub(crate) fn worst(&mut self, now: Instant) -> Duration {
        self.roll(now);
        self.current.max(self.previous)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worst_lag_is_kept_for_a_minute_and_then_forgotten() {
        let t0 = Instant::now();
        let mut meter = LagMeter::new(t0);
        meter.record(t0, t0 + Duration::from_millis(3));
        meter.record(
            t0 + Duration::from_secs(1),
            t0 + Duration::from_millis(1_040),
        );
        assert_eq!(
            meter.worst(t0 + Duration::from_secs(2)),
            Duration::from_millis(40)
        );
        assert_eq!(
            meter.worst(t0 + Duration::from_secs(90)),
            Duration::from_millis(40)
        );
        assert_eq!(meter.worst(t0 + Duration::from_secs(130)), Duration::ZERO);
    }
}
