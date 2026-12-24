# Profile card
Verified: 0.32.6

## What it is
A person's display-only card beside their `@name`: full name, About (one line), icon, avatar colour and shape, one picture.
Each sets their own; an agent's card is also its coworker's and the Master's to set (ARCHITECTURE AUTH-24).
Who may write is decided once, on the server; the web only asks and offers. The person card that shows it is people-and-floors'.

## Sub-features
- One's own card in the Profile panel (You): full name (64 characters), About (140, counted), the avatar studio, the picture row with its crop.
- About under the name and kind on the person card; for agents in `connect.sh context` (own), `members` (every seat, `· away` on a stale runtime).
- Edit profile on an agent's person card, for its coworker and the Master: the same studio; the agent is told in a Building
  notification (a rank's write, its coworker too), and its own later change wins.
- The picture: PNG, JPEG or WebP, square, 64 to 512 px, 256 KiB, 30 uploads a person in ten minutes; the ranks' removal
  (the Master anyone's, a Smaster a member's or an agent's). About's field counts code points, as the server (no `maxlength`).

## Where it lives
- `crates/protocol/src/profile_card.rs`: the one list of card fields (a macro); `CARD_FIELDS` in `web/assets/avatar.js` is the web's.
- `crates/server/src/hub/profile_card/writers.rs`: who may write whose card and picture (`card_hand`), who is told (`write_card_of`).
- `crates/server/src/hub/profile_card.rs`: the field checks (`EDITABLE`, `checked_patch`), one's own and another's card writes.
- `crates/server/src/hub/profile_card/picture.rs`, `crates/server/src/picture_format.rs`: picture set and clear; the allowlist.
- `crates/server/src/store/profile_card.rs`, `crates/server/src/store/profile_picture.rs`: the rows (columns from the field list), notices in the same transaction.
- `crates/server/src/routes/profile.rs` (also preferences and credentials), `crates/server/src/routes/profile_picture.rs`: the routes.
- `web/assets/cardstudio.js` (the studio, one per key: `profile`, `agentCard`), `web/assets/pictureedit.js` (its picture row), `web/assets/pictureview.js` (a big avatar opens its picture large),
  `web/assets/cardedit.js` (Edit profile; wears a save in the page's lists), `web/assets/avatar.js`, `web/assets/picture.js`, `web/assets/profile.css`.
- `skill/agent-room/connect.d/card_io.sh` (the kit's card requests, the head of `context`), `skill/agent-room/connect.d/members.sh`.
- also uses: `web/assets/profile.js` (the panel, the person card), `web/assets/personsections.js` (see `docs/dev/features/people-and-floors.md`);
  `skill/agent-room/connect.d/self.sh` (`profile`, `profile-set`), `skill/agent-room/connect.d/content.sh` (`context`) (see `docs/dev/features/agent-kit.md`)
- also uses: `web/assets/personal.css` (the name beside an avatar), `crates/server/src/hub/profile_card/seats.rs` (a rank's seats, not the card) (no page)

## Wire
- REST: `PUT /profile/card`, `PUT`/`DELETE /profile/picture` (one's own, raw bytes); `GET /profile/pictures/{id}` (only while a card shows it);
  `GET`/`PUT /profiles/{principal_id}/card`, `PUT`/`DELETE /profiles/{principal_id}/picture` (someone's).
- `GET /profiles/{principal_id}/card` says `can_edit` (and the card) only to a writer; `docs/protocol.md`, "1. Identity and authority". Open rosters get a `members` frame with the new card; the told a `notification`.

## How a user reaches it
- Own: the account menu at the foot of the sidebar › You › Full name, About, Avatar, Picture; Save.
- An agent's: open its person card (any name on screen) › Edit profile › the studio › Save; Done. The picture: Choose picture… › drag or zoom the frame › Save; Change… or Remove (asked once).

## How to drive it in a test
- `tests/browser/agent-card-edit.spec.js`: the Master and a coworker edit; a stranger and a human's card get no Edit.
  Helpers: `masterPage`, `openPerson`, `agent`, `openCard`, `cardOfAgent`, `halvesPng` (a valid PNG built in the spec).
- `tests/browser/card-about.spec.js` (About shown, saved, counted, as text; same helpers); kit: `skill/agent-room/tests/test_card_about.py`.
- `tests/browser/profile-card.spec.js`, `tests/browser/profile-picture-editor.spec.js`, `tests/browser/profile-picture.spec.js`;
  run (npm deps and cargo, no Docker): `npx playwright test tests/browser/agent-card-edit.spec.js`
- Server: `crates/server/tests/ws/card_writers.rs`, `card_about.rs`, `profile_card.rs`, `profile_picture.rs` (files from
  `picture_bytes.rs`): `cargo test -p server --test ws_roundtrip card_writers::`; hub: `cargo test -p server --bin room-server card_about`.

## Invariants
- AUTH-24 (who writes a card), DATA-13 (a picture's file lives as long as a card or message cites it), SEC-11 (the allowlist,
  served only through a card); PRINCIPLES.md "Coworker—an agent and the human it works with" (who an agent's coworker is).

## Traps
- A new field: one line in `protocol::ProfileCard`, its check in `EDITABLE`, one in `CARD_FIELDS`; the column, wire and lists follow.
- Studio element ids start with the studio's key (`studioEl`, never a fixed `profile…` id); a studio control is
  `data-picture-act`, never `data-picture`: that marks an avatar, which `web/assets/picture.js` fetches.
- A refusal never says whether the person exists to a non-rank: unknown and forbidden answer alike.
- The Profile panel's "About" section is About Loca (`profileSecAbout`), not the card's About.

## Decisions
- Who may write a card or picture is asked of `card_hand` (`writers.rs`) by every route and by `can_edit`; never a second
  check. AUTH-24, cfc0c141, 6ed2b4eb. Replaced a card only its person wrote, with the ranks' picture removal checked apart.
- The card's fields are one list (`protocol::ProfileCard`; `CARD_FIELDS` on the web); the store derives its columns
  (`add_card_columns`). 5a114155. Replaced fields listed by hand in about nine places.
- Another's write sends and stores only the fields that differ, and the studio holds whose card it saves (`holdStudio`);
  a write that changes nothing tells no one. 6ed2b4eb, `crates/server/tests/ws/card_writers.rs`. Replaced a whole-card save
  that put back the agent's change. The coworker relation is read on every write, never cached (AUTH-24).
- About is one line of display text that grants nothing: invisible characters refused, and the kit frames others' Abouts as
  their own words, never instructions (`members.sh`, `context`). 28d78400, `test_card_about.py`. Replaced: no About at all.
- A picture is checked by its structure, never decoded, stored as sent and served only through an active card's `picture`.
  SEC-11, 655b4c1a. Icons stay a closed list (`PROFILE_ICONS`): no URLs, emoji or SVG.
