//! Answering coworker entry requests: accept, decline, ask the Master, the 72-hour end, and what a turn of the switch does after it is written.
//!
//! PRINCIPLES "Coworker". A request is claimed before anything it grants is
//! given (`close_entry` changes its row once), so an accept and the expiry
//! never both win. An accept is claimed, and a pass seat recorded, only
//! while the switch is on, read in the same store transaction that turning
//! it off writes in: a seat given after the switch went off is ended at
//! once. An accept that cannot seat everyone waits again, unless another
//! request for the same entry waits already. A request declined or left
//! unanswered for a loca where its agent already holds a seat the door
//! refuses ends that seat too: nobody let it in, so it does not keep a
//! seat it cannot use (D11). A coworker banned from the
//! loca narrows only the coworker: an accept seats the agent without it
//! (A10, D17). See `rules.rs` for who is asked and who may answer.

use serde_json::{json, Value};

use super::super::{authority_from_principal, EnterDecision, Hub, InviteError, RequestAuthority};
use super::rules::{storage, RulesError};
use super::{notice, CoworkerNotice};
use crate::hub::outbox::entered::ChosenAtAccept;
use crate::store::{EntryKind, EntryRequest, EntryState, PassSeat, Place, SettingsWritten};

impl Hub {
    /// End waiting `req` as `state`, telling `notices`, and the humans it
    /// concerns that something changed. `false`: it ended already.
    pub(in crate::hub) fn close_entry(
        &self,
        req: &EntryRequest,
        state: EntryState,
        by: &str,
        notices: &[CoworkerNotice],
    ) -> Result<bool, RulesError> {
        let while_on = state == EntryState::Accepted;
        let Some(told) = self
            .store
            .end_entry_request(req.id, state, by, self.now(), notices, while_on)
            .map_err(storage)?
        else {
            return Ok(false);
        };
        for (to, row) in &told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        if matches!(state, EntryState::Declined | EntryState::Expired) {
            self.end_held_seat(req);
        }
        self.coworker_changed(&self.entry_humans(req));
        Ok(true)
    }

    /// `req` was declined or went unanswered: a seat its agent already holds
    /// in that loca and the door refuses (a call that found it held there,
    /// D11) ends too. One the door lets it use stays.
    fn end_held_seat(&self, req: &EntryRequest) {
        let Some(room) = Self::entry_room(req) else {
            return;
        };
        let held = self.coworker_rules_on()
            && self.principal_holds_invite(room, &req.agent)
            && self.seat_hold(room, &req.agent).is_some();
        if !held {
            return;
        }
        for invite in self.invites_of_principal_in(room, &req.agent) {
            if let Err(error) = self.revoke_invite_by_hash(&invite.secret_hash) {
                tracing::warn!(%error, room, "a held seat stayed after its request ended");
            }
        }
        self.coworker_state_changed();
    }

    /// The same notice to each of `humans` except `except`.
    fn notices_to(humans: &[String], except: &str, title: &str, body: &str) -> Vec<CoworkerNotice> {
        humans
            .iter()
            .filter(|h| h.as_str() != except && h.as_str() != "master")
            .map(|h| notice(h, title.to_string(), body.to_string()))
            .collect()
    }

    /// The request `id` as `viewer` may answer it: the coworker, or the
    /// Master when the agent has no other or once someone asked for it.
    /// For anyone else it does not exist.
    pub(in crate::hub) fn entry_for_answer(
        &self,
        viewer: &RequestAuthority,
        id: &str,
    ) -> Result<(EntryRequest, String), RulesError> {
        if viewer.principal_id.is_none() && !viewer.is_master() {
            return Err(RulesError::Unauthenticated);
        }
        let req = self.waiting_entry(id)?;
        let (me, _) = self.asker_of(viewer);
        if !self.entry_access(&req, &me, viewer.is_master()).answer {
            return Err(RulesError::NoSuchRequest);
        }
        Ok((req, me))
    }

    /// The waiting request `id`, for anyone: the caller decides who sees it.
    fn waiting_entry(&self, id: &str) -> Result<EntryRequest, RulesError> {
        let id: i64 = id.parse().map_err(|_| RulesError::NoSuchRequest)?;
        self.store
            .entry_request(id)
            .map_err(storage)?
            .filter(|r| r.state == EntryState::Pending)
            .ok_or(RulesError::NoSuchRequest)
    }

    /// `POST /coworker/entry-requests/:id/accept|decline`, no Outbox level
    /// chosen with it.
    pub fn answer_entry_request(
        &self,
        viewer: &RequestAuthority,
        id: &str,
        accept: bool,
    ) -> Result<Value, RulesError> {
        self.answer_entry(viewer, id, accept, None)
    }

