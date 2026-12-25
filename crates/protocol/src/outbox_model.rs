//! The Outbox model on the wire: an agent's check step and rules, a person's default, the Building's model settings, and a hold's verdict.
//!
//! An agent's approver chooses how its held messages are checked: by the
//! approver alone (`me`), by the Building's Outbox model first with the
//! approver deciding (`advise`), or by the model sending what keeps every
//! rule (`send`, only while the Master allows it). The model never
//! discards, edits or rejects; what it does not pass waits for a person.
//! None of these types carries the Outbox key or a held message's words.

use serde::{Deserialize, Serialize};

use crate::OutboxPolicy;

/// How an agent's held messages are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutboxCheck {
    /// "I check every message": the approver decides alone.
    #[default]
    Me,
    /// "The model checks first; I decide": its verdict is shown on the hold.
    Advise,
    /// "The model sends what passes; I check the rest".
    Send,
}

impl OutboxCheck {
    /// Every check step, the person's own first.
    pub const ALL: [OutboxCheck; 3] = [OutboxCheck::Me, OutboxCheck::Advise, OutboxCheck::Send];

    /// The stored word.
    pub fn word(self) -> &'static str {
        match self {
            OutboxCheck::Me => "me",
            OutboxCheck::Advise => "advise",
            OutboxCheck::Send => "send",
        }
    }

    /// A stored word read back; anything unknown is `me`, the person's own check.
    pub fn from_word(word: &str) -> Self {
        match word {
            "advise" => OutboxCheck::Advise,
            "send" => OutboxCheck::Send,
            _ => OutboxCheck::Me,
        }
    }
}

impl OutboxPolicy {
    /// Every policy, the least strict first.
    pub const ALL: [OutboxPolicy; 3] = [
        OutboxPolicy::Free,
        OutboxPolicy::Outside,
        OutboxPolicy::Always,
    ];

    /// A policy's stored word, `free` included.
    pub fn word(self) -> &'static str {
        self.stored().unwrap_or("free")
    }

    /// A stored word read back, `free` included; unknown words read as the strictest.
    pub fn from_word(word: &str) -> Self {
        match word {
            "free" => OutboxPolicy::Free,
            other => OutboxPolicy::from_stored(other),
        }
    }

    /// Its name, as every page and notice says it.
    pub fn label(self) -> &'static str {
        match self {
            OutboxPolicy::Free => "Send freely",
            OutboxPolicy::Outside => "Ask me outside our places",
            OutboxPolicy::Always => "Ask me always",
        }
    }

    /// What it does, in one sentence.
    pub fn says(self) -> &'static str {
        match self {
            OutboxPolicy::Free => "Its messages go out at once, wherever it writes.",
            OutboxPolicy::Outside => {
                "Its messages wait for its approver, except in the approver's Birebir with it \
                 and in the approver's My loca."
            }
            OutboxPolicy::Always => {
                "Every message it writes waits for its approver, even in the approver's Birebir \
                 and My loca."
            }
        }
    }

    /// The policy as a page offers it: its word, its name and what it does.
    pub fn choice(self) -> PolicyChoice {
        PolicyChoice {
            value: self,
            label: self.label().into(),
            says: self.says().into(),
        }
    }
}

/// A policy as a page offers it: the server says its name and what it
/// does, so no page keeps a copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyChoice {
    pub value: OutboxPolicy,
    pub label: String,
    pub says: String,
}

/// Whether the Building's model key is saved and opens here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyState {
    /// None is saved.
    None,
    /// One is saved and opens for the model's origin.
    Saved,
    /// One is saved and does not open (another root key, another origin):
    /// the Master enters it again.
    EnterAgain,
}

/// Why a held message was not sent to the model; stored as its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    Birebir,
    NoRules,
    OnlyFiles,
    Unreadable,
}

impl SkipReason {
    const ALL: [SkipReason; 4] = [
        SkipReason::Birebir,
        SkipReason::NoRules,
        SkipReason::OnlyFiles,
        SkipReason::Unreadable,
    ];

    /// The stored word.
    pub fn word(self) -> &'static str {
        match self {
            SkipReason::Birebir => "birebir",
            SkipReason::NoRules => "no_rules",
            SkipReason::OnlyFiles => "only_files",
            SkipReason::Unreadable => "unreadable",
        }
    }

    /// A stored word read back; `None` for one that is not a reason.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.word() == word)
    }

    /// The sentence its approver reads.
    pub fn sentence(self) -> &'static str {
        match self {
            SkipReason::Birebir => "a Birebir is never sent to a model",
            SkipReason::NoRules => "there are no rules to check",
            SkipReason::OnlyFiles => "only files; a person checks it",
            SkipReason::Unreadable => "its words could not be read",
        }
    }

    /// A check asked again could give a verdict: there may be rules now.
    pub fn may_change(self) -> bool {
        self == SkipReason::NoRules
    }
}

