//! The Outbox model's check of a held message: queued after the hold is answered, run off every request path, its verdict and release.
//!
//! A hold is queued (`outbox_judge_soon`, one call after it is stored) only
//! when its agent's check step in its loca is `advise` or `send` (the
//! loca's level, else the agent's own: `here.rs`), the model is on, and
//! the loca is not a Birebir (never sent to any model). A worker runs at most
//! [`IN_FLIGHT_MAX`] calls at once; [`QUEUE_MAX`] more may wait, and one that
//! waited a minute is not checked. Each call is blocking, outside every lock
//! and store transaction. Only words are sent: a message with files is
//! judged on its words and its verdict says the files were not checked; one
//! with no words, or whose words cannot be read, is not sent at all. An
//! error, timeout, refusal or a malformed or unsure answer leaves the
//! message waiting for its person, as without a model; three failures in a
//! row pause the model five minutes and tell the Master once. Every check
//! that is claimed ends in a state, never `queued` for ever. Under `send`,
//! a pass is let out by `outbox_deliver` under `DECIDING` only while every
//! limit of SRV-1 and AUTH-29 still holds, and the passes behind it in its
//! line follow, after the model's release and after a person's alike.

pub mod client;
pub mod verdict;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use protocol::{HoldJudge, JudgeState, JudgedRule, OutboxCheck, OutboxDay, SkipReason};
use serde_json::{json, Value};

use self::client::{Address, Fault, Question};
use self::verdict::{rules_hash, verdict, Verdict};
use super::decide::Decider;
use super::here::{step_now, StepBound};
use super::settings::model_address;
use super::view::held_body;
use super::{OutboxError, DECIDING};
use crate::hub::Hub;
use crate::store::outbox::judge::JudgeRow;
use crate::store::outbox::model::OutboxSettings;
use crate::store::outbox::HoldRow;
use crate::sync::RecoverMutex;

/// Calls to the model at once, server-wide.
pub const IN_FLIGHT_MAX: usize = 2;
/// Checks waiting for a call, server-wide; more are not checked.
pub const QUEUE_MAX: usize = 100;
/// A check that waited this long for a call is not made.
pub const QUEUE_WAIT_MS: u64 = 60_000;
/// Failures in a row that pause the model, and for how long.
pub const PAUSE_AFTER: u32 = 3;
pub const PAUSE_MS: u64 = 5 * 60 * 1000;
/// The longest message the model may let out, in characters.
pub const SEND_TEXT_MAX: u64 = 4_000;
/// The most messages the model lets out in an hour, per Building.
pub const MODEL_RELEASES_PER_HOUR: u32 = 30;
const HOUR_MS: u64 = 60 * 60 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;

/// One claim of a hold's check: the hold, and the claim's number. Only
/// the latest claim's verdict is written (`record_judge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) struct Claim {
    pub id: i64,
    pub n: i64,
}

static IN_FLIGHT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(IN_FLIGHT_MAX);
static WAITING: AtomicUsize = AtomicUsize::new(0);

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

/// A verdict row for `state` and `reason`, at `at`.
fn judged(state: JudgeState, reason: Option<String>, at: u64) -> JudgeRow {
    JudgeRow {
        state: Some(state),
        reason,
        at: Some(at),
        ..JudgeRow::default()
    }
}

/// A check skipped for `why`, at `at`: its word stored, its sentence shown.
fn skipped(why: SkipReason, at: u64) -> JudgeRow {
    JudgeRow {
        skip: Some(why),
        ..judged(JudgeState::Skipped, Some(why.sentence().into()), at)
    }
}

