//! Loca Operators on disk: opening a loca with its Operator, appointing one,
//! handing the seat over, and who may appoint.

use rusqlite::{params, OptionalExtension, Row, Transaction};

use super::{parse_sender_type, BuildingRole, LocaOperatorAssignment, LocaOperatorError, Store};

impl Store {
    /// Persist a new room and its founder appointment atomically, never replacing
    /// a room or operator which already exists (including a sealed room).
    pub fn create_room_with_operator(
        &self,
        room: &str,
        settings: &protocol::RoomSettings,
        founder: &str,
        group: Option<&str>,
        at: u64,
    ) -> Result<LocaOperatorAssignment, LocaOperatorError> {
        let Some(mut c) = self.conn() else {
            return Err(LocaOperatorError::Storage);
        };
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage)?;
        validate_target(&tx, founder)?;
        let role = validate_appointer(&tx, founder)?;
        if role == BuildingRole::Member {
            return Err(LocaOperatorError::AppointerNotAuthorized);
        }
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM rooms WHERE room = ?1)",
                params![room],
                |row| row.get(0),
            )
            .map_err(storage)?;
        if exists || query_active(&tx, room)?.is_some() {
            return Err(LocaOperatorError::Conflict);
        }
        Self::write_room_state(&tx, room, &protocol::ChatMode::Free, settings).map_err(storage)?;
        // A group loca is born in its group: never on disk outside it, even
        // for an instant a crash could freeze.
        if group.is_some() {
            super::groups::write_room_group(&tx, room, group, Some(founder), at)
                .map_err(storage)?;
        }
        insert_assignment(&tx, room, founder, founder, role, at)?;
        let assignment = query_active(&tx, room)?.ok_or(LocaOperatorError::Storage)?;
        tx.commit().map_err(storage)?;
        Ok(assignment)
    }

    /// Return the room's one active explicit Loca Operator, if appointed.
    pub fn loca_operator(&self, room: &str) -> Option<LocaOperatorAssignment> {
        let c = self.conn()?;
        c.query_row(
            &operator_query(&format!("a.room = ?1 AND {SEATED}")),
            params![room],
            assignment_from_row,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Every room's active operator principal, for the hub's in-memory mirror.
    pub fn active_loca_operators(&self) -> rusqlite::Result<Vec<(String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare(&format!(
            "SELECT a.room, a.principal_id FROM room_operator_assignments a
             JOIN principals p ON p.id = a.principal_id WHERE {SEATED}"
        ))?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// Full assignment history for audit/review, oldest first.
    pub fn loca_operator_history(&self, room: &str) -> Vec<LocaOperatorAssignment> {
        let Some(c) = self.conn() else {
            return Vec::new();
        };
        let Ok(mut stmt) = c.prepare(&format!(
            "{} ORDER BY a.appointed_at, a.id",
            operator_query("a.room = ?1")
        )) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![room], assignment_from_row) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// Who opened the loca: its first appointment, when the opener appointed
    /// themselves (`create_room_with_operator`). `None` for a loca from
    /// before founders were recorded, whose first row is someone's appointment.
    pub fn loca_founder(&self, room: &str) -> Option<LocaOperatorAssignment> {
        let c = self.conn()?;
        let first = c
            .query_row(
                &format!(
                    "{} ORDER BY a.appointed_at, a.id LIMIT 1",
                    operator_query("a.room = ?1")
                ),
                params![room],
                assignment_from_row,
            )
            .optional()
            .inspect_err(|e| tracing::error!(error = %e, room, "loca founder unreadable"))
            .ok()
            .flatten()?;
        (first.principal_id == first.appointed_by_principal_id).then_some(first)
    }

    /// Move the seat from `expected` to `to` in one transaction, appointed by
    /// `by`. The caller authorized against `expected`; if the seat changed
    /// since (another holder, or the same one appointed again), nothing is
    /// written and `Conflict` comes back.
    pub fn hand_over_loca_operator(
        &self,
        room: &str,
        expected: &LocaOperatorAssignment,
        to: &str,
        by: &str,
        at: u64,
    ) -> Result<LocaOperatorAssignment, LocaOperatorError> {
        let Some(mut c) = self.conn() else {
            return Err(LocaOperatorError::Storage);
        };
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage)?;
        validate_target(&tx, to)?;
        let role = validate_appointer(&tx, by)?;
        if role == BuildingRole::Member {
            return Err(LocaOperatorError::AppointerNotAuthorized);
        }
        let current = query_active(&tx, room)?.ok_or(LocaOperatorError::NotFound)?;
        if current.principal_id != expected.principal_id
            || current.appointed_by_principal_id != expected.appointed_by_principal_id
            || current.appointed_at != expected.appointed_at
        {
            return Err(LocaOperatorError::Conflict);
        }
        if current.principal_id == to {
            return Ok(current);
        }
        tx.execute(
            "UPDATE room_operator_assignments SET revoked_at = ?2
             WHERE room = ?1 AND revoked_at IS NULL",
            params![room, at],
        )
        .map_err(storage)?;
        insert_assignment(&tx, room, to, by, role, at)?;
        let assignment = query_active(&tx, room)?.ok_or(LocaOperatorError::Storage)?;
        tx.commit().map_err(storage)?;
        Ok(assignment)
    }

    /// Atomically appoint or replace the room's explicit operator. Repeating
    /// the same appointment is idempotent and does not manufacture history.
    pub fn appoint_loca_operator(
        &self,
        room: &str,
        principal_id: &str,
        appointed_by_principal_id: &str,
        appointed_at: u64,
    ) -> Result<LocaOperatorAssignment, LocaOperatorError> {
        let Some(mut c) = self.conn() else {
            return Err(LocaOperatorError::Storage);
        };
        let tx = c.transaction().map_err(storage)?;
        validate_target(&tx, principal_id)?;
        let appointed_by_role = validate_appointer(&tx, appointed_by_principal_id)?;
        if appointed_by_role == BuildingRole::Member {
            return Err(LocaOperatorError::AppointerNotAuthorized);
        }

        let current = query_active(&tx, room)?;
        if let Some(current) = current {
            if current.principal_id == principal_id {
                tx.commit().map_err(storage)?;
                return Ok(current);
            }
            // This check and the active-seat lookup are deliberately inside
            // the same transaction. Two concurrent Smaster requests may both
            // observe an empty seat before entering Store; only the first may
            // fill it and the second must fail without revoking its work.
            if appointed_by_role == BuildingRole::Smaster {
                return Err(LocaOperatorError::EmptySeatRequired);
            }
        }
        // Ends the replaced appointment, or one still open for a principal
        // who is disabled and so no longer counts as seated.
        tx.execute(
            "UPDATE room_operator_assignments SET revoked_at = ?2
             WHERE room = ?1 AND revoked_at IS NULL",
            params![room, appointed_at],
        )
        .map_err(storage)?;

        insert_assignment(
            &tx,
            room,
            principal_id,
            appointed_by_principal_id,
            appointed_by_role,
            appointed_at,
        )?;
        let assignment = query_active(&tx, room)?.ok_or(LocaOperatorError::Storage)?;
        tx.commit().map_err(storage)?;
        Ok(assignment)
    }

    /// Revoke using compare-and-swap identity. Callers can authorize against
    /// `loca_operator()` metadata; a concurrent replacement fails closed.
    pub fn revoke_loca_operator(
        &self,
        room: &str,
        expected_principal_id: &str,
        revoked_at: u64,
    ) -> Result<LocaOperatorAssignment, LocaOperatorError> {
        let Some(mut c) = self.conn() else {
            return Err(LocaOperatorError::Storage);
        };
        let tx = c.transaction().map_err(storage)?;
        let mut assignment = query_active(&tx, room)?.ok_or(LocaOperatorError::NotFound)?;
        if assignment.principal_id != expected_principal_id {
            return Err(LocaOperatorError::Conflict);
        }
        let changed = tx
            .execute(
                "UPDATE room_operator_assignments SET revoked_at = ?3
                 WHERE room = ?1 AND principal_id = ?2 AND revoked_at IS NULL",
                params![room, expected_principal_id, revoked_at],
            )
            .map_err(storage)?;
        if changed != 1 {
            return Err(LocaOperatorError::Conflict);
        }
        assignment.revoked_at = Some(revoked_at);
        tx.commit().map_err(storage)?;
        Ok(assignment)
    }
}

/// End, inside the caller's transaction, every seat `principal_id` holds,
/// because they are leaving the Building (their rank or membership ends) or
/// are suspended.
/// The records stay in each loca's history with the time they ended.
pub(super) fn end_seats_of(
    tx: &Transaction<'_>,
    principal_id: &str,
    at: u64,
) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE room_operator_assignments SET revoked_at = ?2
         WHERE principal_id = ?1 AND revoked_at IS NULL",
        params![principal_id, at],
    )
}

