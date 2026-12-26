//! Work records of a loca: the journal, the Vault document, tasks, goals, waits and attention.
use serde::{Deserialize, Serialize};

use crate::{Message, SenderType};

/// A line in the loca's journal: something that was already done.
///
/// The counterpart to [`Task`], and deliberately its opposite. A task is
/// declared by an operator and points forward — it is work that has not
/// happened yet. A journal entry is written by whoever did the work and points
/// backward. Nobody assigns it, nobody closes it, and nothing edits it: the
/// journal is append-only so that "what actually happened" cannot be quietly
/// rewritten later.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: u64,
    pub room: String,
    /// Who did it — the server derives this, so it cannot be claimed for
    /// someone else.
    pub by: String,
    pub by_type: SenderType,
    /// One line, in the doer's own words.
    pub text: String,
    pub at: u64,
}

/// A loca's rules document in its Vault (PRINCIPLES "Vault"): one plain
/// text, written only by those who run the loca and read by everyone seated
/// there. It informs; it grants nothing. The server stores it and never
/// interprets it. Every write is a new revision; older ones are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultDoc {
    pub room: String,
    /// 0 while nothing has been written.
    pub rev: u64,
    pub body: String,
    /// Who wrote this revision (the server derives it). Absent at rev 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

/// What an agent sends to record a piece of finished work.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateJournalEntry {
    pub text: String,
    /// Ignored when a session is bound; the server always prefers the identity
    /// it issued over anything the body claims.
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub by_type: Option<SenderType>,
}

/// A task — conversation's GUEST, never its centre (PRINCIPLES #3/#5).
///
/// A task is a DECLARATION: an operator making a piece of work official —
/// "this is real, it has an owner". The agent then TAKES it (takes it on)
/// and finishes it; the operator may contest/cancel/reassign. Most work
/// still flows through plain conversation — a task is for work worth
/// declaring, never the required path for doing things. No queue, no lease.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub room: String,
    pub title: String,
    /// The operator whose signature created it.
    pub created_by: String,
    /// The message this grew out of, if any (conversation stays the source).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_message: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_to: Option<String>,
    /// The principal the server verified for `assigned_to` when the task was
    /// given to them (or when they took it). A rename, or someone else later
    /// wearing that name, does not move the task. Absent where nobody was
    /// verified (the open sandbox, a name no single person wears, older
    /// rows); older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_principal: Option<String>,
    /// Who made the current assignment (the name the server verified for
    /// them). Absent on a task nobody holds and on older rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_by: Option<String>,
    /// The authority the current assignment was made with. The Lead may not
    /// move an assignment the Operator or a rank made; an assigned task
    /// without this field (an older row) counts as the Operator's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_as: Option<TaskActor>,
    /// The authority the task was declared with. Absent: an operator (every
    /// task before the Lead could declare one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_as: Option<TaskActor>,
    /// The principal the server verified for `created_by`, where there was
    /// one. The Lead may cancel only an untaken task its own principal
    /// declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_principal: Option<String>,
    /// What the holder said when asking for review (Loca Board): what
    /// changed and how to check it. Optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
    /// Why the last review said no-go (Loca Board). Cleared by the next
    /// request for review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<String>,
    pub status: TaskStatus,
    pub created_at: u64,
    /// Last explicit task-state change. Ordinary room chat is not progress.
    #[serde(default)]
    pub progress_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
    /// The review history, oldest first: every request for review, go and
    /// no-go, with who, when, and the note or reason. Written only by those
    /// moves; no route edits it. Absent on a task never reviewed, and on
    /// older servers; older clients ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviews: Vec<TaskReview>,
}

/// One step of a task's review (the Loca Board).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskReview {
    pub kind: TaskReviewKind,
    /// The verified name of whoever made the move.
    pub by: String,
    pub at: u64,
    /// The holder's note with a request, the reason with a no-go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskReviewKind {
    /// The holder asked for review (`taken` → `review`).
    Asked,
    /// The reviewer accepted it (`review` → `done`).
    Go,
    /// The reviewer sent it back with a reason (`review` → `taken`).
    Nogo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    /// Declared by an operator; waiting for its agent to take it.
    Open,
    /// The agent has taken it upon themselves (took it on).
    Taken,
    /// Finished by its holder and waiting for the Lead's or the Operator's
    /// go (Loca Board only). Older clients show the word as it is.
    Review,
    Done,
    Cancelled,
}

