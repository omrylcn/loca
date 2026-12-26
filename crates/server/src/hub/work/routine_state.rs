//! A routine with its periods, and what each act makes of them: the period to do, an edit, a period come due, done, a reminder's turn.
//!
//! Pure: no clock, no store, no lock. The hub reads a routine, asks one of
//! these for the next state, and commits it against the revision it read
//! (`Store::commit_routine`), so every rule here holds under a race too.
//!
//! A period has a row from the moment it comes due, or is done before that.
//! `next_due_at` of the routine is the due moment of the first period with no
//! row yet. A period not done when the next one comes due is missed.

use protocol::{Routine, RoutinePeriod, RoutinePeriodState};

use super::routine_period::{Cadence, Period, Schedule, ScheduleError};
use crate::store::routines::{PeriodRecord, RoutineRecord, RoutineState};

/// The wait between a period's reminders, and until it is overdue.
pub(super) const REMIND_EVERY_MS: u64 = 24 * 60 * 60 * 1000;
/// The owner, the owner again, the Operator.
pub(super) const REMIND_STEPS: u32 = 3;
/// How many earlier periods a routine shows.
const HISTORY_MAX: usize = 8;

/// A reminder whose time has come: one, however many were missed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Turn {
    /// Which of the steps it is, 1 … `REMIND_STEPS`.
    pub step: u32,
    /// The owner is told: at the first two steps, and at the last when no
    /// earlier one reached them.
    pub owner: bool,
    /// The watchers are told: once, when the period is overdue.
    pub watchers: bool,
    /// The Operator is told: at the last step.
    pub operator: bool,
}

pub(super) fn schedule_of(record: &RoutineRecord) -> Result<Schedule, ScheduleError> {
    let cadence = Cadence::of(record.cadence_kind, record.cadence_day)?;
    Schedule::new(cadence, record.due_minute, record.utc_offset_min)
}

fn same_schedule(a: &RoutineRecord, b: &RoutineRecord) -> bool {
    (
        a.cadence_kind,
        a.cadence_day,
        a.due_minute,
        a.utc_offset_min,
    ) == (
        b.cadence_kind,
        b.cadence_day,
        b.due_minute,
        b.utc_offset_min,
    )
}

/// The first period due at or after `now` that has no row in `periods`.
fn first_without_row(schedule: &Schedule, periods: &[PeriodRecord], now: u64) -> u64 {
    let mut next = schedule.next_due(now);
    while periods.iter().any(|row| row.key == schedule.key(next)) {
        next = schedule.next_period(next);
    }
    next.due_at
}

/// Is the period `row` still the one to do: not done, and the next one not
/// yet due?
fn is_open(schedule: &Schedule, row: &PeriodRecord, now: u64) -> bool {
    row.done_at.is_none()
        && schedule
            .period_of(&row.key)
            .is_some_and(|period| schedule.next_period(period).due_at > now)
}

/// The period to do now, or the current one: its key and its due moment.
fn current(state: &RoutineState, now: u64) -> Option<(String, u64)> {
    if state.record.paused {
        return None;
    }
    let schedule = schedule_of(&state.record).ok()?;
    if let Some(row) = state.periods.first() {
        // A done period is shown until its week or month is over.
        let shown = match (row.done_at, schedule.period_of(&row.key)) {
            (Some(_), Some(period)) => schedule.next_period(period).start > now,
            _ => is_open(&schedule, row, now),
        };
        if shown {
            return Some((row.key.clone(), row.due_at));
        }
    }
    let mut period = schedule.period_at(state.record.next_due_at?);
    loop {
        let next = schedule.next_period(period);
        if next.due_at > now {
            break;
        }
        period = next;
    }
    Some((schedule.key(period), period.due_at))
}

fn shown(row: &PeriodRecord, state: RoutinePeriodState) -> RoutinePeriod {
    RoutinePeriod {
        key: row.key.clone(),
        due_at: row.due_at,
        state,
        done_by: row.done_by.clone(),
        done_at: row.done_at,
        note: row.note.clone(),
    }
}

