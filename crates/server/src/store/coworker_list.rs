//! Reads of the coworker relation for lists: every agent's coworker for People, and the human an agent's relation records.

use rusqlite::{params, OptionalExtension};

use super::identity::parse_building_role;
use super::{BuildingRole, Store};

/// One active agent: its id, its Building role, and the name of its
/// accepted human while that human is active (`None`: the Master).
pub(crate) type AgentCoworker = (String, BuildingRole, Option<String>);

impl Store {
    /// Every active agent with its role and its human's name, by id. One
    /// query, so the People list (polled while open) costs no read per row.
    pub(crate) fn agent_coworkers(&self) -> rusqlite::Result<Vec<AgentCoworker>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut st = c.prepare(
            "SELECT p.id, p.building_role,
                    (SELECT h.display_name FROM coworkers c
                       JOIN principals h ON h.id = c.human_principal
                      WHERE c.agent_principal = p.id AND c.state = 'accepted'
                        AND h.disabled_at IS NULL)
               FROM principals p
              WHERE p.kind = 'agent' AND p.disabled_at IS NULL
              ORDER BY p.id",
        )?;
        let rows = st.query_map([], |r| {
            let role: String = r.get(1)?;
            Ok((r.get(0)?, parse_building_role(&role), r.get(2)?))
        })?;
        rows.collect()
    }

    /// The human `agent`'s accepted relation records, whatever that human's
    /// state, `(id, name)`. A suspended human is disabled, so
    /// `coworker_record` (which reads active humans) does not see it, yet
    /// its relation stays stored and comes back when it is resumed.
    pub(crate) fn recorded_coworker(
        &self,
        agent: &str,
    ) -> rusqlite::Result<Option<(String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        let recorded = c
            .prepare_cached(
                "SELECT c.human_principal, COALESCE(p.display_name, '') FROM coworkers c
                   LEFT JOIN principals p ON p.id = c.human_principal
                  WHERE c.agent_principal = ?1 AND c.state = 'accepted'",
            )?
            .query_row(params![agent], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional();
        recorded
    }
}
