//! An agent's Outbox level per loca as its approver reads and sets it: the locas it is in, the level chosen for each, the default.
//!
//! Only the approver computed now (the coworker, else the Master) reads or
//! chooses, from their own person session. A loca the approver may not be
//! told of (`seat_named`) is listed without its id or name, by the handle
//! the coworker pass gives it (`seat_handle`), and chosen by that handle.
//! The Building's least, the Master's word on `send` and whether the loca
//! still exists are met in the write's own transaction; who the approver
//! is, whether the Outbox can work here and what the loca is are read just
//! before it. A Birebir is never given a model step, since a Birebir is
//! never sent to any model. What a loca answers as in force never names a
//! step that cannot happen there (`here.rs`, `step_now`), but for a loca the
//! approver may not be told of: it reads as any other unnamed one would.

use std::collections::{BTreeMap, BTreeSet};

use protocol::{OutboxLevel, OutboxLoca, OutboxLocaDefault, OutboxLocas, OutboxPolicy};

use super::audience::Audience;
use super::decide::OutboxCaller;
use super::here::step_now;
use super::{Approver, OutboxError};
use crate::hub::coworkers::door::{Access, CoworkerDoor};
use crate::hub::{Hub, LocaKind};
use crate::store::outbox::locas::LevelChange;
use crate::store::outbox::model::{OutboxSettings, Stored};
use crate::sync::RecoverMutex;

/// What `PUT /coworker/agents/{agent_id}/outbox/locas/{room}` takes.
pub const LEVEL_BODY: &str = "the body is {\"level\": free, me, advise or send}";

/// Is `level` one the model takes part in?
fn by_the_model(level: OutboxLevel) -> bool {
    matches!(level, OutboxLevel::Advise | OutboxLevel::Send)
}

/// What the notice of a change of `agent`'s coworker says to a person who
/// becomes it, and to the Master it is handed back to, of the `count` locas
/// that keep a level of their own; nothing when none does.
pub(in crate::hub) fn own_levels_say(agent: &str, count: u32) -> Option<String> {
    let locas = match count {
        0 => return None,
        1 => "1 loca keeps its own level".to_string(),
        n => format!("{n} locas keep their own level"),
    };
    Some(format!(
        "In @{agent}'s Outbox {locas}, chosen before, whatever its policy says."
    ))
}

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

impl Hub {
    /// `agent`'s approver when it is `caller`, else `NotApprover`.
    pub(super) fn outbox_locas_approver(
        &self,
        caller: &OutboxCaller,
        agent: &str,
    ) -> Result<Approver, OutboxError> {
        self.outbox_agent(agent)?;
        match self.outbox_approver(agent)? {
            Some(approver) if approver.principal == caller.principal => Ok(approver),
            _ => Err(OutboxError::NotApprover),
        }
    }

    /// Is `agent` in `room` now: the loca's door and the coworker rules'
    /// both let it in? One it is paused in it is not in.
    pub(super) fn outbox_in(&self, room: &str, agent: &str) -> bool {
        self.person_door(room, agent).is_allowed()
            && self.coworker_door(room, agent, Access::Read) == CoworkerDoor::Open
    }

    /// The locas `agent` is in now (`outbox_in`).
    pub(super) fn outbox_agent_locas(&self, agent: &str) -> BTreeSet<String> {
        let rooms: Vec<String> = self.rooms.lock_or_recover().keys().cloned().collect();
        rooms
            .into_iter()
            .filter(|room| self.outbox_in(room, agent))
            .collect()
    }

