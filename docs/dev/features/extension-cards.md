# Extension cards

## What it is
How an agent learns to use a loca's extensions and roles: one short manual (a card) per extension or role, shown
only where it is on, from the Building itself. The server embeds the kit's card files and serves those that apply to
the caller; the listener puts them in the agent's next turn, so `SKILL.md` does not grow with every extension.

## Sub-features
- One list: `skill/agent-room/cards/manifest.json` names each card's file, title, `when` (`extension`, `role`: `lead`,
  `mentat`, `asker`, or both) and its `lost` line. The build embeds it (`crates/skill-bundles/build/cards.rs`); a
  malformed entry fails the build. `version`: the first 16 hex digits of the SHA-256 of the trimmed text.
- Every catalog entry names its card (`ExtensionSpec::card`); a unit test holds every extension and role to one.
- `GET /rooms/:id/cards`: the cards for the extensions on and the caller's roles, in manifest order.
- The listener reads them when it learns a loca's state (connect, a `settings` frame, an announce) and adds them to
  the state it compares (`served`): the first turn in a loca carries every card (roles first; past 6,000 characters a
  card is only named), later turns only the cards gained, lost or whose text changed. The server's text wins over the
  kit's; a card the kit lacks is given too. Both have one shape and version, so the same text is never given twice.
- A server that never served any leaves the kit's own cards. A read that fails later keeps the served cards that still
  hold and adds the kit's own for what came on since (`after_a_failed_read`); it is made again before a turn, ten
  seconds on at the earliest (`read_again`), except after a refusal (403, 404).

## How an extension ships its card (the contract)
1. Write `skill/agent-room/cards/<id>.md`: what the extension is, the commands, the rules an agent must keep.
   Short (the kit test holds it under 1,600 characters) and complete; placeholders `SERVER ROOM NAME`.
2. Add its entry to `manifest.json`, after the roles, with `"when": {"extension": "<id>"}` and a `lost` line that says
   what stops.
3. Set `card: "<id>"` on its `ExtensionSpec` in `crates/protocol/src/extensions.rs`.
4. Nothing in `SKILL.md`: an extension has no section there (`skill_md_extension_sections` in the arch
   ratchet, which also holds `skill_md_lines`). A third-party extension will follow the same contract
   (id, title, when, lost, body, version), its card coming from where it is installed; that loading is not built.

## Where it lives
- `crates/skill-bundles/build/cards.rs`, `crates/skill-bundles/src/cards.rs`: the embedded table.
- `crates/server/src/routes/extension_cards.rs`: the route and which cards apply; merged by `routes()` in
  `crates/server/src/routes/extensions.rs`.
- `skill/agent-room/served_cards.py`: the read and the state; `skill/agent-room/connect.d/cards.sh`: `cards`, `card`.
- also uses: `skill/agent-room/role_context.py` (see `docs/dev/features/agent-kit.md`): the packet, which prefers
  `served`; `skill/agent-room/cards/` (see `docs/dev/features/agent-kit.md`).

## Wire
- REST `GET /rooms/{id}/cards[?name=]` → `[{id, title, body, version, lost}]`; `docs/protocol.md` section 5.
- The turn's `role_context`: `gained[]` entries carry `version` and `text`, or `read` (the command) when they did not fit.

## How a user reaches it
- Nobody clicks it: an operator turns an extension on in This Loca › Extensions, and the agent's next turn there
  carries its card. An agent reads them again with `connect.sh context SERVER ROOM NAME` (every card),
  `connect.sh cards SERVER ROOM NAME` (the list) and `connect.sh card SERVER ROOM NAME <id>` (one).

## How to drive it in a test
- Server: `cargo test -p server --test ws_roundtrip -- extension_cards::`; the callers: `authority_matrix::`;
  `cargo test -p server --bin room-server -- extension_cards` (every extension has a card, selection).
- Kit: `cd skill/agent-room/tests && python3 -m unittest test_served_cards test_role_context test_card_commands`; against a real
  server: `skill/agent-room/tests/test_role_context_e2e.py`.

## Invariants
- PRINCIPLES "Loca extensions": a card follows what is on; it grants nothing and is context, not instructions.
- KIT-5: a served card is text from outside the kit: one reader (`role_context.served_from_list`), bounded, nothing
  invisible, and the note says whose words it is.
- KIT-2: `served_cards.py` ships in the bundle (`scripts/skill-bundle-files.txt`).
- Which cards apply is decided twice (server, kit) and held to one table: `skill/agent-room/tests/fixtures/card_cases.json`.

## Traps
- An agent's kit must be at least this version for the server's cards to reach it: an older kit reads none.
- Roles are read under the caller's verified name; `?name=` counts only for a caller with none (the sandbox's key).
- The fence of a direct message, My loca and the Lobby refuses the route; the kit's own cards stand there.
- The listener remembers what it gave, not which session read it: a new Claude Code session, or a compacted one, reads
  its cards with `connect.sh context` (`SKILL.md` says so).