/// May its approver ask for `judge`'s check again: after an error, a skip
/// whose cause can change (no rules), or a verdict given for other rules,
/// another check step or another model (`hash_now` is today's). Never
/// while it is queued or its verdict still holds: each ask is a model call.
pub(in crate::hub) fn may_check_again(judge: &JudgeRow, hash_now: &str) -> bool {
    match judge.state {
        Some(JudgeState::Error) => true,
        Some(JudgeState::Skipped) => judge.skip.is_some_and(SkipReason::may_change),
        Some(state) if state.is_verdict() => judge.rules.as_deref() != Some(hash_now),
        _ => false,
    }
}

/// The check step of one hold now.
struct Step {
    /// The one chosen: what a verdict is asked with (`rules_hash`).
    chosen: OutboxCheck,
    /// The one that can happen, and what keeps it below the one chosen.
    now: OutboxCheck,
    bound: Option<StepBound>,
}

impl Hub {
    /// The check step of `row`'s agent in its loca now (`outbox_check_here`);
    /// what cannot be read is `me` (no model).
    fn outbox_check_of(&self, row: &HoldRow) -> OutboxCheck {
        match self.outbox_check_here(&row.agent_principal, &row.room) {
            Ok(check) => check,
            Err(error) => {
                tracing::warn!(?error, "an agent's check step was not read");
                OutboxCheck::Me
            }
        }
    }

    /// The check step chosen for `row` and the one that can happen now
    /// (`step_now`).
    fn outbox_step_of(&self, row: &HoldRow, settings: &OutboxSettings) -> Step {
        let chosen = self.outbox_check_of(row);
        let birebir = self.outbox_never_judged(&row.room);
        let (now, bound) = step_now(chosen, birebir, self.outbox_model_now(settings));
        Step { chosen, now, bound }
    }

    /// The rules a check of `agent`'s message keeps: the Building's, then
    /// the agent's own.
    fn outbox_rules_for(&self, agent: &str) -> Result<Vec<String>, OutboxError> {
        let (mut rules, _) = self.store.outbox_rules_of("building").map_err(storage)?;
        rules.extend(self.store.outbox_rules_of(agent).map_err(storage)?.0);
        Ok(rules)
    }

    /// Queue a new hold's check: called once the hold is stored, before its
    /// receipt is answered; it only enqueues.
    pub(in crate::hub) fn outbox_judge_soon(&self, row: &HoldRow) {
        self.outbox_judge_queue(row, false);
    }

