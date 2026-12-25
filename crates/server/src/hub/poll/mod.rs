//! Polls in a loca's chat: who opens, votes in and closes one, its message and result line, and the sweep that closes it on time.
//!
//! A poll is a message of kind `poll` addressed to `all`, written with its
//! record in one commit; its id is the message's. It is no Building
//! notification: it reaches the loca as any message does. Every change is
//! sent to the loca as a `poll` frame carrying what everyone may see
//! (`view::public`); each reader's own ballot is read with `GET`.
//! Not in a Birebir, a person's own loca, the Lobby (`KindPolicy::polls`)
//! or a mentat room, whose line decides who speaks.

mod add;
mod view;

#[cfg(test)]
mod tests;

use protocol::{
    poll_result_text, poll_text, Message, MessageKind, OpenPoll, PollView, SenderType, ServerFrame,
    UnvotedLoca, UnvotedPoll, POLL_OPTIONS_MAX,
};

use crate::hub::{Hub, OperationScope, PostRank, PostReject, Room, HISTORY_LIMIT};
use crate::store::messages::polls::{PollRecord, StoredPoll};
use crate::sync::RecoverMutex;

/// The most polls one loca holds open at once.
pub const OPEN_POLLS_MAX: usize = 20;
/// How long a closed poll is still listed by `GET /rooms/:id/polls`.
pub const CLOSED_LISTED_MS: u64 = 24 * 60 * 60 * 1000;

/// How far a caller stands in the loca of a poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollStanding {
    Member,
    /// The loca's Operator.
    Operator,
    Smaster,
    Master,
}

/// Who acts on a poll, as the route verified them.
#[derive(Clone, Debug)]
pub struct PollCaller {
    /// Their operation key: one ballot each, and the opener's own close.
    pub scope: OperationScope,
    pub name: String,
    pub kind: SenderType,
    pub standing: PollStanding,
}

impl PollCaller {
    /// Who may open a poll: the Master, a Smaster, the loca's Operator, and
    /// any agent that may enter the loca. A person who is only a member may
    /// not. The one place this rule is written.
    pub fn may_open(&self) -> bool {
        self.kind == SenderType::Agent || self.standing != PollStanding::Member
    }

    /// Who may close `poll`: its opener, the loca's Operator, the Master, a Smaster.
    fn may_close(&self, poll: &PollRecord) -> bool {
        self.scope.key == poll.opener_key || self.standing != PollStanding::Member
    }

    /// The principal the server verified for them, when there is one.
    fn principal(&self) -> Option<&str> {
        self.scope.principal()
    }

    /// Their standing before the loca's own rules (`Hub::room_refusal`).
    fn rank(&self) -> PostRank {
        match self.standing {
            PollStanding::Master => PostRank::Master,
            PollStanding::Smaster => PostRank::Smaster,
            PollStanding::Operator | PollStanding::Member => PostRank::Member,
        }
    }
}

