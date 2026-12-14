//! The session a room socket enters with: one taken for another loca is set
//! aside when this loca's own invite came with it.
use super::WsCredentials;
use crate::hub::{self, Hub};
use axum::http::StatusCode;

impl WsCredentials {
    /// A session opens only the loca it was taken for, and a kit presented
    /// its one kept session at every loca. A floor loca refused it as if it
    /// did not exist (404), so the agent never renewed and stayed out with a
    /// valid seat. Beside this loca's own invite such a session is set
    /// aside, for the door and for every later check of this socket: the
    /// invite decides, as when no session is sent. Without that invite
    /// nothing changes: a floor loca still sees nothing.
    pub(super) fn door_session(
        &mut self,
        hub: &Hub,
        room: &str,
    ) -> Result<Option<hub::SessionIdentity>, (StatusCode, &'static str)> {
        let identity = hub.session_identity(self.session.as_deref());
        if self.session.is_some() && identity.is_none() {
            return Err((StatusCode::UNAUTHORIZED, "invalid session token"));
        }
        let elsewhere = identity
            .as_ref()
            .and_then(|s| s.loca.as_deref())
            .is_some_and(|scope| scope != room);
        let own_invite = self
            .invite
            .as_deref()
            .is_some_and(|token| hub.invite_for(room, Some(token)).is_some());
        if elsewhere && own_invite {
            self.session = None;
            return Ok(None);
        }
        Ok(identity)
    }
}
