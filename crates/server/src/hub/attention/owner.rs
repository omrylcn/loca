//! Single-owner selection for manual Attention and automated Care delivery.

use std::collections::{HashMap, HashSet};

use protocol::{AttentionAudience, CareSignal, ReminderRecipient};

use super::super::{Hub, Room};
use crate::sync::RecoverMutex;

impl Hub {
    /// The canonical recipient set for an `Everyone` reminder: `(principal_id,
    /// display_name)` derived from the room's ACTIVE invites (invites) whose
    /// building membership is still live. This is the persistent roster — it
    /// includes members who are currently offline (they are absent from the
    /// in-memory seat map, which `leave` clears at zero connections). Rules
    /// (see the multi-recipient spec): only invites for THIS room; an invite is
    /// skipped when its building membership is gone (revoked); the set is
    /// deduped by the safe canonical `principal_id`, never by display name (two
    /// principals may share a name) nor by a secret invite/member token. The
    /// `principal_id` is a stable non-secret id used internally (e.g. in the
    /// per-member attention id); the display name is what the UI shows.
    /// `Some(roster)` only when EVERY active member resolves to a principal;
    /// `None` when any does not (a roster inconsistency). The caller must treat
    /// `None` as all-or-nothing — emit no attention for the generation and leave
    /// the care mark untouched so the scheduler retries — never a partial
    /// "Everyone" that looks complete to the operator.
    pub(in crate::hub) fn everyone_recipients(&self, room: &str) -> Option<Vec<(String, String)>> {
        // Collect (principal, display_name) under the invite/member locks:
        // the membership record holds the principal it was bound to. The
        // invites→members ordering stays short and is never nested with a
        // store or rooms lock.
        let pairs: Vec<(Option<String>, String)> = {
            let invites = self.invites.lock_or_recover();
            let members = self.members.lock_or_recover();
            invites
                .values()
                .filter(|invite| invite.room == room && !invite.member_id.is_empty())
                .filter_map(|invite| {
                    members.get(&invite.member_id).map(|membership| {
                        (membership.principal_id.clone(), membership.name.clone())
                    })
                })
                .collect()
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (principal_id, display_name) in pairs {
            let Some(principal_id) = principal_id else {
                // An active invite backed by a live membership must resolve to a
                // principal (add_member mints one at admission). If it does not,
                // the roster is inconsistent: abort the whole generation rather
                // than shrink "Everyone" to a partial audience that looks
                // complete, and never fabricate a name/token identity. Only the
                // public display name is logged.
                tracing::error!(
                    room = %room,
                    member = %display_name,
                    "Everyone roster inconsistency: an active member has no resolvable principal; aborting this reminder generation"
                );
                return None;
            };
            if seen.insert(principal_id.clone()) {
                out.push((principal_id, display_name));
            }
        }
        // Deterministic order so the fan-out and its tests are stable.
        out.sort();
        Some(out)
    }

    /// True while `principal_id` still holds an active invite for `room` backed by
    /// a live building membership — the delivery-time re-check so a reminder
    /// pending for someone whose invite/membership was revoked after the snapshot
    /// is never delivered.
    pub(in crate::hub) fn everyone_recipient_active(&self, room: &str, principal_id: &str) -> bool {
        let invites = self.invites.lock_or_recover();
        let members = self.members.lock_or_recover();
        invites
            .values()
            .filter(|invite| invite.room == room && !invite.member_id.is_empty())
            .filter_map(|invite| members.get(&invite.member_id))
            .any(|member| member.principal_id.as_deref() == Some(principal_id))
    }

    pub(in crate::hub) fn care_owner(
        &self,
        rooms: &HashMap<String, Room>,
        room_name: &str,
    ) -> Option<String> {
        let room = rooms.get(room_name)?;
        // Transport presence alone is not enough: a dead wake bridge used to
        // keep the recipient green and swallow care for hours. The operator
        // may address Reminders to the dynamic room lead or one exact person;
        // either is used only while its independently supervised adapter is
        // healthy. Loca-care remains the single availability fallback.
        let mut candidates = match &room.settings.care_recipient {
            ReminderRecipient::Lead => room.settings.lead.clone().into_iter().collect(),
            ReminderRecipient::Person { name } => vec![name.clone()],
            ReminderRecipient::All => {
                let mut names: Vec<String> = room
                    .members
                    .values()
                    .filter(|(_, _, count)| !count.is_empty())
                    .map(|(name, _, _)| name.clone())
                    .collect();
                names.sort();
                names.dedup();
                if let Some(lead) = room.settings.lead.as_ref() {
                    names.retain(|name| name != lead);
                    names.insert(0, lead.clone());
                }
                names
            }
        };
        for recipient in candidates.drain(..) {
            if room
                .members
                .values()
                .any(|(name, _, count)| name == &recipient && !count.is_empty())
                && self
                    .runtime_health_for(&recipient)
                    .is_some_and(|runtime| runtime.ready)
            {
                return Some(recipient);
            }
        }
        // The fallback is a caretaker by identity (`caretakers.rs`), seated
        // in its home loca with a healthy runtime; the first by name when
        // there are several.
        let home = rooms.get(self.home_room.as_str())?;
        self.live_caretaker_names().into_iter().find(|caretaker| {
            home.members
                .values()
                .any(|(name, _, count)| name == caretaker && !count.is_empty())
                && self
                    .runtime_health_for(caretaker)
                    .is_some_and(|runtime| runtime.ready)
        })
    }
    /// Re-home a caretaker relay so the delivered envelope's room matches the
    /// caretaker's home loca (the socket it is delivered on), preserving the
    /// true origin in `source_room`. Only the caretaker fallback is relayed
    /// home; every other owner is delivered in its own room, so its envelope is
    /// left untouched and `source_room` stays empty (origin == delivery room).
    pub(in crate::hub) fn rehome_caretaker_signal(
        &self,
        signal: &mut CareSignal,
        source_room: &str,
    ) {
        // A group loca's reminders are never re-homed to Care, nor a person's own
        // loca's: a reminder carries the loca's last several messages, not one
        // message that asked for the caretaker. (A message that names it arrives
        // alone as a summons: post.rs.) The rooms are held here.
        if self.caretaker_owns(signal.owner.as_deref())
            && self.loca_policy(source_room).caretaker_relay
        {
            signal.source_room = source_room.to_string();
            signal.room = self.home_room.as_ref().clone();
        }
    }
    /// Does the caretaker `caretaker` (proven by its identity, `caretakers.rs`)
    /// own attention `id` of `room`? Its owner is recorded by the name the
    /// caretaker wears.
    pub fn caretaker_owns_attention(
        &self,
        room: &str,
        id: &str,
        caretaker: &crate::store::MemberRecord,
    ) -> bool {
        let actor = caretaker.name.as_str();
        self.caretaker(&caretaker.id).is_some()
            && self
                .rooms
                .lock_or_recover()
                .get(room)
                .and_then(|room| room.attentions.get(id))
                .is_some_and(|attention| attention.owner.as_deref() == Some(actor))
    }
    pub(in crate::hub) fn resolve_attention_owner(
        &self,
        room: &Room,
        audience: &AttentionAudience,
    ) -> Option<(String, Vec<String>)> {
        match audience {
            AttentionAudience::Lead => room
                .settings
                .lead
                .clone()
                .map(|lead| (lead.clone(), vec![lead])),
            AttentionAudience::Person { name } => {
                let name = name.trim().to_string();
                (!name.is_empty()).then(|| (name.clone(), vec![name]))
            }
            AttentionAudience::Group { names } => {
                let mut names: Vec<String> = names
                    .iter()
                    .map(|name| name.trim().to_string())
                    .filter(|name| !name.is_empty())
                    .collect();
                names.sort();
                names.dedup();
                let owner = names
                    .iter()
                    .find(|name| {
                        let seated = room.members.values().any(|(member, _, connections)| {
                            member == *name && !connections.is_empty()
                        });
                        seated
                            && self
                                .runtime_health_for(name)
                                .is_some_and(|runtime| runtime.ready)
                    })
                    .or_else(|| names.first())?
                    .clone();
                Some((owner, names))
            }
        }
    }
}
