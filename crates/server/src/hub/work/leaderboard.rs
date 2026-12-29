//! A loca's leaderboards in the hub: defining and changing one, who may take part, submitting and withdrawing attempts, frames.
//!
//! The route has already checked who may define, change, close or delete a
//! board (the loca's Operator, the Master or a Smaster: the check every loca
//! extension uses; never the Lead). Here the rest is checked: the rules'
//! bounds, that a taker named now holds a seat, and for an attempt that its
//! submitter is a taker under the rules, is not muted here and that their
//! words do not wait in the Outbox. An attempt enters the table at once:
//! nobody approves it. Nothing is kept in the hub: the store is the one copy.

use std::collections::BTreeSet;

use protocol::{
    CreateLeaderboard, EditLeaderboard, Leaderboard, LeaderboardAttempt, LeaderboardMetric,
    RoutinePerson, SenderType, ServerFrame, SubmitAttempt, Takers,
};

use super::super::{BuildingRole, Hub, PostRank, PostReject};
use super::leaderboard_rank::standings;
use crate::store::leaderboards::{
    AttemptDelete, AttemptInsert, AttemptRecord, BoardChange, BoardInsert, LeaderboardRecord,
};
use crate::sync::RecoverMutex;

/// The most boards a loca holds, closed ones included.
pub const LEADERBOARDS_MAX: usize = 20;
/// The most attempts one board holds.
pub const LEADERBOARD_ATTEMPTS_MAX: usize = 2000;
/// The most metrics a board measures.
pub const LEADERBOARD_METRICS_MAX: usize = 5;
/// The most members a board names as its takers.
pub const LEADERBOARD_NAMED_MAX: usize = 50;
/// The highest attempt limit a board sets per participant.
pub const LEADERBOARD_LIMIT_MAX: u32 = 1000;
const TITLE_MAX: usize = 80;
const TEXT_MAX: usize = 500;
const METRIC_NAME_MAX: usize = 40;
const UNIT_MAX: usize = 12;

/// Why a board or an attempt was not written or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaderboardError {
    /// No board, or no attempt, with that id in this loca.
    NotFound,
    /// Another participant's attempt, and the caller may remove only their own.
    NotYours,
    /// The request itself is wrong (title, metrics, values).
    Invalid(String),
    /// Someone named as a taker, by name, holds no seat in the loca.
    NotSeated(String),
    /// The caller is not among the board's takers.
    NotTaker,
    /// The loca refuses the caller's words: they are muted here.
    Muted,
    /// The loca is closed (read-only) or sealed.
    NotWritable,
    /// The loca holds `LEADERBOARDS_MAX`, or the board `LEADERBOARD_ATTEMPTS_MAX`.
    Full,
    /// The board takes no attempts now.
    Closed,
    /// The caller has made the board's limit of attempts.
    OverLimit(u32),
    /// The metrics' number, order, direction or units would change under
    /// attempts.
    MetricsLocked,
    /// The agent's messages wait for its coworker here; an attempt cannot wait.
    Waits,
    NoStorage,
    Storage,
    /// The change is kept, and the board could not be read back after it.
    KeptUnread,
}

impl LeaderboardError {
    /// The HTTP status its refusal is answered with.
    pub fn status(&self) -> u16 {
        match self {
            Self::NotFound => 404,
            Self::NotYours | Self::NotTaker | Self::Muted => 403,
            Self::Invalid(_) | Self::NotSeated(_) => 400,
            Self::NotWritable
            | Self::Full
            | Self::Closed
            | Self::OverLimit(_)
            | Self::MetricsLocked
            | Self::Waits => 409,
            Self::NoStorage | Self::Storage | Self::KeptUnread => 503,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::NotFound => "no such leaderboard or attempt in this loca".into(),
            Self::NotYours => "you may withdraw only your own attempt".into(),
            Self::Invalid(why) => why.clone(),
            Self::NotSeated(who) => {
                format!("{who} has no seat in this loca: a leaderboard's takers sit here")
            }
            Self::NotTaker => "this leaderboard's rules do not let you take part".into(),
            Self::Muted => "you are muted in this loca: you submit no attempts here".into(),
            Self::NotWritable => "this loca is closed — read-only".into(),
            Self::Full => format!(
                "this loca holds {LEADERBOARDS_MAX} leaderboards, or this one \
                 {LEADERBOARD_ATTEMPTS_MAX} attempts, already"
            ),
            Self::Closed => "this leaderboard is closed: it takes no attempts".into(),
            Self::OverLimit(limit) => {
                format!("you have made this leaderboard's limit of {limit} attempts")
            }
            Self::MetricsLocked => "this leaderboard has attempts: its metrics may be renamed, \
                 but not added, removed, reordered, turned or given another unit"
                .into(),
            Self::Waits => "your messages wait for your coworker's approval here, and an \
                 attempt cannot wait: ask your coworker to submit it"
                .into(),
            Self::NoStorage => "leaderboards need the Building's database".into(),
            Self::Storage => "could not save the leaderboard — try again".into(),
            Self::KeptUnread => "your change is kept, but the leaderboard could not be read: \
                 look at it before you try again"
                .into(),
        }
    }
}

