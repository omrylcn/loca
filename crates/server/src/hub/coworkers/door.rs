//! The coworker rules at the door: one function decides every access of a ruled agent, from current state, each time.
//!
//! PRINCIPLES "Coworker". The gates (`rules.rs`) ask before access is given;
//! this is what holds afterwards. `Hub::enter_decision` asks it for every
//! read (REST and the WebSocket handshake), the write fence in
//! `routes::ban_fence` for every REST write, `post_ranked`, `typing` and a
//! birebir's Master call (`update_dm`) for the other writes. A live socket
//! asks it for every frame it sends through its `DoorMemo`: the answer is
//! kept while the coworker epoch stands, and every event that can narrow
//! the door moves the epoch (`coworker_state_changed`, which the sweep
//! calls too), so a frame costs one compare. A suspended or resumed
//! coworker, a new one, a coworker who left, a floor or loca change, a
//! take-out, all change the answer at once; `recheck_coworker_doors` ends
//! the sockets the door now refuses. What cannot be read shuts the door.
//!
//! Open, while the switch is on, for a ruled agent:
//! - a birebir with its coworker or the Master, and any birebir of an
//!   unassigned agent (`birebir_open`); any other birebir to read;
//! - a floor loca when its current coworker is on that floor, or, for an
//!   agent whose coworker is the Master, when the Master let it onto that
//!   floor or into that loca;
//! - a Ground loca (a mentat room too) the current coworker or the Master
//!   let it into, or a rank's call let it into while it has no coworker;
//! - a seat it held when the switch turned on, and a floor it was on then
//!   by the Master's hand (prior, never passable).
//!
//! A refusal carries its reason (`Hold`, `holds.rs`). An agent on a floor
//! without its coworker is held there by these same rules: it keeps its
//! membership, and the door opens by itself once it has its coworker there
//! or the Master lets it stay.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::store::{AccessRecord, CoworkerNotice, PassSeat, Place, MASTER_GRANT, UNASSIGNED_GRANT};
use crate::sync::RecoverMutex;

use super::super::{Hub, SessionIdentity};
use super::holds::{Hold, HoldReason};

/// What a door is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// The door's answer for a ruled agent: open, or held, and why (`holds.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoworkerDoor {
    Open,
    Refused(Hold),
}

/// What a refused agent is told: nothing the ordinary door would not say.
pub const DOOR_REFUSED: &str = "while the coworker rules are on, this agent enters only where its \
                                coworker is, or where its coworker or the Master let it in";

/// A socket's kept door answer: the epoch it was read at, for which
/// principal, and whether the door was open. One per socket (one loca); an
/// answer kept for another principal is never read as this one's.
#[derive(Debug, Default)]
pub struct DoorMemo(Mutex<Option<(u64, String, bool)>>);

