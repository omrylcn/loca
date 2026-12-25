# Outbox
Verified: 0.33.1

## What it is
An agent's messages and their files wait for its coworker's approval (the Master's while it has none) where someone else would read them.
The coworker chooses the policy; a held message shows in its loca only as a wordless line, and leaves when approved or edited.
Notes, tasks and the Wiki are not held. Discarded, undecided for 24 hours, or dropped, a message is never sent and its words are not kept.

## Sub-features
- Policy: `free` (default, no row), `outside` (all but the coworker's Birebir with the agent and the coworker's own loca), `always`.
  Those two places can have other readers: the coworker's other agents and an agent the person added sit in their loca, a called-in Master reads a Birebir.
- Per loca: a level per agent × loca (`free`, `me`, `advise`, `send`), else the policy and check step above as the default, raised to the least (`outbox_level_here`, read by the gate and the model's check);
  "reviewed anywhere" (name refusal, relation guard, `reviewed`, `any_outbox_policy`) sees any non-free level. It outlives leaving and a new coworker; a deleted or sealed loca takes it. Bounds: `OutboxSettings::allows_level` (write, offered `levels`), `step_now` (judge, `in_force`). Beside a policy: `held_somewhere`, `own_levels` (its approver; also in the notice of a new coworker or a hand-back), one read (`own_levels`).
  Locas to choose (computed; `outbox_in`: both doors, so never one it is paused in), the one notice per entry (`outbox_entering` → `outbox_entered`; `outbox_loca_on_floor`; what is only counted: `entered.rs`, header), `keep-default` and a level's `DELETE` (a record, `outbox_loca_kept`, never beside a level), the Accept's level (written between the claim and the seat, `answer_entry`): `docs/protocol.md`, "Locas to choose".
- It works only while the coworker rules are on (`outbox_switched_off`): off, nothing new waits and nothing names it; stored policies stay.
- Available only where every writer is proven too (`outbox_available`: `ROOM_TOKEN` empty, and `REQUIRE_INVITE`, `ADMIN_TOKEN` and `REQUIRE_SESSIONS` all set); elsewhere `PUT` is 409,
  except `free` (a policy can always be lowered); a policy set before keeps holding while no unproven post is taken at all (401).
- A session from an invite issued before memberships has no principal: no policy can apply to it; it cannot use a reviewed agent's name.
- The gate: one call in `post_ranked`; by the proven writer's kind; the loca's refusals first; 202 receipt, 410 dropped, 409 sent, 429 at 50, 401 a name not proven.
- The line: an agent's later messages in a loca wait behind its first waiting one there, whatever the policy is then; only the head is approved or edited.
- Decisions: approve, edit (words, a subset of its files), discard; the approver may download a held file first.
  A release posts at member rank and so meets the loca's mode and rate limit then; it needs the agent active, not suspended and let in (409, it stays discardable).
- While the policy, or any loca's level, is not free only the Master's own decision writes a new coworker (`Answered::OutboxOn`): with the coworker
  rules on a person's accept waits for the Master, whose approval is the Master's own decision; off, it is recorded and never lowers the stored policy, unless a message of the agent waits (409).
- A caretaker's held answer keeps its summons and is released by `summons_answerable`, not a door; `care-` op ids are reserved.
- Notices from Loca: the approver on an agent's first waiting message (`action: outbox`); the agent on every outcome, never the discarded words.
- Expiry and drops: sweep steps (24 hours; a gone or suspended agent); a deleted or sealed loca drops its holds first. Held files are pinned against the upload sweep.
- The Outbox model (a check step and rules per agent, the Building's model, the judge): `docs/dev/features/outbox-model.md`.

## Where it lives
- `crates/server/src/hub/outbox.rs`, `crates/server/src/hub/outbox/gate.rs`, `crates/server/src/hub/outbox/audience.rs`, `crates/server/src/hub/outbox/decide.rs`,
  `crates/server/src/hub/outbox/here.rs`, `crates/server/src/hub/outbox/locas.rs`, `crates/server/src/store/outbox/locas.rs`, `crates/server/src/routes/outbox_locas.rs`,
  `crates/protocol/src/outbox_locas.rs`, `crates/server/src/hub/outbox/choose.rs`, `crates/server/src/hub/outbox/entered.rs`,
  `crates/server/src/hub/outbox/view.rs`, `crates/server/src/hub/outbox/expire.rs`, `crates/server/src/hub/outbox/tests.rs`
- `crates/server/src/store/outbox.rs`, `crates/server/src/routes/outbox.rs`, `crates/protocol/src/outbox.rs`
- also uses: `crates/server/src/hub/post.rs` (the gate line, `room_refusal`, `checked_by`), `crates/server/src/hub/post_reject.rs`, `crates/server/src/hub/sweep.rs` (no page)
- also uses: `crates/server/src/store/attachment_index.rs` (the pins clause), `crates/server/src/store/messages.rs` (two columns), `crates/server/src/store/loca_removal.rs` (not archived) (no page)

## Wire
- `GET|PUT /people/{principal_id}/outbox-policy`; `GET /coworker/agents/{agent_id}/outbox/locas`, `PUT|DELETE /coworker/agents/{agent_id}/outbox/locas/{room}` (a loca's id or its seat handle); `GET /outbox` (holds); `POST /outbox/{id}/approve|edit|discard`; `GET /outbox/{id}/attachments/{file}`; `GET /rooms/{id}/outbox`.
- `POST /rooms/{id}/messages` and `POST /care/summons/{signal_id}/reply` answer 202 `HeldReceipt`, 410, 409, 429, 401; an `op_id` starting `outbox-` is 400.
- Loca frame `outbox` (`line`: id, agent, approver, approver_is_master, since, state `waiting|sent|dropped`).
- `Message.checked_by`, `Message.checked_edited` (the model's marks: `outbox-model.md`). `docs/protocol.md`, "Speech" › Outbox; `docs/protocol-frames.json`.

## How a user reaches it
- The approver: the Outbox at the top of Building › Coworker (`web/assets/outboxpanel.js`), with a count on the tab; the notice "Outbox:
  @agent waits" opens it. An agent's card opens its window (`web/assets/agentwindow.js`): Locas sets the level per loca by floor, Reset, the locas to choose (`web/assets/agentlocas.js`), its default on top (`web/assets/outboxpolicy.js`); Waiting, its holds. `action: outbox-locas` opens Locas. The person card: read only.
  Everyone in the loca: the wordless line (`web/assets/outboxmarks.js`). The kit prints `HELD (202)` and gives the outcome as a notice.

## How to drive it in a test
- Server: `crates/server/tests/ws/outbox.rs` (its `cast` builds a person, their agent, another person, the Master's session
  and a Ground loca): `cargo test -p server --test ws_roundtrip outbox::`; per loca, on the same cast: `outbox_locas::`; locas to choose: `outbox_choose::`, an Accept's level: `outbox_accept::`
- Hub, on a moved clock: `crates/server/src/hub/outbox/tests.rs` (per loca: `crates/server/src/hub/outbox/tests/locas.rs`): `cargo test -p server --bin room-server hub::outbox`

## Invariants
- AUTH-29 (released only by the approver's person session), DATA-10 (`outbox::DECIDING` in the lock order); PRINCIPLES.md "Coworker".

## Traps
- `post_ranked` is near its size ceiling: the gate is one line; everything else lives in `hub/outbox/`.
- A release re-enters `post_ranked` under `DECIDING`; never call a decision from inside a hub lock. A person's and the model's release share `outbox_deliver`.
- Who writes is the proven writer's kind; the body's name only ever refuses (401), never lets through: a name is not proof.
- Not kept by the application: decided words go with secure delete; a backup taken while a message waited keeps it until that backup rotates.
- Notices from Loca are cut to a notice's bounds: kits up to 0.32.9 refuse an over-long row and stop reading later ones.

## Decisions
- A level is per agent × loca, chosen by the approver; no row is the agent's own setting, which stays the default (the per-agent rows and the web's
  per-agent row work unchanged). `advise`/`send` in a Birebir is 409: a Birebir is never sent to a model. `crates/server/src/hub/outbox/locas.rs`. Replaced nothing.
- The approver is derived at each decision, never stored on the hold: a new coworker or the Master (coworker suspended or gone)
  approves at once. `crates/server/src/hub/outbox.rs` (`outbox_approver`). Replaced nothing.
- A held message keeps its body and files only while it waits; the row stays as the audit record. `crates/server/src/store/outbox.rs`.
- A release with no `op_id` is given `outbox-<id>` (reserved), so a second approve answers the sent message, never a copy. `decide.rs`.
