//! A routine's periods: the week or month each occurrence belongs to and its due moment, at the routine's own UTC offset.
//!
//! Pure: no clock, no store. A routine keeps one UTC offset in minutes, taken
//! from its creator's browser, and no time-zone rules, so a due time moves by
//! an hour against the wall clock where summer time begins or ends; the
//! creator edits the offset if it matters. A weekly period is the local week,
//! Monday to Sunday; a monthly one the local calendar month. A monthly day the
//! month does not have (the 31st in April, the 30th in February) falls on the
//! month's last day. Dates are counted in days since 1970-01-01 with the
//! civil-calendar formulas, so no date library is needed.

use protocol::CadenceKind;

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;
/// The widest offset a routine takes, either way: 14 hours (UTC+14 exists).
pub(crate) const MAX_OFFSET_MIN: i16 = 14 * 60;
/// Minutes in a day: a due minute is below it.
const DAY_MINUTES: u16 = 24 * 60;

/// How a routine recurs: on a weekday of every week (1 = Monday … 7 =
/// Sunday) or on a day of every month (1 … 31, clamped to the month's end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cadence {
    Weekly { weekday: u8 },
    Monthly { day: u8 },
}

/// When a routine is due: its cadence, the minute of the local day, and the
/// fixed UTC offset that makes it local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Schedule {
    pub cadence: Cadence,
    /// Minutes after local midnight, 0 … 1439.
    pub due_minute: u16,
    /// Local time minus UTC, in minutes (+180 for UTC+3).
    pub utc_offset_min: i16,
}

/// One occurrence: where its period begins and when it is due, both in
/// Unix milliseconds. Its name in `routine_periods` is `Schedule::key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Period {
    pub start: u64,
    pub due_at: u64,
}

/// Why a schedule was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScheduleError {
    Weekday,
    MonthDay,
    Minute,
    Offset,
}

impl ScheduleError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Weekday => "a weekly routine's day is 1 (Monday) to 7 (Sunday)",
            Self::MonthDay => "a monthly routine's day is 1 to 31",
            Self::Minute => "the due time is a minute of the day, 0 to 1439",
            Self::Offset => "the UTC offset is between -840 and 840 minutes",
        }
    }
}

impl Cadence {
    /// The cadence a kind and a day name, checked.
    pub(crate) fn of(kind: CadenceKind, day: u8) -> Result<Self, ScheduleError> {
        match kind {
            CadenceKind::Weekly if (1..=7).contains(&day) => Ok(Self::Weekly { weekday: day }),
            CadenceKind::Weekly => Err(ScheduleError::Weekday),
            CadenceKind::Monthly if (1..=31).contains(&day) => Ok(Self::Monthly { day }),
            CadenceKind::Monthly => Err(ScheduleError::MonthDay),
        }
    }
}

impl Schedule {
    /// A schedule, checked: a minute of the day and an offset within ±14 h.
    pub(crate) fn new(
        cadence: Cadence,
        due_minute: u16,
        utc_offset_min: i16,
    ) -> Result<Self, ScheduleError> {
        if due_minute >= DAY_MINUTES {
            return Err(ScheduleError::Minute);
        }
        if utc_offset_min.unsigned_abs() > MAX_OFFSET_MIN.unsigned_abs() {
            return Err(ScheduleError::Offset);
        }
        Ok(Self {
            cadence,
            due_minute,
            utc_offset_min,
        })
    }

    /// The period that holds the moment `at` (Unix ms), by local time.
    pub(crate) fn period_at(&self, at: u64) -> Period {
        let day = self.local_ms(at).div_euclid(DAY_MS);
        let first = match self.cadence {
            Cadence::Weekly { .. } => day - weekday_index(day),
            Cadence::Monthly { .. } => {
                let (year, month, _) = civil_from_days(day);
                days_from_civil(year, month, 1)
            }
        };
        self.period_from(first)
    }

    /// The period after `period`.
    pub(crate) fn next_period(&self, period: Period) -> Period {
        let first = self.local_ms(period.start).div_euclid(DAY_MS);
        let next = match self.cadence {
            Cadence::Weekly { .. } => first + 7,
            Cadence::Monthly { .. } => {
                let (year, month, _) = civil_from_days(first);
                if month == 12 {
                    days_from_civil(year + 1, 1, 1)
                } else {
                    days_from_civil(year, month + 1, 1)
                }
            }
        };
        self.period_from(next)
    }

    /// The first occurrence due at or after `now`: this period's while its
    /// due moment has not passed, else the next one's.
    pub(crate) fn next_due(&self, now: u64) -> Period {
        let period = self.period_at(now);
        if period.due_at >= now {
            period
        } else {
            self.next_period(period)
        }
    }

