//! Bounded, condition-based Reminder scheduling and Care publication.

use std::collections::HashMap;

use protocol::{
    Attention, AttentionAudience, AttentionStatus, CareReason, CareSignal, GoalStatus,
    ReminderRecipient, ReminderState, ServerFrame, Task, TaskStatus,
};

use super::super::{CareDraft, CareMark, Hub, Room};
use super::continuity;
use crate::sync::RecoverMutex;

impl Hub {
    pub(in crate::hub) fn goal_caretaker_subject(subject: &mut String, escalated: bool) {
        subject.push_str(if escalated {
            " · Lead remains unavailable · operator review needed"
        } else {
            " · Lead unavailable · loca-care holding continuity"
        });
    }

    /// `caretaker_owns`: the reminder fell back to the caretaker.
    pub(in crate::hub) fn reminder_state(
        caretaker_owns: bool,
        attempt: u32,
        escalated: bool,
    ) -> ReminderState {
        if caretaker_owns {
            ReminderState::Stalled
        } else if escalated || attempt > 1 {
            ReminderState::Overdue
        } else {
            ReminderState::Running
        }
    }

    pub(in crate::hub) fn make_care_signal(
        &self,
        room_name: &str,
        room: &Room,
        draft: CareDraft,
    ) -> CareSignal {
        let context_len = room.settings.care_context_messages as usize;
        let start = room.history.len().saturating_sub(context_len);
        // A reminder that fell back to the caretaker, known by its principal
        // when it has one, else by the label a caretaker wears now.
        let caretaker = match draft.owner_principal_id.as_deref() {
            Some(principal) => self.caretaker_by_principal(principal).is_some(),
            None => self.caretaker_owns(draft.owner.as_deref()),
        };
        let state = Self::reminder_state(caretaker, draft.attempt, draft.escalated);
        let mut subject = draft.subject;
        if caretaker && draft.reason == CareReason::GoalReminder {
            Self::goal_caretaker_subject(&mut subject, draft.escalated);
        }
        let mut signal = CareSignal {
            // One id per delivery attempt. Condition identity belongs to
            // attention_id; timestamps/reasons are not unique enough for an
            // outbox primary key when two conditions fire in the same ms.
            id: Self::secure_token("delivery_", 16),
            attention_id: format!("attention:{room_name}:{}", draft.attention_key),
            room: room_name.to_string(),
            source_room: String::new(),
            reason: draft.reason,
            // An Everyone per-member signal (owner_principal_id set) is addressed
            // to exactly one person, so it carries a Person audience — never the
            // Group audience that would let the mentions filter fan one signal out
            // to every online member (the N×N wake). The group identity for the
            // single-@all projection travels in `group`, not the audience.
            audience: if draft.owner_principal_id.is_some() {
                match draft.owner.clone() {
                    Some(name) => AttentionAudience::Person { name },
                    None => AttentionAudience::Lead,
                }
            } else {
                match &room.settings.care_recipient {
                    ReminderRecipient::Lead => AttentionAudience::Lead,
                    ReminderRecipient::All => {
                        let mut names: Vec<String> = room
                            .members
                            .values()
                            .filter(|(_, _, count)| !count.is_empty())
                            .map(|(name, _, _)| name.clone())
                            .collect();
                        names.sort();
                        names.dedup();
                        AttentionAudience::Group { names }
                    }
                    ReminderRecipient::Person { name } => {
                        AttentionAudience::Person { name: name.clone() }
                    }
                }
            },
            owner_principal_id: draft.owner_principal_id,
            group: draft.group,
            owner: draft.owner,
            target: draft.target,
            participants: draft.participants,
            subject,
            created_by: "care".to_string(),
            context: room.history[start..].to_vec(),
            attempt: draft.attempt,
            at: draft.at,
            escalated: draft.escalated,
            state,
        };
        // A reminder the caretaker owns is its identity's, as its summonses are.
        if caretaker && signal.owner_principal_id.is_none() {
            signal.owner_principal_id = signal
                .owner
                .as_deref()
                .and_then(|owner| self.caretaker_principal_named(owner));
        }
        self.rehome_caretaker_signal(&mut signal, room_name);
        signal
    }
    pub(in crate::hub) fn publish_care_signal(
        &self,
        rooms: &mut HashMap<String, Room>,
        source_room: &str,
        signal: CareSignal,
        already_persisted: bool,
    ) {
        let stable_attention_id = if signal.attention_id.is_empty() {
            signal.id.as_str()
        } else {
            signal.attention_id.as_str()
        };
        let already_resolved = rooms
            .get(source_room)
            .and_then(|room| room.attentions.get(stable_attention_id))
            .is_some_and(|attention| attention.status == AttentionStatus::Resolved)
            || self
                .store
                .attention(stable_attention_id)
                .is_some_and(|attention| attention.status == AttentionStatus::Resolved);
        if already_resolved {
            return;
        }
        // The envelope is re-homed at construction, so its room already IS the
        // delivery room. Deriving delivery_room from signal.room (rather than a
        // decoupled routing key) keeps care_outbox.delivery_room == signal.room,
        // which is what guarantees a socket only ever replays care for its room.
        let delivery_room = signal.room.as_str();
        if signal.owner.is_some() {
            if !already_persisted {
                if let Err(error) = self.store.enqueue_care(delivery_room, &signal) {
                    tracing::error!(
                        %error,
                        room = %source_room,
                        signal_id = %signal.id,
                        "care signal was not published because durable enqueue failed"
                    );
                    return;
                }
            }
            self.care_deliveries
                .lock_or_recover()
                .insert(signal.id.clone(), signal.attention_id.clone());
        }
        let attention_id = if signal.attention_id.is_empty() {
            signal.id.clone()
        } else {
            signal.attention_id.clone()
        };
        let attention = self
            .store
            .attention(&attention_id)
            .unwrap_or_else(|| Attention {
                id: attention_id,
                // Ledger is keyed to the origin loca, not the delivery room.
                room: signal.origin_room().to_string(),
                reason: signal.reason,
                subject: signal.subject.clone(),
                audience: signal.audience.clone(),
                owner: signal.owner.clone(),
                group: signal.group.clone(),
                participants: signal.participants.clone(),
                created_by: signal.created_by.clone(),
                created_at: signal.at,
                attempt: signal.attempt,
                escalated: signal.escalated,
                status: AttentionStatus::Open,
                delivered_at: None,
                claimed_by: None,
                claimed_at: None,
                resolved_at: None,
            });
        let frame = ServerFrame::Care {
            signal: signal.clone(),
        };
        if let Some(source) = rooms.get_mut(source_room) {
            // The browser/operator sees the state in its own room. Filtered
            // agent streams accept it only for the one named owner.
            let _ = source.tx.send(frame.clone());
            source
                .attentions
                .insert(attention.id.clone(), attention.clone());
            let _ = source.tx.send(ServerFrame::Attention { attention });
        }
        if self.caretaker_owns(signal.owner.as_deref())
            && self.loca_policy(source_room).caretaker_relay
        {
            let home = Self::room_mut(rooms, self.home_room.as_str(), &self.default_settings);
            let _ = home.tx.send(frame);
        }
    }
    /// Produce at most one care signal per room per sweep. Explicit waits have
    /// priority; operator-enabled task/goal/silence reminders follow. This
    /// bounds wake storms while preserving counters across restarts.
    pub fn tick_care(&self) {
        let now = (self.now_ms)();
        // A group loca or a person's own loca keeps its in-room reminders but
        // none relayed to Care: a reminder relay carries several of the loca's
        // messages, not one that named the caretaker. Taken before `rooms`.
        let kept_from_care = self.locas_kept_from_care();
        let mut rooms = self.rooms.lock_or_recover();
        // A direct message raises no care: nothing it says may travel to Care.
        let dms = self.dms.lock_or_recover().clone();
        let room_names: Vec<String> = rooms
            .keys()
            .filter(|name| !dms.contains_key(*name))
            .cloned()
            .collect();
        let mut pending = Vec::new();
        for room_name in room_names {
            if rooms
                .get(&room_name)
                .is_some_and(|room| room.settings.archived)
            {
                continue;
            }
            let owner = self.care_owner(&rooms, &room_name);
            if kept_from_care.contains(&room_name) && self.caretaker_owns(owner.as_deref()) {
                continue;
            }
            let is_everyone = rooms
                .get(&room_name)
                .is_some_and(|room| matches!(room.settings.care_recipient, ReminderRecipient::All));
            // Reminder generation is room state, not transport state. A
            // Lead/Person reminder must still become a durable Attention and a
            // visible room receipt when no healthy runtime can currently own
            // its Care delivery. `write_care` deliberately persists that
            // owner-less Attention without creating an outbox row; a later
            // sweep can attach a recovered owner to the same generation.
            let Some(room) = rooms.get_mut(&room_name) else {
                continue;
            };
            let wait_after_ms = room.settings.care_wait_secs as u64 * 1_000;
            let cooldown_ms = room.settings.care_cooldown_secs as u64 * 1_000;
            let max_attempts = room.settings.care_max_attempts;
            let mut room_signal: Option<(CareSignal, bool)> = None;
            // Explicit waits remain delivery work: unlike room reminders they
            // do not consume attempts or create a receipt until somebody can
            // actually own the wake-up.
            let cycles = if owner.is_some() {
                Self::wait_cycles(room)
            } else {
                Vec::new()
            };
            let cycle_members: std::collections::HashSet<String> =
                cycles.iter().flatten().cloned().collect();
            for cycle in &cycles {
                let baseline = cycle
                    .iter()
                    .filter_map(|name| room.waits.get(name).map(|wait| wait.since))
                    .max()
                    .unwrap_or(now);
                let key = format!("wait-cycle:{}:{baseline}", cycle.join("+"));
                let mark = room.care_marks.get(&key).copied().unwrap_or(CareMark {
                    last_signal_at: 0,
                    signal_count: 0,
                });
                if mark.signal_count <= max_attempts
                    && !(mark.last_signal_at > 0
                        && now.saturating_sub(mark.last_signal_at) < cooldown_ms)
                {
                    let next_mark = CareMark {
                        last_signal_at: now,
                        signal_count: mark.signal_count.saturating_add(1),
                    };
                    let signal = self.make_care_signal(
                        &room_name,
                        room,
                        CareDraft {
                            attention_key: key.clone(),
                            owner: owner.clone(),
                            owner_principal_id: None,
                            group: None,
                            reason: CareReason::WaitCycle,
                            target: None,
                            participants: cycle.clone(),
                            subject: format!("wait cycle: {}", cycle.join(" → ")),
                            attempt: next_mark.signal_count,
                            at: now,
                            escalated: next_mark.signal_count > max_attempts,
                        },
                    );
                    let already_owned_or_done = room
                        .attentions
                        .get(&signal.attention_id)
                        .is_some_and(|attention| attention.status != AttentionStatus::Open)
                        || self
                            .store
                            .attention(&signal.attention_id)
                            .is_some_and(|attention| attention.status != AttentionStatus::Open);
                    if !already_owned_or_done {
                        // Re-homed at construction: the envelope room IS the
                        // delivery room, so a socket never replays a foreign room.
                        let delivery_room = signal.room.as_str();
                        match self.store.enqueue_care_with_mark(
                            &room_name,
                            &key,
                            next_mark.last_signal_at,
                            next_mark.signal_count,
                            delivery_room,
                            &signal,
                        ) {
                            Ok(()) => {
                                room.care_marks.insert(key, next_mark);
                                room_signal = Some((signal, true));
                                break;
                            }
                            Err(error) => {
                                tracing::error!(%error, room = %room_name, "wait-cycle attention persistence failed");
                            }
                        }
                    }
                }
            }
            let mut names: Vec<String> = if room_signal.is_none() && owner.is_some() {
                room.waits
                    .keys()
                    .filter(|name| !cycle_members.contains(*name))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            names.sort();
            for name in names {
                let Some(wait) = room.waits.get(&name).cloned() else {
                    continue;
                };
                if now.saturating_sub(wait.since) < wait_after_ms {
                    continue;
                }
                if wait
                    .last_signal_at
                    .is_some_and(|last| now.saturating_sub(last) < cooldown_ms)
                {
                    continue;
                }
                // N bounded nudges, then one escalation. Never loop forever.
                if wait.signal_count > max_attempts {
                    continue;
                }
                let mut updated = wait;
                updated.signal_count = updated.signal_count.saturating_add(1);
                updated.last_signal_at = Some(now);
                let escalated = updated.signal_count > max_attempts;
                let target = updated.waiting_for.clone();
                let subject = format!(
                    "{} waits for {}: {}",
                    updated.waiter, updated.waiting_for, updated.reason
                );
                let wait_since = updated.since;
                let attempt = updated.signal_count;
                let participants = vec![updated.waiter.clone(), updated.waiting_for.clone()];
                let signal = self.make_care_signal(
                    &room_name,
                    room,
                    CareDraft {
                        attention_key: format!("wait:{name}:{wait_since}"),
                        owner: owner.clone(),
                        owner_principal_id: None,
                        group: None,
                        reason: CareReason::WaitOverdue,
                        target: Some(target),
                        participants,
                        subject,
                        attempt,
                        at: now,
                        escalated,
                    },
                );
                let already_owned_or_done = room
                    .attentions
                    .get(&signal.attention_id)
                    .is_some_and(|attention| attention.status != AttentionStatus::Open)
                    || self
                        .store
                        .attention(&signal.attention_id)
                        .is_some_and(|attention| attention.status != AttentionStatus::Open);
                if already_owned_or_done {
                    continue;
                }
                // Re-homed at construction: envelope room == delivery room.
                let delivery_room = signal.room.as_str();
                if let Err(error) = self.store.enqueue_care_with_waits(
                    std::slice::from_ref(&updated),
                    delivery_room,
                    &signal,
                ) {
                    tracing::error!(%error, room = %room_name, waiter = %name, "care wait + attention persistence failed");
                    continue;
                }
                room.waits.insert(name.clone(), updated);
                room_signal = Some((signal, true));
                break;
            }
            if room_signal.is_none() {
                let mut candidates = Vec::new();
                if room.settings.care_task_secs > 0 && continuity::serves(&room.settings, "tasks") {
                    let mut tasks: Vec<Task> = room
                        .tasks
                        .values()
                        .filter(|task| matches!(task.status, TaskStatus::Open | TaskStatus::Taken))
                        .cloned()
                        .collect();
                    tasks.sort_by_key(|task| task.id);
                    for task in tasks {
                        // A kept task counts from when the board came back.
                        let baseline = task
                            .progress_at
                            .max(task.created_at)
                            .max(room.settings.board_since.unwrap_or(0));
                        if now.saturating_sub(baseline)
                            >= room.settings.care_task_secs as u64 * 1_000
                        {
                            candidates.push((
                                format!("task:{}", task.id),
                                format!("task:{}:{baseline}", task.id),
                                CareReason::TaskReminder,
                                task.assigned_to.clone(),
                                task.assigned_to.clone().into_iter().collect::<Vec<_>>(),
                                format!(
                                    "task #{} is still {}: {}",
                                    task.id,
                                    match task.status {
                                        TaskStatus::Taken => "taken",
                                        _ => "open",
                                    },
                                    task.title
                                ),
                            ));
                        }
                    }
                }
                if let Some(goal) = room
                    .goals
                    .values()
                    .find(|goal| goal.status == GoalStatus::Active)
                    .filter(|_| continuity::serves(&room.settings, "goals"))
                {
                    let stale_after_secs = goal
                        .stale_after_secs
                        .unwrap_or(room.settings.care_goal_secs);
                    if stale_after_secs > 0 {
                        let baseline = goal.progress_at.max(goal.created_at);
                        if now.saturating_sub(baseline) >= stale_after_secs as u64 * 1_000 {
                            candidates.push((
                                format!("goal:{}", goal.id),
                                format!("goal:{}:{baseline}", goal.id),
                                CareReason::GoalReminder,
                                None,
                                Vec::new(),
                                format!("Goal: {}", goal.outcome),
                            ));
                        }
                    }
                }
                if room.settings.care_silence_secs > 0
                    && room.last_msg_ms > 0
                    && now.saturating_sub(room.last_msg_ms)
                        >= room.settings.care_silence_secs as u64 * 1_000
                {
                    candidates.push((
                        "silence".to_string(),
                        format!("silence:{}", room.last_msg_ms),
                        CareReason::RoomSilence,
                        None,
                        Vec::new(),
                        "operator-enabled room silence check".to_string(),
                    ));
                }

                for (key, attention_key, reason, target, participants, subject) in candidates {
                    let mark = room.care_marks.get(&key).copied().unwrap_or(CareMark {
                        last_signal_at: 0,
                        signal_count: 0,
                    });
                    if mark.signal_count > max_attempts
                        || (mark.last_signal_at > 0
                            && now.saturating_sub(mark.last_signal_at) < cooldown_ms)
                    {
                        continue;
                    }
                    let next_mark = CareMark {
                        last_signal_at: now,
                        signal_count: mark.signal_count.saturating_add(1),
                    };
                    let attempt = next_mark.signal_count;
                    let escalated = attempt > max_attempts;

                    if is_everyone {
                        // Fan out to the canonical roster. On the FIRST emission
                        // of this generation the roster is the active-invite
                        // snapshot; on a retry the generation's own open
                        // attentions ARE the snapshot, so a member who joined
                        // after the reminder started is never added. Each member
                        // is re-checked at delivery time so an invite/membership
                        // revoked after the snapshot is not delivered. The
                        // per-member attention id carries the safe principal id
                        // (never a secret token); the owner is the display name.
                        let recipients: Vec<(String, String)> = if mark.signal_count == 0 {
                            // First emission: the full active-invite snapshot must
                            // resolve completely, or the whole generation aborts
                            // (no writes, mark untouched → the scheduler retries).
                            match self.everyone_recipients(&room_name) {
                                Some(roster) => roster,
                                None => continue,
                            }
                        } else {
                            let prefix = format!("attention:{room_name}:{attention_key}:");
                            let mut existing: Vec<(String, String)> = room
                                .attentions
                                .iter()
                                .filter(|(id, attention)| {
                                    id.starts_with(&prefix)
                                        && attention.status == AttentionStatus::Open
                                })
                                .filter_map(|(id, attention)| {
                                    let principal_id = id.strip_prefix(&prefix)?.to_string();
                                    attention.owner.clone().map(|name| (principal_id, name))
                                })
                                .collect();
                            existing.sort();
                            existing
                        };
                        // Build every per-member signal up front (no writes yet).
                        // A member is skipped only for a LEGITIMATE reason —
                        // revoked after the snapshot, or already claimed/resolved —
                        // which is a correct exclusion, not a partial failure.
                        let mut signals = Vec::new();
                        for (principal_id, display_name) in recipients {
                            if !self.everyone_recipient_active(&room_name, &principal_id) {
                                continue;
                            }
                            let signal = self.make_care_signal(
                                &room_name,
                                room,
                                CareDraft {
                                    attention_key: format!("{attention_key}:{principal_id}"),
                                    owner: Some(display_name),
                                    owner_principal_id: Some(principal_id.clone()),
                                    // Generation id shared by every per-member
                                    // signal of this reminder — secret-free and
                                    // server-derived (no member/invite token).
                                    group: Some(format!("attention:{room_name}:{attention_key}")),
                                    reason,
                                    target: target.clone(),
                                    participants: participants.clone(),
                                    subject: subject.clone(),
                                    attempt,
                                    at: now,
                                    escalated,
                                },
                            );
                            let done = room
                                .attentions
                                .get(&signal.attention_id)
                                .is_some_and(|a| a.status != AttentionStatus::Open)
                                || self
                                    .store
                                    .attention(&signal.attention_id)
                                    .is_some_and(|a| a.status != AttentionStatus::Open);
                            if done {
                                continue;
                            }
                            signals.push(signal);
                        }
                        if signals.is_empty() {
                            continue;
                        }
                        // All per-member attentions + the single generation mark
                        // commit in ONE transaction — all or nothing.
                        if let Err(error) = self.store.enqueue_everyone_care(
                            &room_name,
                            &key,
                            next_mark.last_signal_at,
                            next_mark.signal_count,
                            &signals,
                        ) {
                            tracing::error!(%error, room = %room_name, signal_key = %key, "everyone care batch persistence failed");
                            continue;
                        }
                        room.care_marks.insert(key, next_mark);
                        for signal in signals {
                            pending.push((room_name.clone(), signal, true));
                        }
                        break;
                    }

                    let signal = self.make_care_signal(
                        &room_name,
                        room,
                        CareDraft {
                            attention_key,
                            owner: owner.clone(),
                            owner_principal_id: None,
                            group: None,
                            reason,
                            target,
                            participants,
                            subject,
                            attempt,
                            at: now,
                            escalated,
                        },
                    );
                    let already_owned_or_done = room
                        .attentions
                        .get(&signal.attention_id)
                        .is_some_and(|attention| attention.status != AttentionStatus::Open)
                        || self
                            .store
                            .attention(&signal.attention_id)
                            .is_some_and(|attention| attention.status != AttentionStatus::Open);
                    if already_owned_or_done {
                        continue;
                    }
                    // Re-homed at construction: envelope room == delivery room.
                    let delivery_room = signal.room.as_str();
                    if owner.is_none() {
                        let already_visible = room.attentions.contains_key(&signal.attention_id)
                            || self.store.attention(&signal.attention_id).is_some();
                        if already_visible {
                            continue;
                        }
                        if let Err(error) = self.store.enqueue_care(delivery_room, &signal) {
                            tracing::error!(%error, room = %room_name, signal_key = %key, "owner-less reminder persistence failed");
                            continue;
                        }
                        // Do not burn a delivery attempt while no delivery was
                        // possible. The room sees attempt 1 now; a recovered
                        // owner later receives attempt 1 for this same id.
                        room_signal = Some((signal, true));
                        break;
                    }
                    if let Err(error) = self.store.enqueue_care_with_mark(
                        &room_name,
                        &key,
                        next_mark.last_signal_at,
                        next_mark.signal_count,
                        delivery_room,
                        &signal,
                    ) {
                        tracing::error!(%error, room = %room_name, signal_key = %key, "care mark + attention persistence failed");
                        continue;
                    }
                    room.care_marks.insert(key, next_mark);
                    room_signal = Some((signal, true));
                    break;
                }
            }
            if let Some((signal, persisted)) = room_signal {
                pending.push((room_name.clone(), signal, persisted));
            }
        }
        for (room, signal, persisted) in pending {
            self.publish_care_signal(&mut rooms, &room, signal, persisted);
        }
    }
}
