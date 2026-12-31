//! Building settings (`GET/PUT /building/settings`): what the Building runs
//! on, as the Master and Smasters read it, and its display name. The display
//! name, the coworker rules switch, the seats a new loca opens with and how
//! large a file may be are what the Master changes here at runtime.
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

/// Why the coworker rules switch did not turn.
#[derive(Debug, PartialEq, Eq)]
pub enum CoworkerRulesError {
    /// Only the Master turns it (PRINCIPLES "Coworker").
    MasterOnly,
    /// A memory-only Building has nowhere to keep it.
    MemoryOnly,
    /// The door is not invite-only, so the rules could not hold: why.
    Unavailable(&'static str),
    /// The write failed.
    Storage,
}

/// Why a number (the seats of a new loca, the file limit) was not changed.
#[derive(Debug, PartialEq, Eq)]
pub enum SettingNumberError {
    MasterOnly,
    /// Outside these two, both allowed.
    Range(usize, usize),
    MemoryOnly,
    Storage,
}

/// What the Master asks to change; `None` is left as it is.
#[derive(Debug, Default, Clone, Copy)]
pub struct SettingsChange<'a> {
    /// `Some("")` clears the name.
    pub name: Option<&'a str>,
    /// The coworker rules switch.
    pub rules: Option<bool>,
    /// The seats a new loca opens with; `Some(None)` goes back to the
    /// environment's number (`LOCA_CAPACITY`).
    pub seats: Option<Option<u32>>,
    /// The largest file, in MB; `Some(None)` goes back to the environment's
    /// number (`ATTACHMENT_MAX_BYTES`).
    pub file_mb: Option<Option<u32>>,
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
    Seats(SettingNumberError),
    FileLimit(SettingNumberError),
}

impl SettingsChange<'_> {
    /// The refusal of a change that could not be made at all, told of the
    /// first field asked for.
    fn refused(
        &self,
        name: BuildingNameError,
        rules: CoworkerRulesError,
        number: SettingNumberError,
    ) -> SettingsRefusal {
        match self {
            Self { name: Some(_), .. } => SettingsRefusal::Name(name),
            Self { rules: Some(_), .. } => SettingsRefusal::Rules(rules),
            Self { seats: Some(_), .. } => SettingsRefusal::Seats(number),
            _ => SettingsRefusal::FileLimit(number),
        }
    }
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

const MB: u64 = 1024 * 1024;

/// What the files of one loca may take together (`ATTACHMENT_ROOM_MAX_BYTES`).
fn loca_files_max_bytes() -> u64 {
    super::attachment_env_u64(
        "ATTACHMENT_ROOM_MAX_BYTES",
        super::ATTACHMENT_ROOM_MAX_BYTES_DEFAULT,
    )
}

/// The most the Master may set for one file: what the store reads back, and
/// no more than one loca may hold.
fn file_mb_max() -> u32 {
    let most = crate::store::attachments::MAX_BLOB_BYTES.min(loca_files_max_bytes());
    (most / MB).max(1) as u32
}