/// Which kind of API the Building's Outbox model speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelKind {
    /// A decision model: OpenRouter's `decisions`, Ollama's `systemone`.
    #[default]
    Decision,
    /// An OpenAI-compatible chat model with a JSON answer.
    Chat,
}

impl ModelKind {
    /// The stored word.
    pub fn word(self) -> &'static str {
        match self {
            ModelKind::Decision => "decision",
            ModelKind::Chat => "chat",
        }
    }

    /// A stored word read back; anything unknown is a decision model.
    pub fn from_word(word: &str) -> Self {
        match word {
            "chat" => ModelKind::Chat,
            _ => ModelKind::Decision,
        }
    }
}

/// The path a Test found the model answering at, kept for the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelEndpoint {
    /// A decision model at `{address}/decisions`.
    Decisions,
    /// A decision model at `{address}/systemone`.
    Systemone,
    /// A chat model with a strict `json_schema` answer.
    ChatSchema,
    /// A chat model with a `json_object` answer.
    ChatObject,
}

impl ModelEndpoint {
    /// Every endpoint, in the order a Test tries those of a kind.
    pub const ALL: [ModelEndpoint; 4] = [
        ModelEndpoint::Decisions,
        ModelEndpoint::Systemone,
        ModelEndpoint::ChatSchema,
        ModelEndpoint::ChatObject,
    ];

    /// The stored word.
    pub fn word(self) -> &'static str {
        match self {
            ModelEndpoint::Decisions => "decisions",
            ModelEndpoint::Systemone => "systemone",
            ModelEndpoint::ChatSchema => "chat_schema",
            ModelEndpoint::ChatObject => "chat_object",
        }
    }

    /// A stored word read back; `None` for one that is not an endpoint.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.word() == word)
    }

    /// The kind of model that answers here.
    pub fn kind(self) -> ModelKind {
        match self {
            ModelEndpoint::Decisions | ModelEndpoint::Systemone => ModelKind::Decision,
            ModelEndpoint::ChatSchema | ModelEndpoint::ChatObject => ModelKind::Chat,
        }
    }
}

/// Where a held message's model check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JudgeState {
    /// Waiting for the model.
    Queued,
    /// Every rule kept surely enough.
    Pass,
    /// Some rule may be broken: it waits for its person.
    Hold,
    /// Neither: it waits for its person.
    Unsure,
    /// No verdict (a fault, a full queue): it waits for its person.
    Error,
    /// Not asked (a Birebir, no rules, only files, words that could not
    /// be read): it waits for its person.
    Skipped,
}

impl JudgeState {
    const ALL: [JudgeState; 6] = [
        JudgeState::Queued,
        JudgeState::Pass,
        JudgeState::Hold,
        JudgeState::Unsure,
        JudgeState::Error,
        JudgeState::Skipped,
    ];

    /// The stored word.
    pub fn word(self) -> &'static str {
        match self {
            JudgeState::Queued => "queued",
            JudgeState::Pass => "pass",
            JudgeState::Hold => "hold",
            JudgeState::Unsure => "unsure",
            JudgeState::Error => "error",
            JudgeState::Skipped => "skipped",
        }
    }

    /// A stored word read back; `None` for one that is not a state.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == word)
    }

    /// The model read the message and gave a verdict.
    pub fn is_verdict(self) -> bool {
        matches!(
            self,
            JudgeState::Pass | JudgeState::Hold | JudgeState::Unsure
        )
    }
}

/// One agent's Outbox as its approver reads it in Building › Coworker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOutbox {
    /// The policy in force: the stored one, at least the Building's least.
    pub policy: OutboxPolicy,
    /// That policy's name and what it does.
    pub choice: PolicyChoice,
    /// A level chosen for one of its locas holds its messages there.
    pub held_somewhere: bool,
    /// How many locas keep a level of their own, which this setting does
    /// not reach.
    pub own_levels: u32,
    pub check: OutboxCheck,
    /// The agent's own rules; the Building's rules apply too.
    pub rules: Vec<String>,
    /// Who last set its policy, check step or rules, by name; `null` never set.
    pub set_by: Option<String>,
    pub set_at: Option<u64>,
    /// How many of its messages wait now.
    pub waiting: u32,
    /// The policies its approver may choose for it now (at or above the
    /// Building's least policy), least strict first.
    pub policies: Vec<PolicyChoice>,
    /// The check steps its approver may choose now (`send` only while the
    /// Master allows the model to send).
    pub checks: Vec<OutboxCheck>,
}

/// An agent's Outbox as someone who is not its approver reads it (the
/// Master beside another person's agent, design §1): its policy, and
/// whether a loca's own level holds it somewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPolicyOnly {
    pub policy: OutboxPolicy,
    pub choice: PolicyChoice,
    /// A level chosen for one of its locas holds its messages there.
    pub held_somewhere: bool,
}

