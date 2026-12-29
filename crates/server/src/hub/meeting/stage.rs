//! A Meeting's stage given to an agent, the hub's side: the give and the turn it wakes the agent to, the views it shows, the sweep.
//!
//! MEET-12. A person seated in the meeting gives the stage to an agent that
//! sits in it (`meeting_stage_give`); the agent never takes it, asks for it
//! or passes it on. The agent then hears one `meeting_stage_given` on its
//! own loca sockets, as a spoken name reaches it (`transcript.rs`), and shows
//! views with its own credential (`routes/meeting_stage.rs`). A view is
//! words in front of the whole meeting, so an agent whose words wait for
//! approval in this loca (its Outbox) neither gets the stage nor shows
//! anything: asked from the store without the `audio` lock at the give and
//! again at every view; the sweep ends the view of one whose words begin to
//! wait. Where the loca refuses the agent's messages (`room_refusal`:
//! Paused, Restricted) it refuses its view with the same sentence, but for
//! round robin, whose turns are of the chat: the stage was given by hand.
//! The book keeps the rest (`book/stage.rs`); nothing
//! here writes to the store, and no body or title is logged.
use protocol::audio::stage::{MAX_VIEW_BODY, MAX_VIEW_TITLE};
use protocol::audio::{MeetingView, MeetingViewKind};
use protocol::ServerFrame;

use super::super::super::post::PostRank;
use super::super::super::profile_card::{bidi_control, emoji_joiner, invisible};
use super::super::super::{secret_hash, Hub, PostReject, RecoverMutex};
use super::super::{AudioBook, Read};
use super::agents::AgentRead;
use super::book::agents::InLoca;
use super::book::stage::{Given, ShowRefusal};
use super::channel::ACT_EVERY_MS;
use super::eligibility::MEETING_EXTENSION;
use super::types::{Now, Outcome, Refusal, SocketId};

/// One `meeting_stage_give`, as the channel knows its sender.
pub(super) struct StageAct<'a> {
    pub(super) socket: SocketId,
    pub(super) token: &'a str,
    pub(super) room: &'a str,
    pub(super) now: Now,
}

/// Why an agent's view was not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StageReject {
    /// The caller does not have the stage here.
    NotYours,
    /// Shown too often.
    Rate,
    /// Its words wait for approval here.
    Held,
    /// The store could not answer.
    Unavailable,
    /// The loca refuses what it says now, with this sentence.
    Refused(String),
    /// The view itself: what is wrong with it.
    Unfit(String),
}

impl From<ShowRefusal> for StageReject {
    fn from(refusal: ShowRefusal) -> Self {
        match refusal {
            ShowRefusal::NotYours => Self::NotYours,
            ShowRefusal::Rate => Self::Rate,
        }
    }
}

/// A picture an emoji is made of: the symbols and pictographs, not letters,
/// digits or the punctuation of code.
fn pictograph(c: char) -> bool {
    matches!(c, '\u{A9}' | '\u{AE}' | '\u{203C}' | '\u{2049}' | '\u{2122}' | '\u{2139}'
        | '\u{2194}'..='\u{21AA}' | '\u{231A}'..='\u{23FF}' | '\u{25AA}'..='\u{27BF}'
        | '\u{2934}'..='\u{2935}' | '\u{2B05}'..='\u{2B55}' | '\u{3030}' | '\u{303D}'
        | '\u{3297}' | '\u{3299}' | '\u{1F000}'..='\u{1FAFF}')
}

/// A character a reader would not see or that moves the text around it. The
/// joiner and the presentation selectors pass inside an emoji only: after a
/// picture (`before`, the last character that is not one of them), and the
/// joiner with a picture after it too; a selector also in a keycap (`1️⃣`).
/// Between letters they would make two names look like one.
fn hidden(c: char, before: Option<char>, next: Option<char>) -> bool {
    if emoji_joiner(c) {
        let picture = before.is_some_and(pictograph);
        let keycap = next == Some('\u{20E3}')
            && before.is_some_and(|b| b.is_ascii_digit() || matches!(b, '#' | '*'));
        return if c == '\u{200D}' {
            !(picture && next.is_some_and(pictograph))
        } else {
            !(picture || keycap)
        };
    }
    bidi_control(c) || invisible(c) || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Each character of `text`, and whether it is [`hidden`] where it stands.
fn seen(text: &str) -> impl Iterator<Item = (char, bool)> + '_ {
    let mut before = None;
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        let c = chars.next()?;
        let hides = hidden(c, before, chars.peek().copied());
        if !emoji_joiner(c) {
            before = Some(c);
        }
        Some((c, hides))
    })
}

