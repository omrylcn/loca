# Notes
Verified: 0.32.8

## What it is
A loca's shared, editable current facts: keyed Markdown documents (decisions, links, settings).
Anyone at the table may write unless a note names its writers; the last change wins and is signed.
An extension (`notes`), on by default; a Birebir's one, always on, for its two alone (AUTH-21).

## Sub-features
- The Notes tab: cards, the New note form, edit with kept drafts, Read more (a reader), Delete (asked once), and History
  (every update archives the replaced version in `note_revisions`, newest first; a delete takes them along).
- `can_write` (names, no `@`) only warns (`notewarn`): anyone may write or delete. Deleted elsewhere: a control or a 404 takes the card.
- Read-only (409) while the loca or Birebir is closed, or its other side left (`notes_read_only`); an empty key, `.` or `..` is refused (400).
- Save to Notes from a message's ⋯ menu. Kit: `notes`, `note-get`, `note-create`, `note-update` (the body only; the key encoded); no delete.

## Where it lives
- `crates/server/src/hub/notes.rs`: list, create, update (soft permission), history, delete, read-only; the broadcasts.
- `web/assets/notes.js`: the tab, drafts and kept words, the reader, `postNote` (the one create request), live note frames.
- also uses: `crates/server/src/routes/content.rs` (the handlers), `crates/server/src/store/content.rs` (`notes`,
  `note_revisions`; `replace_note`), `crates/protocol/src/notes.rs` (`Note`, `CreateNote`, `UpdateNote`), `EXTENSIONS` in its `lib.rs`,
  `crates/server/src/routes/extensions.rs` (`extension_fence`) (no page)
- also uses: `web/assets/app.js` (the card clicks, `toggleHistory`, `deleteNote`), `web/assets/socket.js` (`note`, `notewarn`,
  the `note-deleted:` control), `web/assets/msgactions.js` (Save to Notes), `web/assets/page-content.css` (no page)
- also uses: `skill/agent-room/connect.d/content.sh` (the kit's note commands) (see `docs/dev/features/agent-kit.md`)

## Wire
- REST: `GET/POST /rooms/{id}/notes`, `GET/PUT/DELETE /rooms/{id}/notes/{key}`, `GET /rooms/{id}/notes/{key}/history` (404 once deleted)
  (`crates/server/src/router.rs`); `docs/protocol.md` section 9, `docs/concepts.md` "Loca extensions" lists the prefix.
- Frames: `note`, `notewarn`, `control` with `note-deleted:<key>`. 409: a taken key, read-only, or the `id` sent is another note's.

## How a user reaches it
- A loca's Notes tab, there while its Notes extension is on (This Loca › Extensions); a Birebir's always; a dot marks unseen changes.
- New note scrolls to the form below the cards: key, title, Markdown body, writers (none in a Birebir); Create note.
- A card: Edit, History, Delete; Read more opens the whole note (full screen by its button or F, kept per browser; closed by ✕, Esc, a click outside).
- In the chat, a message's ⋯ menu → Save to Notes; the line under it offers Open note.

## How to drive it in a test
- `tests/browser/content-reliability.spec.js`: drafts, words of a deleted note (two people too), a refused save or create, the reader.
  Helper `ownerRoom(page, request, suffix)` seats an invited human in a fresh loca and joins it by setting `state`.
- `tests/browser/message-actions.spec.js`: Save to Notes. Helpers `signIn` (Master by pairing code), `say` (a message
  through `window.onFrame`), `openMenu`, `notes` (reads the server's list). `tests/browser/dm-notes.spec.js`: a Birebir's.
- `tests/browser/canonical-identity.spec.js`: "notes render safe Markdown by default and edit the raw source". Run (npm, cargo):
  `npx playwright test tests/browser/content-reliability.spec.js tests/browser/message-actions.spec.js`
- Server: `crates/server/tests/ws/content.rs` (live frames, soft permission, history, actor), `crates/server/tests/ws/dm_notes.rs`:
  `cargo test -p server --test ws_roundtrip note`. Kit: `cd skill/agent-room/tests && python3 -m unittest test_read_commands`

## Invariants
- AUTH-1 (the writer is the session's or key's; the body's `by` only in the open sandbox or with the shared key), AUTH-21, DATA-6 (both tables), DATA-8 with
  PROTO-3/4 (off refuses, deletes nothing; absent is on), PROTO-1, WEB-2, KIT-1; DATA-1 (notes keep it). PRINCIPLES "Loca extensions", "Birebir".

## Traps
- A redraw goes through `renderNotes`, which saves the open editor's draft first; a live `note` frame otherwise wipes what
  someone is typing. Clear a form only when it still holds what was sent (`newNoteMade`); `newNoteFormHere` before touching it.
- After each `await`, check `state.room`, `state.locaContext`, `buildingStale(gen)`: a late answer must not land in another loca.
  It speaks for the note asked about (`id`), not the key. Of two lists that cross, the one asked for first never replaces the other.
- Only the ranks reassign writers (`is_admin_req`), never the loca's Operator or in a Birebir; at create anyone names them.
- Save to Notes: one save per message in flight; a taken `message-<id>` key: read the notes again, try the next free `-N`;
  "Already in Notes" only when the body is exactly what this save would write.

## Decisions
- Writing, deleting included, is open and the writer list only warns (`notewarn`): whoever holds a fact keeps it. `update_note`, `delete_note`, v0 (4fe713e8).
- Every update archives the version it replaces in the same transaction (`replace_note`): "when and by whom did this change"
  stays answerable, and a failed write leaves no phantom revision. a67bffcb, 60a6585d. Replaced a note kept only as its last body.
- A note has an `id` (random, for life; `add_loca_columns`) a write may name: a later note can wear the same key. `create_note`,
  `update_note`. Replaced a web client that guessed which note was there from revision, time and History.
- Words typed for a note that is gone always become a kept card; only the person moves them, by its button. Replaced a page that filled the New note form itself.
- The history ends with the note (`Store::delete_note`, one transaction); what older servers kept goes when the key is used
  again (`Store::create_note`), at or past a note's number at its edit (`replace_note`), never in bulk; the revision counter starts past them.
- A Birebir's one extension is Notes, always on, with no writers and nobody reassigning them, the Master as one of the two
  included. AUTH-21, f38ec30c, `crates/server/tests/ws/dm_notes.rs`. Replaced agreements kept only as messages that scroll away.
- Save to Notes keys the note by the message, so two tabs make one; a second copy only when asked. `msgactions.js`, 29d21651.
