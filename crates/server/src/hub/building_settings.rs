//! Building settings (`GET/PUT /building/settings`): what the Building runs
//! on, as the Master and Smasters read it, and its display name. The display
//! name and the coworker rules switch are what the Master changes here at
//! runtime.
//!
//! Everything else is the deployment's: it comes from the server's
//! environment at start-up (`LOCA_CAPACITY`, `REQUIRE_INVITE`, …) and is shown
//! under the variable's own name with the value in force, never changed from
//! the browser. A setting the operator wrote in `.env` that the browser could
//! silently override would leave two places that disagree about one number.

use super::profile_card::{bidi_control, invisible};
use super::{Hub, RequestAuthority};
use crate::sync::RecoverMutex;

/// A Building name is one short line.
pub const BUILDING_NAME_MAX_CHARS: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub enum BuildingNameError {
    /// Only the Master names the Building (PRINCIPLES "Building layer": the
    /// Master owns the building and has the final word).
    MasterOnly,
    /// The name is refused; the reason is for the person typing it.
    Invalid(String),
    /// A memory-only Building (no `DB_PATH`) has nowhere to keep it.
    MemoryOnly,
    /// The write failed.
    Storage,
}

/// An agent on a floor its coworker is not on (`CoworkerRulesError::FloorConflicts`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FloorConflict {
    pub agent: serde_json::Value,
    pub floor: serde_json::Value,
}

/// Why the coworker rules switch did not turn.
#[derive(Debug, PartialEq, Eq)]
pub enum CoworkerRulesError {
    /// Only the Master turns it (PRINCIPLES "Coworker").
    MasterOnly,
    /// A memory-only Building has nowhere to keep it.
    MemoryOnly,
    /// The door is not invite-only, so the rules could not hold: why.
    Unavailable(&'static str),
    /// Agents sit on floors their coworkers are not on: the Master settles
    /// each before the rules can hold.
    FloorConflicts(Vec<FloorConflict>),
    /// The write failed.
    Storage,
}

/// What `apply_building_settings` changed: the name as saved (`Some(None)`
/// cleared), and whether the switch changed (`None`: not asked).
#[derive(Debug, PartialEq, Eq)]
pub struct SettingsApplied {
    pub name: Option<Option<String>>,
    pub rules_changed: Option<bool>,
}

/// Why the settings were not changed: the field that was refused, with the
/// reason. Nothing was written.
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsRefusal {
    Name(BuildingNameError),
    Rules(CoworkerRulesError),
}

/// Validate a Building name. `Ok(None)` clears it (empty, or only spaces).
/// One line, no control, direction-control or invisible characters, runs of
/// spaces become one, at most [`BUILDING_NAME_MAX_CHARS`] characters. Display
/// only: it is never an address and nothing reads it for authority.
pub(crate) fn validate_building_name(raw: &str) -> Result<Option<String>, String> {
    let mut name = String::new();
    for c in raw.chars() {
        if c.is_control() && !c.is_whitespace() || bidi_control(c) || invisible(c) {
            return Err("a Building name holds no control or invisible characters".into());
        }
        if matches!(c, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}') {
            return Err("a Building name is one line".into());
        }
        if c.is_whitespace() {
            if !name.is_empty() && !name.ends_with(' ') {
                name.push(' ');
            }
            continue;
        }
        name.push(c);
    }
    let name = name.trim_end().to_string();
    if name.is_empty() {
        return Ok(None);
    }
    if name.chars().count() > BUILDING_NAME_MAX_CHARS {
        return Err(format!(
            "a Building name is at most {BUILDING_NAME_MAX_CHARS} characters"
        ));
    }
    Ok(Some(name))
}