    /// The period's name: its local week (`2026-W52`, ISO 8601) or month
    /// (`2026-12`). It holds whatever the offset, the day and the time are
    /// changed to, so a done period stays done.
    pub(crate) fn key(&self, period: Period) -> String {
        let first = self.local_ms(period.start).div_euclid(DAY_MS);
        match self.cadence {
            Cadence::Weekly { .. } => {
                // A week belongs to the year its Thursday is in.
                let (year, _, _) = civil_from_days(first + 3);
                let week = (first - first_monday(year)) / 7 + 1;
                format!("{year}-W{week:02}")
            }
            Cadence::Monthly { .. } => {
                let (year, month, _) = civil_from_days(first);
                format!("{year}-{month:02}")
            }
        }
    }

    /// The period a key names under this schedule; `None` for a key of the
    /// other cadence and for one that names no week or month.
    pub(crate) fn period_of(&self, key: &str) -> Option<Period> {
        let (year, rest) = key.split_once('-')?;
        let year: i64 = year.parse().ok().filter(|y| (1970..10_000).contains(y))?;
        let first = match self.cadence {
            Cadence::Weekly { .. } => {
                let week: i64 = rest.strip_prefix('W')?.parse().ok()?;
                first_monday(year) + (week - 1) * 7
            }
            Cadence::Monthly { .. } => {
                let month: u32 = rest.parse().ok().filter(|m| (1..=12).contains(m))?;
                days_from_civil(year, month, 1)
            }
        };
        let period = self.period_from(first);
        (self.key(period) == key).then_some(period)
    }

    /// Do two moments fall on the same local day?
    pub(crate) fn same_day(&self, a: u64, b: u64) -> bool {
        self.local_ms(a).div_euclid(DAY_MS) == self.local_ms(b).div_euclid(DAY_MS)
    }

    /// A moment in this schedule's local time, in words:
    /// `Mon 21 Dec 2026 09:00 (UTC+3)`.
    pub(crate) fn words(&self, at: u64) -> String {
        const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let local = self.local_ms(at);
        let day = local.div_euclid(DAY_MS);
        let minute = local.rem_euclid(DAY_MS) / MINUTE_MS;
        let (year, month, date) = civil_from_days(day);
        let sign = if self.utc_offset_min < 0 { '-' } else { '+' };
        let offset = self.utc_offset_min.unsigned_abs();
        let mut zone = format!("UTC{sign}{}", offset / 60);
        if !offset.is_multiple_of(60) {
            zone.push_str(&format!(":{:02}", offset % 60));
        }
        format!(
            "{} {date} {} {year} {:02}:{:02} ({zone})",
            DAYS[weekday_index(day) as usize],
            MONTHS[month as usize - 1],
            minute / 60,
            minute % 60
        )
    }

    /// The period whose first local day is `first` (days since 1970-01-01).
    fn period_from(&self, first: i64) -> Period {
        let due_day = match self.cadence {
            Cadence::Weekly { weekday } => first + i64::from(weekday) - 1,
            Cadence::Monthly { day } => {
                let (year, month, _) = civil_from_days(first);
                first + i64::from(u32::from(day).min(days_in_month(year, month))) - 1
            }
        };
        Period {
            start: self.utc_ms(first * DAY_MS),
            due_at: self.utc_ms(due_day * DAY_MS + i64::from(self.due_minute) * MINUTE_MS),
        }
    }

    fn local_ms(&self, utc: u64) -> i64 {
        i64::try_from(utc).unwrap_or(i64::MAX) + i64::from(self.utc_offset_min) * MINUTE_MS
    }

    fn utc_ms(&self, local: i64) -> u64 {
        u64::try_from(local - i64::from(self.utc_offset_min) * MINUTE_MS).unwrap_or(0)
    }
}

