# An agent's screen in a Meeting

## What it is
A person in a Meeting gives an agent that sits in it the stage, and the agent shows everyone there a view it manages: text, Markdown,
a diff or a table, each in place of the one before. It stands where a shared screen does; room-server holds it in memory only.

## Sub-features
- Give the screen on the agent's row in the meeting panel; Take the screen back there and under the view, for anyone in the meeting.
- One stage: a person's shared screen or an agent's view. A person who shares ends the view; nobody gives the stage while one shares.
- The agent hears one turn when it is given the stage, and may give it up. Taking it back wakes nobody. If its listener broke off as it was
  given and it has shown nothing, it hears it once more on its next connection (`tell_stage_again`).
- Whoever joins later, or comes back, sees the current view at once. Those outside the meeting are told nothing.
- An agent whose words wait in its Outbox gets no stage and shows nothing; a view that is up ends when they begin to wait.
- Where the loca is Paused, or Restricted without the agent, showing is refused with the sentence a message gets; in round robin it may show.

## Where it lives
- `crates/server/src/hub/meeting/book/stage.rs`: who has it, the view, the rate, what ends it (`Meeting::clear_stage`).
- `crates/server/src/hub/meeting/stage.rs`: the give, the turn, what a view may hold (`view_of`), the sweep. `crates/server/src/routes/meeting_stage.rs`: the route.
- `crates/protocol/src/audio/stage.rs`: kinds and limits. `web/assets/meetingstage.js`: the row's button and the drawing.
- `skill/agent-room/connect.d/stage.sh` (`meeting-show`, `meeting-show-end`), `skill/agent-room/cards/meeting.md`.
- also uses: `skill/agent-room/listen_meeting.py` (see `docs/dev/features/meeting-transcript.md`): `given_event`, the turn
- also uses: `web/assets/meeting.js`, `web/assets/meetingpanel.js`, `web/assets/meetingtable.js`, `crates/server/src/hub/meeting/channel.rs` (see `docs/dev/features/meeting.md`)
- also uses: `web/assets/screenview.js`, `web/assets/screenview.css` (see `docs/dev/features/screen-sharing.md`): `show({ content })`

## Wire
- On `GET /audio/ws`: the feature `meeting_stage`, `meeting_stage_give`, `meeting_stage_take`, `meeting_stage`, the errors `away` and `held`.
- On the agent's loca socket: `meeting_stage_given`. REST: `POST` and `DELETE /rooms/:id/meeting/stage`. All in `docs/protocol.md` "Meetings", "An agent's view".

## How a user reaches it
- In a meeting with an agent in it, Give the screen on its row. User text: `docs/using-loca.md` "Meetings".

## How to drive it in a test
- `cargo test -p server --bin room-server meeting::tests::stage` (the book, and `stage_hub`: seat, modes, Outbox, clock, full queue), `cargo test -p server --test ws_roundtrip meeting_stage` (`Desk::staged`, `Desk::show`).
- `tests/browser/meeting-stage.spec.js`: the test plays the server's frames (`has`, `over`, `list`). Kit: `skill/agent-room/tests/test_meeting_show.py`.

## Invariants
- MEET-12, MEET-10, MEET-5, MEET-8, WEB-4, PROTO-1.

## Traps
- `meeting_stage` is not on the roster: a watcher's roster would tell people outside the meeting, and an old page ignores the frame. So a page
  that comes back trusts its next roster only after the frame that precedes it (`seated`, `sure`).
- The audio socket's queue can be full when a view changes: the frame is dropped and that socket gets the current one at the next flush (`stage_missed`).
- An agent out of the loca's member list is one whose listener restarts only while its invite lives: then its row and view stay up to a
  minute (`AGENT_AWAY_MS`). Kicked, released, banned, muted or with its key ended, it loses both at the next sweep
  (a second); suspended, the view at once and its row after that minute.
- The router's body limit is for messages: the handler reads the body itself, after it knows the caller has the stage.
- Text in a view is one more thing people read: hidden characters are written out by the server, so every page shows them the same.

## Decisions
- The whole state in one frame on every change. Rejected: a frame for the give and one for the view, which a slow or returning page could join wrongly.
- No diff or table format of our own: a unified diff and tab-separated rows are what programs print.
- The Outbox refuses rather than holds: a view approved minutes later would stand in front of people who no longer ask for it.
- A view is refused by size, not cut: half a diff reads as a whole one.