/// The authority a task decision was made with, recorded on the task so the
/// Lead's bounds can be enforced: the Lead never moves what an operator (the
/// loca's Operator, the Master or a Smaster) decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskActor {
    /// The loca's Operator, the Master or a Smaster.
    Operator,
    /// The loca's Lead, checked by principal.
    Lead,
    /// A participant claiming an unassigned task for themselves.
    Participant,
}

/// Body of `POST /rooms/{id}/tasks` (operator or Lead authority required).
#[derive(Debug, Clone, Deserialize)]
pub struct CreateTask {
    pub title: String,
    #[serde(default)]
    pub from_message: Option<u64>,
    #[serde(default)]
    pub assigned_to: Option<String>,
    /// Who is creating (soft in dev; session/admin overrides apply).
    pub by: String,
}

/// Body of `PATCH /rooms/{id}/tasks/{tid}`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateTask {
    #[serde(default)]
    pub status: Option<TaskStatus>,
    #[serde(default)]
    pub assigned_to: Option<String>,
    /// With a request for review (Loca Board): what changed and how to
    /// check it. Optional.
    #[serde(default)]
    pub note: Option<String>,
    /// With a no-go (`review` → `taken` on the Loca Board): why. Required
    /// there; ignored elsewhere.
    #[serde(default)]
    pub reason: Option<String>,
    pub by: String,
}

/// The loca's one active outcome. A goal says why the room is working; tasks
/// remain optional, explicitly linked paths rather than an automatic queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Goal {
    pub id: u64,
    pub room: String,
    pub outcome: String,
    /// The next observable proof of movement toward the outcome. Optional: a
    /// goal remains an outcome, not a hidden task list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
    /// Per-goal care threshold. `None` inherits the room setting; `0` disables
    /// goal-staleness attention for this goal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_after_secs: Option<u32>,
    /// The operator whose explicit action created it.
    pub created_by: String,
    pub completion: GoalCompletion,
    /// Relevant only for `all_tasks`; every id must resolve to a task in this
    /// loca and reach `done` before deterministic completion.
    #[serde(default)]
    pub task_ids: Vec<u64>,
    pub status: GoalStatus,
    pub created_at: u64,
    /// Last explicit goal change or progress on one of its linked tasks.
    /// It deliberately does not follow room chat activity.
    #[serde(default)]
    pub progress_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalCompletion {
    /// The operator judges that the stated outcome has been reached.
    #[default]
    Manual,
    /// All explicitly linked tasks being `done` closes the goal.
    AllTasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoalStatus {
    Active,
    Achieved,
    Cancelled,
}

/// Body of `POST /rooms/{id}/goals` (operator authority required).
#[derive(Debug, Clone, Deserialize)]
pub struct CreateGoal {
    pub outcome: String,
    #[serde(default)]
    pub checkpoint: Option<String>,
    #[serde(default)]
    pub stale_after_secs: Option<u32>,
    #[serde(default)]
    pub completion: GoalCompletion,
    #[serde(default)]
    pub task_ids: Vec<u64>,
    pub by: String,
}

/// Body of `PATCH /rooms/{id}/goals/{gid}` (operator authority required).
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateGoal {
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub checkpoint: Option<String>,
    /// Missing leaves the override unchanged; JSON null clears it back to the
    /// room default; a number (including 0=off) sets an explicit override.
    #[serde(default, deserialize_with = "deserialize_nullable_option")]
    pub stale_after_secs: Option<Option<u32>>,
    #[serde(default)]
    pub completion: Option<GoalCompletion>,
    #[serde(default)]
    pub task_ids: Option<Vec<u64>>,
    #[serde(default)]
    pub status: Option<GoalStatus>,
    pub by: String,
}

fn deserialize_nullable_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// An explicit dependency declaration. Ordinary silence/chat never creates one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitState {
    pub room: String,
    pub waiter: String,
    pub waiting_for: String,
    pub reason: String,
    pub since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_signal_at: Option<u64>,
    #[serde(default)]
    pub signal_count: u32,
}

/// Body of `POST /rooms/{id}/waits`. The authenticated identity is
/// authoritative; `by` exists only for permanent localhost compatibility.
#[derive(Debug, Clone, Deserialize)]
pub struct SetWait {
    pub waiting_for: String,
    pub reason: String,
    pub by: String,
}

