//! A loca's routines in the hub: declaring, editing, finishing, deleting and listing them, who may own or watch one, and their frames.
//!
//! The route has already checked who may act (the loca's Operator, the
//! Master or a Smaster; never the Lead; the owner too for Done). Here the
//! rest is checked: the title, the schedule (`routine_period`), and that the
//! owner and every watcher hold a seat in the loca. Nothing is kept in the
//! hub: the store is the one copy, and each answer reads it.
//!
//! `change_routine` is the one way a routine changes, for a person's request
//! and for the sweep (`routine_sweep.rs`) alike: read it, work out its next
//! state, commit that against the revision read, and begin again when
//! somebody else was first.

use std::collections::{BTreeMap, HashMap};

use protocol::{
    CareReason, CreateRoutine, EditRoutine, JournalEntry, Routine, RoutinePerson, SenderType,
    ServerFrame,
};

use super::super::{BuildingRole, CareDraft, Hub, Room, SeatSource};
use super::routine_period::ScheduleError;
use super::routine_state;
use crate::store::routines::{
    RoutineEffects, RoutineInsert, RoutineNotice, RoutineRecord, RoutineState,
};
use crate::sync::RecoverMutex;

/// The most routines a loca holds, paused ones included.
pub const ROUTINES_MAX: usize = 50;
/// How often a change is worked out again when another one was first.
const CHANGE_TRIES: usize = 8;

/// The longest title, in characters.
pub const ROUTINE_TITLE_MAX: usize = 200;
/// The most people a routine reminds besides its owner.
pub const ROUTINE_WATCHERS_MAX: usize = 20;

/// Why a routine was not declared, changed or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineError {
    /// No routine with that id in this loca.
    NotFound,
    /// The caller is neither its owner nor one who may change it.
    NotYours,
    /// The request itself is wrong (title, schedule, watchers).
    Invalid(String),
    /// The owner or a watcher holds no seat in the loca.
    NotSeated(String),
    /// The loca is closed (read-only) or sealed.
    NotWritable,
    /// The loca holds `ROUTINES_MAX` already.
    Full,
    /// A paused routine has no period to mark done.
    Paused,
    /// The routine shows no such period.
    NoSuchPeriod,
    /// A Done of a period that is over is not taken back.
    NotCurrent,
    /// No database: routines are kept only in one.
    NoStorage,
    Storage,
}

impl RoutineError {
    pub fn message(&self) -> String {
        match self {
            Self::NotFound => "no such routine in this loca".into(),
            Self::NotYours => {
                "only its owner, this loca's operator, the Master or a Smaster marks \
                               a routine done or takes it back"
                    .into()
            }
            Self::Invalid(why) => why.clone(),
            Self::NotSeated(who) => {
                format!("{who} has no seat in this loca: a routine's owner and watchers sit here")
            }
            Self::NotWritable => "this loca is closed — read-only".into(),
            Self::Full => {
                format!("this loca already has {ROUTINES_MAX} routines; delete one first")
            }
            Self::Paused => "this routine is paused: resume it first".into(),
            Self::NoSuchPeriod => "this routine shows no such period".into(),
            Self::NotCurrent => {
                "only the Done of the current week or month can be taken back".into()
            }
            Self::NoStorage => "routines need the Building's database".into(),
            Self::Storage => "could not save the routine — try again".into(),
        }
    }
}

impl From<ScheduleError> for RoutineError {
    fn from(error: ScheduleError) -> Self {
        Self::Invalid(error.message().into())
    }
}

/// A title, trimmed, one line of plain text.
fn checked_title(title: &str) -> Result<String, RoutineError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(RoutineError::Invalid("a routine needs a title".into()));
    }
    if title.chars().count() > ROUTINE_TITLE_MAX {
        return Err(RoutineError::Invalid(format!(
            "a routine's title is at most {ROUTINE_TITLE_MAX} characters"
        )));
    }
    if title
        .chars()
        .any(super::super::identity::hidden_or_breaking)
    {
        return Err(RoutineError::Invalid(
            "a routine's title is one line of plain text, with no control or invisible characters"
                .into(),
        ));
    }
    Ok(title.to_string())
}