/// Monday = 0 … Sunday = 6 for a day counted from 1970-01-01, a Thursday.
fn weekday_index(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The Monday that begins ISO week 1 of `year`: the week with 4 January.
fn first_monday(year: i64) -> i64 {
    let fourth = days_from_civil(year, 1, 4);
    fourth - weekday_index(fourth)
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = i64::from((month + 9) % 12);
    let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date (year, month 1–12, day 1–31) of a day since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u32;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    } as u32;
    let year = year_of_era + era * 400;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR_MS: u64 = 3_600_000;

    /// Unix ms of a UTC date and time.
    fn utc(year: i64, month: u32, day: u32, hour: u64, minute: u64) -> u64 {
        days_from_civil(year, month, day) as u64 * 86_400_000 + hour * HOUR_MS + minute * 60_000
    }

    fn weekly(weekday: u8, due_minute: u16, offset: i16) -> Schedule {
        Schedule::new(
            Cadence::of(CadenceKind::Weekly, weekday).unwrap(),
            due_minute,
            offset,
        )
        .unwrap()
    }

    fn monthly(day: u8, due_minute: u16, offset: i16) -> Schedule {
        Schedule::new(
            Cadence::of(CadenceKind::Monthly, day).unwrap(),
            due_minute,
            offset,
        )
        .unwrap()
    }

    #[test]
    fn civil_dates_round_trip_and_know_their_weekday() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        for (y, m, d) in [
            (2000, 2, 29),
            (2024, 2, 29),
            (2026, 12, 25),
            (2100, 3, 1),
            (1969, 12, 31),
        ] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
        // 2026-12-25 is a Friday; 2026-12-21 a Monday.
        assert_eq!(weekday_index(days_from_civil(2026, 12, 25)), 4);
        assert_eq!(weekday_index(days_from_civil(2026, 12, 21)), 0);
        assert_eq!(days_in_month(2027, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }

    #[test]
    fn a_weekly_period_is_the_local_week_and_due_on_its_weekday() {
        // Monday 09:00 at UTC+3, asked on Wednesday 2026-12-23 at noon UTC.
        let schedule = weekly(1, 9 * 60, 180);
        let now = utc(2026, 12, 23, 12, 0);
        let period = schedule.period_at(now);
        // Local Monday 00:00 (+03:00) is Sunday 21:00 UTC.
        assert_eq!(period.start, utc(2026, 12, 20, 21, 0));
        assert_eq!(period.due_at, utc(2026, 12, 21, 6, 0));
        // That due moment has passed: the next one is a week on.
        assert_eq!(
            schedule.next_due(now),
            Period {
                start: utc(2026, 12, 27, 21, 0),
                due_at: utc(2026, 12, 28, 6, 0),
            }
        );
        // Friday 17:30 in the same week is still ahead of Wednesday.
        let friday = weekly(5, 17 * 60 + 30, 180);
        assert_eq!(friday.next_due(now).due_at, utc(2026, 12, 25, 14, 30));
        // Sunday is the last day of the week, not the first.
        let sunday = weekly(7, 0, 0);
        assert_eq!(sunday.period_at(now).due_at, utc(2026, 12, 27, 0, 0));
    }

    #[test]
    fn a_due_moment_still_counts_at_its_exact_millisecond() {
        let schedule = weekly(1, 9 * 60, 0);
        let due = utc(2026, 12, 21, 9, 0);
        assert_eq!(schedule.next_due(due).due_at, due);
        assert_eq!(schedule.next_due(due + 1).due_at, utc(2026, 12, 28, 9, 0));
    }

    #[test]
    fn a_monthly_day_the_month_lacks_falls_on_its_last_day() {
        let schedule = monthly(31, 10 * 60, 0);
        let feb = schedule.period_at(utc(2027, 2, 10, 0, 0));
        assert_eq!(feb.start, utc(2027, 2, 1, 0, 0));
        assert_eq!(feb.due_at, utc(2027, 2, 28, 10, 0));
        assert_eq!(
            schedule.period_at(utc(2028, 2, 10, 0, 0)).due_at,
            utc(2028, 2, 29, 10, 0)
        );
        assert_eq!(
            schedule.period_at(utc(2027, 4, 1, 0, 0)).due_at,
            utc(2027, 4, 30, 10, 0)
        );
        assert_eq!(
            schedule.period_at(utc(2027, 5, 31, 23, 0)).due_at,
            utc(2027, 5, 31, 10, 0)
        );
        let thirtieth = monthly(30, 0, 0);
        assert_eq!(
            thirtieth.period_at(utc(2027, 2, 1, 0, 0)).due_at,
            utc(2027, 2, 28, 0, 0)
        );
    }

    #[test]
    fn the_offset_decides_which_local_day_and_month_it_is() {
        // 2027-01-01 02:00 UTC is still 31 December, 21:00, at UTC-5.
        let schedule = monthly(1, 8 * 60, -300);
        let now = utc(2027, 1, 1, 2, 0);
        let period = schedule.period_at(now);
        assert_eq!(period.start, utc(2026, 12, 1, 5, 0));
        assert_eq!(period.due_at, utc(2026, 12, 1, 13, 0));
        assert_eq!(schedule.next_due(now).due_at, utc(2027, 1, 1, 13, 0));
        // At UTC+14 the same moment is already 1 January, 16:00: January's
        // 08:00 has passed, so February's is next.
        let east = monthly(1, 8 * 60, 840);
        assert_eq!(east.period_at(now).start, utc(2026, 12, 31, 10, 0));
        assert_eq!(east.next_due(now).due_at, utc(2027, 1, 31, 18, 0));
    }

    #[test]
    fn periods_follow_each_other_without_gaps_across_a_year() {
        let schedule = monthly(31, 9 * 60, 180);
        let mut period = schedule.period_at(utc(2027, 1, 15, 0, 0));
        let mut months = Vec::new();
        for _ in 0..13 {
            let local_first = (period.start as i64 + 180 * 60_000).div_euclid(86_400_000);
            months.push(civil_from_days(local_first));
            let next = schedule.next_period(period);
            assert!(next.start > period.start && next.due_at > period.due_at);
            assert_eq!(schedule.period_at(next.start), next);
            assert_eq!(schedule.period_at(next.start - 1), period);
            period = next;
        }
        let expected: Vec<(i64, u32, u32)> = (1..=12)
            .map(|m| (2027, m, 1))
            .chain([(2028, 1, 1)])
            .collect();
        assert_eq!(months, expected);

        let week = weekly(3, 0, -600);
        let first = week.period_at(utc(2027, 3, 1, 0, 0));
        let second = week.next_period(first);
        assert_eq!(second.start - first.start, 7 * 24 * HOUR_MS);
        assert_eq!(second.due_at - first.due_at, 7 * 24 * HOUR_MS);
    }

    #[test]
    fn a_period_is_named_by_its_local_week_or_month_whatever_the_schedule() {
        let at = utc(2026, 12, 23, 12, 0);
        for schedule in [
            weekly(1, 540, 180),
            weekly(7, 0, -720),
            weekly(5, 1439, 840),
        ] {
            let period = schedule.period_at(at);
            assert_eq!(schedule.key(period), "2026-W52");
            assert_eq!(schedule.period_of("2026-W52"), Some(period));
        }
        let week = weekly(1, 0, 0);
        for (day, key) in [
            ((2026, 12, 31), "2026-W53"),
            ((2027, 1, 3), "2026-W53"),
            ((2027, 1, 4), "2027-W01"),
            ((2024, 12, 30), "2025-W01"),
        ] {
            let period = week.period_at(utc(day.0, day.1, day.2, 5, 0));
            assert_eq!(week.key(period), key);
            assert_eq!(week.period_of(key), Some(period));
        }
        let month = monthly(31, 600, -300);
        let february = month.period_at(utc(2027, 2, 10, 0, 0));
        assert_eq!(month.key(february), "2027-02");
        assert_eq!(month.period_of("2027-02"), Some(february));
        // Another cadence's name, a week the year lacks, and words are none.
        for wrong in [
            "2027-02", "2027-W53", "2027-W00", "2027-W1", "x", "", "-1-W05",
        ] {
            assert_eq!(week.period_of(wrong), None, "{wrong}");
        }
        for wrong in ["2026-W52", "2027-13", "2027-2", "2027-00"] {
            assert_eq!(month.period_of(wrong), None, "{wrong}");
        }
        assert_eq!(
            weekly(1, 540, 180).words(utc(2026, 12, 21, 6, 0)),
            "Mon 21 Dec 2026 09:00 (UTC+3)"
        );
        assert_eq!(
            weekly(1, 540, -210).words(utc(2027, 1, 1, 0, 5)),
            "Thu 31 Dec 2026 20:35 (UTC-3:30)"
        );
    }

    #[test]
    fn a_schedule_outside_its_ranges_is_refused() {
        assert_eq!(
            Cadence::of(CadenceKind::Weekly, 0),
            Err(ScheduleError::Weekday)
        );
        assert_eq!(
            Cadence::of(CadenceKind::Weekly, 8),
            Err(ScheduleError::Weekday)
        );
        assert_eq!(
            Cadence::of(CadenceKind::Monthly, 0),
            Err(ScheduleError::MonthDay)
        );
        assert_eq!(
            Cadence::of(CadenceKind::Monthly, 32),
            Err(ScheduleError::MonthDay)
        );
        let cadence = Cadence::of(CadenceKind::Monthly, 31).unwrap();
        assert_eq!(cadence, Cadence::Monthly { day: 31 });
        assert_eq!(Schedule::new(cadence, 1440, 0), Err(ScheduleError::Minute));
        assert_eq!(Schedule::new(cadence, 0, 841), Err(ScheduleError::Offset));
        assert_eq!(Schedule::new(cadence, 0, -841), Err(ScheduleError::Offset));
        // The lowest offset there is has no positive twin to compare with.
        assert_eq!(
            Schedule::new(cadence, 0, i16::MIN),
            Err(ScheduleError::Offset)
        );
        assert!(Schedule::new(cadence, 1439, -840).is_ok());
        for error in [
            ScheduleError::Weekday,
            ScheduleError::MonthDay,
            ScheduleError::Minute,
            ScheduleError::Offset,
        ] {
            assert!(!error.message().is_empty());
        }
    }
}
