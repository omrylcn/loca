# Routines

## What it is
A loca extension (off by default) for jobs that recur weekly or monthly, each with one owner and the people to remind.
The loca's Operator, the Master and Smasters declare, change, pause and delete them; everyone seated reads them.
Each period is its own record (`routine_periods`), never a Loca Board task; it is done only by an explicit act.

## Sub-features
- Declare, change, pause, resume, delete, list; the owner and watchers are seated (`seated_in`: a live invite, the
  Operator's appointment, a person of the loca's Floor, or a rank who may enter). At most 50 a loca, 20 watchers.
- Schedule: weekly on a weekday or monthly on a day (clamped to the month's end), a minute of the local day, one fixed
  UTC offset per routine taken from the creator's browser; no time-zone data. A period's key is its local week or month.
- Done: the owner or whoever may change it, once per period, a missed one included; one Journal line. Taken back
  (`undone`) by the same people while that period is the current one; the Journal gets a second line.
- Reminders: the owner when due and 24 h later, the watchers once as it is overdue, the Operator (else the Master) 24 h
  after that; each a `care` signal with reason `routine_reminder` to one principal, and for a person with no connection
  in the loca a Building notification too, marked read when the reminder ends.
- An owner who left or is suspended pauses it (`owner_left`); the Operator is told once.
- Not in the Lobby, a Birebir or a mentat room.

## Where it lives
- `crates/protocol/src/extensions.rs`: the `routines` entry (tab key, routes, frames).
- `crates/protocol/src/routine.rs`: `Routine`, `RoutinePeriod`, `RoutinePerson`, `CreateRoutine`, `EditRoutine`, `FinishRoutine`, `UnfinishRoutine`.
- `crates/server/src/hub/work/routines.rs`: the checks, `change_routine` (the one way a routine changes), the frames.
- `crates/server/src/hub/work/routine_state.rs`: the next state of an edit, a mark of done, a period come due, a reminder; pure.
- `crates/server/src/hub/work/routine_done.rs`: Done and its taking back: who may, the note, the Journal line.
- `crates/server/src/hub/work/routine_period.rs`: `Schedule`, the keys, due moments and their words; pure.
- `crates/server/src/hub/work/routine_sweep.rs`: the sweep, the reminders' words, whether one still stands on replay.
- `crates/server/src/store/routines.rs`: `routines`, `routine_watchers`, `routine_periods`; `commit_routine`, one transaction;
  `settle_reminders` ends the signals and the notifications under a key (`routine:3:2026-W52`).
- `crates/server/src/routes/routines.rs`: the handlers, `can_finish` per caller, the router merged whole.
- `skill/agent-room/connect.d/routine.sh`: `routines`, `routine-done` and `routine-undone`; `skill/agent-room/cards/routines.md`: the card.
- `web/assets/routines.js`: what the page holds and asks; `web/assets/routinesview.js`, `web/assets/routineform.js`,
  `web/assets/routines.css`: the tab's cards and the form.
- also uses: `web/assets/socket.js` (see `docs/dev/features/polls.md`): `OWNED_FRAMES` hands over both frames.
- also uses: `skill/agent-room/connect.d/ask.sh` (see `docs/dev/features/polls.md`), `crates/server/src/routes/extensions.rs`
  (no page): `may_manage`, the fence; `crates/server/src/hub/attention/lifecycle.rs` (no page): replay and the list.

## Wire
- REST: `GET/POST /rooms/{id}/routines`, `PATCH/DELETE /rooms/{id}/routines/{routine_id}`,
  `POST /rooms/{id}/routines/{routine_id}/done`, `.../undone`; `docs/protocol.md` section 10.
- Frames: `routine` (`Routine`), `routine_removed`, `filter=all` only; `care` with reason `routine_reminder`.

## How a user reaches it
- This Loca › Extensions: turn Routines on; its tab: the cards and the past for everyone seated, Done for its owner and
  whoever may manage, who also have New routine, Edit, Pause and Delete; a dot while one calls the reader; docs/using-loca.md "Routines". An agent: `connect.sh routines`, `connect.sh routine-done`.

## How to drive it in a test
- Hub, on a moved clock: `crates/server/src/hub/work/tests/routines.rs`: `cargo test -p server --bin room-server -- routine`.
- HTTP, frames and an agent's wake: `crates/server/tests/ws/routines.rs`, `crates/server/tests/ws/routine_flow.rs`:
  `cargo test -p server --test ws_roundtrip -- routine`. `Loca::reopened` changes the database between two servers.
- Kit: `cd skill/agent-room/tests && python3 -m unittest test_routine_commands` (a fake server).
- Page: `npx playwright test tests/browser/routines.spec.js` (the wire answered by the spec, but for its last test).
- The fence: `extensions::` and `principles::`; the callers: `authority_matrix::`; the frames: `--test protocol_frames`.

## Invariants
- DATA-16: one path for every change, held to `rev`; the reminder's clock is the period's row.
- PRINCIPLES "Loca extensions" (refused while off, records kept), "Conversation is conversation" (speech writes none
  of the three tables: `WORK_RECORDS` in `crates/server/tests/ws/principles.rs`).
- DATA: the tables carry `room`, so a rename carries them and a deletion removes them (`ROOM_KEYED_TABLES`).
- AUTH-1: `created_by` and `done_by` are who the server verified.

## Traps
- `router()` and `hub.rs` are at their ratchet ceilings: the routes are one merged router, the hub code is in `work/`.
- The Lead declares tasks but not routines: the check is `may_manage`, not `task_actor`.
- The authority check comes before the id lookup, so a caller who may not change routines learns nothing of which exist.
- A reminder's key carries `rev`: without it a resolved reminder of the same step would swallow the one after a reschedule.
- `connects` is asked of the `Room` in hand: `Hub::connected_in` takes the `rooms` lock that `commit_routine` holds.
- Without a period Done means the one shown now, which after the week rolled over is the next: the kit always names it.
- The page takes reminders from `shownReminders` (`focus.js`; no routine's while off). `routines.calls` repeats the sweep's steps.
