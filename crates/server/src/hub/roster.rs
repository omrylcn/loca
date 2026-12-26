//! A loca's roster: the seats at its table, and which agent seats are away because their runtime stopped reporting.
//!
//! A seat is listed while its socket is open. An agent's socket can outlive
//! what answers for it: Claude Code's listener service stays connected for a
//! while after its session ended. The runtime's health reports
//! (`attention/runtime_health.rs`) say whether something is still running, so
//! an agent seat whose runtime reported to this server and then went quiet for
//! longer than [`ROSTER_STALE_MS`] wears `runtime_stale` and the table draws it
//! away (ARCHITECTURE.md PROTO-11). Only the age of the last report decides:
//! a busy or degraded runtime still reports and stays at the table, and an
//! agent that never reported (a bare listener with no runtime supervisor, an
//! older kit, or any agent since the server restarted) is listed as before.
//! The mark is display only: seats, delivery, mentions and turn order read
//! `Room::members`, never this mark.

use std::collections::{HashMap, HashSet};

use protocol::{Member, SenderType, ServerFrame};

use super::{seat_rank, Hub, Room};
use crate::store::ProfileCard;
use crate::sync::RecoverMutex;

/// How long a runtime that reported may stay quiet before its seat is away.
/// Reports come every few seconds; a minute keeps one slow or lost report
/// from flickering the seat.
pub(in crate::hub) const ROSTER_STALE_MS: u64 = 60_000;

/// What a roster adds to the seats beyond the room itself: each verified
/// person's card, and the agents whose runtime is stale.
pub(in crate::hub) struct RosterView {
    cards: HashMap<String, ProfileCard>,
    stale: HashSet<String>,
}

impl Room {
    /// Is `principal` connected here right now: a seat of theirs with a
    /// socket open?
    pub(in crate::hub) fn connects(&self, principal: &str) -> bool {
        self.seat_principals.iter().any(|(seat, who)| {
            who == principal
                && self
                    .members
                    .get(seat)
                    .is_some_and(|(_, _, sockets)| !sockets.is_empty())
        })
    }

    /// The roster. A seat whose principal the door verified wears that
    /// person's card; an agent seat whose runtime is stale wears
    /// `runtime_stale`; every other seat is listed exactly as before.
    pub(in crate::hub) fn member_list(&self, view: &RosterView) -> Vec<Member> {
        let mut list: Vec<Member> = self
            .members
            .iter()
            .map(|(identity, (name, kind, _))| {
                let principal = self.seat_principals.get(identity);
                let card = principal.and_then(|principal| view.cards.get(principal));
                Member {
                    name: name.clone(),
                    kind: *kind,
                    role: seat_rank(identity).map(str::to_string),
                    principal_id: principal.cloned(),
                    card: card.cloned().unwrap_or_default(),
                    kit_version: self.seat_kit_version(identity).map(|v| v.to_string()),
                    runtime_stale: *kind == SenderType::Agent && view.stale.contains(name),
                }
            })
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    /// Whether one of these names sits here as an agent.
    fn seats_agent_of(&self, names: &[String]) -> bool {
        self.members
            .values()
            .any(|(name, kind, _)| *kind == SenderType::Agent && names.contains(name))
    }
}

impl Hub {
    /// What every roster reads: `cards` (`Hub::profile_cards`, read before
    /// `rooms` where the caller can) and the stale runtimes, read here under
    /// `rooms` when the roster is sent, so a frame never says less than the
    /// last change of the mark already announced.
    pub(in crate::hub) fn roster_view(&self, cards: HashMap<String, ProfileCard>) -> RosterView {
        let stale = self
            .runtime_health
            .lock_or_recover()
            .iter()
            .filter(|(_, record)| record.roster_stale)
            .map(|(name, _)| name.clone())
            .collect();
        RosterView { cards, stale }
    }

    /// The one rule: a runtime is stale once its last report is older than
    /// [`ROSTER_STALE_MS`]. The sweep (`sweep_tick`, every 15 seconds) marks
    /// it, a new report (`report_runtime`) clears it, and each change re-sends
    /// the roster of every loca the agent sits in, never an unchanged one.
    pub(in crate::hub) fn mark_stale_runtimes(&self) {
        let now = (self.now_ms)();
        let changed: Vec<String> = self
            .runtime_health
            .lock_or_recover()
            .iter_mut()
            .filter_map(|(name, record)| {
                let stale = now.saturating_sub(record.seen_at) > ROSTER_STALE_MS;
                (stale != record.roster_stale).then(|| {
                    record.roster_stale = stale;
                    name.clone()
                })
            })
            .collect();
        self.announce_rosters_of(&changed);
    }

    /// Whether the agent `name` went quiet: its runtime reported and then
    /// stopped (the mark above). Every answer that says an agent is online
    /// asks this beside the socket, never the socket alone.
    pub(in crate::hub) fn runtime_stale(&self, name: &str) -> bool {
        self.runtime_health
            .lock_or_recover()
            .get(name)
            .is_some_and(|record| record.roster_stale)
    }

    /// Whether the agent `name` is at `room`'s table now, as its roster
    /// draws it: a seat with an open socket, its runtime not gone quiet.
    pub(in crate::hub) fn agent_at_table(&self, room: &Room, name: &str) -> bool {
        room.members
            .values()
            .any(|(seat, _, sockets)| seat == name && !sockets.is_empty())
            && !self.runtime_stale(name)
    }

    /// Send the roster again in every loca where one of `names` sits as an
    /// agent: the frame every client already takes on each join and leave.
    pub(in crate::hub) fn announce_rosters_of(&self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let cards = self.profile_cards();
        let rooms = self.rooms.lock_or_recover();
        let view = self.roster_view(cards);
        for room in rooms.values().filter(|room| room.seats_agent_of(names)) {
            let members = room.member_list(&view);
            let _ = room.tx.send(ServerFrame::Members { members });
        }
    }
}