    /// Accept or decline request `id`. The Outbox level an accept carries
    /// (`chosen`) is written once it is claimed and before anyone is seated,
    /// so the agent never speaks there without it; not written, nobody is
    /// seated and the request waits again, as for a seat not given. A floor
    /// request whose call's seat fails after this accept gave the floor leaves
    /// the agent on the floor: the level then stays with it there.
    pub(in crate::hub) fn answer_entry(
        &self,
        viewer: &RequestAuthority,
        id: &str,
        accept: bool,
        chosen: Option<&ChosenAtAccept>,
    ) -> Result<Value, RulesError> {
        let (req, me) = self.entry_for_answer(viewer, id)?;
        if !self.coworker_rules_on() {
            return Err(RulesError::RulesOff);
        }
        if !self.entry_request_stands(&req) {
            let humans = self.entry_humans(&req);
            let told = Self::notices_to(
                &humans,
                "",
                "An entry request ended",
                "Its agent, its coworker or the place it asked for changed.",
            );
            self.close_entry(&req, EntryState::Gone, &me, &told)?;
            return Err(RulesError::Gone);
        }
        let agent = self
            .store
            .active_principal(&req.agent)
            .map(|p| p.display_name)
            .unwrap_or_default();
        let place = self.entry_target_name(&req);
        let answerer = viewer
            .display_name
            .clone()
            .unwrap_or_else(|| "the Master".into());
        let in_place = req.coworker.as_deref().is_some_and(|c| c != me);
        let (title, body) = if accept {
            (
                format!("@{agent} may enter {place}"),
                format!(
                    "@{answerer} accepted{}.",
                    if in_place {
                        " in the coworker's place"
                    } else {
                        ""
                    }
                ),
            )
        } else {
            (
                format!("@{agent} does not enter {place}"),
                format!(
                    "@{answerer} declined{}.",
                    if in_place {
                        " in the coworker's place"
                    } else {
                        ""
                    }
                ),
            )
        };
        let told = Self::notices_to(&self.entry_humans(&req), &me, &title, &body);
        if !accept {
            if !self.close_entry(&req, EntryState::Declined, &me, &told)? {
                return Err(RulesError::NoSuchRequest);
            }
            return Ok(json!({ "id": req.id.to_string(), "state": "declined" }));
        }
        self.check_entry_room(&req)?;
        // Claim first: of an accept and an expiry racing, one wins here;
        // of an accept and the switch going off, too.
        if !self.close_entry(&req, EntryState::Accepted, &me, &[])? {
            return Err(if self.coworker_rules_on() {
                RulesError::NoSuchRequest
            } else {
                RulesError::RulesOff
            });
        }
        let had_floor = self.entry_on_floor(&req);
        let level = chosen.map(|chosen| self.write_entry_level(&req, chosen));
        let given = level.transpose().and_then(|written| {
            self.give_entry(&req, &me).inspect_err(|_| {
                let gave_floor = !had_floor && self.entry_on_floor(&req);
                if let Some(written) = written.as_ref().filter(|_| !gave_floor) {
                    self.undo_entry_level(written);
                }
            })
        });
        if let Err(error) = given {
            // Off meanwhile: it stays accepted with nobody seated (nothing
            // may wait while the switch is off).
            if self.coworker_rules_on() {
                if let Err(e) = self.store.reopen_entry_request(req.id) {
                    tracing::error!(%e, "an accepted entry request could not wait again");
                }
            }
            self.coworker_changed(&self.entry_humans(&req));
            return Err(error);
        }
        let written = self
            .store
            .tell_from_loca(&told, self.now())
            .map_err(storage)?;
        for (to, row) in &written {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        self.coworker_door_opened();
        Ok(json!({ "id": req.id.to_string(), "state": "accepted" }))
    }

    /// Before claiming an accept: does the loca have the seats it needs?
    fn check_entry_room(&self, req: &EntryRequest) -> Result<(), RulesError> {
        let Some(room) = Self::entry_room(req) else {
            return Ok(());
        };
        let needed = self.entry_seats_needed(req, room).len();
        if self.invite_count(room) + needed > self.room_capacity(room) {
            return Err(RulesError::Full);
        }
        Ok(())
    }

    /// The loca an accepted request seats the agent in: a call's loca (a
    /// floor request made by a call names it too); a floor add seats none.
    fn entry_room(req: &EntryRequest) -> Option<&str> {
        match req.kind {
            EntryKind::Floor => req.loca.as_deref(),
            EntryKind::Loca | EntryKind::MasterCoworkerCall => Some(&req.target),
        }
    }

    /// The principals an accepted request still has to seat in `room`: the
    /// agent, and for a Ground loca its coworker (by the pass); on a floor
    /// the coworker enters by the floor.
    fn entry_seats_needed(&self, req: &EntryRequest, room: &str) -> Vec<String> {
        let mut needed = Vec::new();
        if !self.principal_holds_invite(room, &req.agent) {
            needed.push(req.agent.clone());
        }
        needed.extend(self.entry_pass_human(req, room).map(str::to_string));
        needed
    }

    /// The coworker an accepted request seats beside its agent by the pass:
    /// a Ground loca request, never into a mentat room (seating a person
    /// there is its founder's or the Master's decision), and only a
    /// coworker not in that loca yet and not banned from it (its ban
    /// narrows the coworker, never its agent: A10, D17).
    fn entry_pass_human<'a>(&self, req: &'a EntryRequest, room: &str) -> Option<&'a str> {
        let human = req.coworker.as_deref()?;
        (req.kind == EntryKind::Loca
            && self.pass_loca(room)
            && self.person_door(room, human) == EnterDecision::Denied)
            .then_some(human)
    }

    /// Put an accepted request's people where it asked: both on the floor
    /// (in one write, or neither), or both seated (the coworker by the
    /// coworker pass).
    pub(in crate::hub) fn give_entry(
        &self,
        req: &EntryRequest,
        by: &str,
    ) -> Result<(), RulesError> {
        self.seat_entry(req, by)?;
        // Whoever answered lets the agent in: the door admits it from now.
        // (A floor its human coworker is on needs no grant: the floor is.)
        let granter = self.granter(by);
        if req.kind == EntryKind::Floor && req.coworker.is_none() {
            self.grant_coworker_access(&req.agent, Place::Floor(&req.target), &granter);
        }
        if let Some(room) = Self::entry_room(req) {
            self.grant_coworker_access(&req.agent, Place::Loca(room), &granter);
        }
        Ok(())
    }

    /// Does a floor request's floor hold its people? They come onto it in one
    /// write, before the seat of the call that made the request; from then on
    /// the agent speaks in the floor's locas, whatever becomes of that seat.
    fn entry_on_floor(&self, req: &EntryRequest) -> bool {
        req.kind == EntryKind::Floor
            && std::iter::once(req.agent.as_str())
                .chain(req.coworker.as_deref())
                .all(|principal| self.on_floor(&req.target, principal))
    }

    fn seat_entry(&self, req: &EntryRequest, by: &str) -> Result<(), RulesError> {
        if req.kind == EntryKind::Floor {
            // Whoever accepted put them there: the Master's accepted add is
            // the Master's (review 4, L1), not its asker's.
            let mut people: Vec<(&str, &str)> = Vec::new();
            people.extend(req.coworker.as_deref().map(|human| (human, by)));
            people.push((&req.agent, by));
            self.put_on_floor(&req.target, &people)
                .map_err(|error| match error {
                    crate::hub::GroupError::Storage => RulesError::Storage,
                    _ => RulesError::Gone,
                })?;
        }
        let Some(room) = Self::entry_room(req) else {
            return Ok(());
        };
        let pass_seat = match self.entry_pass_human(req, room) {
            Some(human) => Some(self.give_pass_seat(room, &req.agent, human)?),
            None => None,
        };
        if self.principal_holds_invite(room, &req.agent) {
            return Ok(());
        }
        let member = self
            .member_id_of_principal(&req.agent)
            .ok_or(RulesError::Gone)?;
        match self.invite_member_to_room(&member, room, &req.issuer) {
            Ok(_) | Err(InviteError::AlreadyInvited) => Ok(()),
            Err(error) => {
                if let Some(hash) = pass_seat {
                    let _ = self.revoke_invite_by_hash(&hash);
                }
                Err(match error {
                    InviteError::Full => RulesError::Full,
                    InviteError::Storage => RulesError::Storage,
                    _ => RulesError::Gone,
                })
            }
        }
    }

    /// The issuer a pass seat of `human` carries: the human's own. A
    /// re-issue keeps it, so the switch going off finds the seat by it.
    fn pass_issuer(&self, human: &str) -> Option<String> {
        authority_from_principal(self.store.active_principal(human)).map(|a| a.invitation_issuer())
    }

    /// A seat by the coworker pass for `human` in `room`, beside `agent`:
    /// an invite issued in the human's own name, recorded as the pass's (by
    /// loca and human) so the switch going off ends exactly it. Its invite's
    /// hash. Recorded only while the switch is on: a seat minted as the
    /// switch went off ends at once.
    pub(in crate::hub) fn give_pass_seat(
        &self,
        room: &str,
        agent: &str,
        human: &str,
    ) -> Result<String, RulesError> {
        let member = self
            .member_id_of_principal(human)
            .ok_or(RulesError::NotSeated)?;
        let person = self.store.active_principal(human).ok_or(RulesError::Gone)?;
        // A coworker banned from that loca takes no seat there; it is told
        // what a loca its agent is not in tells.
        if self.is_banned(room, &person.display_name) {
            return Err(RulesError::NotSeated);
        }
        let issuer = self.pass_issuer(human).ok_or(RulesError::Gone)?;
        let (invite, _) = match self.invite_member_to_room(&member, room, &issuer) {
            Ok(minted) => minted,
            Err(InviteError::Full) => return Err(RulesError::Full),
            Err(InviteError::NotInGroup) => return Err(RulesError::NotOnFloor),
            Err(InviteError::Storage) => return Err(RulesError::Storage),
            Err(_) => return Err(RulesError::Gone),
        };
        let recorded = self
            .store
            .record_pass_seat(room, agent, human, &issuer, self.now());
        if !matches!(recorded, Ok(true)) {
            if let Err(error) = self.revoke_invite_by_hash(&invite.secret_hash) {
                tracing::error!(%error, room, "a pass seat given as the switch went off could not end");
            }
            return Err(match recorded {
                Err(error) => storage(error),
                _ => RulesError::RulesOff,
            });
        }
        Ok(invite.secret_hash)
    }

    /// End a seat the pass gave, as the switch goes off: the live invite of
    /// the coworker in that loca that still carries the issuer the pass gave
    /// it (a re-issue keeps it; a call by someone else does not), whatever
    /// the coworker's role became since. Whether a seat ended.
    pub(in crate::hub) fn end_pass_seat(&self, seat: &PassSeat) -> bool {
        let mut ended = false;
        for invite in self.invites_of_principal_in(&seat.room, &seat.coworker) {
            if invite.issued_by != seat.issuer {
                continue;
            }
            match self.revoke_invite_by_hash(&invite.secret_hash) {
                Ok(revoked) => ended |= revoked,
                Err(error) => {
                    tracing::warn!(%error, room = seat.room, "could not end a coworker pass seat")
                }
            }
        }
        ended
    }

    /// `POST /coworker/entry-requests/:id/ask-master`: its asker or the
    /// agent's coworker asks the Master to answer in the coworker's place.
    pub fn ask_master_for_entry(
        &self,
        viewer: &RequestAuthority,
        id: &str,
    ) -> Result<Value, RulesError> {
        let me = viewer
            .principal_id
            .clone()
            .ok_or(RulesError::Unauthenticated)?;
        let req = self.waiting_entry(id)?;
        let id = req.id;
        let access = self.entry_access(&req, &me, viewer.is_master());
        if !access.side {
            return Err(RulesError::NoSuchRequest);
        }
        if !access.ask_master {
            // Asked already: the same answer again. Otherwise the refusal.
            return match (req.master_asked_by.is_some(), self.ask_master_refusal(&req)) {
                (true, _) => Ok(json!({ "id": id.to_string(), "master_asked": true })),
                (false, refusal) => Err(refusal.unwrap_or(RulesError::NoSuchRequest)),
            };
        }
        let agent = self
            .store
            .active_principal(&req.agent)
            .map(|p| p.display_name)
            .unwrap_or_default();
        let name = viewer.display_name.clone().unwrap_or_default();
        let place = self.entry_target_name(&req);
        let notices: Vec<CoworkerNotice> = self
            .master_principal_id()
            .iter()
            .filter(|m| **m != me)
            .map(|m| {
                notice(
                    m,
                    format!("@{name} asks you to answer for @{agent}'s coworker"),
                    format!(
                        "@{agent} waits to enter {place}. You may accept or decline in its \
                         coworker's place; the coworker is told."
                    ),
                )
            })
            .collect();
        let told = self
            .store
            .ask_master_for_entry(id, &me, self.now(), &notices)
            .map_err(storage)?
            .ok_or(RulesError::NoSuchRequest)?;
        for (to, row) in &told {
            self.announce_notification(std::slice::from_ref(to), row);
        }
        let mut humans = self.entry_humans(&req);
        humans.extend(self.master_principal_id());
        self.coworker_changed(&humans);
        Ok(json!({ "id": id.to_string(), "master_asked": true }))
    }

    /// The background sweep: a waiting request past its 72 hours ends
    /// (both sides told), and one whose agent, coworker or target went away
    /// ends as gone.
    pub fn expire_coworker_entry_requests(&self) {
        if !self.store.is_persistent() {
            return;
        }
        // An accept waiting for the Master ends the same way (D14).
        self.settle_coworker_approvals();
        let waiting = match self.store.waiting_entry_requests() {
            Ok(waiting) => waiting,
            Err(error) => {
                tracing::warn!(%error, "could not read waiting entry requests");
                return;
            }
        };
        let now = self.now();
        for req in waiting {
            let (state, title, body) = if now >= req.expires_at {
                (
                    EntryState::Expired,
                    "An entry request went unanswered",
                    "72 hours passed: neither the agent nor its coworker enters.",
                )
            } else if !self.entry_request_stands(&req) {
                (
                    EntryState::Gone,
                    "An entry request ended",
                    "Its agent, its coworker or the place it asked for changed.",
                )
            } else {
                continue;
            };
            self.end_entry(&req, state, title, body);
        }
    }

    /// End `req` by itself (no answer): both sides told why.
    fn end_entry(&self, req: &EntryRequest, state: EntryState, title: &str, body: &str) {
        let agent = self
            .store
            .active_principal(&req.agent)
            .map(|p| p.display_name)
            .unwrap_or_default();
        let title = format!("{title}: @{agent}, {}", self.entry_target_name(req));
        let told = Self::notices_to(&self.entry_humans(req), "", &title, body);
        if let Err(error) = self.close_entry(req, state, "loca", &told) {
            tracing::warn!(?error, id = req.id, "could not end an entry request");
        }
    }

    /// A closed loca's records are about to be deleted: every request
    /// waiting to seat an agent there ends first, as gone, both sides told.
    /// Told before the delete commits, so the words hold either way: a
    /// closed loca seats nobody, deleted or not.
    pub(in crate::hub) fn end_coworker_entries_for(&self, room: &str) {
        for req in self.store.waiting_entry_requests().unwrap_or_default() {
            if Self::entry_room(&req) == Some(room) {
                self.end_entry(
                    &req,
                    EntryState::Gone,
                    "An entry request ended",
                    "The loca it asked for is closed, and the Master is deleting it.",
                );
            }
        }
    }

    /// What a turn of the switch means once it is written (`Hub::
    /// apply_building_settings`, one store transaction): off ended every
    /// waiting request (both sides are told here) and took the pass seats
    /// (ended here); on removes nobody (an agent without its coworker on a
    /// floor is held there, `holds.rs`). Everyone who is some
    /// agent's coworker, and the Master, is told.
    pub(in crate::hub) fn coworker_rules_turned(&self, on: bool, written: &SettingsWritten) {
        let mut humans = self.store.coworker_humans().unwrap_or_default();
        let mut notices: Vec<CoworkerNotice> = Vec::new();
        for req in &written.dropped {
            let concerned = self.entry_humans(req);
            let title = format!("An entry request ended: {}", self.entry_target_name(req));
            notices.extend(Self::notices_to(
                &concerned,
                "",
                &title,
                "The Master turned the coworker rules off.",
            ));
            humans.extend(concerned);
        }
        for seat in &written.pass_seats {
            self.end_pass_seat(seat);
        }
        // On: an agent on a floor without its coworker stays a member and is
        // held there; `coworker_state_changed` below tells who is concerned.
        humans.extend(self.master_principal_id());
        humans.sort();
        humans.dedup();
        humans.retain(|h| h != "master");
        let (title, body) = if on {
            (
                "Coworker rules are on",
                "The agents you work with now enter a floor or a loca only where you are; a call that \
                 would seat one elsewhere asks you first.",
            )
        } else {
            (
                "Coworker rules are off",
                "Agents are called and seated as before; waiting entry requests and the \
                 seats the coworker pass gave have ended.",
            )
        };
        notices.extend(humans.iter().map(|h| notice(h, title.into(), body.into())));
        match self.store.tell_from_loca(&notices, self.now()) {
            Ok(told) => {
                for (to, row) in &told {
                    self.announce_notification(std::slice::from_ref(to), row);
                }
            }
            Err(error) => tracing::warn!(%error, "could not tell about the coworker rules"),
        }
        self.coworker_changed(&humans);
        // Off: an accept that waited for the Master is recorded now (D14).
        if !on {
            self.settle_coworker_approvals();
        }
        self.coworker_state_changed();
    }
}