/// A routine as the wire gives it at `now`. In a loca that is `closed`
/// nothing is due.
pub(super) fn view(state: RoutineState, now: u64, closed: bool) -> Routine {
    let schedule = schedule_of(&state.record).ok();
    let current = current(&state, now).filter(|_| !closed);
    let period = current.as_ref().map(|(key, due_at)| {
        let row = state.periods.iter().find(|row| &row.key == key);
        let standing = if row.is_some_and(|row| row.done_at.is_some()) {
            RoutinePeriodState::Done
        } else if now >= due_at.saturating_add(REMIND_EVERY_MS) {
            RoutinePeriodState::Overdue
        } else if now >= *due_at || schedule.is_some_and(|s| s.same_day(now, *due_at)) {
            RoutinePeriodState::Due
        } else {
            RoutinePeriodState::Upcoming
        };
        match row {
            Some(row) => shown(row, standing),
            None => RoutinePeriod {
                key: key.clone(),
                due_at: *due_at,
                state: standing,
                done_by: None,
                done_at: None,
                note: None,
            },
        }
    });
    let history = state
        .periods
        .iter()
        .filter(|row| current.as_ref().is_none_or(|(key, _)| *key != row.key))
        .filter(|row| row.done_at.is_some() || row.due_at <= now)
        .take(HISTORY_MAX)
        .map(|row| match row.done_at {
            Some(_) => shown(row, RoutinePeriodState::Done),
            None => shown(row, RoutinePeriodState::Missed),
        })
        .collect();
    let record = state.record;
    Routine {
        id: record.id,
        room: record.room,
        title: record.title,
        owner: record.owner_principal,
        cadence: record.cadence_kind,
        day: record.cadence_day,
        due_minute: record.due_minute,
        utc_offset_min: record.utc_offset_min,
        watchers: record.watchers,
        created_by: record.created_by,
        paused: record.paused,
        paused_reason: record
            .owner_left
            .then(|| "owner_left".to_string())
            .filter(|_| record.paused),
        created_at: record.created_at,
        rev: record.rev,
        next_due_at: record.next_due_at.filter(|_| !closed && !record.paused),
        period,
        history,
        can_finish: None,
    }
}

/// What an edit makes of a routine.
pub(super) struct Edited {
    pub state: RoutineState,
    /// The key of a period that no longer exists: its cadence is gone.
    pub dropped: Option<String>,
    /// The reminders sent so far are over.
    pub restarted: bool,
}

/// `before` with its record replaced by `after` at `now`: the periods follow
/// a changed schedule, owner or pause. A done period stays done; the one to
/// do now takes its new due moment and its reminders begin again.
pub(super) fn edited(
    before: &RoutineState,
    after: RoutineRecord,
    now: u64,
) -> Result<Edited, ScheduleError> {
    let schedule = schedule_of(&after)?;
    let was = &before.record;
    let rescheduled = !same_schedule(was, &after);
    let resumed = was.paused && !after.paused;
    let new_owner = was.owner_principal != after.owner_principal;
    let mut state = RoutineState {
        record: after,
        periods: before.periods.clone(),
    };
    let was_open = match (schedule_of(was), before.periods.first()) {
        (Ok(schedule), Some(row)) => is_open(&schedule, row, now),
        _ => false,
    };
    let mut dropped = None;
    if was_open && was.cadence_kind != state.record.cadence_kind {
        dropped = Some(state.periods.remove(0).key);
    } else if let Some(row) = state.periods.first_mut().filter(|_| was_open) {
        if rescheduled {
            if let Some(period) = schedule.period_of(&row.key) {
                row.due_at = period.due_at;
                row.watchers_told = false;
            }
        }
        if rescheduled || resumed || new_owner {
            row.attempts = 0;
            row.reminded_at = None;
            row.remind_at = Some(row.due_at.max(now));
        }
        if state.record.paused || !is_open(&schedule, row, now) {
            row.remind_at = None;
        }
    }
    if state.record.paused {
        state.record.next_due_at = None;
    } else if rescheduled || resumed {
        state.record.next_due_at = Some(first_without_row(&schedule, &state.periods, now));
    }
    state.record.owner_left &= state.record.paused && !new_owner;
    Ok(Edited {
        restarted: rescheduled || new_owner || was.paused != state.record.paused,
        state,
        dropped,
    })
}

