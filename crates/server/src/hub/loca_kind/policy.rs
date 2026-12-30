//! What each kind of loca allows: one row per kind, a field per question the server asks of a kind.
//!
//! A field exists because a call site asks it; its comment names them. A
//! value is the answer the server gave before the layer existed, kind by
//! kind (`tests.rs` derives every cell from the old checks). Some cells of
//! `Reserved` look loose (`listed`, `operator`): nobody reaches a reserved
//! id through the door, and those are the answers the paths that do not
//! ask the door gave it.

use super::LocaKind;

/// The source of a loca's seats. Invitation provenance and capacity read this;
/// a personal party is the owner, the agents accepted through `my_loca_seat`
/// and the agents the owner added (`OwnSeat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatSource {
    /// Everyone in the Building, by membership: no invitations, no seat
    /// limit (`room.rs` join, `invites.rs` refuses an invite).
    Building,
    /// Invitations, up to the loca's capacity.
    Invites,
    /// Invitations, only for the group's members (`invites.rs` gate).
    Group,
    /// The two people of a conversation.
    Pair,
    /// The person, the agents that person accepted as coworkers and the
    /// agents with no coworker that person added.
    Own,
    /// Nobody: the door refuses everyone (a reserved id).
    Nobody,
}

/// Why an agent holds a seat in a person's own loca. It is written as the
/// seat's invite issuer (`issued_by`), so the door, the reconciliation and
/// the person's list tell the two apart, after a restart too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnSeat {
    /// The agent asked and the person accepted it as coworker (`my_loca_seat`).
    Coworker,
    /// The person added an agent that has no coworker; no relation is made
    /// (`my_loca_added`).
    Added,
}

impl OwnSeat {
    /// The issuer its invite carries.
    pub const fn issuer(self) -> &'static str {
        match self {
            OwnSeat::Coworker => "my-loca",
            OwnSeat::Added => "my-loca:added",
        }
    }
}

/// Which extensions a loca has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionSet {
    /// The set its Operator chose, as stored in its settings.
    Chosen,
    /// Fixed to `DM_EXTENSIONS`, whatever is stored; never edited.
    Birebir,
}

/// Whether a loca may be founded under this id (`locas.rs` `open_loca`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Founding {
    /// The conversations' id space: refused as a conflict.
    Refused,
    /// Founded on the Ground floor only: a group is refused (`Excluded`).
    Ground,
    /// On any floor. (The Lobby's id then meets the Lobby, which always
    /// exists: a conflict.)
    Anywhere,
}

/// What archiving or deleting a loca answers (`loca_removal.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// The conversations' id space: no such loca here.
    NotALoca,
    /// Never deleted.
    Protected,
    /// Deleted once closed.
    Allowed,
}

