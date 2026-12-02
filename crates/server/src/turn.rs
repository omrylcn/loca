//! Deciding when the writing addressed to one agent is one complete turn, in
//! time its caller supplies.
//!
//! A pure, synchronous detector, told about messages, typing and timer ticks.
//!
//! PRINCIPLES "A message is not a model call": a short writing sequence may
//! reach an agent as one turn, a short quiet window closes it, and a hard
//! maximum age anchored to the first message bounds it, so continuous typing
//! never postpones delivery forever. This module owns that decision and
//! nothing else. It holds no socket and no clock: the session (`ws.rs`) tells
//! it what happened and when, and does what it answers. Time is milliseconds
//! on the caller's monotonic clock, so every rule is tested in virtual time.
//!
//! `TurnDetector` is the seam: `QuietWindow` is the rule used today, and a
//! detector that reads the words (an end-of-turn model) can implement the same
//! trait later without the session changing.

/// Milliseconds on a monotonic clock the caller owns.
pub(crate) type Millis = u64;

/// Who wrote a message, as far as deciding a turn needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A person: their typing signal says they are still writing.
    Person,
    /// Another agent. Its typing signal means "replying" (its model is at
    /// work, possibly for someone else), so it never holds this turn; its
    /// turns get a longer quiet window instead (`TurnLimits::agent_quiet_ms`).
    Agent,
    /// The agent this detector delivers to: its own echo.
    Myself,
}

/// One message on its way to the agent.
pub(crate) struct Fragment<M> {
    pub(crate) message: M,
    /// The writer's name, as typing signals name it.
    pub(crate) sender: String,
    pub(crate) origin: Origin,
    /// A room announcement: delivered at once, with whatever is pending.
    pub(crate) announcement: bool,
    /// The sender says this turn is complete (voice input will, at the end of
    /// an utterance): the turn closes at once.
    pub(crate) complete: bool,
}

/// What the detector answers after each event.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict<M> {
    /// Deliver these messages now, in this order, as one turn. A message that
    /// arrived after that turn was due may still be pending: ask `timer` at
    /// the same instant for what comes next.
    Deliver(Vec<M>),
    /// A turn is pending: tell the detector the time (`timer`) at this
    /// instant, unless another event comes first.
    WaitUntil(Millis),
    /// Nothing is pending and no timer is needed.
    Idle,
}

/// The seam between a session and whatever decides that a turn is complete.
/// Every method takes the current instant; the answer replaces any earlier
/// `WaitUntil`.
pub(crate) trait TurnDetector<M> {
    /// A message addressed to the agent arrived.
    fn fragment(&mut self, now: Millis, fragment: Fragment<M>) -> Verdict<M>;
    /// Someone in the loca started (`on`) or stopped typing.
    fn typing(&mut self, now: Millis, who: &str, on: bool) -> Verdict<M>;
    /// The instant of an earlier `WaitUntil` arrived (possibly late), or a
    /// `Deliver` asks what comes next.
    fn timer(&mut self, now: Millis) -> Verdict<M>;
    /// Drop what is pending without delivering it (`/stop`). The messages stay
    /// in history; only their live delivery is cancelled.
    fn discard(&mut self);
}

/// The loca's turn settings, already clamped by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TurnLimits {
    /// A turn holding this many messages closes at once.
    pub(crate) max_messages: usize,
    /// The quiet window of a turn written only by people.
    pub(crate) quiet_ms: Millis,
    /// The quiet window of a turn that holds a message from another agent:
    /// agents write in parts with model time between them, and their
    /// "replying" signal does not hold a turn.
    pub(crate) agent_quiet_ms: Millis,
    /// Hard age from the turn's first message; never extended.
    pub(crate) max_wait_ms: Millis,
}

/// How long an `on` is trusted without news. The browser repeats `on` every
/// 2 s while the words keep changing (`web/assets/socket.js`), so a live
/// writer keeps it fresh and a frozen or closed tab lets it lapse.
pub(crate) const TYPING_VALID_MS: Millis = 4_000;

/// A writer whose message is in the pending turn.
#[derive(Debug)]
struct Writer {
    name: String,
    person: bool,
    /// Their last message in this turn, or when they last said they stopped
    /// typing.
    last_activity: Millis,
}

/// The rule in use: a quiet window that knows about typing.
///
/// - A message opens or extends the pending turn. The hard deadline is the
///   first message plus `max_wait_ms`; reaching `max_messages`, an
///   announcement or a fragment marked complete closes the turn at once. The
///   agent's own echo is ignored.
/// - The quiet window is `agent_quiet_ms` when another agent wrote in the
///   turn, else `quiet_ms`. It counts from the last activity of the turn's
///   writers: their last message, or the moment one of the people among them
///   stops typing. An `off` is that moment; an `on` not renewed within
///   `TYPING_VALID_MS` stops at its expiry. So while a writer types, the
///   turn waits for them, never past the hard deadline.
/// - Only typing frames and expiry change who is typing. A message does not
///   end its sender's typing: the browser posts the message over REST and
///   signals typing over the socket, so the `on` for the next message can
///   arrive before the message it follows.
/// - Typing by anyone with no message in the turn changes nothing; it is
///   remembered (until it lapses) only so it counts if they write.
/// - Once a turn is due it closes, whatever arrives before the timer tick.
#[derive(Debug)]
pub(crate) struct QuietWindow<M> {
    limits: TurnLimits,
    pending: Vec<M>,
    opened_at: Millis,
    writers: Vec<Writer>,
    /// Who said `on`, and when they last said it. Not turn state: a person
    /// still typing when a turn closes is still typing in the next.
    typing: Vec<(String, Millis)>,
}

