//! Locas to choose: where an agent is and its approver has not said what its Outbox is yet; their count, and keeping the default for them all.
//!
//! A pair of agent and loca is to choose while the Outbox is available,
//! the rules bind the agent, it is in the loca (`outbox_in`: not one it is
//! paused in), nobody chose a level or kept the default there, and the loca
//! is not archived nor one of its approver's own places (`Audience::Ours`),
//! the Lobby, the caretaker's loca or the reserved one. It is read from the
//! state as it is, never stored: the locas an agent sat in before this
//! existed are to choose too. Keeping the default records that the approver
//! was asked (`store/outbox/locas.rs`), and no level: what holds there is the
//! default, also when it changes. The notice when an agent comes into some
//! is `entered.rs`'s.

use std::collections::BTreeSet;

use protocol::OutboxLocas;
use serde_json::Value;

use super::audience::Audience;
use super::decide::OutboxCaller;
use super::{Approver, OutboxError};
use crate::hub::{authority_from_principal, Hub, LocaKind, RequestAuthority};
use crate::sync::RecoverMutex;

fn storage<E>(_: E) -> OutboxError {
    OutboxError::Storage
}

impl Hub {
    /// Does the question apply to `agent` now: the Outbox available and
    /// the rules binding it (never the caretaker or a Master Agent)?
    pub(in crate::hub) fn outbox_asks(&self, agent: &str) -> bool {
        self.outbox_available() && self.ruled_agent(agent).is_some()
    }

    /// Is `room` a place `agent`'s approver chooses for: not archived
    /// (nothing is said there), the Lobby, the caretaker's loca or the
    /// reserved one, nor one of their own places?
    pub(super) fn outbox_choosable(
        &self,
        agent: &str,
        room: &str,
        approver: Option<&Approver>,
    ) -> bool {
        match self.loca_kind(room) {
            LocaKind::Lobby | LocaKind::Care | LocaKind::Reserved => false,
            _ => {
                !self.is_archived(room)
                    && self.outbox_audience(agent, room, approver) == Audience::Outside
            }
        }
    }

    /// Of `rooms` (locas `agent` is in), those its approver chooses for and
    /// has not answered: no level there, and the default not kept.
    pub(in crate::hub) fn outbox_to_choose_among(
        &self,
        agent: &str,
        rooms: impl IntoIterator<Item = String>,
    ) -> Result<BTreeSet<String>, OutboxError> {
        if !self.outbox_asks(agent) {
            return Ok(BTreeSet::new());
        }
        let approver = self.outbox_approver(agent)?;
        let chosen = self.store.outbox_loca_levels(agent).map_err(storage)?;
        let kept = self.store.outbox_loca_kept(agent).map_err(storage)?;
        let answered: BTreeSet<String> = chosen
            .into_iter()
            .map(|(room, _)| room)
            .chain(kept.into_iter().map(|(room, _)| room))
            .collect();
        Ok(rooms
            .into_iter()
            .filter(|room| !answered.contains(room))
            .filter(|room| self.outbox_choosable(agent, room, approver.as_ref()))
            .collect())
    }

    /// `agent`'s locas to choose now, by id.
    pub(in crate::hub) fn outbox_locas_to_choose(
        &self,
        agent: &str,
    ) -> Result<BTreeSet<String>, OutboxError> {
        if !self.outbox_asks(agent) {
            return Ok(BTreeSet::new());
        }
        self.outbox_to_choose_among(agent, self.outbox_agent_locas(agent))
    }

    /// The locas of floor `floor`.
    pub(in crate::hub) fn floor_rooms(&self, floor: &str) -> Vec<String> {
        let mut rooms: Vec<String> = self
            .groups
            .lock_or_recover()
            .rooms
            .iter()
            .filter(|(_, group)| group.as_str() == floor)
            .map(|(room, _)| room.clone())
            .collect();
        rooms.sort();
        rooms
    }

    /// How many locas `agent` has to choose, for `viewer` only when they are
    /// its approver (a page lists other people's agents too). What cannot
    /// be read counts none.
    pub(in crate::hub) fn outbox_to_choose_for(
        &self,
        agent: &str,
        viewer: &RequestAuthority,
    ) -> Option<usize> {
        let (me, _) = self.asker_of(viewer);
        let approver = self.outbox_approver(agent).ok().flatten()?;
        if approver.principal != me {
            return None;
        }
        Some(self.outbox_locas_to_choose(agent).map_or_else(
            |error| {
                tracing::warn!(?error, "an agent's locas to choose were not read");
                0
            },
            |rooms| rooms.len(),
        ))
    }

    /// The person's total of locas to choose, summed over the agents of a
    /// Coworker view (`agents`, and the Master's `unclaimed`).
    pub(in crate::hub) fn outbox_to_choose_total(view: &Value) -> u64 {
        ["agents", "unclaimed"]
            .iter()
            .filter_map(|list| view[*list].as_array())
            .flatten()
            .filter_map(|agent| agent["to_choose"].as_u64())
            .sum()
    }

    /// `POST /coworker/agents/{agent_id}/outbox/locas/keep-default[?floor=]`:
    /// recorded for every loca to choose (of `floor` alone) that its
    /// approver was asked and the default holds there, as it is and as it
    /// changes. How many, and the list.
    pub fn outbox_keep_default(
        &self,
        caller: &OutboxCaller,
        agent: &str,
        floor: Option<&str>,
    ) -> Result<(usize, OutboxLocas), OutboxError> {
        let approver = self.outbox_locas_approver(caller, agent)?;
        let mut rooms = self.outbox_locas_to_choose(agent)?;
        if let Some(floor) = floor {
            // One the approver may not see answers as none does.
            authority_from_principal(self.store.active_principal(&approver.principal))
                .and_then(|me| self.group_view(floor, &me).ok())
                .ok_or(OutboxError::NotFound)?;
            let on: BTreeSet<String> = self.floor_rooms(floor).into_iter().collect();
            rooms.retain(|room| on.contains(room));
        }
        let kept = self
            .store
            .keep_outbox_default(agent, rooms, (&approver.principal, (self.now_ms)()))
            .map_err(storage)?;
        Ok((kept, self.outbox_locas_answer(agent, &approver)?))
    }
}