/// The attention key a routine's reminders are filed under: all of them, or
/// those of one period.
pub(super) fn reminder_key(id: u64, period: Option<&str>) -> String {
    match period {
        Some(period) => format!("routine:{id}:{period}"),
        None => format!("routine:{id}"),
    }
}

/// One reminder of a routine, to one principal.
pub(super) struct RoutineReminder {
    /// Under what it is filed, without the principal and the revision that
    /// make it this one reminder's.
    pub under: String,
    pub principal: String,
    pub name: String,
    pub subject: String,
    pub step: u32,
    pub escalated: bool,
    /// The Building notification for a person who has no connection in the
    /// loca, its title and body: it names the loca, never the routine.
    /// Agents get none: they are woken by the reminder itself.
    pub notice: Option<(String, &'static str)>,
}

/// A routine's next state and what goes with it.
pub(super) struct RoutineChange {
    pub state: RoutineState,
    pub dropped: Option<String>,
    /// Attention keys whose reminders are over.
    pub settled: Vec<String>,
    /// A Journal line: who, their kind, the words.
    pub journal: Option<(String, SenderType, String)>,
    pub reminders: Vec<RoutineReminder>,
    /// Whether the loca's pages are told (not while the extension is off).
    pub announced: bool,
}

impl RoutineChange {
    pub(super) fn to(state: RoutineState) -> Self {
        Self {
            state,
            dropped: None,
            settled: Vec::new(),
            journal: None,
            reminders: Vec::new(),
            announced: true,
        }
    }
}

impl Hub {
    /// May `principal` own or watch a routine in `room`: a live invite there
    /// or the loca's Operator appointment (`human_seated`), or, where the
    /// door lets them in, a person of the loca's floor (whose seat needs no
    /// invite) or a rank? An agent of the floor enters a loca only when it is
    /// called there, so it needs its invite. The one answer for declaring, for whether an owner has
    /// left, and for whether a stored reminder is still theirs.
    pub fn seated_in(&self, room: &str, principal: &str) -> bool {
        if self.human_seated(room, principal) {
            return true;
        }
        let Some(who) = self.store.active_principal(principal) else {
            return false;
        };
        let ranked = matches!(who.role, BuildingRole::Master | BuildingRole::Smaster);
        let of_floor = || {
            who.kind == SenderType::User
                && self.loca_policy(room).seats == SeatSource::Group
                && self.group_gate(room, &[principal]) == Some(true)
        };
        (ranked || of_floor()) && self.person_door(room, principal).is_allowed()
    }

    /// Every routine of `room`, oldest first.
    pub fn routines(&self, room: &str) -> Result<Vec<Routine>, RoutineError> {
        let now = (self.now_ms)();
        let closed = !self.is_writable(room);
        let states = self
            .store
            .room_routines(room)
            .map_err(|_| RoutineError::Storage)?;
        Ok(states
            .into_iter()
            .map(|state| routine_state::view(state, now, closed))
            .collect())
    }

    /// The people `routines` name (owner, watchers, who marked a period
    /// done), and, for a caller who may change routines, everyone who may
    /// own one here. By name.
    pub fn routine_people(
        &self,
        room: &str,
        routines: &[Routine],
        manages: bool,
    ) -> Result<Vec<RoutinePerson>, RoutineError> {
        let mut ids: BTreeMap<String, ()> = BTreeMap::new();
        for routine in routines {
            ids.insert(routine.owner.clone(), ());
            let doers = routine.period.iter().chain(&routine.history);
            ids.extend(doers.filter_map(|p| p.done_by.clone()).map(|id| (id, ())));
            ids.extend(routine.watchers.iter().map(|id| (id.clone(), ())));
        }
        if manages {
            let may_own = self
                .store
                .active_principals()
                .into_iter()
                .filter(|who| self.seated_in(room, &who.id));
            ids.extend(may_own.map(|who| (who.id, ())));
        }
        let mut people = Vec::new();
        for id in ids.into_keys() {
            let known = self
                .store
                .principal_ever(&id)
                .map_err(|_| RoutineError::Storage)?;
            if let Some(who) = known {
                people.push(RoutinePerson {
                    seated: self.seated_in(room, &id),
                    principal_id: id,
                    name: who.display_name,
                    kind: who.kind,
                });
            }
        }
        people.sort_by_key(|who| (who.name.to_lowercase(), who.principal_id.clone()));
        Ok(people)
    }

