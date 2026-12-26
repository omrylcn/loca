//! The mint: the write that makes a seat's invite, alone or with the loca's line about it, and its delivery.
//!
//! Every new invite passes [`Hub::mint_seat`], under the invite lock
//! (`member_lifecycle`) with the seat's own checks (`invite_seat`), so two
//! calls cannot both take the last seat. It reads no store: whether the
//! member is suspended or the loca sealed is asked inside the write's own
//! transaction (`Store::issue_invite`), which lets an accepted Meeting call
//! mint under the `audio` lock (MEET-11, DATA-10).
use protocol::{Message, MessageKind, ServerFrame};

use super::super::{
    Hub, InviteError, InviteRecord, LobbyEvent, MemberRecord, RecoverMutex, Room, HISTORY_LIMIT,
};

impl Hub {
    /// Give `member` a seat in `room`: the invite's record, and the invite
    /// itself, handed over once. `said`, when given, is a server line of the
    /// loca written in the invite's transaction: both are there, or neither.
    /// Such a seat follows an answer, not a rank's press, so a ban or a mute
    /// there since it was asked for is found here, under the lock it takes:
    /// `NotInGroup`.
    pub(in crate::hub) fn mint_seat(
        &self,
        member: &MemberRecord,
        room: &str,
        issued_by: &str,
        said: Option<String>,
    ) -> Result<(InviteRecord, String), InviteError> {
        // The seat's checks and the write below share the invite lock: two
        // concurrent calls (or a call racing a group move) cannot each pass a
        // check and then both mint.
        let lifecycle = self.member_lifecycle.lock_or_recover();
        self.invite_seat(member, room)?;
        if said.is_some() && self.kept_out_of_meeting(room, &member.name) {
            return Err(InviteError::NotInGroup);
        }
        let invite = self.new_invite_token();
        let inv = InviteRecord::issued(
            &invite,
            room,
            &member.id,
            // Snapshot for the audit trail — identity lives in the membership.
            &member.name,
            &member.kind,
            self.now(),
            issued_by,
        );
        match said {
            None => self.add_invite_locked(inv.clone(), &invite),
            Some(text) => self.add_invite_said(inv.clone(), &invite, text),
        }
        .map_err(|_| InviteError::Storage)?;
        // Wake an already-running agent in the building lobby. Failure only
        // means nobody is listening at this instant; the invite is sent again
        // on their next Lobby connect while its delivery copy is held (until
        // its first use, or 24 hours after issue). Sent under the invite
        // lock, so a re-issue or revoke of this seat cannot slip in between
        // the mint and its delivery: the Lobby bus carries one seat's invites
        // in the order they became live (see `reissue_invite`).
        let _ = self.lobby_tx.send(LobbyEvent::Called {
            member: member.id.clone(),
            room: inv.room.clone(),
            token: invite.clone(),
        });
        drop(lifecycle);
        Ok((inv, invite))
    }

    /// `add_invite` for a caller that already holds the invite lock
    /// (`member_lifecycle`), which is not re-entrant. `invite` is the invite
    /// `inv` was derived from, in hand only at its mint.
    pub(in crate::hub) fn add_invite_locked(
        &self,
        inv: InviteRecord,
        invite: &str,
    ) -> rusqlite::Result<()> {
        self.may_add_invite(&inv)?;
        self.store.issue_invite(&inv, invite)?;
        self.keep_invite(inv, invite);
        Ok(())
    }

    /// The same, with a line in the loca. A write that reported a failure
    /// may have landed: both rows are taken out again, so a restart finds no
    /// seat nobody was given.
    fn add_invite_said(
        &self,
        inv: InviteRecord,
        invite: &str,
        text: String,
    ) -> rusqlite::Result<()> {
        self.may_add_invite(&inv)?;
        let mut rooms = self.rooms.lock_or_recover();
        let room = rooms
            .get_mut(&inv.room)
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let line = self.call_line(&inv.room, room, text, None);
        if let Err(error) = self.store.issue_invite_said(&inv, invite, &line) {
            if let Err(error) = self.store.forget_seat_said(&inv, &line) {
                tracing::error!(%error, room = %inv.room, "a seat refused may have left its invite: a restart would find it");
            }
            return Err(error);
        }
        room.show_server_line(line);
        drop(rooms);
        self.keep_invite(inv, invite);
        Ok(())
    }

    fn may_add_invite(&self, inv: &InviteRecord) -> rusqlite::Result<()> {
        if !inv.member_id.is_empty() && !self.members.lock_or_recover().contains_key(&inv.member_id)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if self.is_deleted(&inv.room) {
            return Err(rusqlite::Error::InvalidParameterName(
                "room is permanently sealed".into(),
            ));
        }
        Ok(())
    }

    /// Every invite minted here is handed over on the member's Lobby, so it
    /// keeps its delivery copy until its first use or deadline.
    fn keep_invite(&self, inv: InviteRecord, invite: &str) {
        self.invites
            .lock_or_recover()
            .insert(inv.secret_hash.clone(), inv);
        self.hold_delivery(invite);
    }

    /// A `call` line of `loca` (CALL-3), stamped after the loca's last
    /// message; `meeting` is the start of a meeting that had a transcript.
    pub(in crate::hub) fn call_line(
        &self,
        room: &str,
        r: &Room,
        text: String,
        meeting: Option<u64>,
    ) -> Message {
        let mut line = self.loca_line(room, None, text);
        line.kind = MessageKind::Call;
        line.meeting = meeting;
        line.ts = self.next_condition_generation(self.now(), r.last_msg_ms);
        line
    }
}

impl Room {
    /// A line of the server's, once it is stored: into the history, and to
    /// everyone here.
    pub(in crate::hub) fn show_server_line(&mut self, line: Message) {
        self.history.push(line.clone());
        if self.history.len() > HISTORY_LIMIT {
            let overflow = self.history.len() - HISTORY_LIMIT;
            self.history.drain(0..overflow);
        }
        let _ = self.tx.send(ServerFrame::Msg { message: line });
    }
}