/// `text` without the characters nobody sees, for a line of the panel; a
/// control character stands as a space.
pub(super) fn without_hidden(text: &str) -> String {
    let shown = seen(text).filter(|(_, hides)| !hides);
    shown
        .map(|(c, _)| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The view as everyone will see it: a title of one line, and a body in
/// which every hidden or control character stands as its code (`⟨U+202E⟩`),
/// so a diff cannot read one way and mean another. A view that is empty,
/// or larger than its limits once so written, is refused.
pub(crate) fn view_of(
    kind: MeetingViewKind,
    title: &str,
    body: &str,
) -> Result<MeetingView, String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err("a view needs a title: one line that says what it is".into());
    }
    if seen(&title).any(|(c, hides)| c.is_control() || hides) {
        return Err("the title holds no control, direction or invisible characters".into());
    }
    let long = title.chars().count();
    if long > MAX_VIEW_TITLE {
        return Err(format!(
            "the title is one line of at most {MAX_VIEW_TITLE} characters; this one has {long}"
        ));
    }
    let too_large = || format!("a view holds at most {MAX_VIEW_BODY} bytes of text");
    if body.len() > MAX_VIEW_BODY {
        return Err(too_large());
    }
    let body = body.strip_prefix('\u{FEFF}').unwrap_or(body);
    let mut shown = String::with_capacity(body.len());
    for (c, hides) in seen(&body.replace("\r\n", "\n")) {
        if !matches!(c, '\n' | '\t') && (c.is_control() || hides) {
            shown.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            shown.push(c);
        }
    }
    if shown.trim().is_empty() {
        return Err("there is nothing to show: the view's body is empty".into());
    }
    if shown.len() > MAX_VIEW_BODY {
        return Err(too_large());
    }
    Ok(MeetingView {
        kind,
        title,
        body: shown,
    })
}

impl Hub {
    /// The loca has Meeting on, from memory: asked under the lock.
    pub(super) fn stage_allowed(&self, room: &str) -> bool {
        self.rooms
            .lock_or_recover()
            .get(room)
            .is_some_and(|r| r.settings.extension_enabled(MEETING_EXTENSION))
    }

    /// Before the lock: may this agent have the stage of `room`'s meeting?
    /// Not while what it says there waits for its approver.
    pub(super) fn stage_agent_read(&self, room: &str, agent: &str) -> Read<AgentRead> {
        match self.outbox_holds(agent, room) {
            Ok(held) => Read::Yes(AgentRead { may: !held }),
            Err(error) => {
                Read::Unread(format!("the Outbox of an agent given the stage: {error:?}"))
            }
        }
    }

    /// Under the lock: a seated person gives the stage to an agent in the
    /// meeting that is connected to the loca, and the agent is told. One
    /// give an agent and loca every [`ACT_EVERY_MS`], whoever presses: each
    /// wakes it.
    pub(super) fn meeting_stage_give(
        &self,
        audio: &mut AudioBook,
        act: StageAct<'_>,
        agent: &str,
        read: Option<Read<AgentRead>>,
    ) -> Result<Outcome, Refusal> {
        if !self
            .sessions
            .lock_or_recover()
            .contains_key(&secret_hash(act.token))
        {
            return Err(Refusal::Forbidden);
        }
        if audio.meeting.book.socket_room(act.socket) != Some(act.room) {
            return Err(Refusal::NotSeated);
        }
        if !self.stage_allowed(act.room) {
            return Err(Refusal::Off);
        }
        // Not one of the meeting's agents: said before anything else about
        // it, so nobody learns here of another agent's Outbox.
        if !audio.meeting.book.sits_in(act.room, agent) {
            return Err(Refusal::Forbidden);
        }
        match read {
            Some(Read::Yes(AgentRead { may: true })) => {}
            Some(Read::Yes(_)) => return Err(Refusal::Held),
            Some(Read::Unread(why)) => {
                tracing::warn!(room = act.room, %why, "an agent waits for the stage: the store could not answer");
                return Err(Refusal::Unavailable);
            }
            Some(Read::No) | None => return Err(Refusal::Forbidden),
        }
        match self.agent_in_loca(act.room, agent, None).0 {
            InLoca::Here => {}
            InLoca::Away => return Err(Refusal::Away),
            InLoca::Barred => return Err(Refusal::Forbidden),
        }
        let key = (agent.to_string(), act.room.to_string(), "stage");
        let recent = audio
            .meeting
            .acts
            .get(&key)
            .is_some_and(|at| act.now.mono.saturating_sub(*at) < ACT_EVERY_MS);
        if recent && !audio.meeting.book.has_stage(act.room, agent) {
            return Err(Refusal::Rate);
        }
        let (out, given) = audio.meeting.book.give_stage(act.socket, act.room, agent)?;
        if let Some(given) = given {
            audio.meeting.acts.insert(key, act.now.mono);
            let told = self.agent_connections(act.room, agent);
            audio.meeting.book.stage_told(act.room, told);
            self.tell_stage_given(act.room, given);
        }
        Ok(out)
    }

