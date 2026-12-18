//! Runtime readiness policy and its read-only Building projection.

use super::super::{Hub, RuntimeRecord};
use crate::sync::RecoverMutex;

impl Hub {
    fn runtime_record_ready(&self, record: &RuntimeRecord) -> bool {
        let now = (self.now_ms)();
        if now.saturating_sub(record.seen_at) > Self::RUNTIME_SEEN_TTL_MS {
            return false;
        }
        match record.wake.as_str() {
            "IDLE" => true,
            "OK" => {
                record.ack != "PENDING"
                    || now.saturating_sub(record.progress_at) <= Self::RUNTIME_ACK_GRACE_MS
            }
            "RUNNING" => now.saturating_sub(record.progress_at) <= Self::RUNTIME_WAKE_GRACE_MS,
            _ => false,
        }
    }
    pub(in crate::hub) fn runtime_health_for(&self, name: &str) -> Option<protocol::RuntimeHealth> {
        let record = self.runtime_health.lock_or_recover().get(name).cloned()?;
        Some(protocol::RuntimeHealth {
            wake: record.wake.clone(),
            ack: record.ack.clone(),
            delivery_id: record.delivery_id.clone(),
            attention_id: record.attention_id.clone(),
            stored: record.stored,
            accepted: record.accepted,
            first_response: record.first_response,
            final_response: record.final_response,
            turn_completed: record.turn_completed,
            seen_at: record.seen_at,
            progress_at: record.progress_at,
            ready: self.runtime_record_ready(&record),
            profile: record.profile.clone(),
        })
    }
    /// A runtime profile worth keeping: each value one short lowercase word.
    /// Anything else is dropped, never shown.
    fn runtime_profile_valid(profile: &protocol::RuntimeProfile) -> bool {
        let word = |value: &str| {
            (1..=32).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        word(&profile.runtime)
            && profile.sandbox.as_deref().is_none_or(word)
            && profile.approval.as_deref().is_none_or(word)
    }
    /// A heartbeat without a profile (the hub's own tests).
    #[cfg(test)]
    pub fn report_runtime_health(
        &self,
        name: &str,
        update: protocol::RuntimeHealthUpdate,
    ) -> Option<protocol::RuntimeHealth> {
        self.report_runtime(name, update, None)
    }
    /// `report_runtime_health` with the runtime's profile beside it; an
    /// invalid profile is dropped and the heartbeat still counts.
    pub fn report_runtime(
        &self,
        name: &str,
        update: protocol::RuntimeHealthUpdate,
        profile: Option<protocol::RuntimeProfile>,
    ) -> Option<protocol::RuntimeHealth> {
        let profile = profile.filter(Self::runtime_profile_valid);
        const STATES: &[&str] = &[
            "IDLE",
            "RUNNING",
            "OK",
            "FAILED",
            "RESTARTING",
            "MANUAL",
            "UNVERIFIED",
        ];
        if !STATES.contains(&update.wake.as_str())
            || !["IDLE", "PENDING", "OK", "UNVERIFIED"].contains(&update.ack.as_str())
            || update
                .delivery_id
                .as_ref()
                .is_some_and(|value| value.len() > 200)
            || update
                .attention_id
                .as_ref()
                .is_some_and(|value| value.len() > 300)
        {
            return None;
        }
        let now = (self.now_ms)();
        let mut health = self.runtime_health.lock_or_recover();
        let changed = health.get(name).is_none_or(|old| {
            old.wake != update.wake
                || old.ack != update.ack
                || old.delivery_id != update.delivery_id
                || old.attention_id != update.attention_id
                || old.stored != update.stored
                || old.accepted != update.accepted
                || old.first_response != update.first_response
                || old.final_response != update.final_response
                || old.turn_completed != update.turn_completed
        });
        // A runtime its rosters show away comes back to the table now, not
        // at the next sweep (`roster.rs`).
        let was_stale = health.get(name).is_some_and(|old| old.roster_stale);
        let progress_at = if changed {
            now
        } else {
            health.get(name).map(|old| old.progress_at).unwrap_or(now)
        };
        let record = RuntimeRecord {
            wake: update.wake,
            ack: update.ack,
            delivery_id: update.delivery_id,
            attention_id: update.attention_id,
            stored: update.stored,
            accepted: update.accepted,
            first_response: update.first_response,
            final_response: update.final_response,
            turn_completed: update.turn_completed,
            seen_at: now,
            progress_at,
            profile,
            roster_stale: false,
        };
        health.insert(name.to_string(), record);
        drop(health);
        if was_stale {
            self.announce_rosters_of(&[name.to_string()]);
        }
        self.runtime_health_for(name)
    }
    /// Everyone the building knows: who they are, which locas they sit in, and
    /// whether they are connected right now.
    ///
    /// This is what makes "call someone in" possible from the UI. Until now the
    /// server only knew who was *in a room*; a member with no seat was
    /// invisible, so the master had nobody to pick from and every invitation
    /// started from scratch — mint a token, hand it over, run setup.
    /// `residents` as a viewer may read it: people are listed, but a group
    /// loca the viewer cannot enter is never named as where someone sits.
    pub fn residents_for(&self, viewer: &crate::hub::RequestAuthority) -> Vec<protocol::Resident> {
        let mut hidden = self.group_locas_hidden_from(viewer);
        // A rank may know a pair exists, but its operational activity is not
        // part of another person's public Building presence.
        hidden.extend(self.dms.lock_or_recover().keys().cloned());
        hidden.extend(
            self.store
                .my_locas()
                .unwrap_or_default()
                .into_iter()
                .map(|l| l.room),
        );
        let mut residents = self.residents();
        if !hidden.is_empty() {
            for resident in &mut residents {
                resident.locas.retain(|room| !hidden.contains(room));
                if let Some(runtime) = resident.runtime.as_mut() {
                    let private_id = |id: &str| {
                        hidden.iter().any(|room| {
                            id.starts_with(&format!("{room}:")) || id.contains(&format!(":{room}:"))
                        })
                    };
                    if runtime.attention_id.as_deref().is_some_and(private_id) {
                        runtime.attention_id = None;
                    }
                    if runtime.delivery_id.as_deref().is_some_and(private_id) {
                        runtime.delivery_id = None;
                    }
                }
            }
        }
        residents
    }

    pub fn residents(&self) -> Vec<protocol::Resident> {
        use std::collections::BTreeMap;
        let mut by_name: BTreeMap<String, protocol::Resident> = BTreeMap::new();

        // Membership IS residency — the list starts here and nothing below
        // adds a name to it. An invite or a live connection can decorate a
        // member with locas/online, but it cannot make someone a resident;
        // that used to happen and it blurred "known to the building" into
        // "was once handed a token", which is how ghosts were born.
        for m in self.members.lock_or_recover().values() {
            let membership_id = m.id.clone();
            by_name.insert(
                m.name.clone(),
                protocol::Resident {
                    suspended: self.member_suspended(&m.id),
                    online: self.lobby_is_online(&membership_id),
                    membership_id: Some(membership_id),
                    name: m.name.clone(),
                    kind: m.kind.clone(),
                    locas: Vec::new(),
                    runtime: self.runtime_health_for(&m.name),
                    runtime_stale: m.kind == "agent" && self.runtime_stale(&m.name),
                    kit_version: None,
                    joined_at: Some(m.joined_at),
                },
            );
        }

        // Invites say where a member currently sits.
        // A direct message, and a person's own loca, are nobody else's
        // business: neither ever shows as "where" (both live in the `bb-` space).
        for inv in self.invites.lock_or_recover().values() {
            if !self.loca_policy(&inv.room).shown_as_where {
                continue;
            }
            if let Some(e) = by_name.get_mut(&inv.name) {
                if !e.locas.contains(&inv.room) {
                    e.locas.push(inv.room.clone());
                }
            }
        }

        // A live connection lights a member up — members only; the master and
        // watchers are the building's own, not residents.
        let rooms = self.rooms.lock_or_recover();
        for (room, r) in rooms.iter() {
            // The Lobby room is where one waits, not a loca one sits in: a
            // member there is online, and "where" stays empty (Lobby).
            let private = !self.loca_policy(room).shown_as_where;
            for (name, _, _) in r.members.values() {
                if let Some(e) = by_name.get_mut(name) {
                    e.online = true;
                    if !private && !e.locas.contains(room) {
                        e.locas.push(room.clone());
                    }
                }
            }
        }

        drop(rooms);
        let mut residents: Vec<protocol::Resident> = by_name.into_values().collect();
        self.add_kit_versions(&mut residents);
        residents
    }
}