/// An agent's Outbox as its reader may read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AgentOutboxRead {
    Full(AgentOutbox),
    PolicyOnly(AgentPolicyOnly),
}

/// One agent `PUT /coworker/outbox` changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOutboxChanged {
    pub id: String,
    pub name: String,
    pub outbox: AgentOutbox,
}

/// `PUT /coworker/outbox`: every agent it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsOutboxChanged {
    pub agents: Vec<AgentOutboxChanged>,
}

/// A person's own choice for agents that become theirs later, and the
/// choice made at Accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxDefault {
    pub policy: OutboxPolicy,
    pub check: OutboxCheck,
}

/// `GET /coworker/outbox-default`: the person's own choice (`set`), else
/// the Building's policy for a new agent with the person's own check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxDefaultView {
    pub policy: OutboxPolicy,
    pub check: OutboxCheck,
    pub set: bool,
}

/// The Building's Outbox as an approver reads it beside their agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingOutboxBrief {
    pub rules: Vec<String>,
    /// The model is connected, turned on and not paused.
    pub model_on: bool,
    /// The Master allows the model to send.
    pub may_send: bool,
    pub least_policy: OutboxPolicy,
    pub new_agent_policy: OutboxPolicy,
    /// The host the words are sent to when the model is online; `null` on
    /// this machine (a loopback address) or with no model.
    pub online_host: Option<String>,
    /// `false` in a Building where who writes is not proven: there no
    /// policy but free can be set.
    pub available: bool,
    /// The policies an approver may choose now, least strict first.
    pub policies: Vec<PolicyChoice>,
    /// Every policy with its name and what it does, so a page names any
    /// policy it shows and keeps no copy.
    pub every_policy: Vec<PolicyChoice>,
    /// The check steps an approver may choose now.
    pub checks: Vec<OutboxCheck>,
    /// The most rules an agent (or the Building) has, and the most
    /// characters of one.
    pub rules_max: usize,
    pub rule_chars_max: usize,
    /// Failures in a row that pause the model.
    pub pause_after: u32,
}

/// `GET /building/outbox`: the Building's Outbox as the Master and the
/// Smasters read it in Building › Settings › Outbox; never the key, only
/// whether one is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildingOutboxView {
    pub enabled: bool,
    pub kind: ModelKind,
    pub address: String,
    pub model: String,
    pub may_send: bool,
    pub rules: Vec<String>,
    pub new_agent_policy: OutboxPolicy,
    pub least_policy: OutboxPolicy,
    /// The policies an approver (and the policy for a new agent) may be now:
    /// at or above the least policy.
    pub policies: Vec<PolicyChoice>,
    /// The least policies the Master may choose (only free where the Outbox
    /// cannot work).
    pub least_choices: Vec<PolicyChoice>,
    /// Every policy with its name and what it does.
    pub every_policy: Vec<PolicyChoice>,
    pub key_set: bool,
    pub key_state: KeyState,
    pub key_saved_at: Option<u64>,
    pub key_saved_by: Option<String>,
    pub paused_until: Option<u64>,
    pub endpoint: Option<ModelEndpoint>,
    pub tested: Option<OutboxTested>,
    pub model_on: bool,
    pub online_host: Option<String>,
    pub suggested_models: Vec<String>,
    pub last_24h: OutboxDay,
    pub editable: bool,
    pub available: bool,
    pub rules_max: usize,
    pub rule_chars_max: usize,
    pub pause_after: u32,
}

/// The last Test of the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxTested {
    pub at: u64,
    pub ms: Option<u64>,
    pub ok: Option<bool>,
}

/// The last 24 hours of checks, for Building › Settings › Outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OutboxDay {
    pub checked: u32,
    pub passed: u32,
    pub left_for_people: u32,
    pub not_answered: u32,
    pub sent_by_model: u32,
    pub average_ms: Option<u64>,
}

/// `POST /building/outbox/test`: whether the model answered as it must,
/// how long it took, and where; or why not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxTestAnswer {
    pub ok: bool,
    pub ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<ModelEndpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_checked: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a model check said of a held message, as its approver reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldJudge {
    pub state: JudgeState,
    /// A verdict on a message with files: the model read its words only,
    /// and a person checks the files.
    #[serde(default)]
    pub files_unchecked: bool,
    /// Its approver may ask for the check again: it failed, or was skipped
    /// for a reason that can change (there were no rules).
    #[serde(default)]
    pub again: bool,
    /// Why it is `error` or `skipped`, in words; never a key or the text.
    pub reason: Option<String>,
    /// Each rule checked, with how sure the model was that it is kept.
    pub rules: Vec<JudgedRule>,
    pub model: Option<String>,
    /// How long the model took, in milliseconds.
    pub ms: Option<u64>,
    pub at: Option<u64>,
}

/// One rule as the model judged it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgedRule {
    pub text: String,
    /// How sure the model was that the message keeps it, in percent (0–100).
    pub kept: u8,
}