/// Plain text, trimmed, a tab turned into a space, between 1 (when
/// `required`) and `max` characters; `None` for an empty optional one.
fn checked_text(
    what: &str,
    text: &str,
    max: usize,
    required: bool,
    one_line: bool,
) -> Result<Option<String>, LeaderboardError> {
    let text = text.trim().replace('\t', " ");
    if text.is_empty() {
        return match required {
            true => Err(LeaderboardError::Invalid(format!(
                "a leaderboard needs {what}"
            ))),
            false => Ok(None),
        };
    }
    if text.chars().count() > max {
        return Err(LeaderboardError::Invalid(format!(
            "{what} is at most {max} characters"
        )));
    }
    let hidden = |c: char| {
        let breaks = c == '\n' || c == '\r';
        (one_line || !breaks) && super::super::identity::hidden_or_breaking(c)
    };
    if text.chars().any(hidden) {
        return Err(LeaderboardError::Invalid(format!(
            "{what} is plain text, with no control or invisible characters"
        )));
    }
    Ok(Some(text))
}

/// The metrics, each checked: one to five, a name each, distinct names.
fn checked_metrics(
    metrics: &[LeaderboardMetric],
) -> Result<Vec<LeaderboardMetric>, LeaderboardError> {
    if metrics.is_empty() || metrics.len() > LEADERBOARD_METRICS_MAX {
        return Err(LeaderboardError::Invalid(format!(
            "a leaderboard measures 1 to {LEADERBOARD_METRICS_MAX} metrics"
        )));
    }
    let mut kept: Vec<LeaderboardMetric> = Vec::new();
    for metric in metrics {
        let name = checked_text("a metric's name", &metric.name, METRIC_NAME_MAX, true, true)?
            .unwrap_or_default();
        let unit = match &metric.unit {
            Some(unit) => checked_text("a metric's unit", unit, UNIT_MAX, false, true)?,
            None => None,
        };
        if kept
            .iter()
            .any(|k| k.name.to_lowercase() == name.to_lowercase())
        {
            return Err(LeaderboardError::Invalid(format!(
                "two metrics are named {name}"
            )));
        }
        kept.push(LeaderboardMetric {
            name,
            unit,
            better: metric.better,
        });
    }
    Ok(kept)
}

/// The metrics' shape: how many, in what order, which way each is better and
/// what its values count in. All but the names, which say nothing of a value.
fn reshaped(before: &[LeaderboardMetric], after: &[LeaderboardMetric]) -> bool {
    before.len() != after.len()
        || before
            .iter()
            .zip(after)
            .any(|(was, now)| was.better != now.better || was.unit != now.unit)
}

/// The named takers, trimmed and once each, no more than a board names.
fn named_once(named: &[String]) -> Result<Vec<String>, LeaderboardError> {
    let mut kept: Vec<String> = Vec::new();
    for principal in named.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        if !kept.iter().any(|k| k == principal) {
            kept.push(principal.to_string());
        }
    }
    match kept.len() > LEADERBOARD_NAMED_MAX {
        true => Err(named_count()),
        false => Ok(kept),
    }
}

fn named_count() -> LeaderboardError {
    LeaderboardError::Invalid(format!(
        "a leaderboard for named members names 1 to {LEADERBOARD_NAMED_MAX} of them"
    ))
}

