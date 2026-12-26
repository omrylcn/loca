//! Who a person in a Meeting may call into it: the one rule the list, the ring, the accept and the sweep ask (MEET-11).
//!
//! A person seated in the loca, or on its Floor without a seat; on the
//! Ground floor, which has no membership, anyone in the Building. Never an
//! agent, never someone the loca's door keeps out (banned or muted there,
//! suspended, Care for anyone but a rank). [`Hub::meeting_callee`] reads the
//! store and runs without the `audio` lock (MEET-5); under it
//! [`Hub::still_callable`] asks again what memory knows. The seat itself is
//! the invite's own rule (`invite_door_for`, `invite_seat`), never a copy of it.
//!
//! Everyone the rule lets in is named to every caller: a person it keeps out
//! is refused as someone who does not exist.
use protocol::SenderType;

use super::super::super::{
    BuildingRole, EnterDecision, Hub, InviteError, MemberRecord, PrincipalIdentity, RecoverMutex,
    SessionIdentity,
};
use super::super::{yes, Read};
use super::types::Refusal;

/// Someone who may be called, as the loca's rules read them.
pub(crate) struct Callee {
    pub(crate) principal: String,
    pub(crate) name: String,
    pub(crate) seat: CalleeSeat,
}

/// The seat they join from.
pub(crate) enum CalleeSeat {
    /// Seated in the loca: an invite, or their open page.
    Held,
    /// The Master or a Smaster the door lets in: they sit down by rank.
    ByRank,
    /// None yet: accepting gives this member one.
    Given(Box<MemberRecord>),
}

impl CalleeSeat {
    pub(crate) fn held(&self) -> bool {
        matches!(self, CalleeSeat::Held)
    }
}

/// The caller: a seat given at their call is issued in their name.
pub(crate) struct Caller {
    pub(crate) session: SessionIdentity,
    pub(crate) person: PrincipalIdentity,
}

impl Hub {
    /// May `person` be called into a meeting of `room`? `Read::No`: not at
    /// all, with no reason given; `Err(NoSeat)`: only the loca's seats are
    /// all taken.
    pub(crate) fn meeting_callee(
        &self,
        room: &str,
        person: &PrincipalIdentity,
    ) -> Read<Result<Callee, Refusal>> {
        if person.kind != SenderType::User || person.role == BuildingRole::MasterAgent {
            return Read::No;
        }
        if self.kept_out_of_meeting(room, &person.display_name) {
            return Read::No;
        }
        let session = Hub::signed_in(person.clone());
        let door = yes!(self.human_door(room, &session, person));
        if door == EnterDecision::Banned {
            return Read::No;
        }
        let callee = |seat| {
            Read::Yes(Ok(Callee {
                principal: person.id.clone(),
                name: person.display_name.clone(),
                seat,
            }))
        };
        let member = match self.member_id_of_principal(&person.id) {
            None => None,
            Some(id) => match self.store.member_suspended(&id) {
                Ok(false) => self.members.lock_or_recover().get(&id).cloned(),
                Ok(true) => return Read::No,
                Err(error) => return Read::Unread(format!("a person called: {error}")),
            },
        };
        let admitted = door == EnterDecision::Allowed;
        if self.has_loca_seat(room, &person.id) {
            return if admitted {
                callee(CalleeSeat::Held)
            } else {
                Read::No
            };
        }
        // Outside the loca's Floor, a rank included: the Master enters any
        // Floor's loca, and is called into one only from their seat there.
        if self.group_gate(room, &[&person.id]) == Some(false) {
            return Read::No;
        }
        if matches!(person.role, BuildingRole::Master | BuildingRole::Smaster) {
            return if admitted {
                callee(CalleeSeat::ByRank)
            } else {
                Read::No
            };
        }
        let Some(member) = member else {
            return Read::No;
        };
        let known = || Some(member.clone());
        if self
            .invite_door_for(&member.id, room, false, known)
            .is_err()
        {
            return Read::No;
        }
        match self.invite_seat(&member, room) {
            Ok(()) => callee(CalleeSeat::Given(Box::new(member))),
            Err(InviteError::Full) => Read::Yes(Err(Refusal::NoSeat)),
            Err(_) => Read::No,
        }
    }

    /// A seat in the loca: an invite, or an open page at its table.
    pub(crate) fn has_loca_seat(&self, room: &str, principal: &str) -> bool {
        self.principal_holds_invite(room, principal) || self.holds_loca_seat(room, principal)
    }

    /// Under the `audio` lock, from memory: what [`Hub::meeting_callee`]
    /// said of someone still stands. A seat still to give is asked where it
    /// is given, under the invite lock.
    pub(crate) fn still_callable(&self, room: &str, callee: &Callee) -> bool {
        if self.kept_out_of_meeting(room, &callee.name) {
            return false;
        }
        match callee.seat {
            CalleeSeat::Held => self.has_loca_seat(room, &callee.principal),
            CalleeSeat::ByRank | CalleeSeat::Given(_) => {
                self.group_gate(room, &[&callee.principal]) != Some(false)
            }
        }
    }
}
