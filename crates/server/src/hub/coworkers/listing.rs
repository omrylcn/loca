//! The People list's coworker column: each agent's human, or null for the Master, for the agents the coworker rules bind.
//!
//! A caretaker and a Master Agent stand outside the coworker rules, so no
//! coworker is shown for them: not on their card, not in the People list,
//! not among the Master's agents. Who that is, `rules.rs` alone says
//! (`rules_bind_agent`).

use std::collections::HashMap;

use serde_json::{json, Value};

use super::super::{BuildingRole, Hub};

impl Hub {
    /// The People list's rows (`GET /residents`), each agent row given
    /// `coworker`: its human's name, or null while the Master is its
    /// coworker. A row the rules do not bind gets none.
    pub(crate) fn with_coworkers(&self, mut rows: Value) -> Value {
        let agents: HashMap<String, (BuildingRole, Option<String>)> =
            match self.store.agent_coworkers() {
                Ok(agents) => agents
                    .into_iter()
                    .map(|(id, role, human)| (id, (role, human)))
                    .collect(),
                Err(error) => {
                    tracing::warn!(%error, "the agents' coworkers could not be read");
                    return rows;
                }
            };
        for row in rows.as_array_mut().into_iter().flatten() {
            let Some(id) = row.get("principal_id").and_then(Value::as_str) else {
                continue;
            };
            let Some((role, human)) = agents.get(id) else {
                continue;
            };
            if self.rules_bind_agent(id, *role) {
                row["coworker"] = json!(human);
            }
        }
        rows
    }
}