/// Who `takers` names: nobody unless the rules name them, else someone, and
/// none of the `unseated` (each with the name a refusal says) who was not
/// named `before`: one who left does not stop the board's other changes.
fn takers_named(
    takers: Takers,
    named: Vec<String>,
    unseated: &[(String, String)],
    before: &[String],
) -> Result<Vec<String>, LeaderboardError> {
    if takers != Takers::Named {
        return Ok(Vec::new());
    }
    if named.is_empty() {
        return Err(named_count());
    }
    match unseated.iter().find(|(id, _)| !before.contains(id)) {
        Some((_, name)) => Err(LeaderboardError::NotSeated(name.clone())),
        None => Ok(named),
    }
}

fn limit_of(asked: Option<u32>) -> Result<Option<u32>, LeaderboardError> {
    match asked {
        None | Some(0) => Ok(None),
        Some(limit) if limit > LEADERBOARD_LIMIT_MAX => Err(LeaderboardError::Invalid(format!(
            "the attempt limit is at most {LEADERBOARD_LIMIT_MAX}"
        ))),
        limit => Ok(limit),
    }
}

fn attempt_view(record: AttemptRecord) -> LeaderboardAttempt {
    LeaderboardAttempt {
        id: record.id,
        board: record.board,
        by: record.principal,
        name: record.name,
        kind: record.kind,
        values: record.values,
        note: record.note,
        at: record.at,
    }
}

/// A board as everyone sees it, with its table; `with_attempts` adds every
/// attempt, newest first.
fn board_view(
    record: LeaderboardRecord,
    attempts: Vec<AttemptRecord>,
    with_attempts: bool,
) -> Leaderboard {
    let attempts: Vec<LeaderboardAttempt> = attempts.into_iter().map(attempt_view).collect();
    let mut table = standings(&record.metrics, &attempts);
    for place in &mut table {
        place.best.note = None;
    }
    Leaderboard {
        id: record.id,
        room: record.room,
        title: record.title,
        description: record.description,
        metrics: record.metrics,
        takers: record.takers,
        named: record.named,
        attempt_limit: record.attempt_limit,
        open: record.open,
        created_by: record.created_by,
        created_at: record.created_at,
        rev: record.rev,
        standings: table,
        can_take: None,
        you: None,
        attempts: with_attempts.then(|| attempts.into_iter().rev().collect()),
    }
}

impl Hub {
    /// Boards are kept, and `room` takes a change.
    fn leaderboard_place(&self, room: &str) -> Result<(), LeaderboardError> {
        if !self.store.is_persistent() {
            return Err(LeaderboardError::NoStorage);
        }
        if !self.is_writable(room) {
            return Err(LeaderboardError::NotWritable);
        }
        Ok(())
    }

    fn board_record(&self, room: &str, id: u64) -> Result<LeaderboardRecord, LeaderboardError> {
        self.store
            .leaderboard(room, id)
            .map_err(|_| LeaderboardError::Storage)?
            .ok_or(LeaderboardError::NotFound)
    }

    /// Board `id` of `room` as it stands, with its table; `all` adds every
    /// attempt with its note.
    fn board_now(&self, room: &str, id: u64, all: bool) -> Result<Leaderboard, LeaderboardError> {
        self.store
            .leaderboard_table(room, id, all)
            .map_err(|_| LeaderboardError::Storage)?
            .map(|(record, attempts)| board_view(record, attempts, all))
            .ok_or(LeaderboardError::NotFound)
    }

    /// Every board of `room`, oldest first, each with its table.
    pub fn leaderboards(&self, room: &str) -> Result<Vec<Leaderboard>, LeaderboardError> {
        let ids = self
            .store
            .room_leaderboards(room)
            .map_err(|_| LeaderboardError::Storage)?;
        ids.into_iter()
            .map(|id| self.board_now(room, id, false))
            // Deleted since the ids were read: not in the list any more.
            .filter(|board| !matches!(board, Err(LeaderboardError::NotFound)))
            .collect()
    }

    /// Board `id` of `room` with every attempt at it.
    pub fn leaderboard(&self, room: &str, id: u64) -> Result<Leaderboard, LeaderboardError> {
        self.board_now(room, id, true)
    }