impl Hub {
    /// The Building's display name, if the Master gave it one.
    pub fn building_name(&self) -> Option<String> {
        self.store.building_name().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the Building name");
            None
        })
    }

    /// Change the Building's runtime settings: its name (`Some("")` clears
    /// it) and the coworker rules switch, either or both. Master only. Every
    /// refusal is found before anything is written, and both are written in
    /// one store transaction: both change, or neither. A turn of the switch
    /// then does what it means (`coworker_rules_turned`).
    pub fn apply_building_settings(
        &self,
        actor: &RequestAuthority,
        name: Option<&str>,
        rules: Option<bool>,
    ) -> Result<SettingsApplied, SettingsRefusal> {
        if !actor.is_master() {
            return Err(match name {
                Some(_) => SettingsRefusal::Name(BuildingNameError::MasterOnly),
                None => SettingsRefusal::Rules(CoworkerRulesError::MasterOnly),
            });
        }
        let name = name
            .map(validate_building_name)
            .transpose()
            .map_err(|reason| SettingsRefusal::Name(BuildingNameError::Invalid(reason)))?;
        if !self.store.is_persistent() {
            return Err(match name {
                Some(_) => SettingsRefusal::Name(BuildingNameError::MemoryOnly),
                None => SettingsRefusal::Rules(CoworkerRulesError::MemoryOnly),
            });
        }
        if let (Some(true), Some(why)) = (rules, self.coworker_rules_unavailable()) {
            return Err(SettingsRefusal::Rules(CoworkerRulesError::Unavailable(why)));
        }
        // The check, the snapshot and the write take turns with every seat
        // and floor change (the invite lock): nothing slips in between.
        let lifecycle = rules.map(|_| self.member_lifecycle.lock_or_recover());
        let turning_on = rules == Some(true) && !self.coworker_rules_on();
        if turning_on {
            let conflicts = self.floor_conflicts();
            if !conflicts.is_empty() {
                let named = |id: &str, name: Option<String>| serde_json::json!({ "id": id, "name": name.unwrap_or_else(|| id.to_string()) });
                let listed = conflicts
                    .iter()
                    .map(|(agent, floor)| FloorConflict {
                        agent: named(
                            agent,
                            self.store.active_principal(agent).map(|p| p.display_name),
                        ),
                        floor: named(floor, self.floor_label(floor)),
                    })
                    .collect();
                return Err(SettingsRefusal::Rules(CoworkerRulesError::FloorConflicts(
                    listed,
                )));
            }
        }
        let prior = if turning_on {
            self.coworker_prior_snapshot()
        } else {
            Vec::new()
        };
        let written = self
            .store
            .write_building_settings(
                name.as_ref().map(|n| n.as_deref()),
                rules,
                &prior,
                actor.principal_id.as_deref(),
                self.now(),
            )
            .map_err(|error| {
                tracing::warn!(%error, "could not save the Building settings");
                match name {
                    Some(_) => SettingsRefusal::Name(BuildingNameError::Storage),
                    None => SettingsRefusal::Rules(CoworkerRulesError::Storage),
                }
            })?;
        drop(lifecycle);
        if let (Some(on), true) = (rules, written.rules_changed) {
            self.coworker_rules_turned(on, &written);
        }
        Ok(SettingsApplied {
            name,
            rules_changed: rules.map(|_| written.rules_changed),
        })
    }

    /// Whether the coworker rules are on (PRINCIPLES "Coworker"): turned on,
    /// and the door invite-only, without which they could not hold. A store
    /// that cannot be read answers off: the rules add limits, so failing to
    /// read them must not invent limits nobody turned on.
    pub fn coworker_rules_on(&self) -> bool {
        self.coworker_rules_unavailable().is_none()
            && self.store.coworker_rules_on().unwrap_or_else(|error| {
                tracing::warn!(%error, "could not read the coworker rules switch; treated as off");
                false
            })
    }

    /// The switch as a check that refuses reads it (the door, a floor
    /// write): one that cannot be read counts as on (review 4, L5).
    pub(in crate::hub) fn coworker_rules_held(&self) -> bool {
        self.coworker_rules_unavailable().is_none()
            && self.store.coworker_rules_on().unwrap_or_else(|error| {
                tracing::warn!(%error, "could not read the coworker rules switch; held as on");
                true
            })
    }

    /// Why the coworker rules cannot be on here, or `None`. They bind who
    /// enters a loca by invitation, so every other way in must be shut: the
    /// shared Building key, an open house without REQUIRE_INVITE, a Building
    /// without an admin key (where everyone is the Master).
    pub fn coworker_rules_unavailable(&self) -> Option<&'static str> {
        if !self.room_token.is_empty() {
            Some("Coworker rules need invite-only entry: the shared Building key lets any agent walk into an ordinary loca")
        } else if !self.require_invite {
            Some("Coworker rules need invite-only entry: without REQUIRE_INVITE any agent may walk into an ordinary loca")
        } else if self.admin_open() {
            Some(
                "Coworker rules need invite-only entry: without ADMIN_TOKEN everyone is the Master",
            )
        } else if !self.require_sessions() {
            Some("Coworker rules need REQUIRE_SESSIONS: without it a writer could name itself in what it sends")
        } else {
            None
        }
    }

    /// The settings view for a Building rank. `public_server` is
    /// `PUBLIC_SERVER_URL` (the route reads the environment). Values are the
    /// ones in force, after the server's own clamping.
    pub fn building_settings(
        &self,
        viewer: &RequestAuthority,
        public_server: Option<String>,
    ) -> serde_json::Value {
        let master = viewer.is_master();
        serde_json::json!({
            "name": self.building_name(),
            "name_max_chars": BUILDING_NAME_MAX_CHARS,
            "coworker_rules": self.coworker_rules_on(),
            "coworker_rules_unavailable": self.coworker_rules_unavailable(),
            // What this viewer may change here: the Master the name and
            // the coworker rules, a Smaster nothing.
            "editable": match (master, self.coworker_rules_unavailable()) {
                (true, None) => vec!["name", "coworker_rules"],
                (true, Some(_)) => vec!["name"],
                (false, _) => Vec::new(),
            },
            "version": env!("CARGO_PKG_VERSION"),
            // DB_PATH set: kept on disk. Its path is not shown.
            "persistent": self.store.is_persistent(),
            // Read at start-up; changed only by editing the environment and
            // restarting the server.
            "environment": {
                "PUBLIC_SERVER_URL": public_server,
                "REQUIRE_INVITE": self.require_invite,
                "REQUIRE_SESSIONS": self.require_sessions,
                "LOCA_CAPACITY": self.loca_capacity(),
                "LOCA_CAPACITY_MAX": self.loca_capacity_max(),
                "RATE_LIMIT": self.default_settings.rate_limit,
                "RATE_WINDOW_SECS": self.default_settings.rate_window_secs,
                "NOTIFICATION_RATE_LIMIT": self.notification_send_limit(),
                "LOCA_CARETAKERS": self.configured_caretaker_names(),
                "LOCA_AGENT_ROOM": self.home_room(),
            },
            // There is no download of the whole Building: a verified snapshot
            // is taken offline on the host (docs/backup-restore.md).
            "backup": {
                "download": false,
                "doc": "docs/backup-restore.md",
            },
        })
    }
}