impl Hub {
    /// The one door of the coworker rules (module docs). A switch or a
    /// principal that cannot be read counts as on and as ruled.
    pub fn coworker_door(&self, room: &str, agent: &str, access: Access) -> CoworkerDoor {
        if !self.coworker_rules_held() || !self.ruled_or_unread(agent) {
            return CoworkerDoor::Open;
        }
        if let Some(dm) = self.dm(room) {
            let Some(other) = dm.other(agent) else {
                return CoworkerDoor::Open;
            };
            return if access == Access::Read || self.birebir_open(agent, other) {
                CoworkerDoor::Open
            } else {
                CoworkerDoor::Refused(Hold::of(HoldReason::BirebirNotCoworker))
            };
        }
        if !self.coworker_loca(room) {
            return CoworkerDoor::Open;
        }
        // What cannot be read keeps the door shut.
        let Ok(coworker) = self.coworker_of_agent(agent) else {
            return CoworkerDoor::Refused(Hold::of(HoldReason::Unreadable));
        };
        let has = |place: Place<'_>, by: &[&str]| {
            self.store
                .coworker_access(agent, place, by, false)
                .unwrap_or(false)
                || self
                    .store
                    .coworker_access(agent, place, &[], true)
                    .unwrap_or(false)
        };
        let held = match (self.group_of(room), coworker.as_deref()) {
            // The floor's answer (`floor_hold`); an agent whose coworker is
            // the Master may still enter one loca the Master let it into.
            (Some(floor), human) => self
                .floor_hold(&floor, agent, human, true)
                .filter(|reason| {
                    *reason != HoldReason::NotPlacedByMaster
                        || !has(Place::Loca(room), &[MASTER_GRANT])
                }),
            (None, Some(human)) => {
                (!has(Place::Loca(room), &[human, MASTER_GRANT])).then_some(HoldReason::NotLetIn)
            }
            // An agent with no coworker now also enters where a rank's call
            // let it in by the unassigned rule (D3), only while it has none.
            (None, None) => (!(has(Place::Loca(room), &[MASTER_GRANT])
                || (self.unassigned_agent(agent) && has(Place::Loca(room), &[UNASSIGNED_GRANT]))))
            .then_some(HoldReason::NotLetIn),
        };
        match held {
            None => CoworkerDoor::Open,
            Some(reason) => CoworkerDoor::Refused(Hold::of(reason)),
        }
    }

    /// The door to read, as a live socket asks it at every frame: its kept
    /// answer while the epoch stands, else the door again.
    pub fn coworker_door_memo(&self, room: &str, agent: &str, memo: &DoorMemo) -> bool {
        let epoch = self.store.coworker_epoch();
        if let Some((at, who, open)) = &*memo.0.lock_or_recover() {
            if *at == epoch && who == agent {
                return *open;
            }
        }
        // The epoch is read before the door: an event during this read
        // moves it past what is kept, and the next frame reads again.
        let open = self.coworker_door(room, agent, Access::Read) == CoworkerDoor::Open;
        *memo.0.lock_or_recover() = Some((epoch, agent.to_string(), open));
        open
    }

    /// The principal a request or a socket acts as, from its credential
    /// alone, never from a body: its session's principal (or the member a
    /// loca-scoped session proves), the admin key's, or the invite's member.
    pub fn caller_principal(
        &self,
        room: &str,
        admin: Option<&str>,
        invite: Option<&str>,
        session: Option<&SessionIdentity>,
    ) -> Option<String> {
        if let Some(session) = session {
            if let Some(principal) = session.principal_id.clone() {
                return Some(principal);
            }
            if let Some(member) = session.member.as_deref() {
                return self.member_principal(member);
            }
        }
        self.resolve_authority(admin, None)
            .principal_id
            .or_else(|| self.principal_id_for_invite(room, invite))
    }

    /// `coworker` let `agent` into `place` (a call it was there for, an
    /// entry it accepted, the Master's own act): the door admits it from now.
    pub(in crate::hub) fn grant_coworker_access(&self, agent: &str, place: Place<'_>, by: &str) {
        if let Err(error) = self
            .store
            .record_coworker_grant(agent, place, by, self.now())
        {
            tracing::error!(%error, agent, "a coworker grant was not recorded");
        }
    }

    /// What agents hold as the switch turns on, to keep as prior: their live
    /// seats and their floors. Taken under the invite lock with the write.
    pub(in crate::hub) fn coworker_prior_snapshot(
        &self,
    ) -> Vec<(String, Option<String>, Option<String>)> {
        let seats: Vec<(String, String)> = self
            .invites
            .lock_or_recover()
            .values()
            .map(|invite| (invite.member_id.clone(), invite.room.clone()))
            .collect();
        let mut prior: Vec<(String, Option<String>, Option<String>)> = seats
            .into_iter()
            .filter_map(|(member, room)| {
                let principal = self.member_principal(&member)?;
                self.ruled_agent(&principal)?;
                // A seat in a floor loca is prior only for an agent whose
                // coworker is the Master and that sits on that floor by the
                // Master's hand. One beside its human sits there by the
                // human (review 4, M1, as for floors): kept as prior, it
                // would open that loca once its coworker became the Master
                // (a human who left, D6), though it is held on the floor.
                if let Some(floor) = self.group_of(&room) {
                    if !matches!(self.coworker_of_agent(&principal), Ok(None))
                        || self.floor_not_the_masters(&floor, &principal)
                    {
                        return None;
                    }
                }
                Some((principal, Some(room), None))
            })
            .collect();
        let floors: Vec<(String, Vec<String>)> = self
            .groups
            .lock_or_recover()
            .members
            .iter()
            .map(|(floor, people)| (floor.clone(), people.iter().cloned().collect()))
            .collect();
        // A floor is prior only for an agent whose coworker is the Master
        // and whom the Master put there; one someone else put there is
        // held there (`holds.rs`). An agent beside its human is on a floor
        // by that human, and only while it is there (review 4, M1).
        for (floor, people) in floors {
            for principal in people {
                if self.ruled_agent(&principal).is_some()
                    && matches!(self.coworker_of_agent(&principal), Ok(None))
                    && !self.floor_not_the_masters(&floor, &principal)
                {
                    prior.push((principal, None, Some(floor.clone())));
                }
            }
        }
        prior
    }

    /// End every live socket of a ruled agent the door now refuses: called
    /// at each event that can change its answer, and by the sweep.
    pub(in crate::hub) fn recheck_coworker_doors(&self) {
        if !self.coworker_rules_on() {
            return;
        }
        let live: Vec<(String, String, String)> = {
            let rooms = self.rooms.lock_or_recover();
            rooms
                .iter()
                .flat_map(|(room, r)| {
                    r.seat_principals.iter().filter_map(|(seat, principal)| {
                        let (label, _, sockets) = r.members.get(seat)?;
                        (!sockets.is_empty())
                            .then(|| (room.clone(), label.clone(), principal.clone()))
                    })
                })
                .collect()
        };
        let mut ended: HashSet<(String, String)> = HashSet::new();
        for (room, name, principal) in live {
            if self.coworker_door(&room, &principal, Access::Read) != CoworkerDoor::Open
                && ended.insert((room.clone(), name.clone()))
            {
                self.close_connections(&room, &name);
            }
        }
    }

    /// Keep the records true to what is held now: a pass seat ends when its
    /// agent no longer sits there or its coworker changed (and only then is
    /// its record dropped), and its human is told why (D15); a grant or
    /// prior record goes when its seat or floor has ended. Called at the
    /// same events, and by the sweep.
    pub(in crate::hub) fn reconcile_coworker_records(&self) {
        let mut told = Vec::new();
        for seat in self.store.pass_seats().unwrap_or_default() {
            let current = self.coworker_of_agent(&seat.agent).ok().flatten();
            let agent_there = self.principal_holds_invite(&seat.room, &seat.agent);
            let still_its = current.as_deref() == Some(seat.coworker.as_str());
            if agent_there && still_its {
                continue;
            }
            let ended = self.end_pass_seat(&seat);
            if let Err(error) =
                self.store
                    .forget_pass_seat(&seat.room, &seat.coworker, Some(&seat.issuer))
            {
                tracing::warn!(%error, "a pass seat's record stayed");
            }
            if ended {
                told.push(self.pass_seat_ended(&seat, still_its));
            }
        }
        self.tell_now(&told);
        for record in self.store.coworker_access_records().unwrap_or_default() {
            if !self.access_record_holds(&record) {
                if let Err(error) = self.store.forget_coworker_access(&record) {
                    tracing::warn!(%error, "a coworker access record stayed");
                }
            }
        }
    }

    /// What the human of a pass seat that just ended is told: where, and
    /// why (its agent no longer sits there, or it is no longer its coworker).
    fn pass_seat_ended(&self, seat: &PassSeat, still_its: bool) -> CoworkerNotice {
        let agent = self
            .store
            .active_principal(&seat.agent)
            .map(|p| p.display_name)
            .unwrap_or_default();
        let loca = self.loca_label(&seat.room);
        let why = if still_its {
            format!("@{agent} no longer sits there, and the seat was yours only beside it.")
        } else {
            format!("You are no longer @{agent}'s coworker, and the seat was yours only as its coworker.")
        };
        super::notice(
            &seat.coworker,
            format!("Your seat in the loca {loca} ended"),
            format!("The coworker pass gave you that seat beside @{agent}. {why}"),
        )
    }

    fn access_record_holds(&self, record: &AccessRecord) -> bool {
        match (record.room.as_deref(), record.floor.as_deref()) {
            (Some(room), _) => self.principal_holds_invite(room, &record.agent),
            (None, Some(floor)) => self.on_floor(floor, &record.agent),
            (None, None) => false,
        }
    }

    /// Something that can change the door's answer happened: the records
    /// follow, the epoch moves (every kept socket answer is read again),
    /// the sockets the door now refuses end, and a hold on a floor that
    /// started or ended is told once (`tell_coworker_holds`).
    pub(in crate::hub) fn coworker_state_changed(&self) {
        self.reconcile_coworker_records();
        self.reconcile_my_locas();
        self.store.move_coworker_epoch();
        self.recheck_coworker_doors();
        self.tell_coworker_holds();
    }
}
