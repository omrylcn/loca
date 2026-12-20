//! Whether a loca is one of an agent's and its approver's own places, or outside them: the one answer the `outside` policy reads.

use super::Approver;
use crate::hub::{Hub, LocaKind};

/// Where an agent's message would be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) enum Audience {
    /// The approver's own places with the agent: their Birebir, or the
    /// approver's own loca. Not only the two of them read there: the
    /// approver's other agents and an agent the person added sit in their
    /// loca, and a Master called into a Birebir reads it.
    Ours,
    /// Anyone else could read it.
    Outside,
}

impl Hub {
    /// Is `room` one of `agent`'s (a principal) places with `approver`? No
    /// approver (no Master yet), or a record that cannot be read, is
    /// `Outside`: the gate holds rather than lets through. A later list of
    /// trusted locas is one more `Ours` here; nothing else changes.
    pub(in crate::hub) fn outbox_audience(
        &self,
        agent: &str,
        room: &str,
        approver: Option<&Approver>,
    ) -> Audience {
        let Some(approver) = approver else {
            return Audience::Outside;
        };
        let ours = match self.loca_kind(room) {
            LocaKind::Birebir => self.dm(room).is_some_and(|dm| {
                (dm.a == agent && dm.b == approver.principal)
                    || (dm.b == agent && dm.a == approver.principal)
            }),
            LocaKind::Own => self
                .store
                .my_loca_record(room)
                .ok()
                .flatten()
                .is_some_and(|own| own.owner == approver.principal),
            LocaKind::Lobby
            | LocaKind::Care
            | LocaKind::Ordinary
            | LocaKind::Group
            | LocaKind::Reserved => false,
        };
        if ours {
            Audience::Ours
        } else {
            Audience::Outside
        }
    }
}
