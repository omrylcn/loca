//! Who came: the lines Care shows when someone arrives in the Building.
//!
//! An agent that asks to join has its line when it asks
//! (`announce_join_request`). Someone admitted to the Building has one when
//! a rank (or a Master Agent, for an agent) admits them or approves a
//! person's request, and a Smaster one when
//! they have come in and are known by a name of their own. Each arrival is
//! said once per principal (`care_line`'s `once`), and these lines are
//! passive: they address nobody, and `overview_hears` keeps them out of a
//! Lead's and Live's turns too.

use protocol::MessageKind;

use super::super::{BuildingRole, Hub, MemberRecord, Message};

impl Hub {
    /// Someone became a member: a rank or a Master Agent admitted them (a
    /// person or an agent), or a rank approved a person's join request (an
    /// agent's request has its own line already).
    pub(in crate::hub) fn announce_admitted(&self, member: &MemberRecord) {
        let who = member.principal_id.as_deref().unwrap_or(&member.id);
        self.care_line(
            |_| None,
            format!(
                "{} ({}) joined the Building — {}.",
                shown(&member.name),
                member.kind,
                admitted_by(&member.admitted_by)
            ),
            Some(&format!("arrival:{who}")),
        );
    }

    /// A Smaster came in: called where a sign-in succeeded (a session was
    /// recorded, `POST /sessions`) and where a Smaster set their own name
    /// (`PUT /profile`). Said once per person, and only by a name of their
    /// own: a code minted without one wears a placeholder
    /// (`unnamed_smaster_name`) until its holder chooses one, so the line
    /// waits for that. A refused use of the code (a door it does not open, a
    /// session that could not be recorded) never gets here. A Smaster who
    /// had come in before this Building announced arrivals is no arrival
    /// (`Store::smaster_was_already_in`).
    pub fn note_smaster_arrival(&self, principal_id: &str) {
        let Some(person) = self.store.active_principal(principal_id) else {
            return;
        };
        if person.role != BuildingRole::Smaster
            || is_unnamed_smaster(&person.display_name)
            || self.store.smaster_was_already_in(principal_id)
        {
            return;
        }
        self.care_line(
            |_| None,
            format!(
                "{} (Smaster) came in for the first time — given the rank by the Master.",
                shown(&person.display_name)
            ),
            Some(&format!("arrival:{principal_id}")),
        );
    }

    /// `note_smaster_arrival` for the principal a just-recorded session is
    /// bound to.
    pub fn note_arrival_with_session(&self, session_token: &str) {
        if let Some(principal) = self
            .session_identity(Some(session_token))
            .and_then(|session| session.principal_id)
        {
            self.note_smaster_arrival(&principal);
        }
    }

    /// The name a Smaster code minted without one wore until its holder
    /// chose theirs at sign-in. A key with no name is a free key now, which
    /// makes nobody; such placeholders remain only in Buildings that made
    /// them before, and the tests make them to stand for those.
    #[cfg(test)]
    pub fn unnamed_smaster_name(&self) -> String {
        format!("{UNNAMED}{:04x}", self.now() & 0xffff)
    }

    /// Does the overview of `room` (Live, or `name` as its Lead) bring
    /// `message` to a mentions socket? Everything, except a passive server
    /// line (addressed to nobody): Care's (an arrival) are for the ranks to
    /// read, and one that replies to a message (an option added to a poll)
    /// marks that message's change on the page. Neither is a model's turn.
    /// The kit keeps the same rule for what it recovers after an outage
    /// (`listen_addressing.py` `is_passive_line`).
    pub fn overview_hears(&self, room: &str, name: &str, message: &Message) -> bool {
        let passive = message.sender == "loca"
            && message.kind == MessageKind::Announce
            && message.target.is_none()
            && (message.reply_to.is_some() || !self.loca_policy(room).server_lines_wake);
        !passive && (self.is_live(room) || self.is_lead(room, name))
    }
}

const UNNAMED: &str = "yeni-";

/// Is this the placeholder `unnamed_smaster_name` gives?
fn is_unnamed_smaster(name: &str) -> bool {
    name.strip_prefix(UNNAMED)
        .is_some_and(|tail| tail.len() == 4 && tail.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A name inside a server line, as plain text: in code quotes, so the page
/// renders no emphasis or link from it, and with no `@`, so it calls nobody.
fn shown(name: &str) -> String {
    format!("`{}`", name.replace('`', "'").replace('@', "＠"))
}

/// Who admitted a member, from the record `RequestAuthority::
/// invitation_issuer` wrote, read as the call dialog reads it.
fn admitted_by(by: &str) -> String {
    match (by, by.split_once(':')) {
        ("master", _) => "admitted by the Master".into(),
        ("master-console", _) => "admitted at the Master desk".into(),
        (_, Some(("master-agent", agent))) => {
            format!("admitted by {} (Master Agent)", shown(agent))
        }
        (_, Some((_, smaster))) if super::super::invite_issuer_rank(by) == 2 => {
            format!("admitted by {} (Smaster)", shown(smaster))
        }
        _ => format!("admitted by {}", shown(by)),
    }
}