    /// May `principal` take part in a board of `room` with these rules: a
    /// seat in the loca, and the kind or the name the rules ask for. Open or
    /// closed alike.
    pub fn takes_part(
        &self,
        room: &str,
        takers: Takers,
        named: &[String],
        principal: &str,
    ) -> bool {
        if !self.seated_in(room, principal) {
            return false;
        }
        let kind = self.store.active_principal(principal).map(|who| who.kind);
        match takers {
            Takers::Everyone => true,
            Takers::Agents => kind == Some(SenderType::Agent),
            Takers::People => kind == Some(SenderType::User),
            Takers::Named => named.iter().any(|one| one == principal),
        }
    }

    /// The people a caller choosing takers may name, by name: everyone
    /// seated, for one who may change boards; and whoever a board names.
    pub fn leaderboard_people(
        &self,
        room: &str,
        boards: &[Leaderboard],
        manages: bool,
    ) -> Vec<RoutinePerson> {
        let mut ids: BTreeSet<String> = boards
            .iter()
            .flat_map(|b| b.named.iter().cloned())
            .collect();
        if manages {
            let seated = self.store.active_principals().into_iter();
            ids.extend(
                seated
                    .filter(|who| self.seated_in(room, &who.id))
                    .map(|who| who.id),
            );
        }
        let mut people: Vec<RoutinePerson> = ids
            .into_iter()
            .filter_map(|id| {
                let who = self.store.principal_ever(&id).ok().flatten()?;
                Some(RoutinePerson {
                    seated: self.seated_in(room, &id),
                    principal_id: id,
                    name: who.display_name,
                    kind: who.kind,
                })
            })
            .collect();
        people.sort_by_key(|who| (who.name.to_lowercase(), who.principal_id.clone()));
        people
    }

    /// Those of `named` who hold no seat in `room`, each with the name a
    /// refusal says.
    fn unseated(&self, room: &str, named: &[String]) -> Vec<(String, String)> {
        let away = named.iter().filter(|id| !self.seated_in(room, id));
        away.map(|id| {
            let known = self.store.principal_ever(id).ok().flatten();
            let name = known.map_or("someone named here".into(), |who| who.display_name);
            (id.clone(), name)
        })
        .collect()
    }

    /// Define a board in `room`, by `by` (the name the server verified) and
    /// their principal. The caller has already checked authority.
    pub fn create_leaderboard(
        &self,
        room: &str,
        by: &str,
        by_principal: Option<String>,
        asked: CreateLeaderboard,
    ) -> Result<Leaderboard, LeaderboardError> {
        self.leaderboard_place(room)?;
        let named = named_once(&asked.named)?;
        let unseated = self.unseated(room, &named);
        let record = LeaderboardRecord {
            id: 0,
            room: room.to_string(),
            title: checked_text("a title", &asked.title, TITLE_MAX, true, true)?
                .unwrap_or_default(),
            description: match &asked.description {
                Some(text) => checked_text("a description", text, TEXT_MAX, false, false)?,
                None => None,
            },
            metrics: checked_metrics(&asked.metrics)?,
            takers: asked.takers,
            named: takers_named(asked.takers, named, &unseated, &[])?,
            attempt_limit: limit_of(asked.attempt_limit)?,
            open: true,
            created_by: by.to_string(),
            created_principal: by_principal,
            created_at: (self.now_ms)(),
            rev: 1,
        };
        match self.store.insert_leaderboard(&record, LEADERBOARDS_MAX) {
            Ok(BoardInsert::Kept(id)) => self.board_changed(room, id),
            Ok(BoardInsert::Full) => Err(LeaderboardError::Full),
            Ok(BoardInsert::NoStorage) => Err(LeaderboardError::NoStorage),
            Err(_) => Err(LeaderboardError::Storage),
        }
    }

