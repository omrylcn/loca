//! Attention ownership, lifecycle, runtime-health, and reminder scheduling.

mod addressing;
mod care_reply;
mod continuity;
mod lifecycle;
mod owner;
mod runtime_health;
mod scheduler;

pub use care_reply::{SummonsAnswerError, CARE_ANSWER_OP_PREFIX, SUMMONS_ANSWER_WINDOW_MS};
