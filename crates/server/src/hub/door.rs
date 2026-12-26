//! The door: who may enter which loca, and which identity a request acts as.

use super::{
    secret_hash, BuildingRole, EnterDecision, Hub, LegacyOwner, LocaKind, Message, OperationScope,
    PrincipalIdentity, PrivateDoor, RequestAuthority, SenderType, SessionIdentity,
};

impl Hub {
    /// May this room credential enter `room`? An active per-device credential
    /// inherits the transitional building-key access of its durable Member
    /// record; loca-specific invites remain separate, scoped bearers.
    /// That indirection is important: revoking the original legacy bearer must
    /// close the door, while another credential of the same principal keeps
    /// the principal's inherited building-key access.
    pub fn may_enter(&self, room: &str, token: Option<&str>) -> bool {
        self.invite_for(room, token).is_some() || self.reaches_building(token)
    }

    /// Does this room credential reach every ordinary loca through the
    /// building key (`may_enter` without an invite)?
    pub fn reaches_building(&self, token: Option<&str>) -> bool {
        let Some(token) = token else {
            return self.is_member(None);
        };
        if self.store.credential_is_revoked(token) {
            return false;
        }
        if let Some(member) = self.member_for_credential(Some(token)) {
            // What the building key's rule answers for the membership's own
            // key, asked by that key's hash: an installation upgraded with
            // ROOM_TOKEN set to a member's key still reaches the building
            // with every credential of that member.
            return self.is_member_key_hash(&member.secret_hash);
        }
        // Memory-only/dev mode and an as-yet unmigrated shared ROOM_TOKEN keep
        // their compatibility behavior. A known revoked credential never
        // reaches this fallback.
        self.is_member(Some(token))
    }

    /// THE single door decision. Every gate — the blanket middleware, the REST
    /// loca check, and the WS handshake — calls this and only this. Before, each
    /// had its own copy of the rules and fixing one broke another; this is the
    /// one place the rules live.
    ///
    /// Inputs are the three credentials a caller can present (HTTP headers on
    /// REST, WebSocket subprotocol credentials on WS):
    ///   - `admin_tok`: the admin key (`x-admin-token`) — master/smaster
    ///   - `invite_tok`: an invite or the building key (`x-room-token`)
    ///   - `session`:   an identity taken earlier (`x-session-token`)
    ///
    /// A `name_for_ban` hint lets the WS door pass the query `?name=` when there
    /// is no session yet; REST passes `None` and the ban is judged from whatever
    /// identity the credentials resolve to.
    ///
    /// What it admits, the coworker rules then narrow for a ruled agent
    /// (`coworker_door`, read): every REST read, every WebSocket handshake
    /// and every frame a socket is sent passes here.
    pub fn enter_decision(
        &self,
        room: &str,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        name_hint: Option<&str>,
    ) -> EnterDecision {
        self.enter_decision_kept(room, admin_tok, invite_tok, session, name_hint, None)
    }

    /// `enter_decision` as a live socket asks it at every frame: the
    /// coworker door through the socket's memo (`coworker_door_memo`).
    pub fn enter_decision_kept(
        &self,
        room: &str,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        name_hint: Option<&str>,
        memo: Option<&super::coworkers::door::DoorMemo>,
    ) -> EnterDecision {
        use super::coworkers::door::{Access, CoworkerDoor};
        let decision =
            self.ordinary_enter_decision(room, admin_tok, invite_tok, session, name_hint, || {
                self.own_loca_owner(room)
            });
        if decision != EnterDecision::Allowed {
            return decision;
        }
        let Some(principal) = self.caller_principal(room, admin_tok, invite_tok, session) else {
            return decision;
        };
        let open = match memo {
            Some(memo) => self.coworker_door_memo(room, &principal, memo),
            None => self.coworker_door(room, &principal, Access::Read) == CoworkerDoor::Open,
        };
        if open {
            decision
        } else {
            EnterDecision::Denied
        }
    }

