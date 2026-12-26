//! Which agents a spoken line names: the forms an agent is called by, and a Turkish-aware match with case suffixes, anywhere in the line.
//!
//! Phase 2b (D14): an agent's spoken forms come from its name alone
//! (`backend-bot` is also said `backend bot`); a profile-card alias comes
//! later. A form matches a word, or a run of words, of the line, compared
//! case-folded the Turkish way (`I`→`ı`, `İ`→`i`) and then without the
//! Turkish letters' marks, so `Backend'e`, `backende`, `BACKEND’in` and
//! `backendle` all name `backend`, while `backends` and `frontend` do not.
//! Deciding whether the person asked the agent something is the agent's own
//! judgement: a match only wakes it, and the line shows whom it woke.

/// The Turkish case and possessive endings an addressed name may carry, with
/// their buffer letters; the empty ending is the bare name.
const SUFFIXES: &[&str] = &[
    "", "a", "e", "ya", "ye", "i", "u", "yi", "yu", "da", "de", "ta", "te", "dan", "den", "tan",
    "ten", "in", "un", "nin", "nun", "la", "le", "yla", "yle", "na", "ne", "nda", "nde", "ndan",
    "nden", "ca", "ce", "cim", "cigim", "im", "um", "ciler", "ler", "lar",
];

/// Lower-case the Turkish way, then fold the Turkish letters to plain ones.
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(|c| match c {
            'I' => vec!['ı'],
            'İ' => vec!['i'],
            other => other.to_lowercase().collect(),
        })
        .map(|c| match c {
            'ı' => 'i',
            'ş' => 's',
            'ğ' => 'g',
            'ü' => 'u',
            'ö' => 'o',
            'ç' => 'c',
            'â' => 'a',
            'î' => 'i',
            'û' => 'u',
            other => other,
        })
        .collect()
}

/// The words of `text`, folded: letters and digits; an apostrophe joins a
/// name to its ending (`backend'e` is one word, `backende`).
pub(super) fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in fold(text).chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else if matches!(c, '\'' | '’' | '`') {
            continue;
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// The forms an agent named `name` is called by, as shown (for hotwords):
/// the name itself, and with `-`, `_` and `.` said as spaces.
pub(crate) fn spoken_forms(name: &str) -> Vec<String> {
    let name = name.trim().trim_start_matches('@');
    let mut forms = vec![name.to_string()];
    let spaced: String = name
        .chars()
        .map(|c| if matches!(c, '-' | '_' | '.') { ' ' } else { c })
        .collect();
    let spaced = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if !spaced.is_empty() && spaced != name {
        forms.push(spaced);
    }
    forms.retain(|form| !form.is_empty());
    forms
}

/// The form's words, folded; `None` for a form with no word in it.
fn form_words(form: &str) -> Option<Vec<String>> {
    let words = words(form);
    (!words.is_empty()).then_some(words)
}

/// `form` occurs in `line`: its words in a row, the last one with at most a
/// Turkish ending.
fn names(line: &[String], form: &[String]) -> bool {
    let Some((last, head)) = form.split_last() else {
        return false;
    };
    line.windows(form.len()).any(|window| {
        let (end, start) = window.split_last().expect("a window of at least one word");
        start == head
            && end
                .strip_prefix(last.as_str())
                .is_some_and(|rest| SUFFIXES.contains(&rest))
    })
}

/// The agents, of `agents` (`(principal, name)`), that `text` names.
pub(crate) fn named_in<'a>(
    text: &str,
    agents: &'a [(String, String)],
) -> Vec<&'a (String, String)> {
    let line = words(text);
    agents
        .iter()
        .filter(|(_, name)| {
            spoken_forms(name)
                .iter()
                .filter_map(|form| form_words(form))
                .any(|form| names(&line, &form))
        })
        .collect()
}

/// Agents whose spoken forms are empty or the same as another's: a spoken
/// name would wake both, or none (warned when one is brought in).
pub(crate) fn clashes(agents: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (_, name)) in agents.iter().enumerate() {
        let mine: Vec<Vec<String>> = spoken_forms(name)
            .iter()
            .filter_map(|form| form_words(form))
            .collect();
        let shared = agents.iter().enumerate().any(|(j, (_, other))| {
            j != i
                && spoken_forms(other)
                    .iter()
                    .filter_map(|form| form_words(form))
                    .any(|form| mine.contains(&form))
        });
        if mine.is_empty() || shared {
            out.push(name.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|name| (format!("pr_{name}"), name.to_string()))
            .collect()
    }

    fn woken(text: &str, of: &[(String, String)]) -> Vec<String> {
        named_in(text, of)
            .into_iter()
            .map(|(_, name)| name.clone())
            .collect()
    }

    #[test]
    fn a_name_is_heard_with_its_turkish_endings_anywhere_in_the_line() {
        let seated = agents(&["backend", "deniz-bot"]);
        for line in [
            "backend 412 merged mi",
            "Peki Backend'e soralım",
            "BACKEND’in fikri ne",
            "bunu backendle konuşalım",
            "backende sorarız, sonra bakarız",
            "tamam, backend.",
            "Bir de backendden duyalım",
        ] {
            assert_eq!(woken(line, &seated), ["backend"], "{line}");
        }
        for line in [
            "backends are down",
            "frontend ne diyor",
            "back end hazır mı",
            "",
            "backendcilerle konuştum ama",
        ] {
            assert!(woken(line, &seated).is_empty(), "{line}");
        }
    }

    #[test]
    fn a_name_with_a_dash_is_heard_spoken_as_words() {
        let seated = agents(&["deniz-bot"]);
        assert_eq!(spoken_forms("deniz-bot"), ["deniz-bot", "deniz bot"]);
        assert_eq!(woken("Deniz bot'a soralım", &seated), ["deniz-bot"]);
        assert_eq!(woken("deniz-bot hazır mı", &seated), ["deniz-bot"]);
        assert!(woken("Deniz geldi mi", &seated).is_empty());
    }

    #[test]
    fn the_turkish_capitals_fold_to_their_own_small_letters() {
        let seated = agents(&["İlkay", "Işık"]);
        assert_eq!(woken("ilkaya sor", &seated), ["İlkay"]);
        assert_eq!(woken("ışıkla konuştuk", &seated), ["Işık"]);
        assert_eq!(woken("ISIK nerede", &seated), ["Işık"]);
    }

    #[test]
    fn two_agents_named_in_one_line_both_wake() {
        let seated = agents(&["backend", "infra"]);
        assert_eq!(
            woken("backend ile infra birlikte baksın", &seated),
            ["backend", "infra"]
        );
    }

    #[test]
    fn a_name_two_agents_share_is_a_clash() {
        assert_eq!(
            clashes(&agents(&["backend", "infra"])),
            Vec::<String>::new()
        );
        assert_eq!(
            clashes(&agents(&["deniz-bot", "deniz_bot", "infra"])),
            ["deniz-bot", "deniz_bot"]
        );
        assert_eq!(clashes(&agents(&["---"])), ["---"]);
    }
}
