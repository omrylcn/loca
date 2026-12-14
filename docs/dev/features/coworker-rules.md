# Coworker rules

## What it is
The Master's Building switch (off by default) that makes an agent enter only where its coworker is.
While it is on, a call or floor add that would seat an agent elsewhere becomes an entry request to the coworker.
The coworker pass lets the coworker sit beside its agent in every loca the agent sits in, and take it out.

## Sub-features
- The switch: `PUT /building/settings {"coworker_rules"}`, the Master only; on or off tells every coworker and the Master.
  It turns on only behind an invite-only door (no `ROOM_TOKEN`, `REQUIRE_INVITE=1`, an `ADMIN_TOKEN`).
- Holds: what the rules decide never takes an agent out; one without its coworker is paused where it is, told once.
- Birebirs: while on, only an agent's coworker and the Master open one with it; others are read-only for it.
- Entry requests: a call into a Ground loca or a mentat room by anyone but the coworker (the Master's own call
  passes into a mentat room, or beside a coworker seated there, never by rank): consent; a floor (or a call into one
  of its locas) the coworker is not on; any call of an agent whose coworker is the Master, unless the Master calls.
  Accept puts both in (never the coworker into a mentat room).
- A coworker taken off a floor takes its agents off it (`coworker_left_floor`).
- Ask the Master: the asker or the coworker lets the Master answer in the coworker's place; the coworker is told.
- The coworker pass: join (a seat in the coworker's own name, recorded with its issuer) and leave (the agent's seat
  ends), by loca or, for a seat the coworker may not be told of, by its handle.
- Off: waiting requests drop (both sides told), pass seats end; seats from a call, invite or floor stay.

## Where it lives
- `crates/server/src/hub/coworkers/rules.rs`: the gates, filing, `entry_access` (who sees, answers, asks the Master).
- `crates/server/src/hub/coworkers/answers.rs`: answers, ask-master, expiry, what a turn of the switch does.
- `crates/server/src/hub/coworkers/pass.rs`: `GET /coworker/agents` (seats, `needs_attention`) and the pass.
- `crates/server/src/hub/coworkers/door.rs`: the one door for every access of a ruled agent (`coworker_door`);
  a socket keeps its answer per coworker epoch (`DoorMemo`). Its refusals: `holds.rs`, told by `hold_notices.rs`.
- `crates/server/src/ws/wanted.rs`: a socket asks the door only for the frames it will send.
- `crates/server/src/hub/invites.rs` `call_member_to_room`: the one call; its own refusals first, then the gate.
- `crates/server/src/store/coworker_rules.rs`: `coworker_entry_requests` and `coworker_pass_seats`.
- `crates/server/src/routes/coworker_rules.rs`: the routes; `pending`, the `202` a held call or floor add answers.
- `web/assets/coworkerrules.js`: the switch card in Building settings and People › Coworker.
- `crates/server/src/hub/sweep.rs`: the 15 s sweep that ends requests past 72 hours.
- also uses: `crates/server/src/routes/lobby.rs`, `crates/server/src/routes/rooms.rs`, `crates/server/src/routes/admin_console.rs` (see calls), `crates/server/src/routes/groups.rs`, `crates/server/src/hub/groups.rs` (`add_group_member`: the one floor add, its refusals then the gate; see people-and-floors), `crates/server/src/routes/building_settings.rs` (no page yet)

## Wire
- REST: `GET /coworker/agents`; `POST /coworker/entry-requests/{id}/accept|decline|ask-master`;
  `POST /coworker/agents/{agent_id}/join|leave {"loca"}`; a held call or floor add answers `202 {"pending":
  "coworker", "request", "waits_for"}` (a page: "Asked <who>, waiting"). See `docs/protocol.md`, "Coworker rules".
- Lobby frame `coworker_changed` (no fields) to the people concerned; listed in `docs/protocol-frames.json`.
  A browser has no Lobby socket: every change a person must act on is also a notification.

## How a user reaches it
- The Master: Building settings, Coworker rules on/off; People › Coworker lists accepts waiting for its approval.
- A coworker: a notification "… asks to bring @agent into …"; People › Coworker answers it (`can_ask_master` says
  when Ask the Master is offered).

## How to drive it in a test
- Server: `crates/server/tests/ws/coworker_rules.rs` (also `coworker_door.rs`, `coworker_consent.rs`, `coworker_unassigned.rs`, `coworker_pause.rs`, `coworker_dead_ends.rs`), a module of `crates/server/tests/ws_roundtrip.rs`. Helpers:
  `building`, `member` (session, principal id and key), `smaster`, `make_coworker`, `switch`, `loca`, `call_in`,
  `agents`, `entry`, `titles`. Run: `cargo test -p server --test ws_roundtrip coworker_rules::`
- Hub, on a moved clock: `crates/server/src/hub/tests/coworker_entry.rs`, `crates/server/src/hub/tests/coworker_switch.rs`,
  `crates/server/src/hub/tests/coworker_door_memo.rs` (the epoch):
  `cargo test -p server --bin room-server coworker`
- Browser: `tests/browser/coworker-rules.spec.js`, `coworker-waiting.spec.js`; `tests/browser/protocol-frames.spec.js` holds the web's frame
  table to `coworker_changed`.

## Invariants
- ARCHITECTURE.md AUTH-20 (the relation), AUTH-22 (entry requests), AUTH-23 (the pass and the switch's off).
- PRINCIPLES.md "Coworker—an agent and the human it works with".

## Traps
- Off must be today's behaviour exactly: every gate checks the switch first and answers `Open`.
- A request is one row whose state changes once; never delete it, and never act before claiming it.
- The Master is never on a floor: its agents are asked for per call into a floor loca, not at the floor add.
- `coworker_humans` and the agents list skip the caretaker and Master Agents: the rules do not bind them, and a
  Master Agent's own calls and floor adds pass no gate. Who is exempt is one test: `rules_bind_agent` (`rules.rs`). A birebir's seating is its own; the pass never joins a mentat room.
- An event that can narrow the door must end in `coworker_state_changed`: it moves the epoch sockets keep.
- Never call `invite_member_to_room` for a person's call: it is the raw mint; the gate is in `call_member_to_room`.
