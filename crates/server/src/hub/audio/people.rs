//! Who a socket's session is on the audio channel, and whether two people may call: read three-state, never a store error read as "no".
//!
//! Every Birebir and Meeting check of a person starts here (`read.rs`),
//! always without the `audio` lock (`seen.rs`, `meeting/ask.rs`). A `No`
//! closes a socket or ends a call; an `Unread` never does.
use super::super::{Hub, PrincipalIdentity, SenderType, SessionIdentity};
use super::{yes, AudioPeer, Read};

impl Hub {
    /// The principal's stored kind is authoritative; even an admin session
    /// or spoofed user query cannot turn an agent into a human.
    /// A store that cannot answer is `Unread`, never "not a human"
    /// (`audio/read.rs`).
    pub(crate) fn audio_human(&self, token: &str) -> Read<(SessionIdentity, PrincipalIdentity)> {
        let session = yes!(Read::of("a session", self.session_read(token)));
        let Some(id) = session.principal_id.clone() else {
            return Read::No;
        };
        let principal = yes!(Read::of("a person", self.store.active_principal_read(&id)));
        Read::Yes((session, principal)).filter(|(session, principal)| {
            principal.kind == SenderType::User && session.kind == SenderType::User
        })
    }
    /// The two people of the Birebir `room`, the sender first. Everything is
    /// read three-state, and nothing is read twice: the conversation is
    /// read-only exactly when one of its two people is no longer active,
    /// which the two reads here answer (`dm_read_only` asked it again
    /// through a reader that took an error for "gone", review 4 M1); and
    /// its door, for a person read as a human of the pair, is the pair door
    /// that `dm.other` has answered (coworker rules bind agents only), so
    /// the shared door is not asked.
    pub(super) fn audio_pair(&self, token: &str, room: &str) -> Read<(AudioPeer, AudioPeer)> {
        let (session, actor) = yes!(self.audio_human(token));
        if session.loca.as_deref().is_some_and(|only| only != room) || !self.is_writable(room) {
            return Read::No;
        }
        let Some(other) = self
            .dm(room)
            .and_then(|dm| dm.other(&actor.id).map(str::to_string))
        else {
            return Read::No;
        };
        let peer = yes!(
            Read::of("the other person", self.store.active_principal_read(&other))
                .filter(|peer| peer.kind == SenderType::User)
        );
        Read::Yes((
            AudioPeer {
                principal_id: actor.id,
                name: actor.display_name,
            },
            AudioPeer {
                principal_id: peer.id,
                name: peer.display_name,
            },
        ))
    }
}