/// The `building_settings` row that says `close_seats_of_disabled_once` ran.
const SEATS_OF_DISABLED_CLOSED: &str = "operator_seats_of_disabled_closed";

/// Once per database: before 0.30.4 a removed or departed Smaster and a
/// revoked, departed or suspended member kept the Operator seats they held.
/// Each such open appointment ends when its principal was disabled; the
/// record stays in the loca's history. Returns how many ended.
pub(super) fn close_seats_of_disabled_once(
    conn: &mut rusqlite::Connection,
    now: u64,
) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let first = tx.execute(
        "INSERT OR IGNORE INTO building_settings (key, value, updated_by_principal, updated_at)
         VALUES (?1, 'done', NULL, ?2)",
        params![SEATS_OF_DISABLED_CLOSED, now as i64],
    )?;
    let closed = if first == 1 {
        tx.execute(
            "UPDATE room_operator_assignments
             SET revoked_at = (SELECT max(p.disabled_at, room_operator_assignments.appointed_at)
                               FROM principals p WHERE p.id = room_operator_assignments.principal_id)
             WHERE revoked_at IS NULL AND principal_id IN
                 (SELECT id FROM principals WHERE disabled_at IS NOT NULL)",
            [],
        )?
    } else {
        0
    };
    tx.commit()?;
    if closed > 0 {
        tracing::info!(
            closed,
            "ended Operator seats still held by people no longer in the Building or suspended"
        );
    }
    Ok(closed)
}

