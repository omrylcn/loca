//! Routines on the wire: a recurring job of a loca, how it recurs, and the bodies that declare and change it.
use serde::{Deserialize, Serialize};

use crate::SenderType;

/// How a routine recurs: on a weekday of every week, or on a day of every
/// month (a day the month lacks falls on its last day).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CadenceKind {
    Weekly,
    Monthly,
}

impl CadenceKind {
    /// The word stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    /// The kind a stored word names, if any.
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "weekly" => Some(Self::Weekly),
            "monthly" => Some(Self::Monthly),
            _ => None,
        }
    }
}

/// A routine as the API and the `routine` frame give it: a job of a loca
/// that recurs, its one owner, who else is reminded, and when it is next
/// due. Declared and changed only by the loca's Operator, the Master or a
/// Smaster; each period is its own record, never a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routine {
    pub id: u64,
    pub room: String,
    pub title: String,
    /// The principal who does it; a member of the loca.
    pub owner: String,
    pub cadence: CadenceKind,
    /// 1 (Monday) … 7 (Sunday) for a weekly routine; 1 … 31 for a monthly
    /// one, where a day the month lacks falls on its last day.
    pub day: u8,
    /// Minutes after local midnight when it is due, 0 … 1439.
    pub due_minute: u16,
    /// Local time minus UTC, in minutes, as its creator's browser gave it.
    pub utc_offset_min: i16,
    /// The principals reminded when it is overdue, besides its owner.
    pub watchers: Vec<String>,
    /// The name the server verified for whoever declared it.
    pub created_by: String,
    pub paused: bool,
    /// Why the server paused it: `owner_left`. Absent when a person did, and
    /// while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<String>,
    pub created_at: u64,
    /// Rises with every change: a page drops a frame with a lower one than
    /// it holds.
    pub rev: u64,
    /// When the next period is due (Unix ms). Absent while it is paused and
    /// in a closed loca.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_due_at: Option<u64>,
    /// The period to do now: the one past its due time that is not done,
    /// else the current one. Absent while it is paused and in a closed loca.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<RoutinePeriod>,
    /// The periods before it, newest first, at most eight: each `done` or
    /// `missed`. A period that passed while it was paused is not among them.
    #[serde(default)]
    pub history: Vec<RoutinePeriod>,
    /// Whether the caller may mark a period done: its owner, the loca's
    /// Operator, the Master or a Smaster. Absent in the `routine` frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_finish: Option<bool>,
}

/// Where one period of a routine stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoutinePeriodState {
    /// Due on a later day.
    Upcoming,
    /// Due today, or past due by less than 24 hours.
    Due,
    /// 24 hours or more past due.
    Overdue,
    Done,
    /// The next one came due before anyone marked it done.
    Missed,
}

/// One week or month of a routine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutinePeriod {
    /// The local week or month it is, as text: `2026-W52`, `2026-12`.
    pub key: String,
    pub due_at: u64,
    pub state: RoutinePeriodState,
    /// The principal who marked it done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Someone `GET /rooms/:id/routines` names: a routine's owner, watcher or
/// doer, and, for a caller who may change routines, whoever may own one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutinePerson {
    pub principal_id: String,
    pub name: String,
    pub kind: SenderType,
    /// Whether they may own or watch a routine here now; `false` for one who
    /// has left the loca.
    pub seated: bool,
}

/// Body of `POST /rooms/:id/routines/:routine_id/done`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FinishRoutine {
    /// The period's key; the routine's `period` when absent.
    #[serde(default)]
    pub period: Option<String>,
    /// One line about it.
    #[serde(default)]
    pub note: Option<String>,
}

/// Body of `POST /rooms/:id/routines/:routine_id/undone`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UnfinishRoutine {
    /// The period's key; the routine's `period` when absent.
    #[serde(default)]
    pub period: Option<String>,
}

/// Body of `POST /rooms/:id/routines`.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateRoutine {
    pub title: String,
    pub owner: String,
    pub cadence: CadenceKind,
    pub day: u8,
    pub due_minute: u16,
    pub utc_offset_min: i16,
    #[serde(default)]
    pub watchers: Vec<String>,
}

/// Body of `PATCH /rooms/:id/routines/:routine_id`: what is given changes,
/// the rest stays. `cadence` and `day` come together, since a day means
/// nothing without its cadence. `paused: true` pauses it, `false` resumes it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct EditRoutine {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub cadence: Option<CadenceKind>,
    #[serde(default)]
    pub day: Option<u8>,
    #[serde(default)]
    pub due_minute: Option<u16>,
    #[serde(default)]
    pub utc_offset_min: Option<i16>,
    #[serde(default)]
    pub watchers: Option<Vec<String>>,
    #[serde(default)]
    pub paused: Option<bool>,
}