/// Why a poll request is refused.
#[derive(Debug, PartialEq, Eq)]
pub enum PollReject {
    /// This loca has no polls (its kind, or a mentat room).
    NotHere(&'static str),
    /// The caller may not open a poll.
    OpenerOnly,
    /// The caller may not close this poll.
    CloserOnly,
    /// A closed (read-only) or deleted loca.
    ReadOnly,
    /// The poll asked for breaks its bounds.
    Invalid(&'static str),
    NotFound,
    /// The poll is closed.
    Closed,
    /// The ballot names no option, or too many.
    BadChoice(&'static str),
    /// The agent's messages wait for its approver here; a poll cannot wait.
    Waits,
    /// The loca holds `OPEN_POLLS_MAX` open polls.
    TooMany,
    /// The poll holds `POLL_OPTIONS_MAX` options: none can be added.
    Full,
    /// The caller has added an option to this poll already (one each).
    AddedAlready,
    /// The agent's messages wait for its approver here; an option it adds
    /// would be its words in the loca, and they cannot wait.
    AddWaits,
    /// The loca refuses this caller's words now (a ban, a mute, its mode).
    Refused(PostReject),
    /// A Building without a database keeps no polls.
    NoStorage,
    Storage,
}

impl PollReject {
    /// The sentence a refusal answers with.
    pub fn message(&self) -> String {
        match self {
            PollReject::NotHere(why) | PollReject::Invalid(why) | PollReject::BadChoice(why) => {
                (*why).to_string()
            }
            PollReject::OpenerOnly => "opening a poll takes the loca's Operator, the Master, a \
                 Smaster or an agent of this loca; ask one of them"
                .into(),
            PollReject::CloserOnly => "a poll is closed by whoever opened it, the loca's \
                 Operator, the Master or a Smaster"
                .into(),
            PollReject::ReadOnly => "this loca is closed — read-only".into(),
            PollReject::NotFound => "no such poll in this loca".into(),
            PollReject::Closed => "this poll is closed".into(),
            PollReject::Waits => "your messages wait for your coworker's approval here, and a \
                 poll cannot wait: ask your coworker to open it"
                .into(),
            PollReject::TooMany => {
                format!("this loca already has {OPEN_POLLS_MAX} open polls; close one first")
            }
            PollReject::Full => {
                format!("this poll already has {POLL_OPTIONS_MAX} options, the most a poll holds")
            }
            PollReject::AddedAlready => {
                "you have added an option to this poll already; each person adds one".into()
            }
            PollReject::AddWaits => "your messages wait for your coworker's approval here, and \
                 an option added to a poll cannot wait: ask your coworker to add it"
                .into(),
            PollReject::Refused(reject) => reject.message(),
            PollReject::NoStorage => "polls need the Building's database".into(),
            PollReject::Storage => "could not save the poll — try again".into(),
        }
    }
}

impl Hub {
    /// May polls be read and changed in `room`: its kind, a mentat room, a
    /// database to keep them, a loca that is open.
    fn poll_place(&self, room: &str) -> Result<(), PollReject> {
        if !self.loca_policy(room).polls {
            return Err(PollReject::NotHere(
                "a Birebir, a person's own loca and the Lobby have no polls",
            ));
        }
        if self.is_mentat_room(room) {
            return Err(PollReject::NotHere(
                "a mentat room has no polls: its line decides who speaks",
            ));
        }
        if !self.store.is_persistent() {
            return Err(PollReject::NoStorage);
        }
        if !self.is_writable(room) {
            return Err(PollReject::ReadOnly);
        }
        Ok(())
    }

    /// An agent whose messages wait for its approver in `room` (or would):
    /// its poll is its message, and it cannot wait.
    fn poll_words_wait(&self, room: &str, caller: &PollCaller) -> Result<(), PollReject> {
        let (SenderType::Agent, Some(agent)) = (caller.kind, caller.principal()) else {
            return Ok(());
        };
        if self.outbox_switched_off() {
            return Ok(());
        }
        let behind = self
            .store
            .outbox_head(agent, room)
            .map_err(|_| PollReject::Storage)?
            .is_some();
        let held = self
            .outbox_level_here(agent, room)
            .map_err(|_| PollReject::Storage)?
            .held;
        if behind || held {
            return Err(PollReject::Waits);
        }
        Ok(())
    }

    /// Open a poll in `room`: its message, to `all`, and its record, in one
    /// commit; then the message and the `poll` frame to the loca.
    pub fn open_poll(
        &self,
        room: &str,
        caller: &PollCaller,
        asked: &OpenPoll,
    ) -> Result<PollView, PollReject> {
        self.poll_place(room)?;
        if !caller.may_open() {
            return Err(PollReject::OpenerOnly);
        }
        let now = (self.now_ms)();
        let poll = asked.checked(now).map_err(PollReject::Invalid)?;
        // Its words are read by people and by agents' models, and repeated in
        // the server's own result line: one line each, nothing unseen.
        if std::iter::once(&poll.question)
            .chain(&poll.options)
            .any(|text| text.chars().any(crate::hub::identity::hidden_or_breaking))
        {
            return Err(PollReject::Invalid(
                "a poll's question and options are one line each, with no hidden characters",
            ));
        }
        self.post_check(room, caller.principal())
            .map_err(PollReject::Refused)?;
        self.poll_words_wait(room, caller)?;
        let open = self
            .store
            .open_poll_count(room, now)
            .map_err(|_| PollReject::Storage)?;
        if open >= OPEN_POLLS_MAX {
            return Err(PollReject::TooMany);
        }
        let mut rooms = self.rooms.lock_or_recover();
        let r = Self::room_mut(&mut rooms, room, &self.default_settings);
        Self::room_refusal(r, &caller.name, None, caller.rank()).map_err(PollReject::Refused)?;
        // A poll calls everyone: it counts in the loca's rate window as a
        // message does (a rank is past it, as there).
        let counted = caller.rank() == PostRank::Member && r.settings.rate_limit > 0;
        if counted {
            r.rate_refusal(&caller.name, now)
                .map_err(PollReject::Refused)?;
        }
        let text = poll_text(&poll, poll.closes_at.map(|at| at - now));
        let mut msg = self.loca_line(room, Some("all".into()), text);
        msg.kind = MessageKind::Poll;
        msg.sender = caller.name.clone();
        msg.sender_type = caller.kind;
        msg.sender_principal = caller.principal().map(str::to_string);
        msg.ts = self.next_condition_generation(now, r.last_msg_ms);
        let record = PollRecord {
            id: msg.id,
            room: room.to_string(),
            question: poll.question,
            options: poll.options,
            multiple: poll.multiple,
            anonymous: poll.anonymous,
            opened_by: caller.name.clone(),
            opener_key: caller.scope.key.clone(),
            opened_at: msg.ts,
            closes_at: poll.closes_at,
            closed_at: None,
            closed_by: None,
        };
        self.store
            .insert_poll(&msg, &record)
            .map_err(|_| PollReject::Storage)?;
        r.last_msg_ms = msg.ts;
        if counted {
            r.rate_note(&caller.name, now);
        }
        let stored = StoredPoll {
            record,
            ballots: Vec::new(),
            added: Vec::new(),
        };
        Self::show_poll_line(r, msg);
        let _ = r.tx.send(ServerFrame::Poll {
            poll: view::public(&stored, now),
        });
        Ok(view::for_reader(&stored, &caller.scope.key, now))
    }

    /// The polls of `room` open now or closed in the last day, as `reader` sees them.
    pub fn room_polls(&self, room: &str, reader: &PollCaller) -> Result<Vec<PollView>, PollReject> {
        if !self.loca_policy(room).polls || !self.store.is_persistent() {
            return Ok(Vec::new());
        }
        let now = (self.now_ms)();
        let polls = self
            .store
            .room_polls(room, now.saturating_sub(CLOSED_LISTED_MS))
            .map_err(|_| PollReject::Storage)?;
        Ok(polls
            .iter()
            .map(|stored| view::for_reader(stored, &reader.scope.key, now))
            .collect())
    }

    /// Replace the caller's ballot in poll `id` with `choices` (none takes
    /// it back), and send the poll's new state to the loca.
    pub fn vote_poll(
        &self,
        room: &str,
        id: u64,
        caller: &PollCaller,
        choices: &[u32],
    ) -> Result<PollView, PollReject> {
        self.poll_place(room)?;
        self.post_check(room, caller.principal())
            .map_err(PollReject::Refused)?;
        let now = (self.now_ms)();
        let mut choices = choices.to_vec();
        choices.sort_unstable();
        let check = |record: &PollRecord| {
            if view::closed_at(record, now).is_some() {
                return Err(PollReject::Closed);
            }
            if choices.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(PollReject::BadChoice("an option is chosen twice"));
            }
            if choices
                .iter()
                .any(|&choice| choice as usize >= record.options.len())
            {
                return Err(PollReject::BadChoice(
                    "no option of this poll has that number",
                ));
            }
            if !record.multiple && choices.len() > 1 {
                return Err(PollReject::BadChoice("this poll takes one choice"));
            }
            Ok(())
        };
        // Taken before the ballot is written and held until its frame is
        // sent, as a close does: frames then leave in the order of the writes.
        let rooms = self.rooms.lock_or_recover();
        let cast = self
            .store
            .cast_ballot(
                room,
                id,
                (&caller.scope.key, &caller.name),
                &choices,
                now,
                check,
            )
            .map_err(|_| PollReject::Storage)?
            .ok_or(PollReject::NotFound)?;
        let stored = match cast {
            Ok(stored) => stored,
            Err(PollReject::Closed) => {
                // Its time passed and the sweep has not closed it yet.
                drop(rooms);
                self.finish_poll(room, id, None)?;
                return Err(PollReject::Closed);
            }
            Err(refused) => return Err(refused),
        };
        if let Some(r) = rooms.get(room) {
            let _ = r.tx.send(ServerFrame::Poll {
                poll: view::public(&stored, now),
            });
        }
        drop(rooms);
        Ok(view::for_reader(&stored, &caller.scope.key, now))
    }

    /// Close poll `id` now, as `caller`: its result line and its last state
    /// to the loca.
    pub fn close_poll(
        &self,
        room: &str,
        id: u64,
        caller: &PollCaller,
    ) -> Result<PollView, PollReject> {
        self.poll_place(room)?;
        let now = (self.now_ms)();
        let found = self
            .store
            .poll(room, id)
            .map_err(|_| PollReject::Storage)?
            .ok_or(PollReject::NotFound)?;
        if !caller.may_close(&found.record) {
            return Err(PollReject::CloserOnly);
        }
        if found.record.closed_at.is_some() {
            return Err(PollReject::Closed);
        }
        // A poll whose time passed closes by its time, whoever asks.
        let by = view::closed_at(&found.record, now)
            .is_none()
            .then_some(caller.name.as_str());
        let closed = self.finish_poll(room, id, by)?.ok_or(PollReject::Closed)?;
        Ok(view::for_reader(&closed, &caller.scope.key, now))
    }

    /// Close poll `id` of `room` (by `by`, or by its time), write its result
    /// line to the opener and send both to the loca. `Ok(None)`: it was
    /// closed already, by another close or the sweep.
    fn finish_poll(
        &self,
        room: &str,
        id: u64,
        by: Option<&str>,
    ) -> Result<Option<StoredPoll>, PollReject> {
        let now = (self.now_ms)();
        let mut rooms = self.rooms.lock_or_recover();
        let r = Self::room_mut(&mut rooms, room, &self.default_settings);
        let last = r.last_msg_ms;
        let line = |stored: &StoredPoll| {
            // Its words name nobody: an `@` in them calls no one a second time.
            let text = poll_result_text(&view::public(stored, now)).replace('@', "＠");
            let mut msg = self.loca_line(room, Some(stored.record.opened_by.clone()), text);
            msg.reply_to = Some(stored.record.id);
            msg.ts = self.next_condition_generation(now, last);
            msg
        };
        let Some((closed, msg)) = self
            .store
            .close_poll(room, id, now, by, line)
            .map_err(|_| PollReject::Storage)?
        else {
            return Ok(None);
        };
        Self::show_poll_line(r, msg);
        let _ = r.tx.send(ServerFrame::Poll {
            poll: view::public(&closed, now),
        });
        Ok(Some(closed))
    }

    /// Keep `msg` in the loca's history and send it to the loca.
    fn show_poll_line(r: &mut Room, msg: Message) {
        r.history.push(msg.clone());
        if r.history.len() > HISTORY_LIMIT {
            let overflow = r.history.len() - HISTORY_LIMIT;
            r.history.drain(0..overflow);
        }
        let _ = r.tx.send(ServerFrame::Msg { message: msg });
    }

    /// The open polls the caller has not voted in, by loca: `caller_in`
    /// gives the caller in a loca they may enter, `None` elsewhere.
    pub fn unvoted_polls(
        &self,
        caller_in: impl Fn(&str) -> Option<PollCaller>,
    ) -> Vec<UnvotedLoca> {
        let now = (self.now_ms)();
        let open = match self.store.open_polls(now) {
            Ok(open) => open,
            Err(error) => {
                tracing::error!(%error, "could not read the open polls");
                return Vec::new();
            }
        };
        let mut locas: Vec<UnvotedLoca> = Vec::new();
        for record in open {
            if self.poll_place(&record.room).is_err() {
                continue;
            }
            let Some(caller) = caller_in(&record.room) else {
                continue;
            };
            if self
                .store
                .has_ballot(record.id, &caller.scope.key)
                .unwrap_or(true)
            {
                continue;
            }
            let poll = UnvotedPoll {
                id: record.id,
                question: record.question,
                opened_by: record.opened_by,
                closes_at: record.closes_at,
            };
            match locas.last_mut().filter(|loca| loca.room == record.room) {
                Some(loca) => loca.polls.push(poll),
                None => locas.push(UnvotedLoca {
                    room: record.room,
                    polls: vec![poll],
                }),
            }
        }
        locas
    }

    /// Close every poll whose time has passed (`sweep_tick`). A closed or
    /// deleted loca keeps its polls as they are: no line is written there.
    pub(crate) fn expire_polls(&self) {
        let now = (self.now_ms)();
        let due = match self.store.polls_due(now) {
            Ok(due) => due,
            Err(error) => {
                tracing::error!(%error, "could not read the polls due to close");
                return;
            }
        };
        for (room, id) in due {
            if self.poll_place(&room).is_err() {
                continue;
            }
            if let Err(reject) = self.finish_poll(&room, id, None) {
                tracing::error!(room, id, error = %reject.message(), "could not close a poll");
            }
        }
    }
}