fn insert_assignment(
    tx: &Transaction<'_>,
    room: &str,
    principal_id: &str,
    appointed_by_principal_id: &str,
    role: BuildingRole,
    at: u64,
) -> Result<(), LocaOperatorError> {
    tx.execute(
        "INSERT INTO room_operator_assignments
         (room, principal_id, appointed_by_principal_id, appointed_by_role, appointed_at, revoked_at)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
        params![room, principal_id, appointed_by_principal_id, role_str(role), at],
    ).map_err(storage)?;
    Ok(())
}

fn validate_target(tx: &Transaction<'_>, principal_id: &str) -> Result<(), LocaOperatorError> {
    let kind: Option<String> = tx
        .query_row(
            "SELECT kind FROM principals WHERE id = ?1 AND disabled_at IS NULL",
            params![principal_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage)?;
    match kind.as_deref() {
        None => Err(LocaOperatorError::PrincipalNotFound),
        Some("human") => Ok(()),
        Some(_) => Err(LocaOperatorError::PrincipalMustBeHuman),
    }
}

fn validate_appointer(
    tx: &Transaction<'_>,
    principal_id: &str,
) -> Result<BuildingRole, LocaOperatorError> {
    let role: Option<String> = tx
        .query_row(
            "SELECT building_role FROM principals WHERE id = ?1 AND disabled_at IS NULL",
            params![principal_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage)?;
    role.as_deref()
        .map(parse_role)
        .ok_or(LocaOperatorError::AppointerNotFound)
}

fn query_active(
    tx: &Transaction<'_>,
    room: &str,
) -> Result<Option<LocaOperatorAssignment>, LocaOperatorError> {
    tx.query_row(
        &operator_query(&format!("a.room = ?1 AND {SEATED}")),
        params![room],
        assignment_from_row,
    )
    .optional()
    .map_err(storage)
}

/// An appointment holds the seat while it is not revoked and its principal is
/// not disabled: a vacant seat stays visibly unassigned (PRINCIPLES).
const SEATED: &str = "a.revoked_at IS NULL AND p.disabled_at IS NULL";

fn operator_query(predicate: &str) -> String {
    format!(
        "SELECT a.room, a.principal_id, p.display_name, p.kind,
                a.appointed_by_principal_id, a.appointed_by_role,
                a.appointed_at, a.revoked_at, b.display_name
         FROM room_operator_assignments a
         JOIN principals p ON p.id = a.principal_id
         JOIN principals b ON b.id = a.appointed_by_principal_id
         WHERE {predicate}"
    )
}

fn assignment_from_row(row: &Row<'_>) -> rusqlite::Result<LocaOperatorAssignment> {
    let kind: String = row.get(3)?;
    let role: String = row.get(5)?;
    Ok(LocaOperatorAssignment {
        room: row.get(0)?,
        principal_id: row.get(1)?,
        display_name: row.get(2)?,
        kind: parse_sender_type(&kind),
        appointed_by_principal_id: row.get(4)?,
        appointed_by_name: row.get(8)?,
        appointed_by_role: parse_role(&role),
        appointed_at: row.get(6)?,
        revoked_at: row.get(7)?,
    })
}

fn role_str(role: BuildingRole) -> &'static str {
    match role {
        BuildingRole::Master => "master",
        BuildingRole::Smaster => "smaster",
        BuildingRole::Member => "member",
        // Never an appointer; the column's CHECK refuses it if it ever were.
        BuildingRole::MasterAgent => "master_agent",
    }
}

fn parse_role(role: &str) -> BuildingRole {
    match role {
        "master" => BuildingRole::Master,
        "smaster" => BuildingRole::Smaster,
        "master_agent" => BuildingRole::MasterAgent,
        _ => BuildingRole::Member,
    }
}

fn storage(_: rusqlite::Error) -> LocaOperatorError {
    LocaOperatorError::Storage
}
