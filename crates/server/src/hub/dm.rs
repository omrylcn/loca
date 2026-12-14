//! Direct message: a private loca for exactly two people (PRINCIPLES "Birebir").
//!
//! A direct message is an ordinary loca underneath — history, attachments, reactions
//! and live delivery travel the same path — but its door belongs to the pair:
//! `enter_decision` admits only the two principals (or the invite minted for an
//! agent side), never a rank. The Master learns only that it exists, and reads
//! it only after one side calls the Master in.

use protocol::{Message, SenderType, ServerFrame};
use std::sync::atomic::Ordering;

use super::{Hub, Room, SessionIdentity};
use crate::store::Dm;
use crate::sync::RecoverMutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmError {
    /// Only a human opens a direct message; an agent answers in one.
    NotHuman,
    /// The caller has no stable identity to bind the direct message to.
    NoIdentity,
    /// No active person carries that name.
    PeerNotFound,
    /// One cannot open a direct message with oneself.
    SelfPair,
    /// A member may open one only with someone at a shared table.
    NoSharedTable,
    /// While the coworker rules are on, only an agent's coworker and the
    /// Master open one with it.
    CoworkerOnly,
    /// While the coworker rules are on, an agent the rules hold in this
    /// birebir writes nothing here, a call of the Master included.
    Held,
    /// The Master sealed this pair's direct message; it does not come back.
    Sealed,
    /// The caller is not one of the two.
    NotParty,
    /// Only the side that called the Master in may send the Master out.
    NotCaller,
    /// The Master is not in this direct message.
    MasterNotIn,
    /// The Master is one of the two: there is nobody to call in.
    MasterIsASide,
    Storage,
}

impl DmError {
    /// What a person reads: a direct message is a "private conversation" on screen
    /// (the code keeps the word).
    pub fn message(self) -> &'static str {
        match self {
            Self::NotHuman => "only a person opens a private conversation",
            Self::NoIdentity => "sign in with your own identity to write privately",
            Self::PeerNotFound => "nobody by that name is in the building",
            Self::SelfPair => "a private conversation needs two people",
            Self::NoSharedTable => "you can write privately only to someone you sit with in a loca",
            Self::CoworkerOnly => {
                "while the coworker rules are on, only an agent's coworker and the Master open a \
                 private conversation with it"
            }
            Self::Held => super::coworkers::rules::BIREBIR_HELD,
            Self::Sealed => "this conversation was sealed and cannot be reopened",
            Self::NotParty => "not found",
            Self::NotCaller => "only the one who called the Master in can send the Master out",
            Self::MasterNotIn => "the Master is not in this conversation",
            Self::MasterIsASide => "the Master is already one of the two here",
            Self::Storage => "could not save — try again",
        }
    }
}

/// What the Master may know about a direct message: that it exists, between whom,
/// and when it was last active. Never its words.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DmOverview {
    pub room: String,
    pub between: [String; 2],
    pub opened_at: u64,
    pub last_at: u64,
    pub archived: bool,
    pub master_in: bool,
    pub history_open: bool,
}

/// Someone the caller may write to privately, with the card they show
/// beside their `@name` (display only).
#[derive(Debug, Clone, serde::Serialize)]
pub struct DmCandidate {
    pub name: String,
    pub kind: SenderType,
    pub role: &'static str,
    pub principal_id: String,
    #[serde(flatten)]
    pub card: crate::store::ProfileCard,
}

/// What a party sees about its own direct message.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DmView {
    pub room: String,
    pub peer: String,
    pub peer_kind: SenderType,
    /// The other side's principal, so a client shows the card of exactly
    /// that person on the lines it wrote (`sender_principal`).
    pub peer_principal: String,
    /// The other side's card (`peer_full_name`, `peer_icon`, ...), display
    /// only; empty once that side has left the building.
    #[serde(flatten)]
    pub peer_card: protocol::PeerCard,
    /// A side has left the building (or is suspended): nothing more can be
    /// said here (PRINCIPLES "Birebir", lifecycle).
    pub read_only: bool,
    pub master_in: bool,
    /// The Master is one of the two: nobody can be called in, so the
    /// interface offers no call.
    pub master_is_a_side: bool,
    pub master_called_by_me: bool,
    pub master_since: Option<u64>,
    pub history_allowed_by_me: bool,
    pub history_open: bool,
}