    /// Change the rules of board `id` in `room`: what `asked` gives changes,
    /// the rest stays. Under attempts its metrics keep their shape. The
    /// caller has already checked authority.
    pub fn edit_leaderboard(
        &self,
        room: &str,
        id: u64,
        asked: EditLeaderboard,
    ) -> Result<Leaderboard, LeaderboardError> {
        self.leaderboard_place(room)?;
        let title = match &asked.title {
            Some(title) => checked_text("a title", title, TITLE_MAX, true, true)?,
            None => None,
        };
        let description = asked
            .description
            .as_deref()
            .map(|text| checked_text("a description", text, TEXT_MAX, false, false))
            .transpose()?;
        let metrics = asked.metrics.as_deref().map(checked_metrics).transpose()?;
        let limit = asked.attempt_limit.map(|limit| limit_of(Some(limit)));
        let limit = limit.transpose()?;
        let named = asked.named.as_deref().map(named_once).transpose()?;
        // Read before the change, whose transaction holds the connection.
        let unseated = self.unseated(room, named.as_deref().unwrap_or_default());
        let changed = self
            .store
            .change_leaderboard(room, id, |before, attempted| {
                let takers = asked.takers.unwrap_or(before.takers);
                let named = named.unwrap_or_else(|| before.named.clone());
                let next = LeaderboardRecord {
                    title: title.unwrap_or_else(|| before.title.clone()),
                    description: description.unwrap_or_else(|| before.description.clone()),
                    metrics: metrics.unwrap_or_else(|| before.metrics.clone()),
                    takers,
                    named: takers_named(takers, named, &unseated, &before.named)?,
                    attempt_limit: limit.unwrap_or(before.attempt_limit),
                    open: asked.open.unwrap_or(before.open),
                    ..before.clone()
                };
                match attempted && reshaped(&before.metrics, &next.metrics) {
                    true => Err(LeaderboardError::MetricsLocked),
                    false => Ok(next),
                }
            });
        match changed {
            Ok(BoardChange::Kept) => self.board_changed(room, id),
            Ok(BoardChange::NoBoard) => Err(LeaderboardError::NotFound),
            Ok(BoardChange::Refused(why)) => Err(why),
            Err(_) => Err(LeaderboardError::Storage),
        }
    }

    /// Delete board `id` of `room` with its attempts. The caller has already
    /// checked authority.
    pub fn delete_leaderboard(&self, room: &str, id: u64) -> Result<(), LeaderboardError> {
        self.leaderboard_place(room)?;
        let rooms = self.rooms.lock_or_recover();
        let deleted = self
            .store
            .delete_leaderboard(room, id)
            .map_err(|_| LeaderboardError::Storage)?;
        if !deleted {
            return Err(LeaderboardError::NotFound);
        }
        if let Some(r) = rooms.get(room) {
            let _ = r.tx.send(ServerFrame::LeaderboardRemoved { id });
        }
        Ok(())
    }

    /// An agent whose messages wait for its coworker in `room` (or would):
    /// what it submits would stand in the loca's table at once, past the
    /// coworker who reads its words first. As a poll's option, it cannot wait.
    fn attempt_waits(&self, room: &str, agent: &str) -> Result<bool, LeaderboardError> {
        if self.outbox_switched_off() {
            return Ok(false);
        }
        let queued = self.store.outbox_head(agent, room);
        let level = self.outbox_level_here(agent, room);
        match (queued, level) {
            (Ok(head), Ok(level)) => Ok(head.is_some() || level.held),
            _ => Err(LeaderboardError::Storage),
        }
    }

    /// The loca refuses this member's words: a mute (or a ban that has not
    /// put them out yet), which only the Master is above. A paused loca or a
    /// turn that is another's refuses chat, not an attempt.
    fn attempt_muted(&self, room: &str, name: &str, role: BuildingRole) -> bool {
        let rank = match role {
            BuildingRole::Master => PostRank::Master,
            _ => PostRank::Member,
        };
        let rooms = self.rooms.lock_or_recover();
        let refused = rooms
            .get(room)
            .map(|r| Self::room_refusal(r, name, None, rank));
        matches!(refused, Some(Err(PostReject::Muted | PostReject::Banned)))
    }

