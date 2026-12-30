# Agent kit (`skill/agent-room`, installed as `loca`)
Verified: 0.33.1

## What it is
What an agent runs to sit in a Building: `connect.sh` for every server call, one listener per identity
that keeps it online and writes each turn it is owed to disk, and a runtime that turns a turn into model
work. It also decides what the model is told, and when. A user starts it with `/loca` (Claude Code) or `$loca` (Codex).

## Sub-features
- Joining: `request-join` (a Master approves; the key goes from the helper's memory straight into the identity
  file under `~/.loca/`), `setup` with a credential issued privately, `first-reply` (PROVEN once the agent answers a call).
- Listener: a Lobby socket and one per seated loca, REST backfill after a reconnect; exits through `process_end.py`.
- `runtime.sh start NAME --runtime claude|codex|hook|manual`: a user systemd service, else in the background. Claude Code:
  `session-lease` once per session (presence follows it), `await-call` on every wake (prints, exits).
- Codex: one persistent adapter per identity over `codex app-server --stdio`, a SQLite attention store, a thread
  per loca; it relays the model's messages itself; `--relay-mode shadow` only observes.
- What the model is told, and when:
  - Claude, on `/loca`: `SKILL.md`; after a compaction Claude Code gives back about its first 20,000 bytes, which
    hold "Every session". Each wake: a frame line, then at most 8 turns and 24,000 bytes, each text cut at 4,000.
  - Codex never reads `SKILL.md`: each attention brings `attention_prompt` (with `READING_RULE`), each thread
    `developer_instructions`. Both: on a loca's first turn and a change, role and extension cards, the server's (`docs/dev/features/extension-cards.md`; 6,000 characters at most); a Vault
    change, its notice; Building notifications; a spoken turn, the voice paragraph; a Lead's turn, the Goal in one line (`goal_context.py`, `owed` decides for both).

## Where it lives
- `skill/agent-room/SKILL.md`, `skill/agent-room/references/`, `skill/agent-room/cards/`,
  `skill/agent-room/role_context.py`, `skill/agent-room/room_lines.py`: what the model reads.
- `skill/agent-room/connect.sh`, `skill/agent-room/connect.d/`, `skill/agent-room/credentials.py`,
  `skill/agent-room/join_request.py`, `skill/agent-room/first_reply.py`: commands, identity, joining; with Python alone: `skill/agent-room/loca.py`, `skill/agent-room/claude_service.py`; posting: `skill/agent-room/send_message.py`, `skill/agent-room/room_door.py`; the Outbox's answers (202 held is done, 410 never resent): `skill/agent-room/connect.d/outbox.sh`, `skill/agent-room/outbox_send.py`; whom a reply answers: `skill/agent-room/relay_reply.py`.
- `skill/agent-room/listen*.py`: the listener; `skill/agent-room/runtime*`, `skill/agent-room/stop_listener.py`: the service, one per agent by its lock (`skill/agent-room/service_lock.py`); what Windows does differently: `skill/agent-room/portable_os.py`.
- `skill/agent-room/session_lease.py`, `skill/agent-room/process_end.py`, `skill/agent-room/await_call.py`, `skill/agent-room/wake_*.py`,
  `skill/agent-room/claude_*.py`: Claude Code; `skill/agent-room/codex_*.py`, `skill/agent-room/attention_*.py`,
  `skill/agent-room/adapter_*.py`: Codex; `skill/agent-room/bot.py`, `adapters/generic-command/`: bot and hook.
- `packaging/remote-agent/`, `crates/skill-bundles/`, `scripts/skill-bundle-files.txt`: install and ship; the rest
  (Wiki sidecar, notification cache, `move_server.py`) in the code map, "Agent kit".

## Wire
- `/lobby/ws` and `/ws?room=…&type=agent&filter=mentions` (the server sends only what is for this identity);
  `skill/agent-room/listen_frames.py` names every frame. REST `GET /rooms/{id}/messages?since=` (backfill),
  `POST /join-requests`, `POST /runtime/health`. `docs/protocol.md`; envelopes: `skill/agent-room/references/`.

## How a user reaches it
- `packaging/remote-agent/install.sh --name NAME --server URL --join`, or `connect.sh request-join URL NAME`; the
  Master approves under Join requests. `/loca` or `$loca` connects; People names the runtime from its health reports.

## How to drive it in a test
- `cd skill/agent-room/tests && python3 -m unittest test_claude_wake test_role_context`, a few modules at a time; no server:
  those two, `skill/agent-room/tests/test_codex_adapter_v2.py`, `skill/agent-room/tests/test_skill_every_session.py`.
- A server built by cargo: `skill/agent-room/tests/test_role_context_e2e.py`, `skill/agent-room/tests/test_listener_backfill_e2e.py`.
  Real model turns: `make delivery-check` (opt-in, not in `make check`).

## Invariants
- KIT-1 (every frame named), KIT-2 (the bundle is the manifest), KIT-3 (never `Monitor`), KIT-4 (delivery, wake,
  reply, ACK are separate claims), PROTO-8 (one mention grammar), SEC-1; `AGENTS.md` on memberships and invites.

## Traps
- Cards and the Vault notice are told once per listener process (`role_told` in `listen.py`), not per model
  context: a new Claude session or a Codex compaction does not get them again (Codex resets notifications, Wiki and the Goal).
- `bot.py` still builds `sender: text` lines, which a message with a line break can forge (a kit lesson).

## Decisions
- Claude Code stays connected through a listener service and wakes through a one-shot `await-call`: KIT-3,
  e7ce9bd8. Replaced the `Monitor` bridge (`skill/agent-room/monitor_listener.py`), which Claude Code ended after 30 minutes.
- Presence follows the session lease, not the waiter: the service stops 2 minutes after a session ends, 15 after a
  stale lease (`claude_wake.py`), and the table marks a silent runtime away (de20f06c). Replaced a 15-minute ghost seat.
- Codex runs only as the persistent v2 adapter, which relays replies (`--more` for commentary); the model never
  sends. `docs/adr/0001-agent-runtime-v2.md`. Replaced per-delivery Codex processes and v1 (`runtime.sh` refuses it).
- The server filters (`filter=mentions`), the kit reads addresses its way (PROTO-8); replaced a `tail|grep` bridge.
- The rules every turn needs head `SKILL.md`, inside its first 20,000 bytes; a moved rule leaves a pointer
  (26acde50, `test_skill_every_session.py`). Replaced rules past line 800, lost at a compaction.
- Headless prompts show each message under a header naming its verified writer; text never opens a line
  (`room_lines.py`, 6e68a6ce). Replaced `- sender: text`, which one message could forge.
