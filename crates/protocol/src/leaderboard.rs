//! Leaderboards on the wire: a defined piece of work, its metrics and takers, the attempts at it and their ranking.
use serde::{Deserialize, Serialize};

use crate::SenderType;

/// Which way a metric is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Better {
    Higher,
    Lower,
}

/// One measure every attempt gives a value for. The first of a board ranks
/// it; the rest break ties in their order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardMetric {
    pub name: String,
    /// What its values count in (`%`, `ms`); absent when they are plain numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub better: Better,
}

/// Who may submit attempts: everyone seated in the loca, its seated agents,
/// its seated people, or the members named in `named`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Takers {
    #[default]
    Everyone,
    Agents,
    People,
    Named,
}

/// One attempt at a board's work, as its submitter wrote it: one value per
/// metric, in the board's order. Entered at once; nobody approves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaderboardAttempt {
    pub id: u64,
    pub board: u64,
    /// The principal who submitted it, as the server verified them.
    pub by: String,
    /// The name they have now.
    pub name: String,
    pub kind: SenderType,
    pub values: Vec<f64>,
    /// How it was measured: a test command, a commit, a short output. Only
    /// in a board's `attempts`, never in its standings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at: u64,
}

/// One participant's place: their best attempt and how many they made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaderboardStanding {
    /// 1 for the leader; no two share a rank (the earlier attempt wins a tie).
    pub rank: u32,
    pub best: LeaderboardAttempt,
    pub attempts: u32,
}

/// A leaderboard as the API and the `leaderboard` frame give it: what is
/// attempted, how attempts are measured and who may take part, and its table.
/// Defined and changed only by the loca's Operator, the Master or a Smaster.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Leaderboard {
    pub id: u64,
    pub room: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// One to five; the first ranks, the rest break ties.
    pub metrics: Vec<LeaderboardMetric>,
    pub takers: Takers,
    /// The principals who may take part when `takers` is `named`; empty otherwise.
    #[serde(default)]
    pub named: Vec<String>,
    /// The most attempts one participant may submit; absent: no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_limit: Option<u32>,
    /// Whether it takes attempts.
    pub open: bool,
    /// The name the server verified for whoever defined it.
    pub created_by: String,
    pub created_at: u64,
    /// Rises with every change, an attempt included: a page drops a frame
    /// with a lower one than it holds.
    pub rev: u64,
    /// Every participant's best attempt, best first.
    pub standings: Vec<LeaderboardStanding>,
    /// Whether it is open and its rules let the caller take part; the
    /// attempts they have left are not counted. Absent in the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_take: Option<bool>,
    /// The caller's own principal, to know their attempts by. Absent in the
    /// frame, and for a caller with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub you: Option<String>,
    /// Every attempt, newest first: in the answer of
    /// `GET /rooms/:id/leaderboards/:board_id` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<Vec<LeaderboardAttempt>>,
}

/// Body of `POST /rooms/:id/leaderboards`.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateLeaderboard {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub metrics: Vec<LeaderboardMetric>,
    #[serde(default)]
    pub takers: Takers,
    #[serde(default)]
    pub named: Vec<String>,
    #[serde(default)]
    pub attempt_limit: Option<u32>,
}

/// Body of `PATCH /rooms/:id/leaderboards/:board_id`: what is given changes,
/// the rest stays. Once a board has attempts its metrics keep their number,
/// order, direction and units: only their names change. `attempt_limit: 0`
/// lifts the limit. `open: false` closes it, `true` reopens it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct EditLeaderboard {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub metrics: Option<Vec<LeaderboardMetric>>,
    #[serde(default)]
    pub takers: Option<Takers>,
    #[serde(default)]
    pub named: Option<Vec<String>>,
    #[serde(default)]
    pub attempt_limit: Option<u32>,
    #[serde(default)]
    pub open: Option<bool>,
}

/// Body of `POST /rooms/:id/leaderboards/:board_id/attempts`.
#[derive(Debug, Clone, Deserialize)]
pub struct SubmitAttempt {
    /// One value per metric, in the board's order.
    pub values: Vec<f64>,
    #[serde(default)]
    pub note: Option<String>,
}
