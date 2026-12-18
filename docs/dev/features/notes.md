# Notes
Verified: 0.32.6

## What it is
A loca's shared, editable current facts: keyed Markdown documents (decisions, links, settings).
Anyone at the table may write unless a note names its writers; the last change wins and is signed.
An extension (`notes`), on by default; a Birebir's one, always on, for its two alone (AUTH-21).

## Sub-features
- The Notes tab: cards, the New note form, edit with kept drafts, Read more (a reader), Delete (asked once), and History
  (every update archives the replaced version in `note_revisions`, newest first).
- Soft write permission (`can_write`, a list of display names without `@`): an unlisted writer succeeds and a `notewarn` is broadcast.
- Read-only (409) while the loca or Birebir is closed, or a Birebir's other side left (`notes_read_only`).
- Save to Notes from a message's ⋯ menu. Kit: `notes`, `note-get`, `note-create`, `note-update` (the body only); no delete.

## Where it lives
- `crates/server/src/hub/notes.rs`: list, create, update (soft permission), history, delete, read-only; the broadcasts.
- `web/assets/notes.js`: the tab, drafts, the reader, `postNote` (the one create request), live note frames.
- also uses: `crates/server/src/routes/content.rs` (the handlers), `crates/server/src/store/content.rs` (`notes`,
  `note_revisions`; `replace_note`), `crates/protocol/src/lib.rs` (`Note`, `CreateNote`, `UpdateNote`, the `notes` spec in `EXTENSIONS`),
  `crates/server/src/routes/extensions.rs` (`extension_fence`) (no page)
- also uses: `web/assets/app.js` (the card clicks, `toggleHistory`, `deleteNote`), `web/assets/socket.js` (`note`, `notewarn`,
  the `note-deleted:` control), `web/assets/msgactions.js` (Save to Notes), `web/assets/page-content.css` (no page)
- also uses: `skill/agent-room/connect.d/content.sh` (the kit's note commands) (see `docs/dev/features/agent-kit.md`)

## Wire
- REST: `GET/POST /rooms/{id}/notes`, `GET/PUT/DELETE /rooms/{id}/notes/{key}`, `GET /rooms/{id}/notes/{key}/history`
  (`crates/server/src/router.rs`); `docs/protocol.md` names no note route, `docs/concepts.md` "Loca extensions" lists the prefix.
- Frames: `note`, `notewarn`, `control` with `note-deleted:<key>`. 409: a taken key or read-only; 503: the store failed; 403: Notes off.

## How a user reaches it
- A loca's Notes tab, there while its Notes extension is on (This Loca › Extensions); a Birebir's always; a dot marks unseen changes.
- New note scrolls to the form below the cards: key, title, Markdown body, writers (none in a Birebir); Create note.
- A card: Edit, History, Delete; Read more opens the whole note (closed by ✕, Esc, a click outside).
- In the chat, a message's ⋯ menu → Save to Notes; the line under it offers Open note.

## How to drive it in a test
- `tests/browser/content-reliability.spec.js`: drafts, a refused save or create keeps the draft, Read more and the reader.
  Helper `ownerRoom(page, request, suffix)` seats an invited human in a fresh loca and joins it by setting `state`.
- `tests/browser/message-actions.spec.js`: Save to Notes. Helpers `signIn` (Master by pairing code), `say` (a message
  through `window.onFrame`), `openMenu`, `notes` (reads the server's list). `tests/browser/dm-notes.spec.js`: a Birebir's.
- `tests/browser/canonical-identity.spec.js`: "notes render safe Markdown by default and edit the raw source". Run (npm, cargo):
  `npx playwright test tests/browser/content-reliability.spec.js tests/browser/message-actions.spec.js`
- Server: `crates/server/tests/ws/content.rs` (live frames, soft permission, history, actor), `crates/server/tests/ws/dm_notes.rs`:
  `cargo test -p server --test ws_roundtrip note`. Kit: `cd skill/agent-room/tests && python3 -m unittest test_read_commands`

## Invariants
- AUTH-1 (the writer is the session's; with no session, `actor_of` still takes the body's `by`: B-52), AUTH-21 (a Birebir's Notes), DATA-6 (`notes`, `note_revisions`
  move with the loca), DATA-8 with PROTO-3 and PROTO-4 (off is refused, deletes nothing; absent means on), PROTO-1, WEB-2, KIT-1.
- DATA-1 names messages and work only; notes keep its rule. PRINCIPLES.md: "Loca extensions"; "Birebir—a private two-person loca".

## Traps
- A redraw goes through `renderNotes`, which saves the open editor's draft first (keyed by loca and key); a live
  `note` frame otherwise wipes what someone is typing. Clear a form only when it still holds what was sent.
- After each `await`, check `state.room`, `state.locaContext`, `buildingStale(gen)`: a late answer must not land in another loca.
- Writers are reassigned only by the ranks (Master or Smaster, token or session: `is_admin_req`), never by the loca's
  Operator, never in a Birebir; at create anyone may name them (a Birebir drops them).
- Delete checks no writers and sends no `notewarn`; watchers learn it from the `note-deleted:<key>` control. The key's
  `note_revisions` stay: a new note under that key shows the old one's history.
- Save to Notes: one save per message in flight; a taken `message-<id>` key means read the notes again and try the next
  free `message-<id>-N`; "Already in Notes" only when the body is exactly what this save would write.

## Decisions
- Writing is open by default and the writer list only warns (`notewarn`), never refuses: a fact anyone at the table holds
  should be kept by whoever has it. `update_note`; `crates/server/tests/ws/content.rs`. The v0 design (4fe713e8).
- Every update archives the version it replaces in the same transaction (`replace_note`): "when and by whom did this change"
  stays answerable, and a failed write leaves no phantom revision. a67bffcb, 60a6585d. Replaced a note kept only as its last body.
- A Birebir's one extension is Notes, always on, with no writers and nobody reassigning them, the Master as one of the two
  included. AUTH-21, f38ec30c, `crates/server/tests/ws/dm_notes.rs`. Replaced agreements kept only as messages that scroll away.
- Save to Notes keys the note by the message (`message-<id>`) and makes a second copy only when asked; the server keeps keys
  unique, so two tabs make one note. `msgactions.js`, 29d21651, `message-actions.spec.js`.