    /// What `reader`, `agent`'s approver, is told `room` is called: its
    /// title or id; a Birebir and a person's own loca, whose ids say
    /// nothing, by whose they are, the reader's own as theirs.
    pub(super) fn outbox_loca_name(&self, agent: &str, room: &str, reader: &str) -> String {
        match self.loca_kind(room) {
            LocaKind::Birebir => match self.dm(room).as_ref().and_then(|dm| dm.other(agent)) {
                Some(other) if other == reader => {
                    format!("your Birebir with @{}", self.outbox_name(agent))
                }
                Some(other) => format!("a Birebir with @{}", self.outbox_name(other)),
                None => "a Birebir".into(),
            },
            LocaKind::Own => match self.own_loca_read(room).ok().flatten() {
                Some(owner) if owner == reader => "My loca".into(),
                Some(owner) => format!("@{}'s own loca", self.outbox_name(&owner)),
                None => "a person's own loca".into(),
            },
            _ => self.loca_label(room),
        }
    }

    /// `GET /coworker/agents/{agent_id}/outbox/locas`.
    pub fn outbox_locas(
        &self,
        caller: &OutboxCaller,
        agent: &str,
    ) -> Result<OutboxLocas, OutboxError> {
        let approver = self.outbox_locas_approver(caller, agent)?;
        self.outbox_locas_answer(agent, &approver)
    }

    /// `PUT` (`Some`) or `DELETE` (`None`, back to the default) of the level
    /// of `agent` in `place`: a loca's id the approver may be told of, or the
    /// handle of one it may not.
    pub fn set_outbox_loca_level(
        &self,
        caller: &OutboxCaller,
        agent: &str,
        place: &str,
        level: Option<OutboxLevel>,
    ) -> Result<OutboxLocas, OutboxError> {
        let approver = self.outbox_locas_approver(caller, agent)?;
        let room = self.outbox_level_place(agent, &approver, place)?;
        self.write_outbox_loca_level(agent, &room, level, &approver)?;
        self.outbox_locas_answer(agent, &approver)
    }

    /// Write `level` (`None`: back to the default) for `agent` in `room`
    /// as `approver`'s, within the Building's bound.
    fn write_outbox_loca_level(
        &self,
        agent: &str,
        room: &str,
        level: Option<OutboxLevel>,
        approver: &Approver,
    ) -> Result<(), OutboxError> {
        if level.is_some_and(by_the_model) && self.outbox_never_judged(room) {
            let (teller, rules_on) = (Self::outbox_teller(approver), self.coworker_rules_on());
            // A loca they may not be told of is not told by its kind either.
            let why = if self.seat_named(room, agent, teller, rules_on) {
                "a Birebir is never sent to the Outbox model: choose free or I check"
            } else {
                "the Outbox model checks nothing in this loca: choose free or I check"
            };
            return Err(OutboxError::Refused(why.into()));
        }
        let outside = self.outbox_audience(agent, room, Some(approver)) == Audience::Outside;
        let change = LevelChange {
            agent,
            room,
            level,
            outside,
        };
        self.store
            .set_outbox_loca_level(
                &change,
                &approver.principal,
                ((self.now_ms)(), self.outbox_available()),
            )
            .map_err(storage)?
            .map_err(OutboxError::from)
    }

    /// Who the approver is told a loca is: `None` for the Master, who is
    /// told of every one.
    fn outbox_teller(approver: &Approver) -> Option<&str> {
        (!approver.is_master).then_some(approver.principal.as_str())
    }

    /// The loca `place` names for `approver`: a handle among the agent's
    /// locas and chosen ones, or an existing loca they may be told of.
    /// Anything else is `NotFound`, as for a loca that does not exist.
    fn outbox_level_place(
        &self,
        agent: &str,
        approver: &Approver,
        place: &str,
    ) -> Result<String, OutboxError> {
        let mut known = self.outbox_agent_locas(agent);
        for (room, _) in self.store.outbox_loca_levels(agent).map_err(storage)? {
            known.insert(room);
        }
        if let Some(room) = known
            .into_iter()
            .find(|room| self.seat_handle(agent, room) == place)
        {
            return Ok(room);
        }
        let exists = self.rooms.lock_or_recover().contains_key(place);
        let rules_on = self.coworker_rules_on();
        if exists && self.seat_named(place, agent, Self::outbox_teller(approver), rules_on) {
            return Ok(place.to_string());
        }
        Err(OutboxError::NotFound)
    }

