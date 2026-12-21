//! A loca's kind, ownership lookup, policy and seat source, decided in one layer.
//!
//! Every other module asks [`Hub::loca_kind`] (what is it?) or
//! [`Hub::loca_policy`] (what does it allow?) and never tells the kinds
//! apart itself: no other file reads `LOBBY_ROOM`, `DM_PREFIX`, the
//! configured home loca, the conversation map or the groups table to decide
//! a kind (ARCHITECTURE "SRV-6").
//!
//! One lookup order: Lobby id, Care id, the conversation record, the personal
//! ownership record, reserved conversation namespace, group record, ordinary.
//! Care never overlaps the Lobby, a conversation id or a floor loca: start-up
//! refuses that configuration. Personal locas live only in the reserved namespace.
//!
//! Locks: `loca_kind` takes `dms`, the store, then `groups`, one at a time.
//! It may run under `rooms`, never under `dms`, `groups`, `deleted` or the
//! store connection. `named_kind` takes no lock for paths holding those leaves.
//!
//! A kind has a variant, a policy row, an ownership lookup here, a seat
//! source and an exhaustive door arm. The private door reads every ownership
//! record before dispatching; each private seat rule then admits its parties.
//! SeatSource owns invitation provenance and capacity; the personal party is
//! decided by `sits_in_my_loca` (the coworker seat rule `my_loca_seat` and
//! the person's own adds, told apart by `OwnSeat`), shared by
//! reconciliation and the door.

mod policy;
#[cfg(test)]
mod tests;

pub use policy::{ExtensionSet, Founding, KindPolicy, OwnSeat, Removal, SeatSource};

use super::{ChatMode, Hub, RecoverMutex, Room};
use crate::store::Store;

/// The Lobby room's id: every Building member lands there first.
const LOBBY_ROOM: &str = "lobby";

/// What a loca is. One kind per id, decided by [`Hub::loca_kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocaKind {
    /// The Lobby room: where everyone in the Building lands first and may
    /// talk. Every member reaches it by membership alone; it takes no
    /// invitations, has no seat limit, carries no extensions, and is never
    /// deleted, closed or moved into a group (PRINCIPLES "Lobby").
    Lobby,
    /// The Building's own loca, İye (PRINCIPLES "İye"): the caretaker's table.
    Care,
    /// A loca on the Ground floor, entered by invitation.
    Ordinary,
    /// A group's loca: only its group's members see and enter it (PRINCIPLES "Groups").
    Group,
    /// A private two-person conversation (PRINCIPLES "Birebir").
    Birebir,
    /// A person and the agents whose coworker requests that person accepted.
    Own,
    /// An id in the conversations' id space that names no conversation.
    Reserved,
}

impl Hub {
    /// Every direct message room id starts with this; no ordinary loca may.
    pub const DM_PREFIX: &'static str = "bb-";

    /// The kind of `room`. An id that names no loca yet is `Ordinary` (or
    /// `Reserved` in the conversations' id space): whether a loca exists is
    /// the rooms map's question, under a lock this must not take.
    pub fn loca_kind(&self, room: &str) -> LocaKind {
        self.loca_kind_from(
            room,
            || self.dms.lock_or_recover().contains_key(room),
            // A person's loca is only ever in the conversations' id space;
            // an ordinary loca's kind (a Meeting's, every second) asks no
            // store and cannot fail on the registry (review 4, N9).
            || room.starts_with(Self::DM_PREFIX) && self.own_loca_owner(room).is_some(),
            || self.groups.lock_or_recover().rooms.contains_key(room),
        )
    }

    /// What `room` allows: its kind's row, and the Building's reservation of
    /// Care (`RESERVED_LOCA`, AUTH-12) over it where it names this loca.
    pub fn loca_policy(&self, room: &str) -> KindPolicy {
        let row = *self.loca_kind(room).policy();
        if self.is_reserved_room(room) {
            row.reserved()
        } else {
            row
        }
    }

