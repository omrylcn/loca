//! Whose words a transcribed line is while an agent speaks: the person's own, or the agent's come back through their microphone.
//!
//! MEET-13. The book keeps what was read a while (`Spoken` in `voice.rs`);
//! a line is compared with it by `echo.rs`, which knows only words.
use super::super::super::{echo, named};
use super::super::{Book, Now, Outcome};

/// How long after its end an answer's words may still come back as a line.
pub(crate) const ECHO_TAIL_MS: u64 = 2_000;
/// A person's line this long stops the agent.
pub(crate) const TALK_LINE_MS: u64 = 1_000;

/// Whose words a transcribed line is while an agent speaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LineOf {
    /// The person's own. `hushed`: where part of the line follows the
    /// answer, the agents (principals) the answer names; it wakes none of
    /// them, since the name may be the loudspeaker's.
    Person { hushed: Vec<String> },
    /// The agent's answer, come back through the person's microphone.
    /// `first`: the first such line of this person for this answer.
    Agent { first: bool },
}

/// A line as the transcriber stamped it.
#[derive(Clone, Copy)]
pub(crate) struct HeardLine<'a> {
    pub(crate) principal: &'a str,
    pub(crate) text: &'a str,
    pub(crate) from: u64,
    pub(crate) to: u64,
}

impl Book {
    /// Whose words a transcribed line is. One that is surely the person's
    /// own, and long enough, stops the agent it was said over. A short line
    /// is a person's whatever it repeats, and once the agent is silent it is
    /// compared with nothing.
    pub(crate) fn voice_line(
        &mut self,
        now: Now,
        room: &str,
        line: HeardLine<'_>,
    ) -> (LineOf, Outcome) {
        let mut out = Outcome::default();
        let mut hushed = Vec::new();
        let Some(meeting) = self.meetings.get_mut(room) else {
            return (LineOf::Person { hushed }, out);
        };
        let agents: Vec<(String, String)> = meeting
            .agents
            .roster()
            .into_iter()
            .map(|agent| (agent.principal_id, agent.name))
            .collect();
        let short = echo::is_short(line.text);
        let tail = if short { 0 } else { ECHO_TAIL_MS };
        let near = meeting.voice.spoken.iter_mut().filter(|s| {
            line.to > s.from && s.to.is_none_or(|to| line.from < to.saturating_add(tail))
        });
        let mut repeats = 0;
        for spoken in near {
            let follows = echo::follows(line.text, &spoken.words);
            repeats = repeats.max(follows);
            if follows >= echo::ECHO_FROM && !short {
                // A speech is told of once, whichever of its parts it repeats.
                let question = spoken.question;
                let speech = meeting.voice.spoken.iter_mut();
                let first = speech
                    .filter(|s| s.question == question)
                    .fold(true, |first, s| {
                        s.told.insert(line.principal.to_string()) && first
                    });
                return (LineOf::Agent { first }, out);
            }
            if follows >= echo::PERSON_BELOW {
                let named = named::named_in(&spoken.text, &agents);
                hushed.extend(named.into_iter().map(|(agent, _)| agent.clone()));
            }
        }
        let over_it = meeting
            .voice
            .spoken
            .back()
            .is_some_and(|s| s.to.is_none() && line.from >= s.from);
        let said = line.to.saturating_sub(line.from) >= TALK_LINE_MS;
        if over_it && said && repeats < echo::PERSON_BELOW {
            meeting.talked_over(now, room, &mut out);
        }
        (LineOf::Person { hushed }, out)
    }
}