/// A new routine's first due moment: the next one from `now`, so one
/// declared after this week's moment waits for the next.
pub(super) fn first_due(record: &RoutineRecord, now: u64) -> Result<u64, ScheduleError> {
    Ok(schedule_of(record)?.next_due(now).due_at)
}

/// What a request to mark a period done comes to.
pub(super) enum Finish {
    /// It was done already: the routine as it stands.
    Already,
    /// The routine names no such period.
    NoSuchPeriod,
    Done {
        state: Box<RoutineState>,
        key: String,
    },
}

/// Mark `key` done (the period to do now when absent) by the principal `by`.
/// Any period the routine shows may be marked, a missed one included.
pub(super) fn finished(
    state: &RoutineState,
    key: Option<&str>,
    by: &str,
    note: Option<String>,
    now: u64,
) -> Finish {
    let Some((current_key, due_at)) = current(state, now) else {
        return Finish::NoSuchPeriod;
    };
    let key = key.unwrap_or(&current_key).to_string();
    let mut state = state.clone();
    if !state.periods.iter().any(|row| row.key == key) {
        if key != current_key {
            return Finish::NoSuchPeriod;
        }
        // Done before it came due, or before the sweep saw it come due.
        let Ok(schedule) = schedule_of(&state.record) else {
            return Finish::NoSuchPeriod;
        };
        close_reminders(&mut state.periods);
        state.periods.insert(0, new_row(key.clone(), due_at));
        state.record.next_due_at = Some(first_without_row(&schedule, &state.periods, now));
    }
    let Some(row) = state.periods.iter_mut().find(|row| row.key == key) else {
        return Finish::NoSuchPeriod;
    };
    if row.done_at.is_some() {
        return Finish::Already;
    }
    row.done_by = Some(by.to_string());
    row.done_at = Some(now);
    row.note = note;
    row.remind_at = None;
    Finish::Done {
        state: Box::new(state),
        key,
    }
}

/// What a request to take a Done back comes to.
pub(super) enum Undo {
    /// It is not done: the routine as it stands.
    NotDone,
    /// Not the period to do now: what is past stays as it was marked.
    NotCurrent,
    Undone {
        state: Box<RoutineState>,
        key: String,
    },
}

/// Take back the Done of `key` (the period to do now when absent), its note
/// with it. The reminders go on where they were: the next one at its own
/// hour, never at once for what passed while it was done, except the first
/// when there has been none.
pub(super) fn undone(state: &RoutineState, key: Option<&str>, now: u64) -> Undo {
    let Some((current_key, _)) = current(state, now) else {
        return Undo::NotCurrent;
    };
    if key.is_some_and(|key| key != current_key) {
        return Undo::NotCurrent;
    }
    let mut state = state.clone();
    let row = state.periods.iter_mut().find(|row| row.key == current_key);
    let Some(row) = row.filter(|row| row.done_at.is_some()) else {
        return Undo::NotDone;
    };
    row.done_by = None;
    row.done_at = None;
    row.note = None;
    row.remind_at = match row.attempts {
        0 => Some(row.due_at.max(now)),
        REMIND_STEPS.. => None,
        taken => {
            let passed = now.saturating_sub(row.due_at) / REMIND_EVERY_MS + 1;
            Some(row.due_at + passed.max(u64::from(taken)) * REMIND_EVERY_MS)
        }
    };
    Undo::Undone {
        state: Box::new(state),
        key: current_key,
    }
}

/// Is the latest period with a row still the one to do?
pub(super) fn has_open_period(state: &RoutineState, now: u64) -> bool {
    match (schedule_of(&state.record), state.periods.first()) {
        (Ok(schedule), Some(row)) => is_open(&schedule, row, now),
        _ => false,
    }
}

