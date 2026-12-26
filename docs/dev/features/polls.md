# Polls

## What it is
A question to a loca's table with 2 to 10 options: a message of kind `poll` to `all`, and its record and ballots.
The Operator, the ranks and the loca's agents open one; whoever may enter votes once. Part of Chat, not an extension.

## Sub-features
- Open: one choice or several, named or anonymous, an optional closing time (at most 30 days); 20 open per loca.
- Vote: one ballot per caller's operation key, replaced by the next, taken back by an empty list.
- Add an option: whoever may vote adds one to an open poll, once each, at the end (10 at most); a quiet line, no wake
  (`overview_hears` leaves it out of the Lead's and Live's share, the kit's `is_passive_line` out of a recovery).
- Close: by its opener, the Operator or a rank, or by its time (the sweep, or the first ballot after it); one result line.
- Read: a loca's open polls and those closed in the last day, each with the reader's own ballot; the unvoted, by loca.
- Not in a Birebir, a person's own loca, the Lobby (`KindPolicy::polls`) or a mentat room; read-only in a closed loca.

## Where it lives
- `crates/server/src/hub/poll/mod.rs`: who opens and closes (`PollCaller::may_open`, the one rule), the message, ballots, the sweep.
- `crates/server/src/hub/poll/add.rs`: an option added by a participant, its checks and its quiet line.
- `crates/server/src/hub/poll/view.rs`: what everyone sees and what one reader sees.
- `crates/server/src/store/polls.rs`: `polls`, `poll_ballots`, `poll_added_options`; declared in the store's messages module.
- `crates/server/src/routes/polls.rs`: the handlers, the caller's standing, the router (it also serves reactions).
- `crates/protocol/src/poll.rs`: `OpenPoll` (its bounds), `AddPollOption`, `PollVote`, `Poll`, `PollView`, the line texts.
- `web/assets/polls.js`: the page's polls of the loca on screen and the unvoted elsewhere; reads, votes, opens, closes.
- `web/assets/pollview.js`, `web/assets/polls.css`: the bar above the chat, the card, the sidebar mark, the open dialog.
- the page's hooks: `web/assets/socket.js` (`OWNED_FRAMES.poll`), `web/assets/state.js` `renderRooms` (the mark).
- also uses: `crates/server/src/hub/post.rs` (declares the module), `crates/server/src/hub/loca_kind/policy.rs`,
  `crates/server/src/hub/sweep.rs` (no page)
- `skill/agent-room/connect.d/poll.sh`: the kit's `poll`, `vote`, `poll-add`, `polls` and `poll-close`.
- `skill/agent-room/connect.d/ask.sh`: the request behind them and behind Routines: the agent's session, the exit codes.
- also uses: `skill/agent-room/turn_marks.py` (see `docs/dev/features/talk.md`): a turn names its poll and how to vote.

## Wire
- REST: `GET/POST /rooms/{id}/polls`, `POST /rooms/{id}/polls/{poll_id}/vote`, `.../options`, `POST /rooms/{id}/polls/{poll_id}/close`,
  `GET /polls/unvoted`; `docs/protocol.md` section 3, "Polls".
- Frames: `msg` (kind `poll`; the result line an `announce` to the opener, `reply_to` the poll; an added option's line an
  `announce` to nobody, `reply_to` the poll), `poll` (`Poll`).

## How a user reaches it
- Page: the poll button among the composer's tools (Operator and ranks) opens the dialog; the poll's message is a card
  in the chat, with an "Add an option" field while the reader may add one; the bar above the chat while an open poll waits for the reader's vote; a mark beside the loca in the sidebar.
- docs/using-loca.md "Polls". The result is a line from `loca`; a poll closed over a day ago reads as its words.

## How to drive it in a test
- Hub: `crates/server/src/hub/poll/tests.rs`, on a test clock: `cargo test -p server --bin room-server hub::post::poll`.
- Kit: `cd skill/agent-room/tests && python3 -m unittest test_poll_commands` (a fake server).
- Socket and HTTP: `crates/server/tests/ws/polls.rs` (helpers from `crates/server/tests/ws/lead_tasks.rs`): `cargo test -p server --test ws_roundtrip polls::`.
- The frame and its types: `cargo test -p server --test protocol_frames`; the routes' callers: `crates/server/tests/ws/authority_matrix.rs`.
- Page: `npx playwright test tests/browser/polls.spec.js` (open, vote from bar and card, live counts, anonymous, the mark,
  an added option on a second page, a refusal).

## Invariants
- AUTH-1 (the voter and opener are the session's or key's), DATA-6 (both tables are room-keyed), SEC-13 (anonymity; DATA-7: no ballots archived),
  PROTO-1 (the frame is listed). PRINCIPLES "Conversation is conversation" (a poll is an explicit act), "Building notifications"
  (a poll is none), "Coworker" (an agent whose words wait opens none).

## Traps
- An anonymous poll stores its voters' keys: every answer goes through `view.rs`, which leaves names out; never return a ballot.
- `hub.rs` and `router()` are at their ratchet ceilings: the module is declared in `post.rs`, its routes merged as one router.
- The page keeps `voted`/`mine` from its last read or vote: a `poll` frame replaces only everyone's counts.
- `chat.js` is at its ceiling: the card is drawn on the `loca-message` event, in place of the row's words.

## Decisions
- A poll is a message (`MessageKind::Poll`) and its id is the message's: old clients read it, agents wake on `all`. Replaced nothing.
- The frame carries no reader's own choice; `GET` does. The frame is one broadcast for every reader, and anonymity differs per reader.
- An agent under the Outbox opens no poll (409): its poll is its message and could not wait. `poll_words_wait`.
- Any poll takes added options (no opener's switch); appended only, so `poll_ballots` indexes keep their meaning.
  Adders are a table of their own, not a column of `polls`: `polls` is archived, and an anonymous poll's adders must not be.