    /// `own_loca` is the own-loca registry's answer for `room`, asked where
    /// the private door has always asked it (every caller but the audio
    /// channel's `human_door` passes the read itself).
    fn ordinary_enter_decision(
        &self,
        room: &str,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        name_hint: Option<&str>,
        own_loca: impl FnOnce() -> Option<String>,
    ) -> EnterDecision {
        // Rank first: the master is never banned from their own building, and
        // a smaster enters by rank once the ban is read. master + smaster,
        // resolved in ONE place — by the raw admin key OR a live admin session
        // (the browser holds the session, not the key). Without the session
        // branch the door turned the master away in invite mode: the admin
        // session's loca is None, so it matched no loca and every room read/WS
        // handshake 401'd.
        let credential_authority = self.resolve_authority(admin_tok, None);
        // A Master Agent's door is decided here, before every other rule: it
        // enters only a loca it opened itself (`hub/master_agent.rs`).
        if let Some(session) = session.filter(|s| s.building_role == BuildingRole::MasterAgent) {
            return self.master_agent_door(room, session.principal_id.as_deref());
        }
        if Self::is_master_agent(&credential_authority) {
            return self.master_agent_door(room, credential_authority.principal_id.as_deref());
        }
        if session.is_some_and(|s| s.loca.as_deref().is_some_and(|scope| scope != room)) {
            return EnterDecision::Denied;
        }
        if self.named_kind(room) == Some(LocaKind::Lobby) {
            return self.lobby_door(
                room,
                &credential_authority,
                admin_tok,
                invite_tok,
                session,
                name_hint,
            );
        }
        // A direct message and a group loca come BEFORE the rank bypass below: no
        // Smaster reaches either by rank (see `private_door`).
        match self.private_door(
            room,
            &credential_authority,
            admin_tok,
            invite_tok,
            session,
            name_hint,
            own_loca,
        ) {
            PrivateDoor::Private(decision) => return decision,
            PrivateDoor::Reserved => return EnterDecision::Denied,
            PrivateDoor::Ordinary => {}
        }
        self.ground_door(
            room,
            credential_authority,
            admin_tok,
            invite_tok,
            session,
            name_hint,
        )
    }

    /// The door of a loca on the Ground floor (Care too), once no private
    /// door answered for it.
    fn ground_door(
        &self,
        room: &str,
        credential_authority: RequestAuthority,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        name_hint: Option<&str>,
    ) -> EnterDecision {
        // The Master alone stands above a ban. A Smaster is a rank, not an
        // exemption: a ban the Master put on one holds like anyone else's
        // (PRINCIPLES "Smaster": where it conflicts with the Master, the
        // Master wins), so the ban is read before the rank lets anyone in.
        if self.master_at_door(&credential_authority, admin_tok, invite_tok, session) {
            return EnterDecision::Allowed;
        }
        if self.banned_at_door(room, invite_tok, session, &credential_authority, name_hint) {
            return EnterDecision::Banned;
        }
        if credential_authority.is_building_admin() && admin_tok.is_some() {
            return EnterDecision::Allowed;
        }
        if session.map(|s| s.admin).unwrap_or(false) {
            return EnterDecision::Allowed;
        }

        let principal_at_door = session
            .and_then(|identity| identity.principal_id.as_deref())
            .or(credential_authority.principal_id.as_deref());
        if principal_at_door
            .is_some_and(|principal_id| self.is_operator_principal(room, principal_id))
        {
            return EnterDecision::Allowed;
        }

        // An invite for THIS loca, or the building key (is_member) — may_enter
        // already folds both. An invite for another loca opens nothing.
        if self.may_enter(room, invite_tok) {
            return EnterDecision::Allowed;
        }

        // A person signed in with their own key holds a live invite for this
        // loca: the invite is their seat, whichever credential they came with.
        if let Some(principal) = session.and_then(|s| s.principal_id.as_deref()) {
            if self.principal_holds_invite(room, principal) {
                return EnterDecision::Allowed;
            }
        }

        // A session opens the loca it was minted for.
        if let Some(s) = session {
            match &s.loca {
                Some(l) if l == room => return EnterDecision::Allowed,
                Some(_) => {}
                // A session with no loca was taken with a Building-level
                // credential. Only one taken with the building key itself
                // (`building_key`) reaches the whole building, exactly as the
                // key does: the browser takes a session once and stops sending
                // the key. A session taken with a member's own key or profile
                // credential is that member signed in — it got everything it
                // is entitled to from the rules above and nothing from the key.
                // In invite-only mode (no ROOM_TOKEN) there is no building key,
                // so a loca-less session reaches nothing through it.
                None if s.building_key && !self.room_token.is_empty() => {
                    return EnterDecision::Allowed
                }
                None => {}
            }
        }

        EnterDecision::Denied
    }