/// The part of a direct message a called-in Master may read, fixed at the moment the
/// permission was checked (see `Hub::dm_witness_window`).
#[derive(Debug, Clone, Copy)]
pub(super) struct WitnessWindow {
    /// Nothing stamped before this time.
    floor: u64,
    /// Nothing with an id above this one.
    through_id: u64,
}

impl Hub {
    /// Every direct message room id starts with this; no ordinary loca may.
    pub const DM_PREFIX: &'static str = "bb-";

    pub fn dm(&self, room: &str) -> Option<Dm> {
        self.dms.lock_or_recover().get(room).cloned()
    }

    /// Restore the direct messages at boot, after their rooms. Each room's
    /// extension set is fixed (`DM_EXTENSIONS`) whatever was saved: one
    /// opened before it had Notes saved none.
    pub(super) fn load_dms(&self) {
        let loaded = self
            .store
            .load_dms()
            .expect("persistent direct messages are unreadable; refusing to start");
        {
            let mut rooms = self.rooms.lock_or_recover();
            for b in &loaded {
                if let Some(r) = rooms.get_mut(&b.room) {
                    super::extensions::fix_dm_extensions(&mut r.settings);
                }
            }
        }
        let mut dms = self.dms.lock_or_recover();
        for b in loaded {
            dms.insert(b.room.clone(), b);
        }
    }

    pub fn is_dm(&self, room: &str) -> bool {
        self.dms.lock_or_recover().contains_key(room)
    }

