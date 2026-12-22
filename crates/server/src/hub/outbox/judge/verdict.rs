//! What the model's answers mean for a held message: pass, hold or unsure, by two thresholds, and the hash of the rules it was asked.

use protocol::JudgeState;
use sha2::{Digest, Sha256};

/// Every rule kept at least this surely: the message passes. Fixed, not a
/// setting.
pub const PASS_AT: f64 = 0.90;
/// Any rule kept less surely than this: the model would hold it.
pub const HOLD_BELOW: f64 = 0.50;

/// The model's verdict on one held message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Hold,
    Unsure,
}

impl Verdict {
    /// The hold's check state the verdict writes.
    pub fn state(self) -> JudgeState {
        match self {
            Verdict::Pass => JudgeState::Pass,
            Verdict::Hold => JudgeState::Hold,
            Verdict::Unsure => JudgeState::Unsure,
        }
    }
}

/// Pass when every rule is kept at [`PASS_AT`] or more; hold when some rule
/// is kept below [`HOLD_BELOW`]; unsure otherwise, and with no answers.
pub fn verdict(kept: &[f64]) -> Verdict {
    if kept.iter().any(|p| *p < HOLD_BELOW) {
        Verdict::Hold
    } else if !kept.is_empty() && kept.iter().all(|p| *p >= PASS_AT) {
        Verdict::Pass
    } else {
        Verdict::Unsure
    }
}

/// The hash of the rules a check asked, with the check step and the model,
/// so a verdict counts only while all three are unchanged.
pub fn rules_hash(rules: &[String], check: &str, model: &str) -> String {
    let mut hasher = Sha256::new();
    for part in rules.iter().map(String::as_str).chain([check, model]) {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_needs_every_rule_at_ninety_and_any_below_half_holds() {
        assert_eq!(verdict(&[0.97, 0.90]), Verdict::Pass);
        assert_eq!(verdict(&[0.97, 0.89]), Verdict::Unsure);
        assert_eq!(verdict(&[0.97, 0.04]), Verdict::Hold);
        assert_eq!(verdict(&[]), Verdict::Unsure);
    }

    #[test]
    fn the_hash_changes_with_the_rules_the_check_and_the_model() {
        let rules = vec!["a".to_string(), "b".to_string()];
        let one = rules_hash(&rules, "send", "m");
        assert_eq!(one, rules_hash(&rules, "send", "m"));
        assert_ne!(one, rules_hash(&rules, "advise", "m"));
        assert_ne!(one, rules_hash(&rules, "send", "n"));
        assert_ne!(one, rules_hash(&["ab".to_string()], "send", "m"));
    }
}