    /// The door for a person the audio channel has already read as a human
    /// (`person`, three-state): the ordinary door, and nothing it cannot
    /// read taken for an answer (review 4, M2 and N9).
    /// - The coworker rules bind only agents, so their step, which holds a
    ///   person it cannot read as a ruled agent and refuses them, is not
    ///   taken: for a person read as a human it answers Open anyway.
    /// - The own-loca registry is read three-state, and only in the
    ///   conversations' id space, the only place a person's loca can be.
    ///
    /// A Floor loca's door is the group door, which reads memory only; the
    /// floor's coworker holds (`floor_hold`) are part of the coworker step.
    pub(in crate::hub) fn human_door(
        &self,
        room: &str,
        session: &SessionIdentity,
        person: &crate::store::PrincipalIdentity,
    ) -> crate::hub::audio::Read<EnterDecision> {
        use crate::hub::audio::Read;
        if person.kind != SenderType::User {
            return Read::No;
        }
        let own = match self.own_loca_read(room) {
            Ok(own) => own,
            Err(error) => return Read::Unread(format!("the own-loca registry: {error}")),
        };
        Read::Yes(self.ordinary_enter_decision(
            room,
            None,
            None,
            Some(session),
            Some(&session.name),
            || own,
        ))
    }

    /// The door's answer for the person `principal`, signed in as
    /// themselves: what `enter_decision` says to a session taken with their
    /// own key. Whoever needs to know where someone may go without their
    /// credential at hand asks this (the coworker rules do) and never works
    /// it out again. Takes the door's locks (DATA-10).
    pub(in crate::hub) fn person_door(&self, room: &str, principal: &str) -> EnterDecision {
        match self.as_signed_in(principal) {
            Some(person) => {
                self.ordinary_enter_decision(room, None, None, Some(&person), None, || {
                    self.own_loca_owner(room)
                })
            }
            None => EnterDecision::Denied,
        }
    }

    /// `person_door` for a loca of a floor as if it stood on the Ground
    /// floor: who could still enter it after such a move.
    pub(in crate::hub) fn person_door_on_ground(
        &self,
        room: &str,
        principal: &str,
    ) -> EnterDecision {
        let Some(person) = self.as_signed_in(principal) else {
            return EnterDecision::Denied;
        };
        let nobody = self.resolve_authority(None, None);
        self.ground_door(room, nobody, None, None, Some(&person), None)
    }

    /// The session `principal` would hold after signing in with their own
    /// key: never stored, only shown to the door. It carries no building key
    /// and is confined to no loca. `None` when they are not active.
    fn as_signed_in(&self, principal: &str) -> Option<SessionIdentity> {
        self.store.active_principal(principal).map(Hub::signed_in)
    }

    /// `as_signed_in` for a person already read.
    pub(in crate::hub) fn signed_in(person: PrincipalIdentity) -> SessionIdentity {
        SessionIdentity {
            principal_id: Some(person.id),
            building_role: person.role,
            name: person.display_name,
            kind: person.kind,
            loca: None,
            member: None,
            invite: None,
            building_key: false,
            admin: matches!(person.role, BuildingRole::Master | BuildingRole::Smaster),
            expires_at: u64::MAX,
        }
    }

    /// Is the caller kept out of `room` by a ban? The door's ban step alone,
    /// with its exemptions (a Master Agent is judged by its own door, the
    /// Master stands above every ban). Every route scoped to one loca asks
    /// it (`routes::ban_fence`), whatever its own gate: a person banned from
    /// a loca does not run it from outside either, a Smaster included.
    pub fn banned_from(
        &self,
        room: &str,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
    ) -> bool {
        let credential_authority = self.resolve_authority(admin_tok, None);
        if session.is_some_and(|s| s.building_role == BuildingRole::MasterAgent)
            || Self::is_master_agent(&credential_authority)
        {
            return false;
        }
        if self.master_at_door(&credential_authority, admin_tok, invite_tok, session) {
            return false;
        }
        // A server without an admin key opens every group to everyone
        // (`group_door`), its bans included.
        if self.admin_open()
            && credential_authority.is_master()
            && self.loca_kind(room) == LocaKind::Group
        {
            return false;
        }
        self.banned_at_door(room, invite_tok, session, &credential_authority, None)
    }