    /// The kinds an id names by itself, the Lobby and Care, with no lock;
    /// `None` for every other id. For the hot paths that decide the rest
    /// themselves (the door) and for paths that may hold `dms` or `groups`
    /// (`is_deleted`).
    pub(in crate::hub) fn named_kind(&self, room: &str) -> Option<LocaKind> {
        match self.loca_kind_from(room, || false, || false, || false) {
            kind @ (LocaKind::Lobby | LocaKind::Care) => Some(kind),
            LocaKind::Ordinary
            | LocaKind::Group
            | LocaKind::Birebir
            | LocaKind::Own
            | LocaKind::Reserved => None,
        }
    }

    /// The lookup order over the conversation, personal ownership and group records.
    /// are asked only when an earlier step has not decided. The door reads
    /// both itself, before it answers (`private_door`), and passes them.
    pub(in crate::hub) fn loca_kind_from(
        &self,
        room: &str,
        birebir: impl FnOnce() -> bool,
        own: impl FnOnce() -> bool,
        group: impl FnOnce() -> bool,
    ) -> LocaKind {
        if room == LOBBY_ROOM {
            LocaKind::Lobby
        } else if room == self.home_room.as_str() {
            LocaKind::Care
        } else if birebir() {
            LocaKind::Birebir
        } else if own() {
            LocaKind::Own
        } else if room.starts_with(Self::DM_PREFIX) {
            LocaKind::Reserved
        } else if group() {
            LocaKind::Group
        } else {
            LocaKind::Ordinary
        }
    }

    /// The ownership record used to classify Own, read for every id at the
    /// private door. An unreadable registry never falls through to rank access.
    pub(in crate::hub) fn own_loca_owner(&self, room: &str) -> Option<String> {
        self.store
            .my_loca_record(room)
            .expect("own-loca registry unreadable; refusing kind decision")
            .map(|record| record.owner)
    }

    /// Whether `room` is in the conversations' id space, where every
    /// Birebir and every person's own loca is (and no meeting runs): asks
    /// nothing, so a caller can refuse such an id before any registry read.
    pub(in crate::hub) fn in_conversation_space(room: &str) -> bool {
        room.starts_with(Self::DM_PREFIX)
    }

    /// `own_loca_owner` with a store error told apart, for a caller that
    /// must not take it for an answer (the audio channel's `human_door`).
    /// A person's loca is always in the conversations' id space
    /// (`my_loca_room_id`): any other id has none, and asks no store.
    pub(in crate::hub) fn own_loca_read(&self, room: &str) -> rusqlite::Result<Option<String>> {
        if !room.starts_with(Self::DM_PREFIX) {
            return Ok(None);
        }
        Ok(self.store.my_loca_record(room)?.map(|record| record.owner))
    }

    /// A person's id in the reserved conversation namespace, independent of names.
    pub fn my_loca_room_id(owner: &str) -> String {
        crate::store::hashed_id(Self::DM_PREFIX, &format!("my|{owner}"))
    }

    /// Private seating admits an invite only through its own source: the pair's
    /// agent call, or an agent accepted or added by the owner of a personal loca.
    pub(in crate::hub) fn private_seat_invite_allowed(
        &self,
        room: &str,
        member_id: &str,
        private_agent_call: bool,
    ) -> bool {
        match self.loca_policy(room).seats {
            SeatSource::Pair => {
                private_agent_call
                    && self
                        .member_by_id(member_id)
                        .is_some_and(|m| m.kind == "agent")
                    && self.dm(room).is_some_and(|pair| {
                        self.member_principal(member_id)
                            .is_some_and(|p| pair.has(&p))
                    })
            }
            SeatSource::Own => self.my_loca_invite_allowed(room, member_id, private_agent_call),
            SeatSource::Nobody => false,
            SeatSource::Building | SeatSource::Invites | SeatSource::Group => true,
        }
    }