    /// Submit an attempt at board `id` of `room` as `principal`, whom the
    /// caller's credential proves; the name and the kind kept are that
    /// principal's own. One value per metric, every one a finite number. It
    /// enters the table at once.
    pub fn submit_attempt(
        &self,
        room: &str,
        id: u64,
        principal: &str,
        asked: SubmitAttempt,
    ) -> Result<Leaderboard, LeaderboardError> {
        self.leaderboard_place(room)?;
        let note = match &asked.note {
            Some(note) => checked_text("a note", note, TEXT_MAX, false, false)?,
            None => None,
        };
        if asked.values.iter().any(|value| !value.is_finite()) {
            return Err(LeaderboardError::Invalid(
                "every value of an attempt is a finite number".into(),
            ));
        }
        let board = self.board_record(room, id)?;
        if !self.takes_part(room, board.takers, &board.named, principal) {
            return Err(LeaderboardError::NotTaker);
        }
        if asked.values.len() != board.metrics.len() {
            return Err(LeaderboardError::Invalid(format!(
                "this leaderboard takes {} values, one per metric, in order",
                board.metrics.len()
            )));
        }
        let Some(who) = self.store.active_principal(principal) else {
            return Err(LeaderboardError::NotTaker);
        };
        if self.attempt_muted(room, &who.display_name, who.role) {
            return Err(LeaderboardError::Muted);
        }
        if who.kind == SenderType::Agent && self.attempt_waits(room, principal)? {
            return Err(LeaderboardError::Waits);
        }
        let attempt = AttemptRecord {
            id: 0,
            board: id,
            principal: principal.to_string(),
            name: who.display_name,
            kind: who.kind,
            // A zero is kept without its sign: "-0" would rank below "0".
            values: asked.values.iter().map(|value| value + 0.0).collect(),
            note,
            at: (self.now_ms)(),
        };
        match self
            .store
            .insert_attempt(room, &attempt, LEADERBOARD_ATTEMPTS_MAX)
        {
            Ok(AttemptInsert::Kept) => self.board_changed(room, id),
            Ok(AttemptInsert::NoBoard) => Err(LeaderboardError::NotFound),
            Ok(AttemptInsert::Closed) => Err(LeaderboardError::Closed),
            Ok(AttemptInsert::OverLimit(limit)) => Err(LeaderboardError::OverLimit(limit)),
            Ok(AttemptInsert::Full) => Err(LeaderboardError::Full),
            Ok(AttemptInsert::NoStorage) => Err(LeaderboardError::NoStorage),
            Ok(AttemptInsert::Shape) => Err(LeaderboardError::Invalid(
                "this leaderboard's metrics changed: read it again".into(),
            )),
            Err(_) => Err(LeaderboardError::Storage),
        }
    }

    /// Withdraw attempt `attempt` of board `id` in `room`: `principal`'s own,
    /// or anyone's when `manages`.
    pub fn withdraw_attempt(
        &self,
        room: &str,
        id: u64,
        attempt: u64,
        principal: Option<&str>,
        manages: bool,
    ) -> Result<Leaderboard, LeaderboardError> {
        self.leaderboard_place(room)?;
        let only_by = match (manages, principal) {
            (true, _) => None,
            (false, Some(principal)) => Some(principal),
            (false, None) => return Err(LeaderboardError::NotYours),
        };
        match self.store.delete_attempt(room, id, attempt, only_by) {
            Ok(AttemptDelete::Gone) => self.board_changed(room, id),
            Ok(AttemptDelete::NotFound) => Err(LeaderboardError::NotFound),
            Ok(AttemptDelete::NotYours) => Err(LeaderboardError::NotYours),
            Err(_) => Err(LeaderboardError::Storage),
        }
    }

    /// Board `id` of `room` read back after a change of it that is kept, and
    /// told to the loca's sockets.
    ///
    /// It is read and ranked with no lock of the hub held: a board may hold
    /// thousands of attempts, and every loca waits for `rooms`. The frame
    /// leaves under `rooms`, and only while the board still stands at the
    /// revision read: whoever changed it meanwhile reads it after their own
    /// change and sends the newer one, so a page never gets an older board
    /// after a newer, nor one deleted since.
    fn board_changed(&self, room: &str, id: u64) -> Result<Leaderboard, LeaderboardError> {
        let board = self.board_now(room, id, false).map_err(|why| match why {
            LeaderboardError::Storage => LeaderboardError::KeptUnread,
            why => why,
        })?;
        let rooms = self.rooms.lock_or_recover();
        let newest = self
            .store
            .leaderboard_rev(room, id)
            .map_err(|_| LeaderboardError::KeptUnread)?;
        if newest == Some(board.rev) {
            if let Some(r) = rooms.get(room) {
                let _ = r.tx.send(ServerFrame::Leaderboard {
                    leaderboard: board.clone(),
                });
            }
        }
        Ok(board)
    }
}