    /// Is the caller at the door the Master? The root key (as the admin or
    /// the room credential), the Master's own key, or a live session of the
    /// Master. A credential must be presented: on a server without an admin
    /// key everyone resolves to the Master, and a ban has to keep working
    /// there for whoever comes without one.
    pub(in crate::hub) fn master_at_door(
        &self,
        credential_authority: &RequestAuthority,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
    ) -> bool {
        (credential_authority.is_master() && admin_tok.is_some())
            || (!self.admin_token.is_empty() && invite_tok == Some(self.admin_token.as_str()))
            || session.is_some_and(|s| s.admin && s.building_role == BuildingRole::Master)
    }

    /// Is the caller at the door banned from `room`? The name the door reads
    /// (`door_name`), and for a Smaster who came with their own key also the
    /// name that key proves: a room credential beside it names someone else,
    /// and a ban on the Smaster must not be stepped round by carrying one.
    pub(in crate::hub) fn banned_at_door(
        &self,
        room: &str,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        credential_authority: &RequestAuthority,
        name_hint: Option<&str>,
    ) -> bool {
        let door = self.door_name(invite_tok, session, credential_authority, name_hint);
        if door.is_some_and(|name| self.is_banned(room, &name)) {
            return true;
        }
        if credential_authority.is_building_admin()
            && credential_authority
                .display_name
                .as_deref()
                .is_some_and(|name| self.is_banned(room, name))
        {
            return true;
        }
        // A socket that no session, invite for this loca or membership names
        // sits under its `?name=` hint (`ws::ws_handler`), whatever else the
        // door read the name from (a rank's key, the open server's stand-in
        // Master): a banned label takes no seat.
        name_hint.is_some_and(|hint| {
            session.is_none()
                && self.invite_for(room, invite_tok).is_none()
                && self.member_for_credential(invite_tok).is_none()
                && self.is_banned(room, hint)
        })
    }

    /// Whose name is at this door? A session names itself; otherwise an invite
    /// carries a name; otherwise the caller's ?name= hint. This is the name a
    /// ban is checked against.
    pub(in crate::hub) fn door_name(
        &self,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        credential_authority: &RequestAuthority,
        name_hint: Option<&str>,
    ) -> Option<String> {
        session
            .map(|s| s.name.clone())
            .or_else(|| {
                invite_tok
                    .and_then(|t| self.invite_by_token(t))
                    .map(|i| i.name)
            })
            // A member's own key presented as the room credential names its
            // member: without this the Lobby's ban was checked against the
            // caller's ?name= hint, which the caller chooses.
            .or_else(|| {
                invite_tok
                    .and_then(|t| self.member_for_credential(Some(t)))
                    .map(|m| m.name)
            })
            .or_else(|| credential_authority.display_name.clone())
            .or_else(|| name_hint.map(str::to_string))
    }

