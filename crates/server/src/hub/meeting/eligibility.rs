//! Who may be in a loca's Meeting, and where one may run.
//!
//! Where: a loca whose kind allows one (`KindPolicy::meeting`: ordinary,
//! Floor and Care locas; never the Lobby, a Birebir or a person's own loca),
//! that is no mentat room, exists, is open, and has the `meeting` extension
//! on. Who joins or starts: a human session of an active human principal,
//! not bound to another loca, that the loca's door lets in, holding a seat
//! there, and neither muted nor banned there (asked here as well as at the
//! door, which lets a rank's session past a ban). Who stays: the same
//! without the seat, as someone in a meeting may look at another loca.
//! Chat modes play no part: a mode orders writing, not speech.
//!
//! Every rule is asked whatever the first one answers, so a refusal for a
//! loca that does not exist takes the same work as one for a loca the person
//! may not enter, and both answer `forbidden`.
use super::super::super::{
    BuildingRole, EnterDecision, Hub, PrincipalIdentity, RecoverMutex, SenderType, SessionIdentity,
};
use super::super::{yes, Read};

/// The extension that switches Meeting on in a loca.
pub(crate) const MEETING_EXTENSION: &str = "meeting";

/// A person a meeting may hold, as their session shows them.
pub(crate) struct Person {
    pub principal: String,
    pub name: String,
    /// When the session ends by itself (unix ms).
    pub expires_at: u64,
    /// Their moderation rank in the loca (3 the Master, 2 a Smaster, 1 its
    /// Operator, 0 anyone else).
    pub rank: u8,
}

/// What a seat's re-check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The seat stays; the person's display name and rank in the loca now.
    Stay { name: String, rank: u8 },
    /// The session is gone but the person still may be here (it ran out on
    /// its own, or another of their sessions passes): the seat waits for the
    /// page to come back with a live session.
    Wait,
    /// The right is gone: out at once.
    Out,
    /// The store could not answer: the seat waits like [`Verdict::Wait`],
    /// and the sweep reports it once per meeting every 10 s (review 2,
    /// nit 9): what could not be read, and the error.
    Unread(String),
}

/// Whether a loca may hold a meeting now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Open,
    /// Everything allows one but the extension, which is off.
    Off,
    Never,
}

impl Hub {
    /// Whether `room` may hold a meeting. Every part is asked.
    pub(crate) fn meeting_place(&self, room: &str) -> Place {
        // Never a meeting in a Birebir or a person's own loca: refused before
        // the kind is asked, whose own-loca read panics on a store error
        // (review 5, nit 2). Every such id takes this same short way.
        if Hub::in_conversation_space(room) {
            return Place::Never;
        }
        let kind = self.loca_policy(room).meeting;
        let mentat = self.is_mentat_room(room);
        let exists = self.rooms.lock_or_recover().contains_key(room);
        let writable = self.is_writable(room);
        let on = self.extension_enabled(room, MEETING_EXTENSION);
        match (kind & !mentat & exists & writable, on) {
            (false, _) => Place::Never,
            (true, false) => Place::Off,
            (true, true) => Place::Open,
        }
    }

    /// The loca's rules for a person in its meeting, the loca seat aside
    /// (a newcomer needs one too, `ask.rs`): not bound to another loca, let
    /// in by the door, neither muted nor banned there. Every predicate is
    /// computed before they are combined. The door is the one for a person
    /// read as a human (`human_door`): what it cannot read is `Unread`,
    /// never a refusal (review 4, M2).
    pub(crate) fn meeting_rights(
        &self,
        room: &str,
        session: &SessionIdentity,
        principal: &PrincipalIdentity,
    ) -> Read<bool> {
        let unbound = session.loca.as_deref().is_none_or(|only| only == room);
        let kept_out = self.kept_out_of_meeting(room, &session.name)
            | self.kept_out_of_meeting(room, &principal.display_name);
        let door = yes!(self.human_door(room, session, principal));
        Read::Yes(unbound & (door == EnterDecision::Allowed) & !kept_out)
    }

    /// A person's moderation rank in this loca, as the roster shows it: 3
    /// the Master, 2 a Smaster, 1 the loca's Operator, 0 anyone else. From
    /// what was read; no read of its own.
    pub(crate) fn meeting_rank(
        &self,
        room: &str,
        session: &SessionIdentity,
        person: &PrincipalIdentity,
    ) -> u8 {
        let authority = Hub::authority_of(session, person);
        match authority.building_role {
            Some(BuildingRole::Master) => 3,
            Some(BuildingRole::Smaster) => 2,
            _ if self.loca_operator_by(
                room,
                &authority,
                || Some(session.clone()),
                &session.name,
            ) =>
            {
                1
            }
            _ => 0,
        }
    }

    /// Muted or banned in this loca under this name.
    pub(in crate::hub) fn kept_out_of_meeting(&self, room: &str, name: &str) -> bool {
        self.rooms
            .lock_or_recover()
            .get(room)
            .is_some_and(|r| r.muted.contains(name) || r.banned.contains(name))
    }

    /// The principal holds a verified seat in the loca right now (a loca
    /// socket that is not watching from the door).
    pub(crate) fn holds_loca_seat(&self, room: &str, principal: &str) -> bool {
        self.rooms.lock_or_recover().get(room).is_some_and(|r| {
            r.seat_principals
                .iter()
                .any(|(identity, p)| p == principal && r.members.contains_key(identity))
        })
    }

