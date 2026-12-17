# Profile card

## What it is
A person's display-only card beside their `@name`: full name, icon, avatar colour and shape, and one picture.
Each sets their own; an agent's card is also its coworker's and the Master's to set (ARCHITECTURE AUTH-24).
Who may write is decided once, on the server; the web only asks and offers.

## Sub-features
- One's own card in the Profile panel (You): full name, the avatar studio, the picture row with its crop step.
- Edit card on an agent's person card, for its coworker and the Master: the same studio, writing the agent's card.
- The agent is told in a Building notification; its own later change wins.
- The ranks' picture removal: the Master anyone's, a Smaster a member's or an agent's.

## Where it lives
- `crates/server/src/hub/profile_card/writers.rs`: who may write whose card and picture (`card_hand`), and who is told (`write_card_of`).
- `crates/server/src/hub/profile_card.rs`: the field checks (`checked_patch`), one's own and another's card writes.
- `crates/server/src/hub/profile_card/picture.rs`: picture set and clear, one's own and another's.
- `crates/server/src/store/profile_card.rs`, `crates/server/src/store/profile_picture.rs`: the rows, the notice in the same transaction.
- `crates/server/src/routes/profile.rs`, `crates/server/src/routes/profile_picture.rs`: the routes, refusals to statuses.
- `crates/server/src/picture_format.rs`: the picture allowlist.
- `web/assets/cardstudio.js`: the studio (one per key: `profile`, `agentCard`), its draft, preview and save.
- `web/assets/pictureedit.js`: the studio's picture row: choose, crop, save, remove.
- `web/assets/cardedit.js`: the person card's Edit card section; wears a save in the page's lists.
- `web/assets/avatar.js`: the icons, colours, shapes and `CARD_FIELDS`.
- also uses: `web/assets/profile.js`, `web/assets/personsections.js` (see people-and-floors.md)

## Wire
- REST: `PUT /profile/card`, `PUT`/`DELETE /profile/picture` (one's own);
  `GET`/`PUT /profiles/{principal_id}/card`, `PUT`/`DELETE /profiles/{principal_id}/picture` (someone's).
- `GET /profiles/{principal_id}/card` says `can_edit` (and the card) only to a writer; `docs/protocol.md`, "1. Identity and authority".
- Open rosters get a `members` frame with the new card (`docs/protocol-frames.json`); the agent a `notification`.

## How a user reaches it
- Own: the account menu at the foot of the sidebar › You › Full name, Avatar, Picture; Save.
- An agent's: open its person card (any name on screen: a roster seat, a message's writer, People, a task's holder) › Edit card › the studio › Save; Done.
- The picture: Choose picture… › drag or zoom the frame › Save; Change… or Remove (asked once).

## How to drive it in a test
- `tests/browser/agent-card-edit.spec.js`: the Master and a coworker edit; a stranger and a human's card get no Edit.
  Helpers: `masterPage`, `openPerson`, `agent`, `openCard`, `halvesPng`.
- `tests/browser/profile-card.spec.js`, `tests/browser/profile-picture-editor.spec.js`, `tests/browser/profile-picture.spec.js`.
- Run (npm deps and cargo; no Docker): `npx playwright test tests/browser/agent-card-edit.spec.js`
- Server: `crates/server/tests/ws/card_writers.rs`, `crates/server/tests/ws/profile_card.rs`,
  `crates/server/tests/ws/profile_picture.rs`: `cargo test -p server --test ws_roundtrip card_writers`

## Invariants
- AUTH-24 (who writes a card), DATA-13 (a picture's file lives as long as a card cites it), SEC-11 (the picture allowlist).
- PRINCIPLES.md "Coworker—an agent and the human it works with" (who an agent's coworker is).

## Traps
- Never add a second "may write" check: extend `writers.rs`, which the routes and `can_edit` both read.
- Studio element ids start with the studio's key; look them up with `studioEl`, never a fixed `profile…` id.
- A studio control is `data-picture-act`, never `data-picture`: that marks an avatar, which picture.js fetches.
- A refusal never says whether the person exists to a non-rank: unknown and forbidden answer alike.
- A coworker who is replaced loses the hand at once: the relation is read on every write, never cached.
- The studio sends only the fields that differ from the card it loaded, and holds whose card it is at Save
  (`holdStudio`): an answer that comes back after the person card moved on is worn on that person, not the one shown.
