//! The floor side of the coworker rules: an agent is put on a floor only with its coworker, and held, never removed, when that stops being so.
//!
//! PRINCIPLES "Coworker": "An agent sits on a floor only if its coworker is
//! a member of that floor." One test (`floor_lacks_coworker`) is read by
//! every path that puts an agent on a floor: the floor add's gate and the
//! internal floor write. When the relation changes under an agent already
//! on a floor (a new coworker, one suspended, resumed, cleared or gone, the
//! switch turning on), the agent stays a member and is held there until it
//! has its coworker there (`holds.rs`): one outcome for every such change
//! (coverage analysis, D5-D9). A coworker taken off a floor by its manager
//! takes its agents with it (`coworker_left_floor`): that is the manager's
//! own act, and both are told. A loca leaving a floor for Ground takes the
//! one call path (`coworker_loca_moved`). The gates are in `rules.rs`; the
//! door in `door.rs`.

use super::super::{Hub, MemberRecord, RequestAuthority};
use super::{notice, CoworkerNotice};
use crate::store::MASTER_GRANT;
use crate::sync::RecoverMutex;

impl Hub {
    /// PRINCIPLES "Coworker": an agent sits on a floor only if its coworker
    /// is a member. Would `agent` on `floor` break it, with `joining`
    /// joining in the same write? The one test every path that puts an
    /// agent on a floor reads (the floor add's gate, the internal floor
    /// write); the switch is the caller's to read. What cannot be read
    /// breaks it: a floor write is refused rather than guessed.
    pub(in crate::hub) fn floor_lacks_coworker(
        &self,
        floor: &str,
        agent: &str,
        joining: &[&str],
    ) -> bool {
        if !self.ruled_or_unread(agent) {
            return false;
        }
        match self.coworker_of_agent(agent) {
            Ok(Some(human)) => !self.on_floor(floor, &human) && !joining.contains(&human.as_str()),
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// A floor write of `people` (the internal one a Master Agent's
    /// admission and an accepted entry use): refused while the rules are on
    /// (or the switch cannot be read) if it would put an agent on `floor`
    /// without its coworker. Read under the invite lock with the write.
    pub(in crate::hub) fn floor_write_refused(&self, floor: &str, people: &[(&str, &str)]) -> bool {
        let joining: Vec<&str> = people.iter().map(|(principal, _)| *principal).collect();
        self.coworker_rules_held()
            && joining
                .iter()
                .any(|p| self.floor_lacks_coworker(floor, p, &joining))
    }

    /// Did the Master put `agent` on `floor` (its own add, an add it
    /// accepted, or a Master Agent's, which acts on its delegation)? The door
    /// for an agent whose coworker is the Master: it sits there by the
    /// Master's hand.
    pub(in crate::hub) fn floor_by_the_master(&self, floor: &str, agent: &str) -> bool {
        self.on_floor(floor, agent) && matches!(self.masters_hand(floor, agent), Ok(Some(true)))
    }

    /// An agent whose coworker is the Master, put on `floor` by anyone but
    /// the Master: while the rules are on only the Master may (decision 1 of
    /// review 3), so it is held there.
    pub(in crate::hub) fn floor_not_the_masters(&self, floor: &str, agent: &str) -> bool {
        if self.ruled_agent(agent).is_none() || !matches!(self.coworker_of_agent(agent), Ok(None)) {
            return false;
        }
        match self.masters_hand(floor, agent) {
            Ok(Some(by_master)) => !by_master,
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// Was whoever put `agent` on `floor` the Master's hand: the Master, or
    /// a Master Agent at that moment (its admissions grant as the Master,
    /// `master_agent_admissions.rs`; D10 of the coverage analysis)? Judged
    /// by the role it had then, so a Master Agent revoked since still put
    /// it there as the Master. `None`: nobody is recorded.
    fn masters_hand(&self, floor: &str, agent: &str) -> rusqlite::Result<Option<bool>> {
        let Some(by) = self.store.floor_added_by(floor, agent)? else {
            return Ok(None);
        };
        if self.granter(&by) == MASTER_GRANT {
            return Ok(Some(true));
        }
        self.store
            .floor_added_by_master_agent(floor, agent)
            .map(Some)
    }

    /// A loca leaving floor `old` for Ground carries its floor's people by
    /// invite. While the rules are on, a ruled agent whose coworker will not
    /// be at that table (carried itself, seated, or a rank) is not carried:
    /// it takes the gate after the move instead (`coworker_loca_moved`).
    pub(in crate::hub) fn carry_waits_for_coworker(
        &self,
        room: &str,
        old: &str,
        member: &MemberRecord,
    ) -> bool {
        if !self.coworker_rules_on() {
            return false;
        }
        let Some(agent) = member
            .principal_id
            .as_deref()
            .and_then(|p| self.ruled_agent(p))
        else {
            return false;
        };
        match self.coworker_of_agent(&agent.id) {
            Ok(Some(human)) => {
                !(self.on_floor(old, &human)
                    || self.person_door_on_ground(room, &human).is_allowed())
            }
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// After a loca moved between floors or to Ground. From a floor to
    /// Ground, each ruled agent of the old floor takes the one call path
    /// (`call_carried_member`): carried with its coworker, the coworker
    /// grants it; otherwise its coworker is asked (a loca request). Every
    /// move then lets the door end what it now refuses.
    pub(in crate::hub) fn coworker_loca_moved(
        &self,
        room: &str,
        previous: Option<&str>,
        to: Option<&str>,
        by: &RequestAuthority,
    ) {
        if !self.coworker_rules_on() {
            return;
        }
        if let (Some(old), None) = (previous, to) {
            let people: Vec<String> = self
                .groups
                .lock_or_recover()
                .members
                .get(old)
                .map(|m| m.iter().cloned().collect())
                .unwrap_or_default();
            for principal in people {
                if self.ruled_agent(&principal).is_none() {
                    continue;
                }
                let Some(member) = self.member_id_of_principal(&principal) else {
                    continue;
                };
                if let Err(error) = self.call_carried_member(&member, room, by) {
                    tracing::warn!(?error, room, "an agent the move carried was not asked for");
                }
            }
        }
        self.coworker_state_changed();
    }

    /// A member was suspended or resumed. A human's agents follow the
    /// coworker it now is (the Master while it is suspended, itself again
    /// once resumed): where that leaves one on a floor without its coworker
    /// it is held there, and told (`holds.rs`), never taken off (D5, D8).
    pub(in crate::hub) fn coworker_member_turned(&self) {
        if self.coworker_rules_on() {
            self.coworker_state_changed();
        }
    }

    /// The coworker of some agents left the Building (its membership
    /// revoked, left, or its Smaster rank removed): they count as the
    /// Master's now. Each stays on its floors and keeps its seats; where the
    /// Master did not put it, it is held there and told, never taken off
    /// (D6); the door ends what it now refuses.
    pub(in crate::hub) fn coworker_member_left(&self) {
        self.coworker_state_changed();
    }

    /// Write `notices` from Loca and announce them.
    pub(in crate::hub) fn tell_now(&self, notices: &[CoworkerNotice]) {
        if notices.is_empty() {
            return;
        }
        match self.store.tell_from_loca(notices, self.now()) {
            Ok(written) => {
                for (to, row) in &written {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
            }
            Err(error) => tracing::warn!(%error, "could not tell about the coworker rules"),
        }
    }

    /// `human` was taken off floor `floor` by `by`. While the rules are on,
    /// its agents leave the floor with it (an agent is on a floor only with
    /// its coworker): their seats in the floor's locas end with the
    /// membership. The coworker and whoever took it off are told.
    pub(in crate::hub) fn coworker_left_floor(
        &self,
        floor: &str,
        human: &str,
        by: &RequestAuthority,
    ) {
        if !self.coworker_rules_on() {
            return;
        }
        let agents = match self.store.agents_of_coworker(human) {
            Ok(agents) => agents,
            Err(error) => {
                tracing::error!(%error, floor, "could not read whose coworker left a floor");
                // The door still reads again what it kept (final review, L-d).
                self.coworker_state_changed();
                return;
            }
        };
        let (remover, _) = self.asker_of(by);
        let told: Vec<String> = [human.to_string(), remover].into_iter().collect();
        let floor_name = self.floor_label(floor).unwrap_or_else(|| floor.to_string());
        let mut notices = Vec::new();
        for (agent, _, _) in agents {
            let Some(identity) = self.ruled_agent(&agent) else {
                continue;
            };
            if !self.on_floor(floor, &agent) {
                continue;
            }
            if let Err(error) = self.remove_group_member(floor, &agent, by) {
                tracing::error!(
                    ?error,
                    floor,
                    "an agent stayed on a floor its coworker left"
                );
                continue;
            }
            let title = format!(
                "@{} left the floor {floor_name} with its coworker",
                identity.display_name
            );
            notices.extend(told.iter().filter(|to| to.as_str() != "master").map(|to| {
                notice(
                    to,
                    title.clone(),
                    "While the coworker rules are on, an agent stays on a floor only with its \
                     coworker; its seats in the floor's locas ended."
                        .into(),
                )
            }));
        }
        self.coworker_state_changed();
        if notices.is_empty() {
            return;
        }
        self.tell_now(&notices);
        self.coworker_changed(&told);
    }
}
