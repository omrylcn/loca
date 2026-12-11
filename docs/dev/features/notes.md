# Notes

## What it is
A loca's shared, editable current facts: keyed Markdown documents (decisions, links, settings).
Anyone at the table may write unless a note names its writers; the last change wins and is signed.
An extension (`notes`), on by default; a Birebir's one, always on, for its two alone (AUTH-21).

## Sub-features
- The Notes tab: cards, create form, edit with kept drafts, Read more reader, Delete, and History
  (every update archives the replaced version in `note_revisions`).
- Soft write permission (`can_write`): an unlisted writer succeeds and a `notewarn` is broadcast.
- Save to Notes from a message's ⋯ menu in the chat.
- Kit commands: `notes`, `note-get`, `note-create`, `note-update`.

## Where it lives
- `crates/server/src/hub/notes.rs`: list, create, update (soft permission), history, delete; broadcasts.
- `crates/server/src/routes/content.rs`: the handlers (closed loca, actor from the credential).
- `crates/server/src/store/content.rs`: `notes` and `note_revisions` on disk.
- also uses: `crates/protocol/src/lib.rs` (`Note`, `CreateNote`, `UpdateNote`, the `notes` extension; no page)
- `web/assets/notes.js`: the tab, drafts, `postNote` (the one create request), live note frames.
- `web/assets/app.js`: the card click wiring, `toggleHistory`, `deleteNote`.
- `web/assets/msgactions.js`: Save to Notes from a message.
- `web/assets/socket.js`: `note`, `notewarn` and the `note-deleted:` control.
- `web/assets/page-content.css`: the Notes page, cards and reader.
- `skill/agent-room/connect.d/content.sh`: the kit's note commands.

## Wire
- REST: `GET/POST /rooms/{id}/notes`, `GET/PUT/DELETE /rooms/{id}/notes/{key}`,
  `GET /rooms/{id}/notes/{key}/history`, routed in `crates/server/src/router.rs` (`docs/protocol.md`).
- Frames: `note`, `notewarn`, and `control` with `note-deleted:<key>` (`docs/protocol-frames.json`).

## How a user reaches it
- A loca's Notes tab, there while its Notes extension is on (This Loca › Extensions); a dot marks unseen changes.
- New note scrolls to the form below the cards: key, title, Markdown body, writers; Create note.
- A card: Edit, History, Delete; Read more opens the whole note (closed by ✕, Esc, a click outside).
- In the chat, a message's ⋯ menu → Save to Notes; the line under it offers Open note.

## How to drive it in a test
- `tests/browser/content-reliability.spec.js`: drafts across editors, a refused save or create
  keeps the draft, Read more and the reader. Helper `ownerRoom(page, request, suffix)` seats an
  invited human in a fresh loca and joins it by setting `state`.
- `tests/browser/message-actions.spec.js`: Save to Notes. Helpers `signIn` (Master by pairing
  code), `say` (a message through `window.onFrame`), `openMenu`, `notes` (reads the server's list).
- `tests/browser/canonical-identity.spec.js`: "notes render safe Markdown by default and edit the raw source".
- All three use `provisionRooms` from `tests/browser/support/building.js`. Run (needs npm and cargo, no Docker):
  `npx playwright test tests/browser/content-reliability.spec.js tests/browser/message-actions.spec.js`
- Server: `crates/server/tests/ws/content.rs` (live frames, soft permission, history, actor):
  `cargo test -p server --test ws_roundtrip note`
- Kit: `cd skill/agent-room/tests && python3 -m unittest test_read_commands`

## Invariants
- AUTH-1: the writer is the credential's principal; the body's `by` is ignored.
- DATA-1 (its rule, kept for notes): stored before the frame is broadcast; a failed write is 503.
- DATA-6: `notes` and `note_revisions` are in `ROOM_KEYED_TABLES`.
- PROTO-1, WEB-2, KIT-1: every note frame is listed and named by the web and the kit.
- DATA-8 and PROTO-3, PROTO-4: an extension that is off is refused, deletes nothing; absent means on.
- PRINCIPLES.md: "Loca extensions"; "Birebir—a private two-person loca" (its two people's Notes).

## Traps
- A redraw must go through `renderNotes`, which saves the open editor's draft first (keyed by
  loca and key); a live `note` frame otherwise wipes what someone is typing. A refused save or
  create keeps the typed text; clear the form only when it still holds what was sent.
- After each `await`, check `state.room`, `state.locaContext`, `buildingStale(gen)`: a late answer must not land in another loca.
- Only an operator (admin token or admin session) may reassign `can_write`, never a body field.
  Delete has no frame of its own: watchers learn it from the `note-deleted:<key>` control.
- Save to Notes: one save per message in flight; a 409 "exists" means read the notes again and
  try the next free `message-<id>-N` key; "Already in Notes" only when the body is exactly what
  this save would write; show a sentence, never the server's text.
- An open reader follows a live change of its note and closes when the note is deleted; a drag
  that ends on the backdrop does not close it. Read more is measured again on resize.