    /// Declare a routine in `room`, by `by` (the name the server verified)
    /// and their principal. The caller has already checked authority.
    pub fn create_routine(
        &self,
        room: &str,
        by: &str,
        by_principal: Option<String>,
        asked: CreateRoutine,
    ) -> Result<Routine, RoutineError> {
        let now = (self.now_ms)();
        let record = RoutineRecord {
            id: 0,
            room: room.to_string(),
            title: checked_title(&asked.title)?,
            owner_principal: asked.owner.trim().to_string(),
            cadence_kind: asked.cadence,
            cadence_day: asked.day,
            due_minute: asked.due_minute,
            utc_offset_min: asked.utc_offset_min,
            watchers: asked.watchers,
            created_by: by.to_string(),
            created_principal: by_principal,
            paused: false,
            owner_left: false,
            created_at: now,
            rev: 1,
            next_due_at: None,
            held: false,
        };
        let mut record = self.checked_shape(record)?;
        record.next_due_at = Some(routine_state::first_due(&record, now)?);
        self.require_seated(
            &record.room,
            std::iter::once(&record.owner_principal).chain(&record.watchers),
        )?;
        let rooms = self.rooms.lock_or_recover();
        let kept = match self.store.insert_routine(&record, ROUTINES_MAX) {
            Ok(RoutineInsert::Kept(kept)) => kept,
            Ok(RoutineInsert::Full) => return Err(RoutineError::Full),
            Ok(RoutineInsert::NoStorage) => return Err(RoutineError::NoStorage),
            Err(_) => return Err(RoutineError::Storage),
        };
        let state = RoutineState {
            record: kept,
            periods: Vec::new(),
        };
        Ok(self.announce_routine(&rooms, state))
    }

    /// Change routine `id` of `room`: what `asked` gives changes, the rest
    /// stays as it is at the moment of the write. Resuming checks the
    /// owner's seat again, so a routine paused because its owner left is not
    /// resumed for nobody. The caller has already checked authority.
    pub fn edit_routine(
        &self,
        room: &str,
        id: u64,
        asked: EditRoutine,
    ) -> Result<Routine, RoutineError> {
        if asked.cadence.is_some() != asked.day.is_some() {
            return Err(RoutineError::Invalid(
                "give the cadence and the day together".into(),
            ));
        }
        let title = asked.title.as_deref().map(checked_title).transpose()?;
        self.routine_place(room)?;
        self.change_routine(room, id, |before| {
            let current = before.record.clone();
            let record = self.checked_shape(RoutineRecord {
                title: title.clone().unwrap_or(current.title),
                owner_principal: asked
                    .owner
                    .as_ref()
                    .map(|owner| owner.trim().to_string())
                    .unwrap_or(current.owner_principal),
                cadence_kind: asked.cadence.unwrap_or(current.cadence_kind),
                cadence_day: asked.day.unwrap_or(current.cadence_day),
                due_minute: asked.due_minute.unwrap_or(current.due_minute),
                utc_offset_min: asked.utc_offset_min.unwrap_or(current.utc_offset_min),
                watchers: asked.watchers.clone().unwrap_or(current.watchers),
                paused: asked.paused.unwrap_or(current.paused),
                ..current
            })?;
            // An owner named now, or one a resumed routine will remind
            // again, needs a seat; so does a watcher added. Who was there
            // before is not asked again: the sweep pauses for an owner gone.
            let was = &before.record;
            let new_owner = record.owner_principal != was.owner_principal;
            if new_owner || (was.paused && !record.paused) {
                self.require_seated(&record.room, [&record.owner_principal])?;
            }
            self.require_seated(
                &record.room,
                record.watchers.iter().filter(|w| !was.watchers.contains(w)),
            )?;
            let edited = routine_state::edited(before, record, (self.now_ms)())?;
            let mut change = RoutineChange::to(edited.state);
            change.dropped = edited.dropped;
            if edited.restarted {
                change.settled = vec![reminder_key(id, None)];
            }
            Ok(Some(change))
        })
    }

