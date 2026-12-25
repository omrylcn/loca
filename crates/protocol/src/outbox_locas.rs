//! An agent's Outbox per loca on the wire: the level its approver chooses for one loca, and the list of its locas with theirs.
//!
//! A level says, for one agent in one loca, whether its messages there wait
//! for its approver and how a waiting one is checked. Where nobody chose,
//! the agent's own policy and check step are the default; the Building's
//! least holds over both.

use serde::{Deserialize, Serialize};

use crate::{OutboxCheck, OutboxPolicy};

/// What an approver chooses for one agent in one loca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutboxLevel {
    /// Its messages go out unheld (the least may still hold them).
    Free,
    /// They wait; the approver checks each.
    Me,
    /// They wait; the Outbox model reads each and advises the approver.
    Advise,
    /// They wait; the model sends what keeps every rule, the approver checks the rest.
    Send,
}

impl OutboxLevel {
    /// Every level, the least strict first.
    pub const ALL: [OutboxLevel; 4] = [
        OutboxLevel::Free,
        OutboxLevel::Me,
        OutboxLevel::Advise,
        OutboxLevel::Send,
    ];

    /// The stored word.
    pub fn word(self) -> &'static str {
        match self {
            OutboxLevel::Free => "free",
            OutboxLevel::Me => "me",
            OutboxLevel::Advise => "advise",
            OutboxLevel::Send => "send",
        }
    }

    /// A stored word read back; anything unknown is `me`: held, the person's own check.
    pub fn from_word(word: &str) -> Self {
        match word {
            "free" => OutboxLevel::Free,
            "advise" => OutboxLevel::Advise,
            "send" => OutboxLevel::Send,
            _ => OutboxLevel::Me,
        }
    }

    /// The check step a waiting message takes here; `None` for free.
    pub fn check(self) -> Option<OutboxCheck> {
        match self {
            OutboxLevel::Free => None,
            OutboxLevel::Me => Some(OutboxCheck::Me),
            OutboxLevel::Advise => Some(OutboxCheck::Advise),
            OutboxLevel::Send => Some(OutboxCheck::Send),
        }
    }

    /// The level that says "held, checked by `check`", or free.
    pub fn held(held: bool, check: OutboxCheck) -> Self {
        match (held, check) {
            (false, _) => OutboxLevel::Free,
            (true, OutboxCheck::Me) => OutboxLevel::Me,
            (true, OutboxCheck::Advise) => OutboxLevel::Advise,
            (true, OutboxCheck::Send) => OutboxLevel::Send,
        }
    }
}

/// What `POST /coworker/entry-requests/{id}/accept` may carry: the level
/// for each loca the accept lets the agent into.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryAccept {
    pub outbox: Option<OutboxLevel>,
}

/// `PUT /coworker/agents/{agent_id}/outbox/locas/{room}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxLevelChoice {
    pub level: OutboxLevel,
}

/// The agent's own setting, which holds in every loca nobody chose for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxLocaDefault {
    pub policy: OutboxPolicy,
    pub check: OutboxCheck,
}

/// One loca of an agent as its approver reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxLoca {
    /// Its id; `None` where the approver may not be told which loca it is.
    pub loca: Option<String>,
    pub loca_name: Option<String>,
    /// The floor it is on, its id and name; `None` on the Ground floor, for
    /// a Birebir or someone's own loca, and where it is unnamed.
    #[serde(default)]
    pub floor: Option<String>,
    #[serde(default)]
    pub floor_name: Option<String>,
    /// Unnamed: the approver may not be told which loca it is.
    pub hidden: bool,
    /// The handle a hidden loca is chosen by, in place of its id.
    pub seat: Option<String>,
    /// The agent is in it now (not paused there); `false` for a choice
    /// kept from before.
    pub present: bool,
    /// Somebody chose for it; `false`: the default holds.
    pub chosen: bool,
    /// Its approver was asked and keeps the default here: it follows the
    /// default, also when the default changes. Never with a level.
    #[serde(default)]
    pub kept_default: bool,
    /// Its approver still has to choose here: the agent is in it, nobody
    /// chose or kept the default, and it is neither archived nor one of the
    /// approver's own places.
    #[serde(default)]
    pub to_choose: bool,
    /// The choice, when one was made.
    pub level: Option<OutboxLevel>,
    /// What holds there now: the choice or the default, never below the
    /// least, and never a model step that cannot happen there (an unnamed
    /// loca does not tell by it that it is a Birebir).
    pub in_force: OutboxLevel,
    /// The levels its approver may choose there now.
    pub levels: Vec<OutboxLevel>,
    /// Who chose it, or kept the default (their name now), and when.
    pub set_by: Option<String>,
    pub set_at: Option<u64>,
}

/// `GET /coworker/agents/{agent_id}/outbox/locas`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxLocas {
    pub agent: String,
    pub default: OutboxLocaDefault,
    /// The levels the Building lets its approver choose now in any loca.
    pub levels: Vec<OutboxLevel>,
    pub locas: Vec<OutboxLoca>,
}
