//! A held message's model check on disk: the claim that queues it, its verdict while it waits, the model's releases, the day's counts.
//!
//! The verdict columns hold the rule indexes and probabilities only
//! (`judge_answers`), never a rule's or the message's words. Each claim of a
//! check is numbered (`judge_claim`); a verdict is written only while the
//! hold is pending and the claim it was asked under is the latest, so a
//! result that arrives after a person decided, or after the check was
//! claimed again, counts for nothing.

use protocol::{JudgeState, OutboxDay, SkipReason};
use rusqlite::{params, OptionalExtension};

use super::super::Store;
use super::{hold_from_row, no_database, HoldRow, HOLD_COLUMNS};

/// A check queued this long ago with no verdict was lost (a restart): the
/// sweep queues it again.
pub const JUDGE_LOST_MS: u64 = 90_000;

/// A hold's model check as stored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JudgeRow {
    /// `None`: never checked.
    pub state: Option<JudgeState>,
    pub reason: Option<String>,
    /// Why it was skipped, as a word (`judge_skip`).
    pub skip: Option<SkipReason>,
    /// `[[index, probability], …]` as JSON.
    pub answers: Option<String>,
    pub model: Option<String>,
    pub ms: Option<u64>,
    pub at: Option<u64>,
    /// The hash of the rules, check step and model it was asked with.
    pub rules: Option<String>,
}

