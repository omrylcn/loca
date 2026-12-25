# Coworker rules
Verified: 0.33.0

## What it is
The Master's Building switch (off by default) that makes an agent enter only where its coworker is.
While it is on, a call or floor add that would seat an agent elsewhere becomes an entry request to the coworker.
The coworker pass seats the coworker beside its agent in a Ground loca the agent was let into (never a mentat room or a Birebir), and takes the agent out of a loca that is on no floor of the agent's; a floor seat is the floor manager's.

## Sub-features
- The switch: `PUT /building/settings {"coworker_rules"}`, the Master only, on a Building with a database. It turns on
  only behind an invite-only door: no `ROOM_TOKEN`, `REQUIRE_INVITE=1`, an `ADMIN_TOKEN`, `REQUIRE_SESSIONS` (`coworker_rules_unavailable`).
- Holds: what the rules decide never takes an agent out; one without its coworker is paused where it is, told once as each hold
  starts and ends (the agent, its coworker, a floor's founder, the Master). The Master's Let it stay ends only the floor hold of an agent with no coworker that someone else put there (`NotPlacedByMaster`). Only a
  person's act takes an agent out: a coworker taken off a floor takes its agents off it (`coworker_left_floor`).
- Birebirs: an agent with a coworker opens one only with it and the Master (others read); one with none, with anyone.
- Entry requests: a call into a Ground loca or a mentat room by anyone but the coworker (the Master's passes into a mentat
  room, or beside a coworker seated there or its Operator, never by rank); a floor (or a call into one of its locas) the
  coworker is not on. An agent with no coworker: a rank's call into a Ground loca goes ahead and the Master is told;
  a floor loca or a mentat room asks the Master. Accept puts both in (never the coworker into a mentat room).
- A human's accept to be an agent's coworker waits for the Master's Approve while the switch is on (72 hours). A decline names who declined (`Answerer`), to the agent and, when it was the Master, to the human. Ask the Master: the asker or the coworker lets the Master answer in the coworker's place; never a request the Master asked.
  The pass: join (a seat in the coworker's own name, recorded) and leave (the agent's seat ends; by loca or by a seat handle).
- Off: waiting requests drop (both sides told), pass seats end; seats from a call, invite or floor stay. Nobody is asked to be a coworker (`CoworkerError::RulesOff`); what was asked before is answered.
- Building › Coworker, there while the switch is on (`coworkerCore.tabShown`; off, only while a message held before waits, that list alone; its routes answer either way): bulk assign (one transaction; `candidates`, `paused_with`), hand-back and a person's ask (checked in their write; `person_asked`,
  limited apart), an approved ask keeps the Outbox, a coworker at admission (its transaction), the weekly notice (only while the rules are on): `crates/server/src/hub/coworkers/manage.rs`, `crates/server/src/store/coworkers/manage.rs`, `crates/server/tests/ws/coworker_manage.rs`.

## Where it lives
- `crates/server/src/hub/coworkers/`: `rules.rs` (the gates, filing, `entry_access`), `answers.rs` (answers, ask-master,
  expiry, a turn of the switch), `approvals.rs`, `pass.rs` (`GET /coworker/agents`, the pass), `door.rs` (`coworker_door`,
  `DoorMemo`), `holds.rs`, `hold_notices.rs`, `floors.rs`, `floor_view.rs` (a held floor shows no more), `listing.rs`.
- `crates/server/src/ws/wanted.rs` (the door only for frames a socket sends), `crates/server/src/store/coworker_rules.rs` (entry
  requests, pass seats), `crates/server/src/store/coworker_holds.rs` (holds told), `crates/server/src/routes/coworker_rules.rs` (`pending`).
