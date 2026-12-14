//! The floor side of the coworker rules: an agent sits on a floor only with its coworker, kept at every floor path.
//!
//! PRINCIPLES "Coworker": "An agent sits on a floor only if its coworker is
//! a member of that floor." One test (`floor_lacks_coworker`) is read by the
//! internal floor write, the switch turning on (`floor_conflicts`), a
//! coworker taken off a floor (its agents leave with it), a new or resumed
//! coworker (`floors_follow_coworker`), and a loca leaving a floor for
//! Ground (`coworker_loca_moved`). The gates are in `rules.rs`; the door in
//! `door.rs`.

use super::super::{Hub, MemberRecord, RequestAuthority};
use super::{notice, CoworkerNotice};
use crate::store::MASTER_GRANT;
use crate::sync::RecoverMutex;

impl Hub {
    /// PRINCIPLES "Coworker": an agent sits on a floor only if its coworker
    /// is a member. Would `agent` on `floor` break it, with `joining`
    /// joining in the same write? The one test every floor path reads (the
    /// floor add's gate, the internal floor write, the switch turning on, a
    /// new coworker); the switch is the caller's to read. What cannot be
    /// read breaks it: a floor write is refused rather than guessed.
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

    /// Every (agent, floor) that breaks the floor rule now: what keeps the
    /// switch from turning on, for the Master to settle.
    pub(in crate::hub) fn floor_conflicts(&self) -> Vec<(String, String)> {
        let members: Vec<(String, Vec<String>)> = self
            .groups
            .lock_or_recover()
            .members
            .iter()
            .map(|(floor, people)| (floor.clone(), people.iter().cloned().collect()))
            .collect();
        let mut conflicts: Vec<(String, String)> = Vec::new();
        for (floor, people) in members {
            if self.floor_label(&floor).is_none() {
                continue;
            }
            for person in people {
                if self.floor_lacks_coworker(&floor, &person, &[])
                    || self.floor_not_the_masters(&floor, &person)
                {
                    conflicts.push((person, floor.clone()));
                }
            }
        }
        conflicts.sort();
        conflicts
    }

    /// An agent whose coworker is the Master, put on `floor` by anyone but
    /// the Master: while the rules are on only the Master may (decision 1 of
    /// review 3), so the switch waits until the Master settles it.
    /// Did the Master put `agent` on `floor` (its own add, or an add it
    /// accepted)? What the switch reads above, the door for an agent whose
    /// coworker is the Master: it sits on that floor by the Master's hand.
    pub(in crate::hub) fn floor_by_the_master(&self, floor: &str, agent: &str) -> bool {
        self.on_floor(floor, agent)
            && matches!(self.store.floor_added_by(floor, agent), Ok(Some(by)) if self.granter(&by) == MASTER_GRANT)
    }

    fn floor_not_the_masters(&self, floor: &str, agent: &str) -> bool {
        if self.ruled_agent(agent).is_none() || !matches!(self.coworker_of_agent(agent), Ok(None)) {
            return false;
        }
        match self.store.floor_added_by(floor, agent) {
            Ok(Some(by)) => self.granter(&by) != MASTER_GRANT,
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// While the rules are on, `agent` leaves every floor its coworker is
    /// not on (its coworker changed, or the switch just turned on over a
    /// floor change that raced it); its coworker is told why.
    pub(in crate::hub) fn floors_follow_coworker(&self, agent: &str, why: &str) {
        self.leave_floors(agent, why, |floor| {
            self.floor_lacks_coworker(floor, agent, &[])
        });
    }

    /// `agent` leaves, while the rules are on, every floor of its own that
    /// `leaves` names; its coworker is told why.
    fn leave_floors(&self, agent: &str, why: &str, leaves: impl Fn(&str) -> bool) {
        if !self.coworker_rules_on() {
            return;
        }
        let floors: Vec<String> = self
            .groups_of_principal(agent)
            .into_iter()
            .map(|g| g.id)
            .filter(|floor| leaves(floor))
            .collect();
        let master = self.master_authority();
        let name = self
            .store
            .active_principal(agent)
            .map(|p| p.display_name)
            .unwrap_or_default();
        let to = self.coworker_of_agent(agent).ok().flatten();
        let mut notices = Vec::new();
        for floor in floors {
            if let Err(error) = self.remove_group_member(&floor, agent, &master) {
                tracing::error!(
                    ?error,
                    floor,
                    "an agent stayed on a floor without its coworker"
                );
                continue;
            }
            let floor_name = self.floor_label(&floor).unwrap_or(floor);
            notices.extend(to.iter().map(|to| {
                notice(
                    to,
                    format!("@{name} left the floor {floor_name}"),
                    why.to_string(),
                )
            }));
        }
        self.tell_now(&notices);
        self.coworker_changed(&to.into_iter().collect::<Vec<_>>());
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
            Ok(Some(human)) => !(self.human_in_loca(room, &human) || self.on_floor(old, &human)),
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// After a loca moved between floors or to Ground. From a floor to
    /// Ground, each ruled agent of the old floor takes the one call path
    /// (`call_member_to_room`): carried with its coworker, the coworker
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
                if let Err(error) = self.call_member_to_room(&member, room, by) {
                    tracing::warn!(?error, room, "an agent the move carried was not asked for");
                }
            }
        }
        self.coworker_state_changed();
    }

    /// A member was suspended or resumed. A human's agents follow the
    /// coworker it now is (none while suspended, itself again once resumed:
    /// its agents leave the floors it is not on); then the door ends what
    /// it now refuses.
    pub(in crate::hub) fn coworker_member_turned(&self, member_id: &str) {
        if !self.coworker_rules_on() {
            return;
        }
        if let Some(principal) = self.member_principal(member_id) {
            for (agent, _, _) in self
                .store
                .agents_of_coworker(&principal)
                .unwrap_or_default()
            {
                self.floors_follow_coworker(
                    &agent,
                    "Its coworker came back, and while the coworker rules are on an agent stays \
                     on a floor only with its coworker.",
                );
            }
        }
        self.coworker_state_changed();
    }

    /// The agents whose coworker `principal` is, read before it leaves the
    /// Building (its relations end with it).
    pub(in crate::hub) fn coworker_agents_of(&self, principal: Option<&str>) -> Vec<String> {
        principal
            .and_then(|p| self.store.agents_of_coworker(p).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(agent, _, _)| agent)
            .collect()
    }

    /// The coworker of `agents` left the Building (its membership revoked,
    /// left, or its Smaster rank removed): they count as the Master's now.
    /// While the rules are on, each leaves every floor the Master did not
    /// put it on, which the switch would refuse to turn on over; then the
    /// door ends what it now refuses (review 4, M1).
    pub(in crate::hub) fn coworker_member_left(&self, agents: &[String]) {
        for agent in agents {
            self.leave_floors(
                agent,
                "Its coworker left the Building; while the coworker rules are on, only the \
                 Master puts an agent with no other coworker on a floor.",
                |floor| {
                    self.floor_lacks_coworker(floor, agent, &[])
                        || self.floor_not_the_masters(floor, agent)
                },
            );
        }
        self.coworker_state_changed();
    }

    /// Write `notices` from Loca and announce them.
    fn tell_now(&self, notices: &[CoworkerNotice]) {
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