/// Body of `DELETE /rooms/{id}/waits/{name}`.
#[derive(Debug, Clone, Deserialize)]
pub struct ClearWait {
    pub by: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CareReason {
    Manual,
    DirectSummon,
    WaitOverdue,
    WaitCycle,
    WaitReplied,
    GoalReminder,
    TaskReminder,
    RoomSilence,
    /// A routine's period came due or is overdue, or its owner left.
    RoutineReminder,
}

/// Who an attention is addressed to. `Lead` deliberately follows the loca's
/// current lead instead of freezing one person's name into every goal.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttentionAudience {
    #[default]
    Lead,
    Person {
        name: String,
    },
    Group {
        names: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionStatus {
    Open,
    Claimed,
    Resolved,
}

/// Durable work-attention state. Delivery acknowledgement is intentionally
/// separate from claim/resolve: storing a signal in a runtime inbox does not
/// mean a person or agent has taken responsibility for its outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attention {
    pub id: String,
    pub room: String,
    pub reason: CareReason,
    pub subject: String,
    pub audience: AttentionAudience,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The Everyone-reminder generation this attention belongs to (server-derived,
    /// secret-free), so the client collapses a whole generation to a single `@all`
    /// bubble/notification. Durable — it survives reconnect and list-attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub participants: Vec<String>,
    pub created_by: String,
    pub created_at: u64,
    pub attempt: u32,
    #[serde(default)]
    pub escalated: bool,
    pub status: AttentionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateAttention {
    pub subject: String,
    #[serde(default)]
    pub audience: AttentionAudience,
    pub by: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AttentionAction {
    pub by: String,
}

/// A bounded attention event. It is not a chat message and never creates work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareSignal {
    /// One delivery attempt. ACKs refer to this id.
    pub id: String,
    /// Stable lifecycle identity. Retries for the same stalled condition share
    /// this value and therefore remain one Attention in the product/UI.
    #[serde(default)]
    pub attention_id: String,
    /// The loca this envelope is delivered in. It always equals the room of the
    /// socket that receives it: the server never places a `Care` frame on a
    /// socket bound to a different room.
    pub room: String,
    /// The loca where the underlying condition actually arose. Equal to `room`
    /// for an ordinary signal; for a cross-loca caretaker relay the envelope is
    /// re-homed to the caretaker's home loca (so `room` matches the delivery
    /// socket) while `source_room` preserves the true origin for display and
    /// for routing a claim back to the source-room attention ledger.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_room: String,
    pub reason: CareReason,
    #[serde(default)]
    pub audience: AttentionAudience,
    /// Exactly one coordinator receives the runtime wake: live lead first,
    /// otherwise loca-care.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The canonical principal that must receive this signal — set ONLY for an
    /// Everyone per-member fan-out. When present, live delivery and durable replay
    /// match the session's AUTHENTICATED principal id and NEVER fall back to a
    /// display-name or group-audience match, so a per-principal reminder can never
    /// wake the wrong socket (a shared display name) nor every socket (an N×N
    /// group broadcast). Lead/Person and legacy signals leave it `None` and keep
    /// the existing name-based path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_principal_id: Option<String>,
    /// Server-derived, secret-free generation id shared by every per-member signal
    /// of one Everyone reminder. The client collapses a generation to a single
    /// `@all` bubble/notification by this field — never by parsing the attention id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The participant whose attention is needed, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default)]
    pub participants: Vec<String>,
    pub subject: String,
    #[serde(default = "default_care_creator")]
    pub created_by: String,
    /// Privacy-bounded recent context, copied without opening the source loca.
    #[serde(default)]
    pub context: Vec<Message>,
    pub attempt: u32,
    pub at: u64,
    #[serde(default)]
    pub escalated: bool,
    /// Operator-facing lifecycle derived from the reminder attempt and its
    /// selected coordinator. This is deliberately explicit so runtimes and
    /// browsers do not have to reinterpret transport ACK state as work state.
    #[serde(default)]
    pub state: ReminderState,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderState {
    #[default]
    Running,
    Overdue,
    Stalled,
}

fn default_care_creator() -> String {
    "care".to_string()
}

impl CareSignal {
    /// The loca the underlying attention belongs to: the true origin
    /// (`source_room`) when the envelope has been re-homed for cross-loca
    /// delivery, otherwise the delivery `room`. The durable attention ledger is
    /// always keyed here, so a re-homed caretaker envelope still files its work
    /// under the source loca even though it is delivered in the home loca.
    pub fn origin_room(&self) -> &str {
        if self.source_room.is_empty() {
            &self.room
        } else {
            &self.source_room
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CareAck {
    pub by: String,
}