- `web/assets/coworkerrules.js` (the switch, paused agents; the tab's read, seats, requests), `web/assets/coworkermanage.js`, `web/assets/coworkercore.js`, `web/assets/agentwindow.js`, `web/assets/agentlocas.js` (cards, window), `web/assets/coworkeroutbox.css`.
- also uses: `crates/server/src/hub/coworkers.rs`, `crates/server/src/routes/coworkers.rs`, `crates/server/src/store/coworkers.rs`, `crates/server/src/store/coworker_list.rs`
  (the relation), `crates/server/src/*/building_settings.rs` (the switch's row), `crates/server/src/hub/invites.rs` (`call_member_to_room`), `crates/server/src/hub/sweep.rs` (no page)
- also uses: `crates/server/src/routes/groups.rs`, `crates/server/src/hub/groups.rs` (`add_group_member`: the one floor add), `web/assets/coworker.js` (the person card's Coworker section) (see `docs/dev/features/people-and-floors.md`)

## Wire
- REST: `GET /coworker/agents`; `POST /coworker/entry-requests/{id}/accept|decline|ask-master`; `POST /coworker/agents/{agent_id}/join {"loca"}`,
  `…/leave {"loca"|"seat"}`; `POST /coworker/agents/{agent_id}/stay {"floor"}` (the Master); the Master's Approve is
  `POST /coworker-requests/{id}/accept`. A held call or floor add answers `202 {"pending": "coworker", "request", "waits_for"}`
  (a page: "Asked <who>, waiting"). `docs/protocol.md`, "Coworker rules". Lobby frame `coworker_changed` (no fields); a browser
  has no Lobby socket, so whatever a person must act on is also a notification, and the page reads `GET /coworker/agents` again.

## How a user reaches it
- The Master: Settings › Coworker, the switch, paused agents (Let it stay; the row opens Building › Coworker); Building › Coworker: Approve, Decline, No coworker, Works with others; Join requests: an optional coworker (while on).
- A coworker: a notification "… asks to bring @agent into …"; Building › Coworker: Accept, Decline, Ask the Master, Ask; an agent's window: Join, Open, Take out (Locas), Hand back, Change, Set (Coworker).

## How to drive it in a test
- Server: `crates/server/tests/ws/coworker_*.rs` (`coworker_rules.rs` holds the helpers the others import: `building`, `member`,
  `smaster`, `make_coworker`, `switch`, `loca`, `call_in`, `agents`, `entry`, `titles`): `cargo test -p server --test ws_roundtrip coworker_`
- Hub, on a moved clock: `crates/server/src/hub/tests/coworker_entry.rs`, `coworker_switch.rs`, `coworker_door_memo.rs`:
  `cargo test -p server --bin room-server coworker`. Browser: `tests/browser/coworker-rules.spec.js`, `coworker-waiting.spec.js`, `coworker-manage.spec.js`, `coworker-window.spec.js`, `agent-window.spec.js`.

## Invariants
- AUTH-20 (the relation), AUTH-22 (entry requests), AUTH-23 (the pass, the switch off), AUTH-25 (one door); PRINCIPLES.md "Coworker—an agent and the human it works with".

## Traps
- Off must be today's behaviour exactly: every gate checks the switch first and answers `Open`.
- A request is one row whose state changes once; never delete it, and never act before claiming it.
- Who is exempt is one test, `rules_bind_agent` (the caretaker, Master Agents). An event that can narrow the door ends in `coworker_state_changed`: it moves the epoch sockets keep.
- Never call `invite_member_to_room` for a person's call: it is the raw mint; the gate is in `call_member_to_room`.

## Decisions
- Where a human may go is the door's answer (`Hub::person_door`), sent to the page as `can_open`/`can_join`; replaced copies in `rules.rs` and the page.
- One door (`coworker_door`) decides every read and write of a ruled agent from current state, each time (AUTH-25, f7806836):
  the rules had sat where access is created, and three reviews found a hole there. Replaced gates at each grant only. A socket
  keeps the answer per coworker epoch (`DoorMemo`, c7ca0aec), so a frame costs one compare.
- Consent, not reach: only the coworker's own call (or the Master's beside it) seats its agent in a Ground loca; anyone
  else asks, whatever their rank. c7ca0aec (L4). Replaced a rank coworker reaching every Ground loca.
- Hold, never take out: the switch turning on, a coworker changed, suspended or gone leave the agent where it is, paused,
  told once (`holds.rs`). 404b357e, 2c33e405. Replaced a switch that refused (409) and removals by `leave_floors`.