    /// Delete routine `id` of `room`, its periods with it. The caller has
    /// already checked authority.
    pub fn delete_routine(&self, room: &str, id: u64) -> Result<(), RoutineError> {
        self.routine_place(room)?;
        let now = (self.now_ms)();
        let mut rooms = self.rooms.lock_or_recover();
        let deleted = self
            .store
            .delete_routine(room, id, now)
            .map_err(|_| RoutineError::Storage)?;
        if !deleted {
            return Err(RoutineError::NotFound);
        }
        if let Some(r) = rooms.get_mut(room) {
            Self::resolve_condition_attention(r, room, &reminder_key(id, None), now);
            let _ = r.tx.send(ServerFrame::RoutineRemoved { id });
        }
        Ok(())
    }

    /// Routines are kept, and `room` takes a change.
    pub(super) fn routine_place(&self, room: &str) -> Result<(), RoutineError> {
        if !self.store.is_persistent() {
            return Err(RoutineError::NoStorage);
        }
        if !self.is_writable(room) {
            return Err(RoutineError::NotWritable);
        }
        Ok(())
    }

    fn read_routine(&self, room: &str, id: u64) -> Result<RoutineState, RoutineError> {
        self.store
            .routine(room, id)
            .map_err(|_| RoutineError::Storage)?
            .ok_or(RoutineError::NotFound)
    }

    /// Change routine `id` of `room` to what `next` makes of it as it stands
    /// (`None`: leave it), and answer it. `next` is asked again when another
    /// change was written first, so it decides on what it changes; it runs
    /// with no hub lock held.
    pub(super) fn change_routine(
        &self,
        room: &str,
        id: u64,
        next: impl Fn(&RoutineState) -> Result<Option<RoutineChange>, RoutineError>,
    ) -> Result<Routine, RoutineError> {
        for _ in 0..CHANGE_TRIES {
            let before = self.read_routine(room, id)?;
            let Some(change) = next(&before)? else {
                let closed = !self.is_writable(room);
                return Ok(routine_state::view(before, (self.now_ms)(), closed));
            };
            if let Some(routine) = self.commit_routine(before.record.rev, change)? {
                return Ok(routine);
            }
        }
        Err(RoutineError::Storage)
    }

