//! Marking a routine's period done and taking that back: who may, the note, the Journal line, and the reminders that end or go on.

use protocol::{FinishRoutine, Routine, SenderType, UnfinishRoutine};

use super::super::Hub;
use super::routine_state::{self, Finish, Undo};
use super::routines::{reminder_key, RoutineChange, RoutineError};
use crate::store::routines::RoutineState;

/// The longest note on a done period, in characters.
pub const ROUTINE_NOTE_MAX: usize = 200;

/// A note on a done period, trimmed; an empty one is none.
fn checked_note(note: Option<&str>) -> Result<Option<String>, RoutineError> {
    let Some(note) = note.map(str::trim) else {
        return Ok(None);
    };
    if note.chars().count() > ROUTINE_NOTE_MAX {
        return Err(RoutineError::Invalid(format!(
            "a note is at most {ROUTINE_NOTE_MAX} characters"
        )));
    }
    if note.chars().any(super::super::identity::hidden_or_breaking) {
        return Err(RoutineError::Invalid(
            "a note is one line of plain text, with no control or invisible characters".into(),
        ));
    }
    Ok((!note.is_empty()).then(|| note.to_string()))
}

impl Hub {
    /// Mark a period of routine `id` done: the period to do now unless
    /// `asked` names another the routine shows. `principal` is who asks,
    /// `by` their verified name and kind, and `manages` whether they are the
    /// loca's Operator or a rank; anyone else must be the owner at the
    /// moment of the write. The first who does it is kept, with one Journal
    /// line; anyone after is answered with the routine as it stands.
    pub fn finish_routine(
        &self,
        room: &str,
        id: u64,
        principal: &str,
        by: (&str, SenderType),
        manages: bool,
        asked: FinishRoutine,
    ) -> Result<Routine, RoutineError> {
        self.change_done(room, id, principal, manages, |before| {
            let note = checked_note(asked.note.as_deref())?;
            let period = asked.period.as_deref();
            let (state, key) = match routine_state::finished(
                before,
                period,
                principal,
                note.clone(),
                (self.now_ms)(),
            ) {
                Finish::Done { state, key } => (*state, key),
                Finish::Already => return Ok(None),
                Finish::NoSuchPeriod => return Err(RoutineError::NoSuchPeriod),
            };
            let mut line = format!("routine done: {} ({key})", state.record.title);
            if let Some(note) = &note {
                line = format!("{line}: {note}");
            }
            let mut change = RoutineChange::to(state);
            change.settled = vec![reminder_key(id, Some(&key))];
            change.journal = Some((by.0.to_string(), by.1, line));
            Ok(Some(change))
        })
    }

    /// Take back the Done of the period to do now: a press by mistake. Whoever
    /// may mark it may take it back, whoever marked it. The note goes with it;
    /// the Journal, which only grows, gets a line that says so. One that is
    /// not done is answered as it stands.
    pub fn unfinish_routine(
        &self,
        room: &str,
        id: u64,
        principal: &str,
        by: (&str, SenderType),
        manages: bool,
        asked: UnfinishRoutine,
    ) -> Result<Routine, RoutineError> {
        self.change_done(room, id, principal, manages, |before| {
            let (state, key) =
                match routine_state::undone(before, asked.period.as_deref(), (self.now_ms)()) {
                    Undo::Undone { state, key } => (*state, key),
                    Undo::NotDone => return Ok(None),
                    Undo::NotCurrent => return Err(RoutineError::NotCurrent),
                };
            let line = format!("routine not done after all: {} ({key})", state.record.title);
            let mut change = RoutineChange::to(state);
            change.journal = Some((by.0.to_string(), by.1, line));
            Ok(Some(change))
        })
    }

    /// `change_routine` for a Done or its taking back: the owner's at the
    /// moment of the write, or theirs who manage; on a running routine in an
    /// open loca.
    fn change_done(
        &self,
        room: &str,
        id: u64,
        principal: &str,
        manages: bool,
        next: impl Fn(&RoutineState) -> Result<Option<RoutineChange>, RoutineError>,
    ) -> Result<Routine, RoutineError> {
        if !self.store.is_persistent() {
            return Err(RoutineError::NoStorage);
        }
        let changed = self.change_routine(room, id, |before| {
            if !manages && before.record.owner_principal != principal {
                return Err(RoutineError::NotYours);
            }
            self.routine_place(room)?;
            if before.record.paused {
                return Err(RoutineError::Paused);
            }
            next(before)
        });
        // Whoever may finish none learns nothing of which ids exist.
        match changed {
            Err(RoutineError::NotFound) if !manages => Err(RoutineError::NotYours),
            answer => answer,
        }
    }
}