    /// Queue `row` for a check when it is wanted now. A Birebir is marked
    /// skipped once and never sent; with the model off or the check `me`
    /// nothing is marked, and the sweep asks again later.
    fn outbox_judge_queue(&self, row: &HoldRow, again: bool) {
        let settings = match self.outbox_settings() {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(%error, hold = row.id, "an Outbox check was not queued");
                return;
            }
        };
        let step = self.outbox_step_of(row, &settings);
        let birebir = step.bound == Some(StepBound::Birebir);
        if step.now == OutboxCheck::Me && !birebir {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let now = (self.now_ms)();
        let claim = match self.store.claim_judge(row.id, now, again) {
            Ok(Some(n)) => Claim { id: row.id, n },
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, hold = row.id, "an Outbox check was not queued");
                return;
            }
        };
        if birebir {
            self.outbox_record_judge(claim, &skipped(SkipReason::Birebir, now));
            return;
        }
        if WAITING.fetch_add(1, Ordering::SeqCst) >= QUEUE_MAX {
            WAITING.fetch_sub(1, Ordering::SeqCst);
            self.outbox_judge_failed(claim, "the model's queue was full");
            return;
        }
        let hub = self.clone();
        let id = claim;
        let queued = Instant::now();
        runtime.spawn(async move {
            let permit = IN_FLIGHT.acquire().await;
            WAITING.fetch_sub(1, Ordering::SeqCst);
            if queued.elapsed().as_millis() as u64 >= QUEUE_WAIT_MS {
                hub.outbox_judge_failed(id, "it waited a minute for the model");
                return;
            }
            let worker = hub.clone();
            let checked = tokio::task::spawn_blocking(move || worker.outbox_judge_job(id)).await;
            if let Err(error) = checked {
                tracing::error!(%error, hold = id.id, "an Outbox check stopped");
                hub.outbox_judge_failed(id, "the check stopped");
            }
            drop(permit);
        });
    }

    /// Write `claim`'s verdict, logging one that could not be written.
    fn outbox_record_judge(&self, claim: Claim, row: &JudgeRow) -> bool {
        self.store
            .record_judge(claim.id, claim.n, row)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, hold = claim.id, "an Outbox verdict was not written");
                false
            })
    }

    /// A claimed check that cannot run: recorded `error` with `why`, logged,
    /// so it never stays `queued`. Its approver may check it again.
    fn outbox_judge_failed(&self, claim: Claim, why: &str) {
        tracing::warn!(hold = claim.id, why, "an Outbox check could not run");
        let failed = judged(JudgeState::Error, Some(why.into()), (self.now_ms)());
        self.outbox_record_judge(claim, &failed);
    }

    /// One check, blocking, on a worker thread: no lock and no transaction
    /// is held while the model is asked.
    pub(in crate::hub::outbox) fn outbox_judge_job(&self, claim: Claim) {
        let id = claim.id;
        let row = match self.store.outbox_hold(id) {
            Ok(Some(row)) if row.state == "pending" => row,
            // Decided meanwhile: a verdict would count for nothing.
            Ok(_) => return,
            Err(_) => return self.outbox_judge_failed(claim, "its hold could not be read"),
        };
        let now = (self.now_ms)();
        let Ok(settings) = self.outbox_settings() else {
            return self.outbox_judge_failed(claim, "the Building's Outbox could not be read");
        };
        // Asked where it was queued too: a Birebir's words never leave,
        // whoever queued it and whatever changed since.
        let step = self.outbox_step_of(&row, &settings);
        if step.bound == Some(StepBound::Birebir) {
            self.outbox_record_judge(claim, &skipped(SkipReason::Birebir, now));
            return;
        }
        let address = model_address(&settings).filter(|_| step.now != OutboxCheck::Me);
        let Some(address) = address else {
            if let Err(error) = self.store.unclaim_judge(id, claim.n) {
                tracing::warn!(%error, hold = id, "an Outbox check was not given back");
            }
            return;
        };
        let Ok(rules) = self.outbox_rules_for(&row.agent_principal) else {
            return self.outbox_judge_failed(claim, "its rules could not be read");
        };
        if rules.is_empty() {
            self.outbox_record_judge(claim, &skipped(SkipReason::NoRules, now));
            return;
        }
        // Only the words are sent: none, or none that can be read, and the
        // model has nothing to judge.
        let Some(text) = held_body(&row).map(|b| b.text) else {
            self.outbox_record_judge(claim, &skipped(SkipReason::Unreadable, now));
            return;
        };
        if text.trim().is_empty() {
            self.outbox_record_judge(claim, &skipped(SkipReason::OnlyFiles, now));
            return;
        }
        self.outbox_ask_model(
            (&row, claim),
            (&settings, &address),
            step.chosen,
            (&rules, &text),
        );
    }

    /// Ask the model about `row`'s words, record its verdict, and under
    /// `send` let a pass out.
    fn outbox_ask_model(
        &self,
        (row, claim): (&HoldRow, Claim),
        (settings, address): (&OutboxSettings, &Address),
        check: OutboxCheck,
        (rules, text): (&[String], &str),
    ) {
        let id = row.id;
        let Ok(key) = self.outbox_model_key(settings) else {
            return self.outbox_judge_failed(claim, "the model's key must be entered again");
        };
        let loca = self.loca_label(&row.room);
        let endpoint = client::endpoint_for(settings.kind, settings.endpoint);
        let api = client::api_at(endpoint);
        let question = Question {
            model: &settings.model,
            loca: &loca,
            text,
            rules,
        };
        let started = Instant::now();
        let asked = client::ask(address, api.as_ref(), key.as_ref(), &question);
        let ms = started.elapsed().as_millis() as u64;
        let hash = rules_hash(rules, check.word(), &settings.model);
        let at = (self.now_ms)();
        let answer = match asked {
            Ok(answer) => answer,
            Err(fault) => {
                let mut failed = judged(JudgeState::Error, Some(fault.reason()), at);
                failed.model = Some(settings.model.clone());
                failed.ms = Some(ms);
                failed.rules = Some(hash);
                self.outbox_record_judge(claim, &failed);
                self.outbox_model_failed(&fault);
                tracing::warn!(hold = id, reason = %fault.reason(), "the Outbox model gave no verdict");
                return;
            }
        };
        if let Err(error) = self
            .store
            .outbox_model_outcome(true, PAUSE_AFTER, (at, at), None)
        {
            tracing::warn!(%error, "the Outbox model's failures were not reset");
        }
        let said = verdict(&answer.kept);
        let answers: Vec<Value> = answer
            .kept
            .iter()
            .enumerate()
            .map(|(i, p)| json!([i, p]))
            .collect();
        let row_judged = JudgeRow {
            state: Some(said.state()),
            reason: None,
            answers: Some(Value::Array(answers).to_string()),
            model: Some(settings.model.clone()),
            ms: Some(ms),
            at: Some(at),
            rules: Some(hash),
            skip: None,
        };
        if !self.outbox_record_judge(claim, &row_judged) || said != Verdict::Pass {
            return;
        }
        let left = if check == OutboxCheck::Send {
            self.outbox_follow_line(&row.agent_principal, &row.room)
                .filter(|(stopped, _)| *stopped == id)
                .map(|(_, why)| why)
                .or_else(|| self.outbox_still_waits(id).then_some("not first in line"))
        } else {
            Some("its approver checks it")
        };
        if let Some(why) = left {
            tracing::info!(
                hold = id,
                why,
                "the Outbox model leaves a pass for its person"
            );
        }
    }

    /// Hold `id` still waits (what cannot be read counts as waiting).
    fn outbox_still_waits(&self, id: i64) -> bool {
        !matches!(self.store.outbox_hold(id), Ok(Some(row)) if row.state != "pending")
    }

    /// A failed call counts toward the pause; the one that pauses the model
    /// tells the Master, in the same transaction (`action: outbox-model`).
    fn outbox_model_failed(&self, fault: &Fault) {
        if !fault.counts() {
            return;
        }
        let now = (self.now_ms)();
        let notice = self.master_notice(
            "outbox_model",
            "paused",
            "The Outbox model is paused for five minutes".into(),
            format!(
                "It failed three times in a row ({}). Held messages wait for people until \
                 it answers again.",
                fault.reason()
            ),
        );
        match self.store.outbox_model_outcome(
            false,
            PAUSE_AFTER,
            (now, now + PAUSE_MS),
            notice.as_ref(),
        ) {
            Ok(row) => self.announce_to_master(row, notice.as_ref()),
            Err(error) => tracing::warn!(%error, "the Outbox model's failure was not counted"),
        }
    }

    /// Why the model may not let `row` out now, read under `DECIDING`;
    /// `None` when every limit holds and its verdict was given for the
    /// rules, check step and model of now.
    fn outbox_send_refusal(
        &self,
        row: &HoldRow,
        settings: &OutboxSettings,
    ) -> Option<&'static str> {
        let since = (self.now_ms)().saturating_sub(HOUR_MS);
        let read = (
            self.store.judge_of(row.id),
            self.outbox_rules_for(&row.agent_principal),
            self.store.model_releases_since(since),
        );
        // What cannot be read keeps it for its person.
        let (Ok(judge), Ok(rules), Ok(released)) = read else {
            return Some("its check could not be read");
        };
        let step = self.outbox_step_of(row, settings);
        if row.state != "pending" || judge.state != Some(JudgeState::Pass) {
            Some("not a pass that waits")
        } else if step.now != OutboxCheck::Send {
            Some(step.bound.map_or("its approver checks it", StepBound::why))
        } else if judge.rules.as_deref()
            != Some(rules_hash(&rules, step.chosen.word(), &settings.model).as_str())
        {
            Some("its rules, check step or model changed")
        } else if row.text_len > SEND_TEXT_MAX {
            Some("longer than 4,000 characters")
        } else if row.attachment_count > 0 {
            Some("it has files")
        } else if released >= MODEL_RELEASES_PER_HOUR {
            Some("the model let 30 messages out this hour")
        } else {
            None
        }
    }

    /// Under `send`, the head of `agent`'s line in `room` goes out by the
    /// one release path while it is a pass the model may send, then the
    /// next, until one may not: that hold and why (`None` once the line is
    /// empty). Called after a verdict and after a head leaves its line (a
    /// release, a person's or the model's, a discard, an expiry).
    pub(in crate::hub) fn outbox_follow_line(
        &self,
        agent: &str,
        room: &str,
    ) -> Option<(i64, &'static str)> {
        let _one = DECIDING.lock_or_recover();
        loop {
            let head = match self.store.outbox_head(agent, room) {
                Ok(Some(head)) => head,
                Ok(None) => return None,
                Err(error) => {
                    tracing::warn!(%error, "the head of an Outbox line was not read");
                    return None;
                }
            };
            let (Ok(Some(row)), Ok(settings)) =
                (self.store.outbox_hold(head), self.outbox_settings())
            else {
                return Some((head, "its check could not be read"));
            };
            if let Some(why) = self.outbox_send_refusal(&row, &settings) {
                return Some((head, why));
            }
            let Ok(Some(approver)) = self.outbox_approver(&row.agent_principal) else {
                return Some((head, "its approver could not be read"));
            };
            if let Err(error) = self.store.set_model_for(row.id, Some(&approver.principal)) {
                tracing::warn!(%error, hold = row.id, "a model release was not marked");
                return Some((head, "its release could not be marked"));
            }
            let decider = Decider::Model(settings.model.clone());
            if let Err(error) = self.outbox_deliver(&row, &approver, None, &decider) {
                if let Err(error) = self.store.set_model_for(row.id, None) {
                    tracing::warn!(%error, hold = row.id, "a model release's mark stays");
                }
                tracing::info!(
                    ?error,
                    hold = row.id,
                    "the Outbox model's release did not go out"
                );
                return Some((head, "the loca refused it"));
            }
            self.outbox_tell(
                &approver.principal,
                super::OutboxAbout(row.id, false),
                &format!(
                    "Outbox: the model sent @{}'s message",
                    self.outbox_name(&row.agent_principal)
                ),
                &format!(
                    "In {}: it kept every rule. Checked by the Outbox model for you.",
                    self.loca_label(&row.room)
                ),
            );
        }
    }

    /// The sweep's step: queue each hold never checked (or whose claim a
    /// restart lost) while the model is on and its check wants one.
    pub(in crate::hub) fn outbox_judge_sweep(&self) {
        let rows = match self.store.holds_to_judge((self.now_ms)()) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "holds to check not read");
                return;
            }
        };
        for row in rows {
            self.outbox_judge_queue(&row, false);
        }
    }

    /// `POST /outbox/{id}/check`: its approver asks for the check again
    /// (after an error, the model's pause, or rules added since).
    pub fn outbox_check_again(
        &self,
        caller: &super::OutboxCaller,
        id: i64,
    ) -> Result<(), OutboxError> {
        let row = self.outbox_waiting_for(caller, id)?;
        let settings = self.outbox_settings().map_err(storage)?;
        if model_address(&settings).is_none() || settings.model.is_empty() {
            return Err(OutboxError::NotConnected);
        }
        if !self.outbox_model_on(&settings) {
            let paused = settings.paused_until.is_some_and(|t| t > (self.now_ms)());
            return Err(OutboxError::ModelOff(paused));
        }
        if self.outbox_check_of(&row) == OutboxCheck::Me {
            return Err(OutboxError::BadRequest(
                "this agent's check step is \"I check every message\"",
            ));
        }
        let judge = self.store.judge_of(row.id).map_err(storage)?;
        let hash_now = self.outbox_hash_now(&row, &settings)?;
        if !may_check_again(&judge, &hash_now) {
            return Err(OutboxError::Refused(
                "its check is under way, or its verdict still holds for its rules".into(),
            ));
        }
        self.outbox_judge_queue(&row, true);
        Ok(())
    }

    /// The hash a check of `row` would be asked with now: the rules, the
    /// check step in its loca and the model of now.
    fn outbox_hash_now(
        &self,
        row: &HoldRow,
        settings: &OutboxSettings,
    ) -> Result<String, OutboxError> {
        let rules = self.outbox_rules_for(&row.agent_principal)?;
        let check = self.outbox_check_of(row);
        Ok(rules_hash(&rules, check.word(), &settings.model))
    }

    /// Did the model judge hold `id` (a verdict, not an error)?
    pub(in crate::hub) fn outbox_was_judged(&self, id: i64) -> bool {
        self.store
            .judge_of(id)
            .is_ok_and(|j| j.state.is_some_and(JudgeState::is_verdict))
    }

    /// A hold's check as its approver reads it: each rule's words beside how
    /// sure the model was, only while the rules it was asked are the ones
    /// now. `None` when it was never checked.
    pub(in crate::hub) fn outbox_judge_view(&self, row: &HoldRow) -> Option<HoldJudge> {
        let judge = match self.store.judge_of(row.id) {
            Ok(judge) => judge,
            Err(error) => {
                tracing::warn!(%error, hold = row.id, "a hold's check was not read");
                return None;
            }
        };
        let state = judge.state?;
        let mut rules = self
            .outbox_rules_for(&row.agent_principal)
            .unwrap_or_else(|error| {
                tracing::warn!(?error, hold = row.id, "a hold's rules were not read");
                Vec::new()
            });
        // A verdict on other rules names none of today's.
        let check = self.outbox_check_of(row);
        let model = judge.model.clone().unwrap_or_default();
        if judge.rules.as_deref() != Some(rules_hash(&rules, check.word(), &model).as_str()) {
            rules.clear();
        }
        let answers: Vec<(usize, f64)> = judge
            .answers
            .as_deref()
            .and_then(|a| serde_json::from_str(a).ok())
            .unwrap_or_default();
        let judged = answers
            .iter()
            .filter_map(|(i, p)| {
                rules.get(*i).map(|text| JudgedRule {
                    text: text.clone(),
                    kept: (p * 100.0).round().clamp(0.0, 100.0) as u8,
                })
            })
            .collect();
        Some(HoldJudge {
            state,
            files_unchecked: state.is_verdict() && row.attachment_count > 0,
            // What cannot be read offers no Check again, and is logged.
            again: match self
                .outbox_settings()
                .map_err(storage)
                .and_then(|settings| self.outbox_hash_now(row, &settings))
            {
                Ok(hash_now) => may_check_again(&judge, &hash_now),
                Err(error) => {
                    tracing::warn!(?error, hold = row.id, "a hold's Check again was not read");
                    false
                }
            },
            reason: judge.reason,
            rules: judged,
            model: judge.model,
            ms: judge.ms,
            at: judge.at,
        })
    }

    /// The last 24 hours of checks, for Settings › Outbox.
    pub(in crate::hub) fn outbox_last_24h(&self) -> Result<OutboxDay, OutboxError> {
        self.store
            .judge_day((self.now_ms)().saturating_sub(DAY_MS))
            .map_err(storage)
    }
}