impl<M> QuietWindow<M> {
    pub(crate) fn new(limits: TurnLimits) -> Self {
        Self {
            limits,
            pending: Vec::new(),
            opened_at: 0,
            writers: Vec::new(),
            typing: Vec::new(),
        }
    }

    fn window(&self) -> Millis {
        if self.writers.iter().any(|w| !w.person) {
            self.limits.agent_quiet_ms
        } else {
            self.limits.quiet_ms
        }
    }

    /// When the pending turn closes unless something else happens first.
    fn due(&self) -> Millis {
        let hard = self.opened_at.saturating_add(self.limits.max_wait_ms);
        let quiet_from = self
            .writers
            .iter()
            .map(|w| {
                let typing_ends = self
                    .typing
                    .iter()
                    .find(|(name, _)| w.person && *name == w.name)
                    .map_or(0, |(_, on_at)| on_at.saturating_add(TYPING_VALID_MS));
                w.last_activity.max(typing_ends)
            })
            .max()
            .unwrap_or(self.opened_at);
        quiet_from.saturating_add(self.window()).min(hard)
    }

    fn overdue(&self, now: Millis) -> bool {
        !self.pending.is_empty() && now >= self.due()
    }

    fn verdict(&mut self, now: Millis) -> Verdict<M> {
        if self.pending.is_empty() {
            Verdict::Idle
        } else if self.overdue(now) || self.pending.len() >= self.limits.max_messages {
            Verdict::Deliver(self.close())
        } else {
            Verdict::WaitUntil(self.due())
        }
    }

    fn push(&mut self, now: Millis, message: M) {
        if self.pending.is_empty() {
            self.opened_at = now;
        }
        self.pending.push(message);
    }

    fn close(&mut self) -> Vec<M> {
        self.writers.clear();
        std::mem::take(&mut self.pending)
    }

    fn note_message(&mut self, now: Millis, sender: String, person: bool) {
        match self.writers.iter_mut().find(|w| w.name == sender) {
            Some(writer) => writer.last_activity = now,
            None => self.writers.push(Writer {
                name: sender,
                person,
                last_activity: now,
            }),
        }
    }

    /// Forget `on`s too old to matter to any turn.
    fn forget_lapsed_typing(&mut self, now: Millis) {
        let reach = TYPING_VALID_MS
            + self.limits.quiet_ms.max(self.limits.agent_quiet_ms)
            + self.limits.max_wait_ms;
        self.typing
            .retain(|(_, on_at)| on_at.saturating_add(reach) > now);
    }
}

impl<M> TurnDetector<M> for QuietWindow<M> {
    fn fragment(&mut self, now: Millis, fragment: Fragment<M>) -> Verdict<M> {
        let closes_now = fragment.announcement || fragment.complete;
        if self.overdue(now) && !closes_now {
            // The pending turn was due before this message arrived: it goes
            // out as it was, and this message opens the next (`timer`).
            let due = self.close();
            if fragment.origin != Origin::Myself {
                self.push(now, fragment.message);
                self.note_message(now, fragment.sender, fragment.origin == Origin::Person);
            }
            return Verdict::Deliver(due);
        }
        if fragment.announcement {
            // Immediate, but flushing pending chat WITH it still costs one turn.
            self.push(now, fragment.message);
            return Verdict::Deliver(self.close());
        }
        if fragment.origin == Origin::Myself {
            // Ignored before any timer, so the agent's own reply can never
            // delay the person's next turn.
            return self.verdict(now);
        }
        self.push(now, fragment.message);
        self.note_message(now, fragment.sender, fragment.origin == Origin::Person);
        if fragment.complete || self.pending.len() >= self.limits.max_messages {
            return Verdict::Deliver(self.close());
        }
        self.verdict(now)
    }

    fn typing(&mut self, now: Millis, who: &str, on: bool) -> Verdict<M> {
        // Decided by the deadline, not by which arrives first: a turn that
        // was due before this signal closes without it.
        let due = self.overdue(now).then(|| self.close());
        self.forget_lapsed_typing(now);
        let known = self.typing.iter().position(|(name, _)| name == who);
        match (on, known) {
            (true, Some(at)) => self.typing[at].1 = now,
            (true, None) => self.typing.push((who.to_string(), now)),
            (false, Some(at)) => {
                let (_, on_at) = self.typing.swap_remove(at);
                // Typing stopped now, or at its expiry if the `on` lapsed
                // first. Agents' signals never move a turn.
                let stopped = now.min(on_at.saturating_add(TYPING_VALID_MS));
                if let Some(writer) = self.writers.iter_mut().find(|w| w.person && w.name == who) {
                    writer.last_activity = writer.last_activity.max(stopped);
                }
            }
            // An `off` with no `on` before it.
            (false, None) => {}
        }
        match due {
            Some(messages) => Verdict::Deliver(messages),
            None => self.verdict(now),
        }
    }

    fn timer(&mut self, now: Millis) -> Verdict<M> {
        self.verdict(now)
    }

    fn discard(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
