//! A held message as its approver reads it: the hold, the loca it waits in, and how many would read it there.

use std::collections::BTreeSet;

use protocol::{Attachment, Hold, HoldReaders, MessageKind, PostMessage, SenderType};

use super::OUTBOX_HOLD_MS;
use crate::hub::{Hub, LocaKind};
use crate::store::outbox::HoldRow;
use crate::sync::RecoverMutex;

/// A loca kind as the hold names it.
fn kind_word(kind: LocaKind) -> &'static str {
    match kind {
        LocaKind::Lobby => "lobby",
        LocaKind::Care => "care",
        LocaKind::Ordinary => "ordinary",
        LocaKind::Group => "group",
        LocaKind::Birebir => "birebir",
        LocaKind::Own => "own",
        LocaKind::Reserved => "reserved",
    }
}

/// The attachments a hold stored, while it waits.
pub(super) fn held_attachments(row: &HoldRow) -> Vec<Attachment> {
    let Some(json) = row.attachments.as_deref() else {
        return Vec::new();
    };
    serde_json::from_str(json).unwrap_or_else(|error| {
        tracing::error!(%error, hold = row.id, "a held message's files are unreadable");
        Vec::new()
    })
}

/// The post a hold stored, while it waits.
pub(super) fn held_body(row: &HoldRow) -> Option<PostMessage> {
    let json = row.body.as_deref()?;
    serde_json::from_str(json)
        .inspect_err(|error| tracing::error!(%error, hold = row.id, "a held message is unreadable"))
        .ok()
}

impl Hub {
    /// `row` as its approver reads it; `head` when it is first in its line.
    pub(in crate::hub) fn outbox_hold_view(&self, row: &HoldRow, head: bool) -> Hold {
        let body = held_body(row);
        let reply_to = body.as_ref().and_then(|b| b.reply_to);
        let reply_to_sender = reply_to.and_then(|id| {
            self.store
                .message_owner_kind(&row.room, id)
                .inspect_err(|error| tracing::warn!(%error, "replied-to message not read"))
                .ok()
                .flatten()
                .map(|(owner, _)| owner)
        });
        Hold {
            id: row.id,
            room: row.room.clone(),
            room_title: self.loca_label(&row.room),
            room_kind: kind_word(self.loca_kind(&row.room)).to_string(),
            agent: self.outbox_name(&row.agent_principal),
            agent_principal: row.agent_principal.clone(),
            state: row.state.clone(),
            text: body.as_ref().map(|b| b.text.clone()),
            target: body.as_ref().and_then(|b| b.target.clone()),
            reply_to,
            reply_to_sender,
            kind: body.as_ref().map_or(MessageKind::Say, |b| b.kind),
            attachments: held_attachments(row),
            readers: self.outbox_readers(&row.room, &row.agent_principal),
            text_len: row.text_len,
            attachment_count: row.attachment_count,
            created_at: row.created_at,
            expires_at: row.created_at + OUTBOX_HOLD_MS,
            decided_by: row.decided_by.as_deref().map(|by| self.outbox_name(by)),
            decided_at: row.decided_at,
            message_id: row.message_id,
            head,
            judge: self.outbox_judge_view(row),
        }
    }

    /// Who other than `agent` sits in `room` now, by kind: the two sides of
    /// a Birebir, every member in the Lobby, the owner and the seats of
    /// any other loca. Shown to the approver only, as a count.
    fn outbox_readers(&self, room: &str, agent: &str) -> HoldReaders {
        let mut principals: BTreeSet<String> = BTreeSet::new();
        match self.loca_kind(room) {
            LocaKind::Birebir => {
                if let Some(dm) = self.dm(room) {
                    principals.extend([dm.a, dm.b]);
                }
            }
            LocaKind::Lobby => {
                principals.extend(self.store.active_principals().into_iter().map(|p| p.id));
            }
            _ => {
                let members: Vec<String> = self
                    .invites
                    .lock_or_recover()
                    .values()
                    .filter(|invite| invite.room == room)
                    .map(|invite| invite.member_id.clone())
                    .collect();
                principals.extend(members.iter().filter_map(|m| self.member_principal(m)));
                if let Ok(Some(own)) = self.store.my_loca_record(room) {
                    principals.insert(own.owner);
                }
            }
        }
        principals.remove(agent);
        let mut readers = HoldReaders::default();
        for principal in principals {
            match self.store.active_principal(&principal).map(|p| p.kind) {
                Some(SenderType::User) => readers.people += 1,
                Some(SenderType::Agent) => readers.agents += 1,
                None => {}
            }
        }
        readers
    }
}
