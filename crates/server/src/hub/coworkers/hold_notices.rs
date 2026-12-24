//! What a coworker hold says, and to whom: why it holds, what fixes it, and who is told as it starts and as it ends.
//!
//! One rule for who is told (coverage analysis, M3): the agent, with its
//! kit's command or whom to ask; its human coworker; a floor's founder for
//! a floor; and the Master, once for all the holds of a kind that start
//! together. Names only: a loca its human coworker may not enter is not
//! named to it (review 4, L2), and nothing of a floor's locas is told.
//! Nor is another person's suspension: a coworker the Master stands in
//! for is "not available" here; only the Master's own list names it.
//! The holds themselves: `holds.rs`.

use std::collections::BTreeMap;

use super::super::Hub;
use super::holds::{AgentHold, HeldAt, HoldReason};
use super::{notice, CoworkerNotice};
use crate::sync::RecoverMutex;

impl AgentHold {
    fn on_floor(&self) -> bool {
        matches!(self.at, HeldAt::Floor(_))
    }

    /// Where it is held, as a sentence says it.
    fn place(&self) -> String {
        match self.at {
            HeldAt::Floor(_) => format!("on the floor {}", self.place_name),
            HeldAt::Loca(_) => format!("in the loca {}", self.place_name),
        }
    }

    /// Why it is held, said of the agent in the third person.
    fn why(&self) -> String {
        let agent = &self.agent.display_name;
        match (self.reason, &self.coworker, &self.stands_in_for) {
            (HoldReason::NoCoworkerOnFloor, Some(h), _) => format!(
                "@{agent}'s coworker @{} is not on this floor",
                h.display_name
            ),
            (HoldReason::NotLetIn, Some(h), _) => format!(
                "@{agent}'s coworker @{} has not let it in here",
                h.display_name
            ),
            (HoldReason::NotLetIn, None, Some(_)) => {
                format!("@{agent} has no coworker available, and the Master has not let it in here")
            }
            (HoldReason::NotLetIn, None, None) => {
                format!("@{agent} has no coworker, and the Master has not let it in here")
            }
            (_, _, Some(_)) => format!(
                "@{agent} has no coworker available on this floor, and someone other than the \
                 Master put it here"
            ),
            _ => format!(
                "@{agent} has no coworker recorded, and someone other than the Master put it here"
            ),
        }
    }

    /// How it is fixed, without the Master entering the place.
    fn fix(&self) -> String {
        let agent = &self.agent.display_name;
        match (self.reason, &self.coworker, &self.stands_in_for) {
            (HoldReason::NoCoworkerOnFloor, Some(h), _) => format!(
                "@{} joins this floor; or the Master sets another coworker for @{agent}",
                h.display_name
            ),
            (HoldReason::NotLetIn, Some(h), _) => format!(
                "someone in the loca calls @{agent} in again, which asks @{}; or @{} takes it out",
                h.display_name, h.display_name
            ),
            (HoldReason::NotLetIn, None, _) => format!(
                "the Master calls @{agent} in again, or someone in the loca does, which asks the \
                 Master"
            ),
            (_, _, Some(_)) => format!(
                "the Master lets @{agent} stay, or sets another coworker; or its coworker is \
                 available again"
            ),
            _ => format!(
                "the agent names its human (connect.sh coworker-set <server> {agent} <human>), \
                 the human accepts and the Master approves; or the Master sets its coworker, or \
                 lets it stay"
            ),
        }
    }
}

impl Hub {
    /// Holds that start: the floor's founder (a floor), each agent (with
    /// its kit's command or whom to ask), its human coworker, and the
    /// Master once for the floors and once for the locas.
    pub(super) fn hold_notices(&self, started: &[&AgentHold]) -> Vec<CoworkerNotice> {
        let mut notices = Vec::new();
        let (floors, locas): (Vec<&AgentHold>, Vec<&AgentHold>) =
            started.iter().copied().partition(|h| h.on_floor());
        let mut by_floor: BTreeMap<String, Vec<&AgentHold>> = BTreeMap::new();
        for hold in &floors {
            if let HeldAt::Floor(floor) = &hold.at {
                by_floor.entry(floor.clone()).or_default().push(*hold);
            }
        }
        for (floor, holds) in &by_floor {
            let floor_name = &holds[0].place_name;
            let title = match holds.as_slice() {
                [one] => format!(
                    "@{} is paused on the floor {floor_name}",
                    one.agent.display_name
                ),
                many => format!("{} agents are paused on the floor {floor_name}", many.len()),
            };
            let lines: Vec<String> = holds
                .iter()
                .map(|h| format!("{}. To fix it: {}.", h.why(), h.fix()))
                .collect();
            let body = format!(
                "Coworker rules are on. On the floor {floor_name}, these agents neither read nor \
                 write until they have their coworker here. {}",
                lines.join(" ")
            );
            for owner in self.floor_owners(floor) {
                notices.push(notice(&owner, title.clone(), body.clone()));
            }
        }
        for hold in started {
            notices.extend(self.held_agent_notices(hold));
        }
        notices.extend(self.master_hold_notice(&floors, true));
        notices.extend(self.master_hold_notice(&locas, false));
        notices
    }