    /// Rooms whose policy keeps reminders out of Care, read before taking rooms.
    pub(in crate::hub) fn locas_kept_from_care(&self) -> std::collections::HashSet<String> {
        let names: Vec<_> = self.rooms.lock_or_recover().keys().cloned().collect();
        names
            .into_iter()
            .filter(|room| !self.loca_policy(room).caretaker_relay)
            .collect()
    }

    /// Does `RESERVED_LOCA` name `room`? Then only the caretaker is invited
    /// there (AUTH-12); `loca_policy` lays that over the kind's row.
    fn is_reserved_room(&self, room: &str) -> bool {
        !self.reserved_room.is_empty() && room == self.reserved_room.as_str()
    }

    /// The pair's room id. It carries no name, so a rename never moves it and
    /// a URL never reveals who talks to whom.
    pub fn dm_room_id(a: &str, b: &str) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        crate::store::hashed_id(Self::DM_PREFIX, &format!("{a}|{b}"))
    }

    /// The Lobby room always exists: everyone in the Building lands there.
    pub(in crate::hub) fn open_lobby(&self) {
        self.rooms
            .lock_or_recover()
            .entry(LOBBY_ROOM.to_string())
            .or_insert_with(|| Room::with(ChatMode::Free, self.default_settings.clone(), 1));
    }

    /// Is `room` a group loca? The tests' shorthand for `loca_kind`.
    #[cfg(test)]
    pub fn is_group_loca(&self, room: &str) -> bool {
        self.loca_kind(room) == LocaKind::Group
    }
}

impl Hub {
    /// Care's id (`LOCA_AGENT_ROOM`) names one kind only. The lookup takes
    /// Care before a conversation or a group, so a home that were also one
    /// would lose its rules (a group loca its floor's door); refuse to start
    /// instead, saying what to change. Run once the conversations and the
    /// groups are loaded. Moving Care onto a floor is refused at run time
    /// (`on_floors`, `founding`).
    pub(in crate::hub) fn require_care_apart(&self) {
        let home = self.home_room.as_str();
        let clash = if home == LOBBY_ROOM {
            Some("it is the Lobby room's id")
        } else if home.starts_with(Self::DM_PREFIX) || self.dms.lock_or_recover().contains_key(home)
        {
            Some("it is in the private conversations' id space (`bb-`)")
        } else if self.groups.lock_or_recover().rooms.contains_key(home) {
            Some(
                "it is a loca on a floor; to keep it as Care, start once with another \
                 LOCA_AGENT_ROOM and have the Master move it to the Ground floor",
            )
        } else {
            None
        };
        if let Some(why) = clash {
            panic!(
                "LOCA_AGENT_ROOM='{home}' cannot be the Building's Care loca: {why}. \
                 Set LOCA_AGENT_ROOM to another id (`iye` when unset) and start again"
            );
        }
    }
}

/// Is `name`, in any letter case, the Lobby's id? Asked by the start-up
/// rename rule (`loca_name::require_rename_rule`), before the hub exists.
pub fn names_the_lobby(name: &str) -> bool {
    name.eq_ignore_ascii_case(LOBBY_ROOM)
}

/// A loca named `lobby` opened before the Lobby room existed (v0.18 and
/// earlier accepted the name) would become the Lobby on upgrade: its
/// history readable by every member, its Operator moderating the whole
/// Building. Refuse to start until it has a new id. Run after `ROOM_RENAME`,
/// so `ROOM_RENAME=lobby:<new>` is the way through.
pub fn require_no_legacy_lobby(store: &Store) {
    let found = store
        .legacy_loca_records(LOBBY_ROOM)
        .expect("persistent room state is unreadable; refusing to start");
    if !found.is_empty() {
        panic!(
            "a loca named 'lobby' from before the Lobby room exists (it has {}); \
             it would become the Building's Lobby and every member could read it. \
             Start once with ROOM_RENAME=lobby:<new-id> to give it a new id",
            found.join(", ")
        );
    }
}