fn new_row(key: String, due_at: u64) -> PeriodRecord {
    PeriodRecord {
        key,
        due_at,
        done_by: None,
        done_at: None,
        note: None,
        reminded_at: None,
        attempts: 0,
        remind_at: None,
        watchers_told: false,
    }
}

fn close_reminders(periods: &mut [PeriodRecord]) {
    for row in periods {
        row.remind_at = None;
    }
}

/// Every period that has come due by `now` with its row, and the one
/// reminder whose time has come. After a stop the periods in between are
/// missed without a word and only the latest speaks. `None`: nothing is due.
pub(super) fn swept(state: &RoutineState, now: u64) -> Option<(RoutineState, Option<Turn>)> {
    if state.record.paused {
        return None;
    }
    let schedule = schedule_of(&state.record).ok()?;
    let mut state = state.clone();
    let mut changed = false;
    if let Some(next) = state.record.next_due_at.filter(|next| *next <= now) {
        let mut period = schedule.period_at(next);
        let mut due: Vec<Period> = Vec::new();
        while period.due_at <= now {
            due.push(period);
            period = schedule.next_period(period);
        }
        close_reminders(&mut state.periods);
        // No more than the history can show.
        for period in due.iter().skip(due.len().saturating_sub(HISTORY_MAX + 1)) {
            state
                .periods
                .insert(0, new_row(schedule.key(*period), period.due_at));
        }
        if let Some(row) = state.periods.first_mut() {
            row.remind_at = Some(row.due_at);
        }
        state.record.next_due_at = Some(first_without_row(&schedule, &state.periods, now));
        changed = true;
    }
    let mut turn = None;
    if let Some(row) = state.periods.first_mut() {
        if let Some(at) = row.remind_at.filter(|at| *at <= now) {
            changed = true;
            if is_open(&schedule, row, now) {
                let late = u32::try_from((now - at) / REMIND_EVERY_MS).unwrap_or(u32::MAX);
                let step = row
                    .attempts
                    .saturating_add(1)
                    .saturating_add(late)
                    .min(REMIND_STEPS);
                let overdue = now >= row.due_at.saturating_add(REMIND_EVERY_MS);
                let told = Turn {
                    step,
                    owner: step < REMIND_STEPS || row.attempts == 0,
                    watchers: overdue && !row.watchers_told,
                    operator: step == REMIND_STEPS,
                };
                let taken = u64::from(step - row.attempts);
                row.attempts = step;
                row.reminded_at = Some(now);
                row.watchers_told |= told.watchers;
                row.remind_at =
                    (step < REMIND_STEPS).then_some(at.saturating_add(taken * REMIND_EVERY_MS));
                turn = Some(told);
            } else {
                row.remind_at = None;
            }
        }
    }
    changed.then_some((state, turn))
}

/// The routine after its loca was closed, or the extension off, while
/// something came due: the clock begins again at `now`. What came due
/// meanwhile is not reminded, and what was open waits another day.
pub(super) fn released(state: &RoutineState, now: u64) -> RoutineState {
    let mut state = state.clone();
    state.record.held = false;
    let Ok(schedule) = schedule_of(&state.record) else {
        return state;
    };
    if state.record.paused {
        return state;
    }
    if let Some(row) = state.periods.first_mut() {
        let open = is_open(&schedule, row, now);
        row.remind_at = row
            .remind_at
            .filter(|_| open)
            .map(|at| at.max(now + REMIND_EVERY_MS));
    }
    state.record.next_due_at = Some(first_without_row(&schedule, &state.periods, now));
    state
}

/// The routine paused by the server because its owner left the loca.
pub(super) fn owner_gone(state: &RoutineState) -> RoutineState {
    let mut state = state.clone();
    state.record.paused = true;
    state.record.owner_left = true;
    state.record.next_due_at = None;
    close_reminders(&mut state.periods);
    state
}
