# Outbox model
Verified: 0.34.0

## What it is
The Outbox's check of a held message by a model the Master connects: it advises its approver, or, where the Master allows it, sends what keeps every rule.
Each approver sets per agent how its messages are checked and adds rules; the Master sets the Building's model, rules and least policies.
It never discards or edits; anything but a pass waits for a person, as without a model.

## Sub-features
- A loca's level (`outbox.md`, per loca) gives the check step there; else the agent's own.
- An agent's check step (`me`, `advise`, `send`) and up to 8 rules of 200 characters, set and read by its approver alone (the Master and the agent read its policy); all of a person's agents at once; a person's default (also for an agent admitted with that person as coworker); the choice at Accept.
- The Building's bound is one value, `OutboxSettings` (built by `Hub::outbox_settings`, carrying `available`): `allows` inside each write, `in_force`
  (stored raised to `least`, the least that holds: none where the Outbox cannot work) on every read, hold and SQL check (`least_holds`); each choice carries its label and line.
- The Building (Building › Settings › Outbox): the model's kind, address, name, key (sealed, write-only), Test, `may_send` (off by default), Building rules, the policy for a new agent, the least policy.
- The judge: queued after the 202; 2 calls at once, 100 waiting, 60 s, 8 s each; pass every rule ≥ 0.90 (`PASS_AT`), hold any < 0.50, else unsure; three failures pause it 5 minutes.
  Only words are sent: none (files alone) or unreadable words are `skipped`; a verdict on words with files says `files_unchecked`. A claimed check that cannot run ends in `error`.
- `send` releases a pass through `outbox_deliver` under `DECIDING` only while: the Master's switch is on, rules/check/model unchanged, ≤ 4,000 characters, no files, not a Birebir, under 30 an hour;
  after a head leaves its line (a release, a person's included, a discard, an expiry), the passes behind it follow (`outbox_follow_line`).
  Each check takes a claim (`judge_claim`); only the latest claim's verdict is written. Check again only after an error, a skip for want of rules, or a change.
- A Birebir is never sent to any model, loopback included; files and earlier messages are never sent. A sweep step queues what a restart lost.

## Where it lives
- `crates/server/src/hub/outbox/agent.rs`, `crates/server/src/hub/outbox/settings.rs`, `crates/server/src/hub/outbox/sealed.rs`
- `crates/server/src/hub/outbox/judge.rs`, `crates/server/src/hub/outbox/judge/` (`client.rs`: both API kinds behind `ModelApi`; `verdict.rs`)
- `crates/server/src/store/outbox/model.rs`, `crates/server/src/store/outbox/bound.rs`, `crates/server/src/store/outbox/judge.rs`, `crates/server/src/routes/outbox_model.rs`, `crates/protocol/src/outbox_model.rs`
- also uses: `crates/server/src/hub/outbox/decide.rs`, `crates/server/src/hub/outbox/gate.rs` (the one queue call), `crates/server/src/hub/sweep.rs` (see `docs/dev/features/outbox.md`)

## Wire
- `PUT /people/{id}/outbox-policy {policy?, check?, rules?}`, `PUT /coworker/outbox`, `GET|PUT /coworker/outbox-default`, `POST /coworker-requests/{id}/accept {outbox}`.
- `GET|PUT /building/outbox`, `PUT|DELETE /building/outbox/key`, `POST /building/outbox/test`, `POST /outbox/{id}/check`; `Hold.judge`.
- `Message.checked_model`, `Message.checked_advised`. `docs/protocol.md`, "Speech" › Outbox model. No new frame.
- The providers' shapes (read 22 Dec 2026; no trial call made): OpenRouter `POST {base}/decisions` with `model`, `state`, `questions`
  (`type: noul`, `instructions`, `criteria {true, false}`), answered `answers.<key> = {type: noul, noul, confidence}` or `{type: refusal}`,
  https://openrouter.ai/docs/api-reference/decisions; Ollama the same body at `POST /v1/systemone`, https://docs.ollama.com/api/systemone.md;
  the chat fallback's `response_format {type: json_schema, json_schema {name, strict, schema}}`, the answer in `choices[0].message.content`,
  a refusal in `message.refusal`: https://openrouter.ai/docs/features/structured-outputs, https://developers.openai.com/api/reference/resources/chat

## How a user reaches it
- The Master: Building › Settings › Outbox (`web/assets/buildingoutbox.js`). An approver: Building › Coworker (an agent's window: its default
  on the Locas tab, its rules on Check & rules; Apply to all, Agents you become the coworker of later; the verdict on a waiting message, Check again: `web/assets/outboxpolicy.js`; GET
  /outbox read again every 2 s only while a verdict is `queued` and the list is on screen). The words: `web/assets/outboxcore.js` (pure).
- Browser: `tests/browser/outbox-model.spec.js` and `tests/browser/building-outbox.spec.js` against a fake model on loopback
  (`tests/browser/support/fakemodel.js`); the pure parts in `tests/browser/coworker-outbox-core.spec.js`.

## How to drive it in a test
- `crates/server/tests/ws/outbox_model.rs`: a fake model server on loopback answers by the path it is asked at, a decision or a chat shape (kept, broken,
  unsure, a 10 s sleep, 500, malformed, wrong shape, refusal, `decisions` 404, no strict schema, a redirect, past 64 KiB): `cargo test -p server --test ws_roundtrip outbox_model::`.
  A pass not sent is told by its log line (`hold=<id> why=`), never by waiting.
- Unit: `cargo test -p server --bin room-server hub::outbox rootkey outbox_bound` (the client, the address and origin, the verdict, the sealed key, the RFC vectors, the bound).

## Invariants
- SRV-1 (the one model call, never on a waiting path), AUTH-29 (the model's release), SEC-12 (the key), DATA-10 (`outbox::DECIDING`);
  PRINCIPLES.md "Broadcast and agent lifecycle are separate" and "Coworker".

## Traps
- Never call the model, or wait for it, under a lock, in a store transaction or on a request path: the job runs on `spawn_blocking` after the receipt.
- The key is sealed for the model's origin (scheme, host, port); another origin or kind removes it. The address may be any https host or a loopback port, and Test
  reports a status and a time from it: the Master's authority (SEC-12). `ureq` logs at info at most, whatever `RUST_LOG` says.
- No rule's or message's words at INFO or above, and never the key anywhere; `outbox_model_log` records settings' words and rule counts only.
- A verdict counts only for the rules, check step and model it was asked with (`judge_rules`, a hash); a late answer for a decided hold is not written.

## Decisions
- No `Hub` field: the queue is a static semaphore, the pause and the hour's count are on disk (`outbox_model`, `decided_by = 'model'`), so a restart keeps them.
  `crates/server/src/hub/outbox/judge.rs`. Replaced nothing.
- The check step is its own table (`outbox_checks`), not a column of `outbox_policies`, whose absent row means free: lowering a policy keeps the check.
  `crates/server/src/store/outbox/model.rs`. Replaced the design's column.
- The model client is `ureq` (the version loca-scribe uses, rustls already built), blocking on a worker thread; the design named reqwest.
  `crates/server/src/hub/outbox/judge/client.rs`. Replaced nothing.