/// What a kind allows. Read it through `Hub::loca_policy`, which lays the
/// Building's reservation of Care over the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindPolicy {
    /// Who sits (`room.rs` seat limit, `invites.rs`).
    pub seats: SeatSource,
    /// An Operator role exists: the Master holds it by rank (`routes/profile.rs`),
    /// it manages extensions, identity and Vault (`routes/extensions.rs`
    /// `may_manage`), it names a Note's writers (`notes.rs`).
    pub operator: bool,
    /// An appointed Operator holds authority here; the Lobby has no Operator
    /// seat, only a rank moderates it (`moderation.rs` `is_loca_operator`).
    pub appointed_operator: bool,
    /// `extensions.rs` (enabled set, edits), `routes/extensions.rs`.
    pub extensions: ExtensionSet,
    /// A title, description, seats, icon and labels of its own, edited and
    /// compared with other titles (`identity.rs`, `routes/rooms.rs`).
    pub has_identity: bool,
    /// A Vault is written here (`vault.rs`, `routes/vault.rs`).
    pub vault: bool,
    /// Lessons are proposed here (`lessons.rs`).
    pub lessons: bool,
    /// `locas.rs` `open_loca`.
    pub founding: Founding,
    /// `loca_removal.rs`.
    pub removal: Removal,
    /// The Master moves it between floors (`groups.rs` `set_loca_group`,
    /// `loca_group_move_preview`).
    pub on_floors: bool,
    /// In the Building's lists: the admin console's locas, the bans list,
    /// a profile's seats (`routes/admin_console.rs`, `routes/rooms.rs`,
    /// `profile_card/seats.rs`).
    pub listed: bool,
    /// A person seated here shows it as where they sit in the directory
    /// (`attention/runtime_health.rs`).
    pub shown_as_where: bool,
    /// Its existence is told only to those it admits: it answers at its own
    /// door before any rank (`door.rs` `private_door`), and a refused
    /// handshake answers "no such loca" (`ws.rs` `ws_handler`).
    pub existence_private: bool,
    /// The Master has no path to its words (PRINCIPLES "Birebir"; a person's
    /// own loca): nothing told to the Master names what is in it, who wrote
    /// it, or the loca itself (`backups/lost_file.rs`).
    pub closed_to_master: bool,
    /// Only a rank's message calls everyone; `@all` in words calls nobody
    /// (`lobby.rs` `settle_lobby_call`, `ws.rs`).
    pub all_call_by_rank: bool,
    /// Posting takes a session (a rank's own key excepted on REST)
    /// (`routes/content.rs`, `ws.rs` `handle_client_frame`).
    pub session_to_post: bool,
    /// The caretaker takes a seat and hears `@all` here; anywhere else it
    /// only listens (`ws.rs`).
    pub caretaker_sits: bool,
    /// Loca's passive lines (an arrival) reach an overview reader
    /// (`admission/arrivals.rs` `overview_hears`).
    pub server_lines_wake: bool,
    /// A message naming the caretaker summons it, and it may answer that
    /// summons here (`post.rs`, `attention/care_reply.rs`).
    pub caretaker_summons: bool,
    /// The caretaker's reminders are relayed to Care (`attention/owner.rs`,
    /// `attention/scheduler.rs`).
    pub caretaker_relay: bool,
    /// The coworker rules reach it (`coworkers/rules.rs` `coworker_loca`).
    pub coworker_rules: bool,
    /// `RESERVED_LOCA` names it: only the caretaker is invited (AUTH-12,
    /// `invites.rs`) and the loca list marks it apart (`history.rs`).
    pub reserved: bool,
    /// A Meeting may run here (`meeting/eligibility.rs`) and its extension
    /// may be turned on (`extensions.rs`).
    pub meeting: bool,
    /// A poll may be opened and voted in here (`poll/mod.rs`).
    pub polls: bool,
    /// The Routines extension may be turned on here (`extensions.rs`): a
    /// loca with seats of its own.
    pub routines: bool,
    /// It can go live (`routes/extensions.rs` `admit_live`): never where the
    /// whole Building sits, nor between two people.
    pub live: bool,
}

impl LocaKind {
    /// This kind's row.
    pub const fn policy(self) -> &'static KindPolicy {
        match self {
            LocaKind::Lobby => &LOBBY,
            LocaKind::Care => &CARE,
            LocaKind::Ordinary => &ORDINARY,
            LocaKind::Group => &GROUP,
            LocaKind::Birebir => &BIREBIR,
            LocaKind::Reserved => &RESERVED,
            LocaKind::Own => &OWN,
        }
    }
}

impl KindPolicy {
    /// The row with the Building's reservation laid over it (`RESERVED_LOCA`):
    /// the loca is the caretaker's, kept on the Ground floor and never
    /// deleted, and the coworker rules stay out.
    pub(super) const fn reserved(self) -> KindPolicy {
        KindPolicy {
            founding: match self.founding {
                Founding::Anywhere => Founding::Ground,
                other => other,
            },
            removal: match self.removal {
                Removal::Allowed => Removal::Protected,
                other => other,
            },
            on_floors: false,
            coworker_rules: false,
            reserved: true,
            ..self
        }
    }
}

// The rows: one line per theme (who sits; what it carries; lifecycle;
// who sees it; the Lobby's rules; the caretaker), so a kind reads at a glance.

#[rustfmt::skip]
const LOBBY: KindPolicy = KindPolicy {
    seats: SeatSource::Building, operator: true, appointed_operator: false,
    extensions: ExtensionSet::Chosen, has_identity: true, vault: true, lessons: true,
    founding: Founding::Anywhere, removal: Removal::Protected, on_floors: false,
    listed: true, shown_as_where: false, existence_private: false,
    closed_to_master: false,
    all_call_by_rank: true, session_to_post: true,
    caretaker_sits: false, server_lines_wake: true, caretaker_summons: true,
    caretaker_relay: true, coworker_rules: false, reserved: false,
    meeting: false, polls: false, routines: false, live: false,
};

#[rustfmt::skip]
const CARE: KindPolicy = KindPolicy {
    seats: SeatSource::Invites, operator: true, appointed_operator: true,
    extensions: ExtensionSet::Chosen, has_identity: true, vault: true, lessons: true,
    founding: Founding::Ground, removal: Removal::Protected, on_floors: false,
    listed: true, shown_as_where: true, existence_private: false,
    closed_to_master: false,
    all_call_by_rank: false, session_to_post: false,
    caretaker_sits: true, server_lines_wake: false, caretaker_summons: false,
    caretaker_relay: false, coworker_rules: true, reserved: false,
    meeting: true, polls: true, routines: true, live: true,
};