    /// The turn the stage gives its agent, on its own loca sockets only
    /// (`ws/wanted.rs` passes the frame by principal).
    fn tell_stage_given(&self, room: &str, given: Given) {
        let frame = ServerFrame::MeetingStageGiven {
            room: room.to_string(),
            started_at: given.started_at,
            agent: given.agent,
            by: given.by,
            by_principal: given.by_principal,
        };
        if let Some(r) = self.rooms.lock_or_recover().get(room) {
            if r.tx.send(frame).is_err() {
                tracing::warn!(room, "an agent given the stage left before it was told");
            }
        }
    }

    /// `agent` (the principal its credential proves) shows a view in the
    /// meeting of `room`. Whether the stage is its own is asked first, so
    /// nobody else learns anything; then the view, then its Outbox, then,
    /// under the lock, everything that may have changed.
    pub(crate) fn show_on_stage(
        &self,
        room: &str,
        agent: &str,
        (kind, title, body): (MeetingViewKind, &str, &str),
    ) -> Result<(), StageReject> {
        if !self.has_stage(room, agent) {
            return Err(StageReject::NotYours);
        }
        let view = view_of(kind, title, body).map_err(StageReject::Unfit)?;
        match self.outbox_holds(agent, room) {
            Ok(false) => {}
            Ok(true) => return Err(StageReject::Held),
            Err(error) => {
                tracing::warn!(?error, room, "a view waits: an agent's Outbox was not read");
                return Err(StageReject::Unavailable);
            }
        }
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        let known = audio.meeting.book.agent_name(room, agent);
        let (stands, worn) = self.agent_in_loca(room, agent, known.as_deref());
        if stands == InLoca::Barred {
            return Err(StageReject::NotYours);
        }
        if let (Some(name), Some(r)) = (worn.or(known), self.rooms.lock_or_recover().get(room)) {
            match Self::room_refusal(r, &name, None, PostRank::Member) {
                Ok(()) | Err(PostReject::NotYourTurn { .. }) => {}
                Err(why) => return Err(StageReject::Refused(why.message())),
            }
        }
        let now = audio.meeting.now(self.now());
        let out = audio.meeting.book.show_view(now, room, agent, view)?;
        self.meeting_deliver(audio, out);
        Ok(())
    }

    /// `agent` has the stage of `room`'s meeting now.
    pub(crate) fn has_stage(&self, room: &str, agent: &str) -> bool {
        self.audio_lock().meeting.book.has_stage(room, agent)
    }

    /// `agent` gives the stage up.
    pub(crate) fn leave_stage(&self, room: &str, agent: &str) -> Result<(), StageReject> {
        let mut guard = self.audio_lock();
        let audio = &mut *guard;
        let out = audio.meeting.book.end_view(room, agent)?;
        self.meeting_deliver(audio, out);
        Ok(())
    }

    /// From the sweep, under the lock: a loca that turned Meeting off keeps
    /// its running meeting (MEET-4), but no agent's view, which its agent
    /// could no longer change. An agent whose listener broke off as it was
    /// given the stage is told once more when it is back.
    pub(super) fn stage_sweep(&self, audio: &mut AudioBook) {
        for (room, agent) in audio.meeting.book.staged_agents() {
            if !self.stage_allowed(&room) {
                let out = audio.meeting.book.end_stage(&room);
                self.meeting_deliver(audio, out);
                continue;
            }
            let here = self.agent_connections(&room, &agent);
            if let Some(given) = audio.meeting.book.tell_stage_again(&room, &here) {
                self.tell_stage_given(&room, given);
            }
        }
    }