    /// The list `approver` reads: every loca the agent is in now and every
    /// one with a level of its own, named where they may be told of it.
    pub(super) fn outbox_locas_answer(
        &self,
        agent: &str,
        approver: &Approver,
    ) -> Result<OutboxLocas, OutboxError> {
        let settings = self.outbox_settings().map_err(storage)?;
        let model = self.outbox_model_now(&settings);
        let present = self.outbox_agent_locas(agent);
        let chosen: BTreeMap<String, Stored<OutboxLevel>> = self
            .store
            .outbox_loca_levels(agent)
            .map_err(storage)?
            .into_iter()
            .collect();
        let rooms: BTreeSet<&String> = present.iter().chain(chosen.keys()).collect();
        let kept: BTreeMap<String, Stored<()>> = self
            .store
            .outbox_loca_kept(agent)
            .map_err(storage)?
            .into_iter()
            .collect();
        let asks = self.outbox_asks(agent);
        let (teller, rules_on) = (Self::outbox_teller(approver), self.coworker_rules_on());
        let mut locas = Vec::with_capacity(rooms.len());
        for room in rooms {
            let named = self.seat_named(room, agent, teller, rules_on);
            let row = chosen.get(room);
            let keeps = kept.get(room);
            let answered = row
                .map(|r| (&r.set_by, r.set_at))
                .or(keeps.map(|r| (&r.set_by, r.set_at)));
            let here = self.outbox_level_here(agent, room)?;
            // An unnamed loca does not say by its step that it is a Birebir.
            let birebir = named && self.outbox_never_judged(room);
            let (step, _) = step_now(here.check, birebir, model);
            let floor = named.then(|| self.group_of(room)).flatten();
            locas.push(OutboxLoca {
                loca: named.then(|| room.clone()),
                loca_name: named.then(|| self.outbox_loca_name(agent, room, &approver.principal)),
                floor_name: floor.as_deref().and_then(|floor| self.floor_label(floor)),
                floor,
                hidden: !named,
                seat: (!named).then(|| self.seat_handle(agent, room)),
                present: present.contains(room),
                chosen: row.is_some(),
                kept_default: row.is_none() && keeps.is_some(),
                to_choose: asks
                    && answered.is_none()
                    && present.contains(room)
                    && self.outbox_choosable(agent, room, Some(approver)),
                level: row.map(|r| r.value),
                in_force: OutboxLevel::held(here.held, step),
                levels: self.outbox_levels_there(&settings, agent, (room, named), approver),
                set_by: answered.map(|(by, _)| self.outbox_name(by)),
                set_at: answered.map(|(_, at)| at),
            });
        }
        // The named first; the unnamed by their handles, an order no name
        // can be read from.
        locas.sort_by(|a, b| (a.hidden, &a.seat, &a.loca).cmp(&(b.hidden, &b.seat, &b.loca)));
        Ok(OutboxLocas {
            agent: agent.to_string(),
            default: OutboxLocaDefault {
                policy: self.outbox_policy_of(agent)?,
                check: self.outbox_default_check(agent)?,
            },
            // Free is offered while some loca can take it: `outside` leaves
            // the approver's own places.
            levels: settings.levels(false),
            locas,
        })
    }

    /// The levels `approver` may choose for `agent` in `room` now: the
    /// Building's bound there, and no model step in a Birebir they may be
    /// told of (an unnamed loca does not say its kind; its write refuses).
    fn outbox_levels_there(
        &self,
        settings: &OutboxSettings,
        agent: &str,
        (room, named): (&str, bool),
        approver: &Approver,
    ) -> Vec<OutboxLevel> {
        // The audience is read only where the least asks it.
        let outside = settings.least() == OutboxPolicy::Outside
            && self.outbox_audience(agent, room, Some(approver)) == Audience::Outside;
        let mut levels = settings.levels(outside);
        if named && self.outbox_never_judged(room) {
            levels.retain(|level| !by_the_model(*level));
        }
        levels
    }
}
