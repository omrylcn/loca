//! Every active agent's coworker in one read, for the People list.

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
}