    /// From the sweep, without the lock: those of `staged` whose words wait
    /// for approval now, or whose membership is suspended. One the store
    /// cannot say is left as it is.
    pub(super) fn stages_to_end(&self, staged: Vec<(String, String)>) -> Vec<(String, String)> {
        let suspended = |room: &str, agent: &str| {
            self.invites_of_principal_in(room, agent)
                .iter()
                .any(|invite| matches!(self.store.member_suspended(&invite.member_id), Ok(true)))
        };
        staged
            .into_iter()
            .filter(|(room, agent)| {
                matches!(self.outbox_holds(agent, room), Ok(true)) || suspended(room, agent)
            })
            .collect()
    }

    /// Under the lock again: the views of `lost` end, where still up.
    pub(super) fn end_stages(&self, audio: &mut AudioBook, lost: Vec<(String, String)>) {
        for (room, agent) in lost {
            if audio.meeting.book.has_stage(&room, &agent) {
                let out = audio.meeting.book.end_stage(&room);
                self.meeting_deliver(audio, out);
            }
        }
    }

    /// Each seated socket whose queue was full when the stage changed gets
    /// it as it is now, with the rosters that waited.
    pub(super) fn repair_stages(&self, audio: &mut AudioBook) {
        for (socket, room) in std::mem::take(&mut audio.meeting.stage_missed) {
            if let Some(frame) = audio.meeting.book.stage_now(&room, socket) {
                super::channel::push(audio, socket, frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(body: &str) -> String {
        match view_of(MeetingViewKind::Diff, "Fix", body) {
            Ok(view) => view.body,
            Err(why) => panic!("{body:?}: {why}"),
        }
    }

    #[test]
    fn hidden_and_control_characters_stand_as_their_codes() {
        assert_eq!(shown("a\r\n\tb\n"), "a\n\tb\n");
        assert_eq!(shown("\u{FEFF}first"), "first");
        assert_eq!(shown("if admin\u{202E} {"), "if admin⟨U+202E⟩ {");
        assert_eq!(shown("ad\u{200B}min"), "ad⟨U+200B⟩min");
        assert_eq!(shown("\u{1b}[31mred\u{0}"), "⟨U+001B⟩[31mred⟨U+0000⟩");
        assert_eq!(shown("tag\u{E0041}"), "tag⟨U+E0041⟩");
        assert_eq!(shown("one\rtwo"), "one⟨U+000D⟩two");
        // A family emoji keeps the joiners it is made of; words keep their letters.
        let family = "👩\u{200D}👩\u{200D}👧 şğıİ";
        assert_eq!(shown(family), family);
        let made = "❤\u{FE0F}\u{200D}🔥 1\u{FE0F}\u{20E3} 👍🏽 ☎\u{FE0E}";
        assert_eq!(shown(made), made);
        // In a word, at its end and before a picture they are written out.
        assert_eq!(
            shown("is_ad\u{200D}min a\u{FE0F}b x\u{FE0E}"),
            "is_ad⟨U+200D⟩min a⟨U+FE0F⟩b x⟨U+FE0E⟩"
        );
        assert_eq!(shown("a\u{200D}🔥\u{200D}b"), "a⟨U+200D⟩🔥⟨U+200D⟩b");
        assert_eq!(shown("a\u{206A}b\u{206F}"), "a⟨U+206A⟩b⟨U+206F⟩");
        // HTML is text like any other: the page escapes it.
        assert_eq!(shown("<script>1</script>"), "<script>1</script>");
    }

    #[test]
    fn a_view_is_refused_empty_too_large_or_with_no_title_of_one_line() {
        let why = |title: &str, body: &str| {
            view_of(MeetingViewKind::Text, title, body)
                .err()
                .unwrap_or_default()
        };
        assert!(why("  \n ", "x").contains("title"));
        assert!(why("a\u{202E}b", "x").contains("title"));
        assert!(why("a\u{7}b", "x").contains("title"));
        assert!(why("ad\u{200D}min", "x").contains("title"));
        assert!(why("Ship it 🚀", "x").is_empty());
        assert!(why("T", " \n\t").contains("empty"));
        assert!(why(&"ş".repeat(MAX_VIEW_TITLE + 1), "x").contains("121"));
        assert!(why(&"ş".repeat(MAX_VIEW_TITLE), "x").is_empty());
        assert!(why("T", &"x".repeat(MAX_VIEW_BODY)).is_empty());
        assert!(why("T", &"x".repeat(MAX_VIEW_BODY + 1)).contains("bytes"));
        // Within the limit as sent, past it as shown.
        assert!(why("T", &"\u{202E}".repeat(MAX_VIEW_BODY / 3)).contains("bytes"));
        let two_lines = view_of(MeetingViewKind::Text, " two\n lines ", "x");
        assert!(two_lines.is_ok_and(|view| view.title == "two lines"));
    }
}