    /// Write one change, then tell the loca: its reminders, its Journal line
    /// and the `routine` frame, in the order of the writes. `None`: the
    /// routine is no longer at `rev`, and nothing was written.
    fn commit_routine(
        &self,
        rev: u64,
        change: RoutineChange,
    ) -> Result<Option<Routine>, RoutineError> {
        let RoutineChange {
            mut state,
            dropped,
            settled,
            journal,
            reminders,
            announced,
        } = change;
        let now = (self.now_ms)();
        state.record.rev = rev + 1;
        let name = state.record.room.clone();
        let mut rooms = self.rooms.lock_or_recover();
        let Some(room) = rooms.get(&name) else {
            return Err(RoutineError::NotFound);
        };
        // Whoever is not here to see it is told by the Building: read from the
        // roster under the lock of the write.
        let notices: Vec<_> = reminders
            .iter()
            .filter(|reminder| !room.connects(&reminder.principal))
            .filter_map(|reminder| {
                let (title, body) = reminder.notice.clone()?;
                Some(RoutineNotice {
                    principal: reminder.principal.clone(),
                    key: format!("{}:{}", reminder.under, reminder.principal),
                    title,
                    body,
                })
            })
            .collect();
        // The new revision in the key keeps each reminder its own: a claimed
        // or resolved one never swallows a later one.
        let signals: Vec<_> = reminders
            .into_iter()
            .map(|reminder| {
                self.make_care_signal(
                    &name,
                    room,
                    CareDraft {
                        attention_key: format!(
                            "{}:{}:{}",
                            reminder.under, reminder.principal, state.record.rev
                        ),
                        owner: Some(reminder.name.clone()),
                        owner_principal_id: Some(reminder.principal),
                        group: None,
                        reason: CareReason::RoutineReminder,
                        target: Some(reminder.name.clone()),
                        participants: vec![reminder.name],
                        subject: reminder.subject,
                        attempt: reminder.step,
                        at: now,
                        escalated: reminder.escalated,
                    },
                )
            })
            .collect();
        let entry = journal.map(|(by, by_type, text)| JournalEntry {
            id: room.next_journal_id,
            room: name.clone(),
            by,
            by_type,
            text,
            at: now,
        });
        let effects = RoutineEffects {
            dropped: dropped.as_deref(),
            settled: &settled,
            journal: entry.as_ref(),
            reminders: &signals,
            notices: &notices,
            at: now,
        };
        let Some(told) = self
            .store
            .commit_routine(&state, &effects)
            .map_err(|_| RoutineError::Storage)?
        else {
            return Ok(None);
        };
        for (notice, row) in notices.iter().zip(&told) {
            self.announce_notification(std::slice::from_ref(&notice.principal), row);
        }
        if let Some(room) = rooms.get_mut(&name) {
            for key in &settled {
                Self::resolve_condition_attention(room, &name, key, now);
            }
            if let Some(entry) = entry {
                Self::show_journal_entry(room, entry);
            }
        }
        for signal in signals {
            self.publish_care_signal(&mut rooms, &name, signal, true);
        }
        if announced {
            return Ok(Some(self.announce_routine(&rooms, state)));
        }
        Ok(Some(routine_state::view(state, now, true)))
    }

    /// `record` with its watchers deduplicated (the owner is never also a
    /// watcher), its schedule checked, and the loca writable.
    fn checked_shape(&self, mut record: RoutineRecord) -> Result<RoutineRecord, RoutineError> {
        self.routine_place(&record.room)?;
        routine_state::schedule_of(&record)?;
        if record.owner_principal.is_empty() {
            return Err(RoutineError::Invalid("a routine needs an owner".into()));
        }
        let mut watchers: Vec<String> = Vec::new();
        for watcher in record.watchers.iter().map(|w| w.trim()) {
            if !watcher.is_empty()
                && watcher != record.owner_principal
                && !watchers.iter().any(|kept| kept == watcher)
            {
                watchers.push(watcher.to_string());
            }
        }
        if watchers.len() > ROUTINE_WATCHERS_MAX {
            return Err(RoutineError::Invalid(format!(
                "a routine reminds at most {ROUTINE_WATCHERS_MAX} people besides its owner"
            )));
        }
        record.watchers = watchers;
        Ok(record)
    }

    /// Every one of `principals` seated in `room`, or the first who is not.
    fn require_seated<'a>(
        &self,
        room: &str,
        principals: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), RoutineError> {
        match principals
            .into_iter()
            .find(|principal| !self.seated_in(room, principal))
        {
            Some(outsider) => Err(RoutineError::NotSeated(outsider.clone())),
            None => Ok(()),
        }
    }

    /// Tell the loca's sockets of a routine as kept, under the lock its
    /// write was made under, and answer it.
    fn announce_routine(&self, rooms: &HashMap<String, Room>, state: RoutineState) -> Routine {
        let routine = routine_state::view(state, (self.now_ms)(), false);
        if let Some(room) = rooms.get(&routine.room) {
            let _ = room.tx.send(ServerFrame::Routine {
                routine: routine.clone(),
            });
        }
        routine
    }
}