impl Store {
    /// Queue hold `id` for a check: its claim's number when this call
    /// claimed it (it waits, and was never checked, or its claim was lost,
    /// or `again` and it is not queued), `None` otherwise.
    pub fn claim_judge(&self, id: i64, at: u64, again: bool) -> rusqlite::Result<Option<i64>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            "UPDATE outbox_holds
                SET judge_state = 'queued', judge_reason = NULL, judge_skip = NULL,
                    judge_answers = NULL, judge_at = ?2,
                    judge_claim = COALESCE(judge_claim, 0) + 1
              WHERE id = ?1 AND state = 'pending'
                AND (judge_state IS NULL
                     OR (?3 AND judge_state <> 'queued')
                     OR (judge_state = 'queued' AND judge_at < ?4))
             RETURNING judge_claim",
            params![
                id,
                at as i64,
                again,
                at.saturating_sub(JUDGE_LOST_MS) as i64
            ],
            |r| r.get(0),
        )
        .optional()
    }

    /// Give claim `claim` of a queued check back (the model went off
    /// meanwhile): never checked again until the sweep finds the model on.
    pub fn unclaim_judge(&self, id: i64, claim: i64) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Ok(());
        };
        c.execute(
            "UPDATE outbox_holds SET judge_state = NULL, judge_at = NULL
              WHERE id = ?1 AND judge_state = 'queued' AND judge_claim = ?2",
            params![id, claim],
        )?;
        Ok(())
    }

    /// Write the verdict of claim `claim`: `false` when the hold no longer
    /// waits or was claimed again since.
    pub fn record_judge(&self, id: i64, claim: i64, row: &JudgeRow) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Err(no_database());
        };
        let changed = c.execute(
            "UPDATE outbox_holds
                SET judge_state = ?2, judge_reason = ?3, judge_answers = ?4, judge_model = ?5,
                    judge_ms = ?6, judge_at = ?7, judge_rules = ?8, judge_skip = ?10
              WHERE id = ?1 AND state = 'pending' AND judge_state = 'queued'
                AND judge_claim = ?9",
            params![
                id,
                row.state.map(JudgeState::word),
                row.reason,
                row.answers,
                row.model,
                row.ms.map(|v| v as i64),
                row.at.map(|v| v as i64),
                row.rules,
                claim,
                row.skip.map(SkipReason::word)
            ],
        )?;
        Ok(changed == 1)
    }

    /// Hold `id`'s check, in any state.
    pub fn judge_of(&self, id: i64) -> rusqlite::Result<JudgeRow> {
        let Some(c) = self.conn() else {
            return Ok(JudgeRow::default());
        };
        let found = c
            .prepare_cached(
                "SELECT judge_state, judge_reason, judge_answers, judge_model, judge_ms,
                        judge_at, judge_rules, judge_skip
                   FROM outbox_holds WHERE id = ?1",
            )?
            .query_row(params![id], |r| {
                Ok(JudgeRow {
                    state: r
                        .get::<_, Option<String>>(0)?
                        .and_then(|w| JudgeState::from_word(&w)),
                    reason: r.get(1)?,
                    answers: r.get(2)?,
                    model: r.get(3)?,
                    ms: r.get::<_, Option<i64>>(4)?.map(|v| v.max(0) as u64),
                    at: r.get::<_, Option<i64>>(5)?.map(|v| v.max(0) as u64),
                    rules: r.get(6)?,
                    skip: r
                        .get::<_, Option<String>>(7)?
                        .and_then(|w| SkipReason::from_word(&w)),
                })
            })
            .optional()?;
        Ok(found.unwrap_or_default())
    }

    /// The pending holds never checked, or whose claim was lost before `now`.
    pub fn holds_to_judge(&self, now: u64) -> rusqlite::Result<Vec<HoldRow>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare_cached(&format!(
            "SELECT {HOLD_COLUMNS} FROM outbox_holds
              WHERE state = 'pending'
                AND (judge_state IS NULL OR (judge_state = 'queued' AND judge_at < ?1))
              ORDER BY id"
        ))?;
        let rows = st.query_map(
            params![now.saturating_sub(JUDGE_LOST_MS) as i64],
            hold_from_row,
        )?;
        rows.collect()
    }

    /// Name the approver a model release is for, on the pending hold, just
    /// before it is let out (`None` clears it when the release failed).
    pub fn set_model_for(&self, id: i64, approver: Option<&str>) -> rusqlite::Result<()> {
        let Some(c) = self.conn() else {
            return Err(no_database());
        };
        c.execute(
            "UPDATE outbox_holds SET model_for = ?2 WHERE id = ?1 AND state = 'pending'",
            params![id, approver],
        )?;
        Ok(())
    }

    /// How many messages the model let out since `since`, in this Building.
    pub fn model_releases_since(&self, since: u64) -> rusqlite::Result<u32> {
        let Some(c) = self.conn() else {
            return Ok(0);
        };
        let n: i64 = c
            .prepare_cached(
                "SELECT COUNT(*) FROM outbox_holds WHERE decided_by = 'model' AND decided_at >= ?1",
            )?
            .query_row(params![since as i64], |r| r.get(0))?;
        Ok(n.max(0) as u32)
    }

    /// The checks of the holds made since `since`.
    pub fn judge_day(&self, since: u64) -> rusqlite::Result<OutboxDay> {
        let Some(c) = self.conn() else {
            return Ok(OutboxDay::default());
        };
        c.query_row(
            "SELECT COUNT(*) FILTER (WHERE judge_state IN ('pass','hold','unsure','error')),
                    COUNT(*) FILTER (WHERE judge_state = 'pass'),
                    COUNT(*) FILTER (WHERE judge_state IN ('hold','unsure')),
                    COUNT(*) FILTER (WHERE judge_state = 'error'),
                    COUNT(*) FILTER (WHERE decided_by = 'model'),
                    AVG(judge_ms) FILTER (WHERE judge_state IN ('pass','hold','unsure'))
               FROM outbox_holds WHERE created_at >= ?1",
            params![since as i64],
            |r| {
                let n =
                    |i: usize| -> rusqlite::Result<u32> { Ok(r.get::<_, i64>(i)?.max(0) as u32) };
                Ok(OutboxDay {
                    checked: n(0)?,
                    passed: n(1)?,
                    left_for_people: n(2)?,
                    not_answered: n(3)?,
                    sent_by_model: n(4)?,
                    average_ms: r.get::<_, Option<f64>>(5)?.map(|v| v.max(0.0) as u64),
                })
            },
        )
    }
}