    /// The principals holding a verified seat in each of `rooms`, in one read.
    pub(crate) fn loca_seat_holders(&self, rooms: &[String]) -> Vec<(String, Vec<String>)> {
        let locked = self.rooms.lock_or_recover();
        rooms
            .iter()
            .map(|room| {
                let holders = locked
                    .get(room)
                    .map(|r| {
                        r.seat_principals
                            .iter()
                            .filter(|(identity, _)| r.members.contains_key(*identity))
                            .map(|(_, principal)| principal.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                (room.clone(), holders)
            })
            .collect()
    }

    /// The re-check of one seat, made every second, with the session of its
    /// current or last socket. The checks that need no session come first:
    /// the person is still active, and neither banned nor muted in the loca,
    /// whatever their session's state (the ban and mute under the seat's
    /// name first, before any store read), so a ban, kick or mute takes the seat
    /// within the second even while the session has run out (review S1). A
    /// store that cannot answer is never read as a lost right: the seat
    /// waits and the next second asks again (review S2).
    pub(crate) fn judge_meeting_seat(
        &self,
        room: &str,
        principal: &str,
        name: &str,
        token: &str,
        expires_at: u64,
    ) -> Verdict {
        // A ban or a mute is in memory: it takes the seat even while the
        // store cannot answer (review 4, N3).
        if self.kept_out_of_meeting(room, name) {
            return Verdict::Out;
        }
        let person = match self.store.active_principal_read(principal) {
            Ok(Some(person)) if person.kind == SenderType::User => person,
            Ok(_) => return Verdict::Out,
            Err(error) => return Verdict::Unread(format!("a seated person: {error}")),
        };
        if self.kept_out_of_meeting(room, &person.display_name) {
            return Verdict::Out;
        }
        let now = self.now();
        let hash = super::super::super::secret_hash(token);
        let known = self.sessions.lock_or_recover().get(&hash).cloned();
        let live = match known.as_ref().filter(|session| session.expires_at > now) {
            None => Ok(false),
            Some(session) => match session.invite.as_deref() {
                Some(invite) => self.invite_session_live(session, invite),
                None if session.principal_id.is_none() || !self.store.is_persistent() => Ok(true),
                None => self.store.principal_session_active_by_hash(&hash, now),
            },
        };
        match (live, known) {
            (Err(error), _) => Verdict::Unread(format!("whether a seat's session stands: {error}")),
            (Ok(true), Some(session)) => {
                let rights = if session.kind == SenderType::User {
                    self.meeting_rights(room, &session, &person)
                } else {
                    Read::No
                };
                match rights {
                    Read::Yes(true) => Verdict::Stay {
                        rank: self.meeting_rank(room, &session, &person),
                        name: person.display_name,
                    },
                    Read::Yes(false) | Read::No => Verdict::Out,
                    Read::Unread(why) => Verdict::Unread(why),
                }
            }
            (Ok(_), _) => {
                // The session is gone: a seat that still holds its place in
                // the loca waits for its page's next session.
                if !self.holds_place_without_session(room, &person) {
                    return Verdict::Out;
                }
                if now >= expires_at {
                    return Verdict::Wait;
                }
                match self.another_session_may_stay(room, &person, token, now) {
                    Read::Yes(()) => Verdict::Wait,
                    Read::No => Verdict::Out,
                    Read::Unread(why) => Verdict::Unread(why),
                }
            }
        }
    }

    /// What a seat whose session is gone keeps: a rank's standing, or a
    /// live invite to the loca under the person's name (a kick or a release
    /// ends it).
    fn holds_place_without_session(&self, room: &str, person: &PrincipalIdentity) -> bool {
        let ranked = matches!(person.role, BuildingRole::Master | BuildingRole::Smaster);
        let invited = self
            .invites
            .lock_or_recover()
            .values()
            .any(|invite| invite.room == room && invite.name == person.display_name);
        // A Building without invites lets every member in.
        let open_house = !self.require_invite && self.room_token.is_empty();
        ranked || invited || open_house
    }

    /// The seat's session ended early (a logout ends one session, a
    /// credential's seventeenth its oldest): another live session of the
    /// person that passes the loca's rules keeps the seat waiting for the page.
    /// The person is the one already read for the seat: never read again,
    /// so no second read can fail into "no person" (review 2, S6). A read
    /// that fails is `Unread`, never a session gone or a right refused.
    fn another_session_may_stay(
        &self,
        room: &str,
        person: &PrincipalIdentity,
        gone: &str,
        now: u64,
    ) -> Read<()> {
        let gone = super::super::super::secret_hash(gone);
        let others: Vec<(String, SessionIdentity)> = self
            .sessions
            .lock_or_recover()
            .iter()
            .filter(|(hash, session)| {
                **hash != gone
                    && session.principal_id.as_deref() == Some(person.id.as_str())
                    && session.kind == SenderType::User
                    && session.expires_at > now
            })
            .map(|(hash, session)| (hash.clone(), session.clone()))
            .collect();
        let mut unread = None;
        for (hash, session) in &others {
            match self.meeting_rights(room, session, person) {
                Read::Yes(true) => {}
                Read::Yes(false) | Read::No => continue,
                Read::Unread(why) => {
                    unread = Some(why);
                    continue;
                }
            }
            let read = match session.invite.as_deref() {
                Some(invite) => self.invite_session_live(session, invite),
                None if !self.store.is_persistent() => Ok(true),
                None => self.store.principal_session_active_by_hash(hash, now),
            };
            match read {
                Ok(true) => return Read::Yes(()),
                Ok(false) => {}
                Err(error) => unread = Some(format!("whether another session stands: {error}")),
            }
        }
        unread.map_or(Read::No, Read::Unread)
    }
}
