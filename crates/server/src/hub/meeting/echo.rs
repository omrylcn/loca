//! Whether a transcribed line is an agent's own answer, come back through somebody's microphone from their loudspeaker.
//!
//! Pure. Words are folded as a spoken name is (`named.rs`) and two match
//! when they are equal or share their first letters, since a transcriber
//! hears an ending wrong more often than a beginning. A line that only
//! partly repeats the answer is kept whole, and so is a line of a few words,
//! which may be the reply the answer asked for: losing a person's true words
//! is worse than a line with some echo in it.
use super::named::words;

/// How many of an answer's words a page can have read: at most 400
/// characters are read aloud.
const SPOKEN_WORDS: usize = 100;
/// Words this long match by their first letters.
const STEM: usize = 4;
/// A line of up to this many words is short: it follows only where all of
/// it stands in the answer in a row, and is a person's even then.
const SHORT: usize = 3;
/// How much of a line, in percent, must follow the answer to be its echo.
pub(super) const ECHO_FROM: usize = 60;
/// Below this much it is surely a person's: such a line stops an agent.
pub(super) const PERSON_BELOW: usize = 30;

/// The lines of `text` that are read aloud: no code, no quote and no table,
/// as the page leaves them out (`speech-text.js`).
pub(super) fn read_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut fenced = false;
    text.lines().map(str::trim_start).filter(move |line| {
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            return false;
        }
        !(fenced || line.starts_with('>') || line.starts_with('|'))
    })
}

/// The words of `text` that are read aloud, folded, without its addresses.
pub(super) fn spoken_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in read_lines(text) {
        let said: Vec<&str> = line
            .split_whitespace()
            .filter(|word| !word.contains("://"))
            .collect();
        out.extend(words(&said.join(" ")));
        if out.len() >= SPOKEN_WORDS {
            out.truncate(SPOKEN_WORDS);
            break;
        }
    }
    out
}

fn alike(a: &str, b: &str) -> bool {
    let stem = |word: &str| {
        word.char_indices()
            .nth(STEM - 1)
            .map(|(at, c)| at + c.len_utf8())
    };
    a == b
        || match (stem(a), stem(b)) {
            (Some(x), Some(y)) => a[..x] == b[..y],
            _ => false,
        }
}

/// The most words of `line` found in `part`, in the same order.
fn in_order(line: &[String], part: &[String]) -> usize {
    let mut best = vec![0usize; part.len() + 1];
    for word in line {
        let mut diagonal = 0;
        for (at, other) in part.iter().enumerate() {
            let above = best[at + 1];
            best[at + 1] = match alike(word, other) {
                true => diagonal + 1,
                false => above.max(best[at]),
            };
            diagonal = above;
        }
    }
    best[part.len()]
}

/// `text` is too short to be told from a person's reply ("yes", "merge it").
pub(super) fn is_short(text: &str) -> bool {
    words(text).len() <= SHORT
}

/// How much of `text`, a transcribed line, repeats in order the answer whose
/// words are `spoken`, in percent; a short line does wholly or not at all.
pub(super) fn follows(text: &str, spoken: &[String]) -> usize {
    let line = words(text);
    if line.is_empty() || spoken.is_empty() {
        return 0;
    }
    if line.len() <= SHORT {
        let whole = spoken
            .windows(line.len())
            .any(|run| run.iter().zip(&line).all(|(a, b)| alike(a, b)));
        return if whole { 100 } else { 0 };
    }
    // Windows of twice the line, each half over the next: words far apart
    // in a long answer do not add up to an echo.
    let most = (0..spoken.len())
        .step_by(line.len())
        .map(|from| {
            let to = spoken.len().min(from + 2 * line.len());
            in_order(&line, &spoken[from..to])
        })
        .max();
    most.unwrap_or(0) * 100 / line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "The build is green since this morning. Two tests were slow, \
        and I moved them to the nightly run. Kerem can merge it when the review is done.";

    fn echo(line: &str, answer: &str) -> bool {
        !is_short(line) && follows(line, &spoken_words(answer)) >= ECHO_FROM
    }

    #[test]
    fn the_answer_heard_back_is_an_echo_also_when_misheard() {
        for line in [
            "The build is green since this morning.",
            "the build is green this morning two test were slow",
            "and I move them to the nightly run",
            "Kerem can merge it",
            "bild is green since this mourning two tests",
        ] {
            assert!(echo(line, ANSWER), "{line}");
        }
    }

    #[test]
    fn a_persons_own_words_are_not() {
        for line in [
            "wait, which tests do you mean by slow ones",
            "no, stop",
            "can we ship it on Friday then",
            "green build",
            // Its words are the answer's, and a person may well say them back.
            "Kerem can merge",
            "nightly run",
            "",
            "...",
            // Some echo and then the person: kept whole.
            "is green since hold on I think we should ask Lale before that",
        ] {
            assert!(!echo(line, ANSWER), "{line}");
        }
    }

    #[test]
    fn turkish_endings_and_capitals_do_not_hide_an_echo() {
        let answer = "Derleme bu sabahtan beri yeşil. İki testi gece koşusuna aldım.";
        assert!(echo("DERLEME bu sabahtan beri yesil", answer));
        assert!(echo("iki testin gece koşusunda aldım", answer));
        assert!(!echo("peki gece koşusu kaçta başlıyor bugün", answer));
    }

    #[test]
    fn words_scattered_over_a_long_answer_are_not_an_echo() {
        let filler = "lorem ipsum dolor sit amet consectetur adipiscing elit ".repeat(3);
        let answer = format!("we {filler} should {filler} ship {filler} today");
        assert!(!echo("we should ship today", &answer));
        assert!(echo(
            "we should ship today",
            "I think we should ship it today"
        ));
    }

    #[test]
    fn what_is_not_read_aloud_is_not_expected_back() {
        let answer = "Fixed:\n```\ncargo test everything\n```\n> you asked for it\n| a | b |\n\
            see https://example.org/run now";
        assert_eq!(spoken_words(answer), ["fixed", "see", "now"]);
        assert_eq!(spoken_words(&"word ".repeat(400)).len(), SPOKEN_WORDS);
    }
}