    /// What a hold that starts tells its agent and its human coworker.
    fn held_agent_notices(&self, hold: &AgentHold) -> Vec<CoworkerNotice> {
        let agent = &hold.agent.display_name;
        let place = hold.place();
        let mut told = vec![notice(
            &hold.agent.id,
            format!("You are paused {place}"),
            format!(
                "Coworker rules are on. {}. To fix it: {}.",
                hold.why(),
                hold.fix()
            ),
        )];
        let Some(human) = &hold.coworker else {
            return told;
        };
        told.push(match &hold.at {
            HeldAt::Floor(_) => notice(
                &human.id,
                format!("@{agent} is paused {place}"),
                format!(
                    "Coworker rules are on. You are @{agent}'s coworker and not on this floor, so \
                     it neither reads nor writes there. Ask an owner of the floor to add you, or \
                     the Master sets another coworker."
                ),
            ),
            HeldAt::Loca(room) => {
                let place = if self.seat_named(room, &hold.agent.id, Some(human.id.as_str()), true)
                {
                    place
                } else {
                    "in a loca you cannot enter".to_string()
                };
                notice(
                    &human.id,
                    format!("@{agent} is paused {place}"),
                    format!(
                        "Coworker rules are on. You are @{agent}'s coworker and have not let it \
                         in there, so it neither reads nor writes there. Someone in that loca \
                         calls it in again, which asks you; or take it out under Building, \
                         Coworker."
                    ),
                )
            }
        });
        told
    }

    /// The Master's one notice for the holds of a kind that start together
    /// (floors, or locas), with names: none when none start.
    fn master_hold_notice(&self, started: &[&AgentHold], floors: bool) -> Option<CoworkerNotice> {
        let master = self.master_principal_id()?;
        let title = match started {
            [] => return None,
            [one] => format!("@{} is paused {}", one.agent.display_name, one.place()),
            many if floors => format!("{} agents are paused on floors", many.len()),
            many => format!("{} agents are paused in locas", many.len()),
        };
        let listed: Vec<String> = started
            .iter()
            .map(|h| format!("@{} {} ({})", h.agent.display_name, h.place(), h.why()))
            .collect();
        let body = if floors {
            format!(
                "Coworker rules are on. Paused until they have their coworker on the floor: {}. \
                 Set a coworker, or let one stay, in Building settings under Coworker rules; \
                 nobody needs to enter the floor.",
                listed.join("; ")
            )
        } else {
            format!(
                "Coworker rules are on. Paused until their coworker or you let them in: {}. Call \
                 one in again, which asks its coworker, or its coworker takes it out.",
                listed.join("; ")
            )
        };
        Some(notice(&master, title, body))
    }

    /// A hold that ended while the agent still holds the place: the agent,
    /// its coworker and (a floor) the floor's founder are told.
    pub(super) fn lift_notices(&self, at: &HeldAt, agent: &str) -> Vec<CoworkerNotice> {
        let Some(identity) = self.ruled_agent(agent) else {
            return Vec::new();
        };
        let coworker = self.coworker_of_agent(agent).ok().flatten();
        let name = &identity.display_name;
        let mut to: Vec<(String, String)> = Vec::new();
        let body = match at {
            HeldAt::Floor(floor) => {
                let Some(floor_name) = self
                    .floor_label(floor)
                    .filter(|_| self.on_floor(floor, agent))
                else {
                    return Vec::new();
                };
                let title = format!("@{name} works on the floor {floor_name} again");
                to.push((agent.to_string(), title.clone()));
                to.extend(coworker.iter().map(|c| (c.clone(), title.clone())));
                to.extend(
                    self.floor_owners(floor)
                        .into_iter()
                        .map(|o| (o, title.clone())),
                );
                "It has its coworker on this floor now, or the Master let it stay: it reads and \
                 writes there again."
            }
            HeldAt::Loca(room) => {
                if !self.principal_holds_invite(room, agent) {
                    return Vec::new();
                }
                let loca = self.loca_label(room);
                to.push((
                    agent.to_string(),
                    format!("@{name} works in the loca {loca} again"),
                ));
                if let Some(human) = &coworker {
                    let place = if self.seat_named(room, agent, Some(human.as_str()), true) {
                        format!("in the loca {loca}")
                    } else {
                        "in a loca you cannot enter".to_string()
                    };
                    to.push((human.clone(), format!("@{name} works {place} again")));
                }
                "Its coworker or the Master let it in: it reads and writes there again."
            }
        };
        to.sort();
        to.dedup_by(|a, b| a.0 == b.0);
        to.into_iter()
            .map(|(who, title)| notice(&who, title, body.into()))
            .collect()
    }

    /// The floor's owners (none for a floor the Master owns: the Master
    /// hears of it in its own notice).
    fn floor_owners(&self, floor: &str) -> Vec<String> {
        let book = self.groups.lock_or_recover();
        match book.live(floor) {
            Some(_) => book.owners_of(floor).to_vec(),
            None => Vec::new(),
        }
    }
}