impl Hub {
    /// The Building's display name, if the Master gave it one.
    pub fn building_name(&self) -> Option<String> {
        self.store.building_name().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the Building name");
            None
        })
    }

    /// Change the Building's runtime settings, any of them. Master only.
    /// Every refusal is found before anything is written, and all are
    /// written in one store transaction: all change, or none. A turn of the
    /// switch then does what it means (`coworker_rules_turned`).
    pub fn apply_building_settings(
        &self,
        actor: &RequestAuthority,
        change: SettingsChange<'_>,
    ) -> Result<SettingsApplied, SettingsRefusal> {
        if !actor.is_master() {
            return Err(change.refused(
                BuildingNameError::MasterOnly,
                CoworkerRulesError::MasterOnly,
                SettingNumberError::MasterOnly,
            ));
        }
        let rules = change.rules;
        let name = change
            .name
            .map(validate_building_name)
            .transpose()
            .map_err(|reason| SettingsRefusal::Name(BuildingNameError::Invalid(reason)))?;
        let (least, most) = (Self::LOCA_CAPACITY_MIN, self.loca_capacity_max());
        if let Some(Some(seats)) = change.seats {
            if !(least..=most).contains(&(seats as usize)) {
                return Err(SettingsRefusal::Seats(SettingNumberError::Range(
                    least, most,
                )));
            }
        }
        if let Some(Some(mb)) = change.file_mb {
            let most = file_mb_max();
            if !(1..=most).contains(&mb) {
                return Err(SettingsRefusal::FileLimit(SettingNumberError::Range(
                    1,
                    most as usize,
                )));
            }
        }
        if !self.store.is_persistent() {
            return Err(change.refused(
                BuildingNameError::MemoryOnly,
                CoworkerRulesError::MemoryOnly,
                SettingNumberError::MemoryOnly,
            ));
        }
        if let (Some(true), Some(why)) = (rules, self.coworker_rules_unavailable()) {
            return Err(SettingsRefusal::Rules(CoworkerRulesError::Unavailable(why)));
        }
        // The snapshot and the write take turns with every seat
        // and floor change (the invite lock): nothing slips in between.
        let lifecycle = rules.map(|_| self.member_lifecycle.lock_or_recover());
        // An agent on a floor without its coworker does not keep the switch
        // off: it is held there (`holds.rs`), so the Master never has to
        // enter a floor to turn the rules on (owner, 2026-12-14).
        let turning_on = rules == Some(true) && !self.coworker_rules_on();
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
                (change.seats, change.file_mb),
                &prior,
                actor.principal_id.as_deref(),
                self.now(),
            )
            .map_err(|error| {
                tracing::warn!(%error, "could not save the Building settings");
                change.refused(
                    BuildingNameError::Storage,
                    CoworkerRulesError::Storage,
                    SettingNumberError::Storage,
                )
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

    /// The seats the Master set for a new loca, under the ceiling in force;
    /// `None` while the environment's number holds. A loca opened while it is
    /// set is given the number as its own, so a later change reaches no loca
    /// that is there.
    pub(in crate::hub) fn chosen_new_loca_seats(&self) -> Option<u32> {
        let most = self.loca_capacity_max() as u32;
        self.store
            .new_loca_seats()
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "could not read the seats of a new loca; LOCA_CAPACITY holds");
                None
            })
            .map(|seats| seats.min(most))
    }

    /// The seats a loca opened now has, unless it is given its own number.
    pub fn new_loca_seats(&self) -> usize {
        self.chosen_new_loca_seats()
            .map_or_else(|| self.loca_capacity(), |seats| seats as usize)
    }

    /// The largest file this server takes now, in bytes: the Master's number
    /// under the ceiling in force, else the environment's.
    pub(crate) fn file_limit_bytes(&self) -> u64 {
        let chosen = self.store.file_limit_mb().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the file limit; ATTACHMENT_MAX_BYTES holds");
            None
        });
        chosen.map_or_else(super::attachment_max_bytes, |mb| {
            u64::from(mb.min(file_mb_max())) * MB
        })
    }

    /// The same in whole MB, as Settings shows it.
    pub fn file_limit_mb(&self) -> u64 {
        (self.file_limit_bytes() / MB).max(1)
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
            // What a loca opened now gets, and the least and most it may be.
            "new_loca_seats": self.new_loca_seats(),
            "new_loca_seats_range": [Self::LOCA_CAPACITY_MIN, self.loca_capacity_max()],
            "file_limit_mb": self.file_limit_mb(),
            "file_limit_mb_range": [1, file_mb_max()],
            "coworker_rules": self.coworker_rules_on(),
            "coworker_rules_unavailable": self.coworker_rules_unavailable(),
            // The agents paused on a floor, for the Master to give each a
            // coworker from that floor's humans; names only, nothing more of
            // the floor. Nobody else, and nothing while the switch is off.
            "coworker_paused": if master && self.coworker_rules_on() {
                self.held_agents_view()
            } else {
                Vec::new()
            },
            // What this viewer may change here: the Master the name, the
            // numbers and the coworker rules, a Smaster nothing.
            "editable": match (master, self.coworker_rules_unavailable()) {
                (true, None) => vec!["name", "new_loca_seats", "file_limit_mb", "coworker_rules"],
                (true, Some(_)) => vec!["name", "new_loca_seats", "file_limit_mb"],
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
                "ATTACHMENT_ROOM_MAX_BYTES": loca_files_max_bytes(),
                "LOCA_CARETAKERS": self.configured_caretaker_names(),
                "LOCA_AGENT_ROOM": self.home_room(),
            },
            // There is no download of the whole Building: the Master's
            // backups stay on the server (`hub/backups.rs`).
            "backup": {
                "download": false,
                "doc": "docs/backup-restore.md",
            },
        })
    }
}