    /// The pair's room id. It carries no name, so a rename never moves it and
    /// a URL never reveals who talks to whom.
    pub fn dm_room_id(a: &str, b: &str) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        crate::store::hashed_id(Self::DM_PREFIX, &format!("{a}|{b}"))
    }

    fn principal_name(&self, principal: &str) -> Option<(String, SenderType)> {
        self.store
            .active_principal(principal)
            .map(|p| (p.display_name, p.kind))
    }

    /// Names seated at a table: live seats plus held invites (an invite is a
    /// seat, PRINCIPLES "Model A"). Direct messages and Care are not shared tables.
    fn shares_a_table(&self, a: &str, b: &str) -> bool {
        let dms = self.dms.lock_or_recover().clone();
        let mut seated: std::collections::HashMap<String, std::collections::HashSet<String>> =
            std::collections::HashMap::new();
        for inv in self.invites.lock_or_recover().values() {
            seated
                .entry(inv.room.clone())
                .or_default()
                .insert(inv.name.clone());
        }
        for (room, r) in self.rooms.lock_or_recover().iter() {
            for (name, _, _) in r.members.values() {
                seated.entry(room.clone()).or_default().insert(name.clone());
            }
        }
        seated.iter().any(|(room, names)| {
            !dms.contains_key(room)
                && !self.is_deleted(room)
                && names.contains(a)
                && names.contains(b)
        })
    }

    /// Everyone the caller may open a direct message with, by the same rule as
    /// `open_dm`: a rank reaches anyone (ranks included), a member only
    /// someone at a shared table; an agent opens none.
    pub fn dm_candidates(&self, opener: &SessionIdentity) -> Vec<DmCandidate> {
        if opener.kind != SenderType::User || opener.loca.is_some() {
            return Vec::new();
        }
        let Some(me) = opener.principal_id.as_deref() else {
            return Vec::new();
        };
        let rank = matches!(
            opener.building_role,
            crate::store::BuildingRole::Master | crate::store::BuildingRole::Smaster
        );
        let cards = self.profile_cards();
        let mut out: Vec<DmCandidate> = self
            .store
            .active_principals()
            .into_iter()
            .filter(|p| p.id != me)
            .filter(|p| p.role != crate::store::BuildingRole::MasterAgent)
            .filter(|p| rank || self.shares_a_table(&opener.name, &p.display_name))
            .map(|p| DmCandidate {
                card: cards.get(&p.id).cloned().unwrap_or_default(),
                principal_id: p.id,
                name: p.display_name,
                kind: p.kind,
                role: match p.role {
                    crate::store::BuildingRole::Master => "master",
                    crate::store::BuildingRole::Smaster => "smaster",
                    crate::store::BuildingRole::Member => "member",
                    crate::store::BuildingRole::MasterAgent => "master_agent",
                },
            })
            .collect();
        out.sort_by(|a, b| (a.role == "member", &a.name).cmp(&(b.role == "member", &b.name)));
        out
    }

    /// Open (or return) the direct message between the caller and `peer_name`.
    /// Returns the direct message and whether it was created now.
    pub fn open_dm(
        &self,
        opener: &SessionIdentity,
        peer_name: &str,
    ) -> Result<(Dm, bool), DmError> {
        if opener.kind != SenderType::User || opener.loca.is_some() {
            return Err(DmError::NotHuman);
        }
        let me = opener.principal_id.clone().ok_or(DmError::NoIdentity)?;
        let peers = self
            .store
            .active_principals_named(peer_name.trim())
            .map_err(|_| DmError::Storage)?;
        let [peer] = peers.as_slice() else {
            return Err(DmError::PeerNotFound);
        };
        // A Master Agent is an automation, not a person to talk to: it enters
        // no loca it did not open, a direct message included.
        if peer.role == crate::store::BuildingRole::MasterAgent {
            return Err(DmError::PeerNotFound);
        }
        if peer.id == me {
            return Err(DmError::SelfPair);
        }
        let room = Self::dm_room_id(&me, &peer.id);
        if self.is_deleted(&room) {
            return Err(DmError::Sealed);
        }
        if let Some(existing) = self.dm(&room) {
            self.ensure_agent_invite(&existing, peer);
            return Ok((existing, false));
        }
        // While the coworker rules are on, only an agent's coworker and the
        // Master open a new one with it (PRINCIPLES "Coworker"); one that
        // exists stays, read-only for the agent (`coworker_door`).
        if self.coworker_rules_on() && !self.may_birebir_with(&peer.id, &me) {
            return Err(DmError::CoworkerOnly);
        }
        // Never adopt a room that already exists as something else.
        if self.rooms.lock_or_recover().contains_key(&room) {
            return Err(DmError::Storage);
        }
        // A rank may open one with anyone it could already call; a member
        // only with someone at a shared table. Checked on opening only.
        let rank = matches!(
            opener.building_role,
            crate::store::BuildingRole::Master | crate::store::BuildingRole::Smaster
        );
        if !rank && !self.shares_a_table(&opener.name, &peer.display_name) {
            return Err(DmError::NoSharedTable);
        }
        let (a, b) = if me <= peer.id {
            (me.clone(), peer.id.clone())
        } else {
            (peer.id.clone(), me.clone())
        };
        let mut settings = self.default_settings.clone();
        // Nothing leaves a direct message: no care reminders, no live broadcast.
        settings.care_goal_secs = 0;
        settings.care_task_secs = 0;
        settings.care_silence_secs = 0;
        settings.live = false;
        settings.lead = None;
        settings.operators = Vec::new();
        // A direct message has one extension, Notes, always on (PRINCIPLES
        // "Loca extensions"). `Hub::extension_enabled` also decides by room
        // kind, whatever was saved.
        super::extensions::fix_dm_extensions(&mut settings);
        let fresh = Dm {
            room: room.clone(),
            a,
            b,
            opened_by: me,
            opened_at: self.now(),
            master_called_by: None,
            master_since: None,
            master_since_ordered: false,
            history_a: false,
            history_b: false,
        };
        let saved = self
            .store
            .create_dm(&fresh, &settings)
            .map_err(|_| DmError::Storage)?;
        self.rooms
            .lock_or_recover()
            .entry(saved.room.clone())
            .or_insert_with(|| Room::with(protocol::ChatMode::Free, settings.clone(), 1));
        self.dms
            .lock_or_recover()
            .insert(saved.room.clone(), saved.clone());
        self.ensure_agent_invite(&saved, peer);
        Ok((saved, true))
    }

    /// An agent side reaches a direct message with an invite delivered over its Lobby
    /// line, exactly like a call. A human side needs none: its own session
    /// identity opens the door.
    fn ensure_agent_invite(&self, b: &Dm, peer: &crate::store::PrincipalIdentity) {
        if peer.kind != SenderType::Agent {
            return;
        }
        if let Some(member) = self.member_by_name(&peer.display_name) {
            if !self.has_active_invite(&b.room, &member.id) {
                let _ = self.invite_member_to_room_inner(&member.id, &b.room, "birebir", true);
            }
        }
    }

    /// The two names of a direct message, as they are worn now.
    pub fn dm_names(&self, b: &Dm) -> [String; 2] {
        let name = |p: &str| {
            self.principal_name(p)
                .map(|(n, _)| n)
                .unwrap_or_else(|| "former member".into())
        };
        [name(&b.a), name(&b.b)]
    }

    /// May `writer` post in `room` now? Not in a direct message a side has
    /// left (read-only for both), nor where the coworker rules' door refuses
    /// the writer to write. The writer is the credential's principal, never
    /// a body's name: a direct message's post with no principal while the
    /// rules are on is refused.
    pub(super) fn post_check(
        &self,
        room: &str,
        writer: Option<&str>,
    ) -> Result<(), super::PostReject> {
        if self.dm(room).is_some_and(|b| self.dm_read_only(&b)) {
            return Err(super::PostReject::Archived);
        }
        let refused = match writer {
            Some(writer) => {
                self.coworker_door(room, writer, super::coworkers::door::Access::Write)
                    != super::coworkers::door::CoworkerDoor::Open
            }
            None => self.dm(room).is_some() && self.coworker_rules_on(),
        };
        if refused {
            return Err(super::PostReject::CoworkerRules);
        }
        Ok(())
    }

    /// Is either side gone? A direct message whose side left the building is
    /// read-only (PRINCIPLES "Birebir", lifecycle).
    pub fn dm_read_only(&self, b: &Dm) -> bool {
        self.principal_name(&b.a).is_none() || self.principal_name(&b.b).is_none()
    }

    /// Whether a post keeps its `voice` mark: only when its writer, the
    /// principal the session proves (never the body), is a person and the
    /// other side of this Birebir an agent. Anywhere else the mark is
    /// dropped and the message is ordinary (docs/protocol.md).
    pub(super) fn voice_honoured(&self, room: &str, writer: Option<&str>) -> bool {
        self.dm_sides(room, writer) == Some((SenderType::User, SenderType::Agent))
    }

    /// `more` ("still working, another message follows") is the agent's
    /// side of the same talk: the agent of a Birebir with a person.
    pub(super) fn more_honoured(&self, room: &str, writer: Option<&str>) -> bool {
        self.dm_sides(room, writer) == Some((SenderType::Agent, SenderType::User))
    }

    /// In a Birebir, the kinds of the writer and of the other side.
    fn dm_sides(&self, room: &str, writer: Option<&str>) -> Option<(SenderType, SenderType)> {
        let (dm, writer) = self.dm(room).zip(writer)?;
        let kind = |principal: &str| self.principal_name(principal).map(|(_, kind)| kind);
        let peer = dm.other(writer)?;
        Some((kind(writer)?, kind(peer)?))
    }

    /// The other side's current name, for a message posted by `sender`.
    pub(super) fn dm_peer_of(&self, room: &str, sender: &str) -> Option<String> {
        let b = self.dm(room)?;
        let [a, bn] = self.dm_names(&b);
        if a == sender {
            Some(bn)
        } else if bn == sender {
            Some(a)
        } else {
            None
        }
    }

    pub fn dm_view(&self, room: &str, principal: &str) -> Option<DmView> {
        let b = self.dm(room)?;
        let other = b.other(principal)?.to_string();
        let active = self.principal_name(&other);
        let card = if active.is_some() {
            self.profile_card(&other)
        } else {
            crate::store::ProfileCard::default()
        };
        let (peer, peer_kind) =
            active.unwrap_or_else(|| ("former member".into(), SenderType::User));
        let mine_is_a = b.a == principal;
        let master_is_a_side = self.dm_master_is_a_side(&b);
        Some(DmView {
            room: b.room.clone(),
            peer,
            peer_kind,
            peer_principal: other,
            peer_card: protocol::PeerCard(card),
            read_only: self.dm_read_only(&b),
            // A call accepted before a Master side was refused is no call:
            // that Master is one of the two, not called in.
            master_in: b.master_since.is_some() && !master_is_a_side,
            master_is_a_side,
            master_called_by_me: b.master_called_by.as_deref() == Some(principal),
            master_since: b.master_since,
            history_allowed_by_me: if mine_is_a { b.history_a } else { b.history_b },
            history_open: b.history_open(),
        })
    }

    /// The direct messages this principal is one side of.
    pub fn dms_of(&self, principal: &str) -> Vec<DmView> {
        let rooms: Vec<String> = self
            .dms
            .lock_or_recover()
            .values()
            .filter(|b| b.has(principal))
            .map(|b| b.room.clone())
            .collect();
        rooms
            .iter()
            .filter(|room| !self.is_deleted(room))
            .filter_map(|room| self.dm_view(room, principal))
            .collect()
    }

    fn update_dm(
        &self,
        room: &str,
        principal: &str,
        change: impl FnOnce(&mut Dm) -> Result<(), DmError>,
    ) -> Result<Dm, DmError> {
        // Calling the Master in, sending it out or opening history is a
        // write: an agent the coworker rules hold here does none of it
        // (review 4, L3). Asked before the map is taken (the door reads it).
        if self.coworker_door(room, principal, super::coworkers::door::Access::Write)
            != super::coworkers::door::CoworkerDoor::Open
        {
            return Err(DmError::Held);
        }
        let mut map = self.dms.lock_or_recover();
        let current = map.get(room).ok_or(DmError::NotParty)?;
        if !current.has(principal) || self.is_deleted(room) {
            return Err(DmError::NotParty);
        }
        let mut next = current.clone();
        change(&mut next)?;
        self.store
            .save_dm_access(&next)
            .map_err(|_| DmError::Storage)?;
        map.insert(room.to_string(), next.clone());
        drop(map);
        if let Some(r) = self.rooms.lock_or_recover().get(room) {
            let _ = r.tx.send(ServerFrame::Control {
                cmd: "birebir-access".into(),
            });
        }
        Ok(next)
    }

    /// Is the Master one of the two? Then the Master already reads it, and
    /// calling the Master in means nothing.
    fn dm_master_is_a_side(&self, b: &Dm) -> bool {
        self.master_principal().is_some_and(|m| b.has(&m.id))
    }

    /// One side calls the Master in. No consent from the other side is
    /// needed; both see it. The Master reads from this moment on.
    pub fn dm_call_master(&self, room: &str, principal: &str) -> Result<Dm, DmError> {
        // The boundary comes from the sequence that stamps every message, not
        // from the wall clock. Message times can run ahead of the clock, and
        // a word said before the call must never fall on the Master's side:
        // this value is above every time already issued and below every later
        // one.
        let now = self.next_condition_generation(self.now(), 0);
        // The Master as a side is checked inside `update_dm`, once it knows
        // the caller is one of the two: anyone else gets the answer a missing
        // conversation gives, never whether the Master has one with someone.
        let master = self.master_principal().map(|m| m.id);
        self.update_dm(room, principal, |b| {
            if master.as_deref().is_some_and(|m| b.has(m)) {
                return Err(DmError::MasterIsASide);
            }
            if b.master_since.is_none() {
                b.master_called_by = Some(principal.to_string());
                b.master_since = Some(now);
                b.master_since_ordered = true;
            }
            Ok(())
        })
    }

    /// The side that called the Master in sends the Master out. Any history
    /// permission ends with the visit.
    pub fn dm_dismiss_master(&self, room: &str, principal: &str) -> Result<Dm, DmError> {
        self.update_dm(room, principal, |b| {
            if b.master_since.is_none() {
                return Err(DmError::MasterNotIn);
            }
            if b.master_called_by.as_deref() != Some(principal) {
                return Err(DmError::NotCaller);
            }
            b.master_called_by = None;
            b.master_since = None;
            b.master_since_ordered = false;
            b.history_a = false;
            b.history_b = false;
            Ok(())
        })
    }

    /// One side allows the called-in Master to read earlier history. It opens
    /// only when both sides have allowed it.
    pub fn dm_allow_history(&self, room: &str, principal: &str) -> Result<Dm, DmError> {
        self.update_dm(room, principal, |b| {
            if b.master_since.is_none() {
                return Err(DmError::MasterNotIn);
            }
            if b.a == principal {
                b.history_a = true;
            } else {
                b.history_b = true;
            }
            Ok(())
        })
    }

    /// The Master's existence-only view (PRINCIPLES: so the Building does not
    /// turn into a dump). Names, times, state — never words.
    pub fn dm_overview(&self) -> Vec<DmOverview> {
        let all: Vec<Dm> = self.dms.lock_or_recover().values().cloned().collect();
        // Read once, not per conversation.
        let master = self.master_principal().map(|m| m.id);
        let mut list: Vec<DmOverview> = all
            .into_iter()
            .filter(|b| !self.is_deleted(&b.room))
            .map(|b| {
                let (last_at, archived) = self
                    .rooms
                    .lock_or_recover()
                    .get(&b.room)
                    .map(|r| (r.last_msg_ms, r.settings.archived))
                    .unwrap_or((0, false));
                DmOverview {
                    between: self.dm_names(&b),
                    room: b.room.clone(),
                    opened_at: b.opened_at,
                    last_at,
                    archived,
                    // As each side sees it (`dm_view`): a call accepted
                    // where the Master is a side is no call.
                    master_in: b.master_since.is_some()
                        && !master.as_deref().is_some_and(|m| b.has(m)),
                    history_open: b.history_open(),
                }
            })
            .collect();
        list.sort_by_key(|b| std::cmp::Reverse(b.last_at));
        list
    }

    /// What a called-in Master may read at this instant: nothing said before
    /// `floor` (the call, or the very start once both sides allowed history)
    /// and nothing with an id above `through_id`. `None` when the Master is
    /// not in, or the direct message is sealed.
    ///
    /// `through_id` is the last message id issued BEFORE the permission is
    /// read. A read that is already under way when the Master is sent out
    /// therefore cannot return what the two say afterwards: those messages
    /// get higher ids. If the Master was sent out and called back in between,
    /// the new call's floor lies above every message the ceiling admits.
    pub(super) fn dm_witness_window(&self, room: &str) -> Option<WitnessWindow> {
        let through_id = self.next_id.load(Ordering::SeqCst).saturating_sub(1);
        let b = self.dm(room)?;
        let since = b.master_since?;
        if !self.rooms.lock_or_recover().contains_key(room) {
            return None;
        }
        Some(WitnessWindow {
            floor: if b.history_open() { 0 } else { since },
            through_id,
        })
    }

    /// What a called-in Master may read: from the call on, or everything once
    /// both sides allowed it. `None` when the Master is not in. This is the
    /// bounded hot tail; [`Hub::dm_witness_messages_after`] pages all of it.
    pub fn dm_witness_messages(&self, room: &str) -> Option<Vec<Message>> {
        let window = self.dm_witness_window(room)?;
        let rooms = self.rooms.lock_or_recover();
        let r = rooms.get(room)?;
        Some(
            r.history
                .iter()
                .filter(|m| m.ts >= window.floor && m.id <= window.through_id)
                .cloned()
                .collect(),
        )
    }

    /// One ordered page of that same view after `since` (exclusive), read
    /// from the durable archive so a long direct message is not cut at the hot tail.
    pub fn dm_witness_messages_after(
        &self,
        room: &str,
        since: u64,
        limit: usize,
    ) -> Option<rusqlite::Result<Vec<Message>>> {
        let window = self.dm_witness_window(room)?;
        Some(self.dm_witness_page(room, &window, since, limit))
    }

    /// Read one page inside a window that was granted earlier. The window,
    /// not the state at reading time, bounds what comes back.
    pub(super) fn dm_witness_page(
        &self,
        room: &str,
        window: &WitnessWindow,
        since: u64,
        limit: usize,
    ) -> rusqlite::Result<Vec<Message>> {
        self.messages_after_within(room, since, window.floor, window.through_id, limit)
    }
}