    /// The door of a loca whose very existence is private: a direct message, the
    /// direct message id space, a group loca. Everything here that costs anything
    /// (the invite's principal, which may read SQLite; the direct message and group
    /// lookups) is read before the answer depends on what the id names, so
    /// an id that names nothing costs this door what a hidden loca costs and
    /// timing does not tell them apart (PRINCIPLES "Birebir", "Groups").
    #[allow(clippy::too_many_arguments)]
    pub(in crate::hub) fn private_door(
        &self,
        room: &str,
        credential_authority: &RequestAuthority,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        name_hint: Option<&str>,
        own_loca: impl FnOnce() -> Option<String>,
    ) -> PrivateDoor {
        let pair = self.dm(room);
        // Asked of every id before the answer depends on what it names.
        let my_loca = own_loca();
        // An agent at the door may hold an invite for this very loca: the invite
        // the opener's call minted for a direct message, or one for a group loca.
        let invited = self.principal_id_for_invite(room, invite_tok);
        let mut principals: Vec<&str> = Vec::new();
        if let Some(s) = session {
            // An invite session stays confined to the loca its invite opened.
            if s.loca.as_deref().is_none_or(|l| l == room) {
                principals.extend(s.principal_id.as_deref());
            }
        }
        principals.extend(credential_authority.principal_id.as_deref());
        principals.extend(invited.as_deref());
        let group_member = self.group_gate(room, &principals);

        // The kind, decided from the two records just read. Only a kind whose
        // existence is private answers at its own door; the direct message id
        // space is reserved: nobody reaches (and so nobody creates by joining
        // or posting) an ordinary loca there, so a pair's room can never be
        // squatted with someone else's invites in it.
        let kind = self.loca_kind_from(
            room,
            || pair.is_some(),
            || my_loca.is_some(),
            || group_member.is_some(),
        );
        match kind {
            LocaKind::Birebir => PrivateDoor::Private(self.pair_door(
                pair.as_ref(),
                session,
                credential_authority,
                invited.as_deref(),
            )),
            LocaKind::Own => {
                PrivateDoor::Private(self.my_loca_door(room, my_loca.as_deref(), &principals))
            }
            LocaKind::Group => PrivateDoor::Private(self.group_door(
                room,
                credential_authority,
                admin_tok,
                invite_tok,
                session,
                name_hint,
                group_member == Some(true),
            )),
            LocaKind::Reserved => PrivateDoor::Reserved,
            LocaKind::Lobby | LocaKind::Care | LocaKind::Ordinary => PrivateDoor::Ordinary,
        }
    }

    /// The door of a direct message: it belongs to its two people. No Master
    /// or Smaster reaches one by rank, and nobody else learns it exists
    /// (PRINCIPLES "Birebir"). The other side may be an agent holding the
    /// invite the opener's call minted for this room (`invited`, its
    /// principal), or a session taken with it.
    fn pair_door(
        &self,
        pair: Option<&crate::store::Dm>,
        session: Option<&SessionIdentity>,
        credential_authority: &RequestAuthority,
        invited: Option<&str>,
    ) -> EnterDecision {
        let principal = session
            .and_then(|s| s.principal_id.as_deref())
            .or(credential_authority.principal_id.as_deref());
        let party = pair.is_some_and(|b| {
            principal.is_some_and(|p| b.has(p)) || invited.is_some_and(|p| b.has(p))
        });
        if party {
            EnterDecision::Allowed
        } else {
            EnterDecision::Denied
        }
    }

    /// The door's answer for a direct message or a group loca, `None` for any other
    /// id; the same answer `enter_decision` gives. A door asks this where it
    /// decides whether the loca exists, so a caller who may not enter one is
    /// refused there exactly as for an id that names nothing, after the same
    /// work (see `private_door`), and no later fence is first to refuse.
    pub fn private_loca_decision(
        &self,
        room: &str,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
    ) -> Option<EnterDecision> {
        let credential_authority = self.resolve_authority(admin_tok, None);
        // A Master Agent is no member of the floor; the loca it opened there
        // is the one private loca whose existence it knows.
        let master_agent = session
            .filter(|s| s.building_role == BuildingRole::MasterAgent)
            .map(|s| s.principal_id.clone())
            .or_else(|| {
                Self::is_master_agent(&credential_authority)
                    .then(|| credential_authority.principal_id.clone())
            });
        if let Some(principal) = master_agent {
            if self.master_agent_door(room, principal.as_deref()) == EnterDecision::Allowed {
                return Some(EnterDecision::Allowed);
            }
        }
        let scoped_elsewhere =
            session.is_some_and(|s| s.loca.as_deref().is_some_and(|scope| scope != room));
        match self.private_door(
            room,
            &credential_authority,
            admin_tok,
            invite_tok,
            session,
            None,
            || self.own_loca_owner(room),
        ) {
            PrivateDoor::Private(_) if scoped_elsewhere => Some(EnterDecision::Denied),
            PrivateDoor::Private(decision) => Some(decision),
            PrivateDoor::Reserved | PrivateDoor::Ordinary => None,
        }
    }