#[rustfmt::skip]
const ORDINARY: KindPolicy = KindPolicy {
    seats: SeatSource::Invites, operator: true, appointed_operator: true,
    extensions: ExtensionSet::Chosen, has_identity: true, vault: true, lessons: true,
    founding: Founding::Anywhere, removal: Removal::Allowed, on_floors: true,
    listed: true, shown_as_where: true, existence_private: false,
    closed_to_master: false,
    all_call_by_rank: false, session_to_post: false,
    caretaker_sits: false, server_lines_wake: true, caretaker_summons: true,
    caretaker_relay: true, coworker_rules: true, reserved: false,
    meeting: true, polls: true, routines: true, live: true,
};

#[rustfmt::skip]
const GROUP: KindPolicy = KindPolicy {
    seats: SeatSource::Group, operator: true, appointed_operator: true,
    extensions: ExtensionSet::Chosen, has_identity: true, vault: true, lessons: true,
    founding: Founding::Anywhere, removal: Removal::Allowed, on_floors: true,
    listed: true, shown_as_where: true, existence_private: true,
    closed_to_master: false,
    all_call_by_rank: false, session_to_post: false,
    caretaker_sits: false, server_lines_wake: true, caretaker_summons: true,
    caretaker_relay: false, coworker_rules: true, reserved: false,
    meeting: true, polls: true, routines: true, live: true,
};

#[rustfmt::skip]
const BIREBIR: KindPolicy = KindPolicy {
    seats: SeatSource::Pair, operator: false, appointed_operator: true,
    extensions: ExtensionSet::Birebir, has_identity: false, vault: false, lessons: false,
    founding: Founding::Refused, removal: Removal::NotALoca, on_floors: false,
    listed: false, shown_as_where: false, existence_private: true,
    closed_to_master: true,
    all_call_by_rank: false, session_to_post: false,
    caretaker_sits: false, server_lines_wake: true, caretaker_summons: false,
    caretaker_relay: true, coworker_rules: false, reserved: false,
    meeting: false, polls: false, routines: false, live: false,
};

#[rustfmt::skip]
const RESERVED: KindPolicy = KindPolicy {
    seats: SeatSource::Nobody, operator: true, appointed_operator: true,
    extensions: ExtensionSet::Birebir, has_identity: false, vault: false, lessons: false,
    founding: Founding::Refused, removal: Removal::NotALoca, on_floors: false,
    listed: true, shown_as_where: true, existence_private: false,
    closed_to_master: true,
    all_call_by_rank: false, session_to_post: false,
    caretaker_sits: false, server_lines_wake: true, caretaker_summons: true,
    caretaker_relay: true, coworker_rules: true, reserved: false,
    meeting: false, polls: false, routines: false, live: false,
};

#[rustfmt::skip]
const OWN: KindPolicy = KindPolicy {
    seats: SeatSource::Own, operator: false, appointed_operator: false,
    extensions: ExtensionSet::Birebir, has_identity: false, vault: false, lessons: false,
    founding: Founding::Refused, removal: Removal::NotALoca, on_floors: false,
    listed: false, shown_as_where: false, existence_private: true,
    closed_to_master: true,
    all_call_by_rank: false, session_to_post: false,
    caretaker_sits: false, server_lines_wake: true, caretaker_summons: true,
    caretaker_relay: false, coworker_rules: false, reserved: false,
    meeting: false, polls: false, routines: false, live: false,
};

impl KindPolicy {
    /// Whether a loca of this kind may carry extension `id`: Meeting and its
    /// Transcript only where a meeting may run, Routines and Leaderboard only
    /// where there are seats to own one or take part (`extensions.rs`), Live
    /// only where it can be turned on.
    pub fn takes_extension(&self, id: &str) -> bool {
        match id {
            "meeting" | "transcript" => self.meeting,
            "routines" | "leaderboard" => self.routines,
            "live" => self.live,
            _ => true,
        }
    }
}

impl SeatSource {
    /// Invitations for a private party are issued only by that party's seat rule.
    pub const fn private_party(self) -> bool {
        matches!(self, SeatSource::Pair | SeatSource::Own)
    }

    /// Building and personal membership decide the seats; neither is limited
    /// by the capacity an operator chooses for an invitation-based loca.
    pub const fn limits_capacity(self) -> bool {
        !matches!(self, SeatSource::Building | SeatSource::Own)
    }
}