    /// The door of a group loca. The Master enters by rank; anyone else only
    /// as a member of the loca's group (`member`, from `private_door`: by the
    /// principal of their session or credential, or, for an agent, of the
    /// invite it holds for this loca). A member still answers to the loca's
    /// bans.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::hub) fn group_door(
        &self,
        room: &str,
        credential_authority: &RequestAuthority,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        name_hint: Option<&str>,
        member: bool,
    ) -> EnterDecision {
        // A server without an admin key opens every group to everyone, as
        // it always has.
        if self.master_at_door(credential_authority, admin_tok, invite_tok, session)
            || (credential_authority.is_master() && self.admin_open())
        {
            return EnterDecision::Allowed;
        }
        if !member {
            return EnterDecision::Denied;
        }
        // The same ban step as every other door: a Smaster's own key is
        // checked under the name it proves too, so an invite carried beside
        // it (somebody else's, into any loca) does not hide the ban.
        if self.banned_at_door(room, invite_tok, session, credential_authority, name_hint) {
            return EnterDecision::Banned;
        }
        EnterDecision::Allowed
    }

    /// The seat key for a connection — one key = one seat. Derived from the
    /// strongest credential at the door, so the same key entering under two
    /// display names lands on ONE seat (the name is just the label).
    ///
    /// Precedence mirrors `enter_decision`: rank first (the master is the
    /// master even if they also hold an invite), then the invite's member, then
    /// the session's member, then the session, then the bare name.
    ///
    /// In open dev mode (no ADMIN_TOKEN) rank identifies nobody, so identity
    /// falls through to the name — two differently-named anons stay distinct,
    /// exactly as before.
    ///
    /// The seat key travels in `Evicted` frames, so it names a membership by
    /// its management id (`mb:<mbid_>`) and an unbound legacy invite by its id
    /// (`dv:<ivid_>`), never by the key or the invite.
    pub fn seat_identity(
        &self,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        session_tok: Option<&str>,
        name: &str,
    ) -> String {
        if let Some(t) = admin_tok {
            if let Some(smaster) = self.smaster_for_code(Some(t)) {
                return format!("sm:pr:{}", smaster.principal_id);
            }
            if !self.admin_token.is_empty() && t == self.admin_token.as_str() {
                // ONE fixed key for the master: whatever name they type, the
                // seat is the same. Per-room, because each roster is per-room.
                return "@master".into();
            }
        }
        if let Some(inv) = invite_tok.and_then(|t| self.invite_by_token(t)) {
            if !inv.member_id.is_empty() {
                // Two invites of the same member (or the same invite twice) are
                // one person — the membership is the identity.
                return format!("mb:{}", inv.member_id);
            }
            return format!("dv:{}", inv.id);
        }
        if let Some(member) = self.member_for_credential(invite_tok) {
            return format!("mb:{}", member.id);
        }
        if let Some(s) = session {
            if s.admin {
                // `admin` is true for every Building administrator, Smaster
                // included. A Smaster is a different person: give it the seat
                // of its own principal, or it would share (and keep evicting)
                // the Master's seat in every loca. Every Smaster seat starts
                // `sm:` so the roster can show the rank (`seat_rank`).
                if s.building_role == BuildingRole::Smaster {
                    if let Some(principal) = &s.principal_id {
                        return format!("sm:pr:{principal}");
                    }
                    if let Some(t) = session_tok {
                        // The seat key travels in `Evicted` frames: name the
                        // session by its hash, never by its token.
                        return format!("sm:st:{}", secret_hash(t));
                    }
                }
                // Every session minted for the one Master principal occupies the
                // same per-loca seat, regardless of the display name used
                // while taking the session.
                return "@master".into();
            }
            // A session taken with a member's own key is bound to the
            // principal (a stored Building). A person's is the membership's
            // seat too: two devices are two readers of it. An agent's is
            // not: a page opened with its key would take the seat over from
            // its kit, which exits when evicted and stays offline.
            let person = s
                .principal_id
                .as_deref()
                .filter(|_| s.kind == SenderType::User);
            let member = s
                .member
                .clone()
                .or_else(|| self.member_id_of_principal(person?));
            if let Some(m) = member {
                return format!("mb:{m}");
            }
            if let Some(t) = session_tok {
                return format!("st:{}", secret_hash(t));
            }
        }
        format!("name:{name}")
    }

    /// Who an `op_id` belongs to (PRINCIPLES: a message that arrives twice
    /// does not produce its effect twice). The same sender gets the same key
    /// over REST and over the WebSocket, under any of its sessions and after
    /// a restart: the principal the door verified, read in the order the
    /// socket names its writer (the session's; else the invite's or the
    /// membership credential's; else the one behind an admin credential,
    /// which is the Master's for the root key and the Smaster's for its
    /// code). Without a principal (a memory-only store) the membership is
    /// the key, by its management id (`mb:<mbid_>`). With neither (the open
    /// sandbox, the shared building key) the display name and kind are all
    /// that names the sender; that key has a prefix no earlier version wrote,
    /// so it cannot meet an older row.
    ///
    /// `legacy` is the key the REST route stored before this version, built
    /// from the same request. It is only ever read, so an operation sent
    /// before the upgrade is still answered with its original message. That
    /// route keyed an invite session by `mb:<membership key>`; `Store::open`
    /// rewrites every such stored key to `mb:<mbid_>` (`rewrite_key_scopes`),
    /// which is what an invite session names its membership by now, so the
    /// same lookup finds it.
    pub fn operation_scope(
        &self,
        room: &str,
        admin_tok: Option<&str>,
        invite_tok: Option<&str>,
        session: Option<&SessionIdentity>,
        kind: SenderType,
        name: &str,
    ) -> OperationScope {
        let kind = match kind {
            SenderType::Agent => "agent",
            SenderType::User => "user",
        };
        let (principal, member) = match session {
            Some(session) => (session.principal_id.clone(), session.member.clone()),
            None => (
                self.principal_id_for_invite(room, invite_tok)
                    .or_else(|| {
                        self.member_for_credential(invite_tok)
                            .and_then(|member| member.principal_id)
                    })
                    .or_else(|| {
                        admin_tok
                            .filter(|token| !token.is_empty())
                            .and_then(|token| {
                                self.resolve_authority(Some(token), None).principal_id
                            })
                    })
                    .or_else(|| self.smaster_for_code(admin_tok).map(|s| s.principal_id)),
                self.invite_for(room, invite_tok)
                    .map(|invite| invite.member_id)
                    .filter(|member| !member.is_empty())
                    .or_else(|| self.member_for_credential(invite_tok).map(|m| m.id)),
            ),
        };
        let key = match (&principal, &member) {
            (Some(principal), _) => format!("pr:{principal}"),
            (None, Some(member)) => format!("mb:{member}"),
            (None, None) => format!("label:{kind}:{name}"),
        };
        let legacy = match session.and_then(|session| session.member.as_deref()) {
            Some(member) => format!("mb:{member}"),
            None => format!("{kind}:{name}"),
        };
        OperationScope {
            prior_rest_key: (legacy != key).then_some(legacy),
            key,
            principal,
        }
    }

    /// Is a record an earlier version stored under `legacy` this sender's?
    /// Proved, never assumed. A record that names its writer belongs to that
    /// writer. One that names none (every REST row before writers were
    /// recorded) is this sender's only when its key can have had one sender:
    /// a membership key (`mb:`). An unverified sender (the open sandbox, the
    /// shared Building key) is its label before and after, so the label is
    /// its proof. A display name proves nothing for a verified sender: two
    /// principals can bear one name, a revoked member's name can be admitted
    /// again, and a Master or Smaster rename leaves no history, so the one
    /// principal that bears a name today need not be the one that wrote
    /// under it. Such a record is `Unknown`; otherwise two senders could
    /// each be answered with the other's message and have their own dropped.
    pub(in crate::hub) fn legacy_operation_owner(
        scope: &OperationScope,
        legacy: &str,
        record: &Message,
    ) -> LegacyOwner {
        if let Some(writer) = record.sender_principal.as_deref() {
            return if scope.principal.as_deref() == Some(writer) {
                LegacyOwner::Sender
            } else {
                LegacyOwner::Other
            };
        }
        if scope.principal.is_none() || legacy.starts_with("mb:") {
            LegacyOwner::Sender
        } else {
            LegacyOwner::Unknown
        }
    }
}
