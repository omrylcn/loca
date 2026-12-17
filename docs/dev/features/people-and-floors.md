# People and floors

## What it is
The Building view a rank (the Master or a Smaster) opens from People: every member with rank, location, kit and join date.
Floors are groups of people with their own locas; the interface says Floor (Ground floor for the default), the code says group.
A floor's founder or the Master adds and removes its people from the floor's card or the person card.

## Sub-features
- People (Members tab): search, People · Agents, the floor filter, sortable columns kept per browser.
- Floors tab: create, rename, archive, delete a floor; its locas and people on one card, in its colour (six, by id).
- The floor card's add-person picker: a search field listing the people one may add.
- The sidebar's locas listed under folding floor headings, each with its own + (new loca on that floor).
- Moving a loca between floors (the Master, under This Loca, after a preview of who loses access).

## Where it lives
- `crates/server/src/hub/groups.rs`: the group book, who may do what, the door's `group_gate`, moving a loca.
- `crates/server/src/routes/groups.rs`: the `/groups` routes and the loca-move routes, errors to statuses.
- `crates/server/src/store/groups.rs`: group tables, members, `group_rooms` and the change log.
- `crates/server/src/routes/members.rs`: `/members`, `/residents`, `/profiles`, ranks and Smasters for People.
- `crates/server/src/store/directory.rs`: when each person joined, for the Joined column.
- `web/assets/people.js`: `fetchPeople` and `renderPeople`, the People table, its search, filters and sort.
- `web/assets/groups.js`: the Floors tab, the add-person picker, floor colours, the loca-move panel.
- `web/assets/keys.js`: `syncBuildingTabs`, which tab a rank sees and which pane shows.
- `web/assets/state.js`, `web/assets/sidebar.js`: the sidebar's floor headings and folding; a heading's + (new loca).
- `web/assets/profile.js`, `web/assets/personsections.js`, `web/assets/coworker.js`: the person card, "Your floors", its Floors and Coworker sections (`docs/protocol.md`, "Coworker"); `web/assets/personref.js`: any name opens that card (WEB-6).
- `web/assets/page-people.css`, `web/assets/floors.css`: the People table, floor cards, picker; six floor colours.
- also uses: `web/assets/personal.css` (floor chips, the picker, floor headings; no page yet), `web/assets/coworkerrules.js` (People › Coworker; see `docs/dev/features/coworker-rules.md`)

## Wire
- REST: `GET/POST /groups`, `GET/PATCH/DELETE /groups/{id}`, `GET /groups/{id}/log`,
  `PUT/DELETE /groups/{id}/members/{principal_id}`, `PUT /rooms/{id}/group`, `GET /rooms/{id}/group/preview`;
  People reads `/residents`, `/profiles`, `/building/ranks`, `/building/bans`, `/join-requests`, `/admission-stock`.
- Routes are in `crates/server/src/router.rs`; the group API is described in `docs/concepts.md` (Groups).
- No socket frame of its own: after a write the page reads `/groups` again (`groupWrite`). Losing a floor
  closes the person's sockets in its locas; see `docs/protocol-frames.json` for `members` and `kicked`.

## How a user reaches it
- A rank presses People in the header: the Members tab lists everyone; the floor chips above filter it. While the Coworker rules are on, anyone with agents (and the Master) has People › Coworker.
- People › Floors: type a name, Create floor; on a card, Rename, Archive, Delete, Remove beside a person.
- On a card, focus "Add a person…": the list opens, typing narrows it, a click (or Enter on a typed match) adds.
- In the sidebar, locas sit under floor headings; a heading folds, its + opens a new loca on that floor.
- In a loca, This Loca › Floor › Change (the Master): pick a floor, read who loses access, Move.

## How to drive it in a test
- `tests/browser/groups.spec.js`: found, add, picker keys, People filter, loca move. Helpers: `rankSession`
  (a Master or Smaster session), `openAs` (one browser context per person), `openGroupsTab`, `sidebarGroup`.
- `tests/browser/floors-sidebar.spec.js`: floor headings and folding. Helpers: `masterSession`, `building`
  (two floors, four locas, a member on one), `openAsMaster`, `openAsMember`, `floors`, `floorOf`.
- Also `tests/browser/person-ref.spec.js` (every name that opens a card), `tests/browser/floor-colours.spec.js`, `tests/browser/floor-card-new-loca.spec.js`, `tests/browser/sidebar-groups.spec.js`,
  `tests/browser/people-sort.spec.js`, `tests/browser/people-actions-layout.spec.js` (helper `masterPage`), `tests/browser/building-members.spec.js`.
- Run (npm deps and cargo; the config starts the server with `cargo run`; no Docker):
  `npx playwright test tests/browser/groups.spec.js tests/browser/floors-sidebar.spec.js` (add the others by path)
- Server: `crates/server/tests/ws/groups.rs`, a module of `crates/server/tests/ws_roundtrip.rs`:
  `cargo test -p server --test ws_roundtrip groups::`

## Invariants
- WEB-6 (a name opens its person card by principal id, never by name), SEC-3 (an outsider sees no group loca), SEC-4 (a group loca's words reach only the caretaker they name, never Care's history or its other sockets), DATA-10
  (lock order: `rooms` then `groups`), AUTH-11 (a Smaster notifies only its own groups).
- PRINCIPLES.md "Groups—a group's own locas" and "Authority and departure matrix".

## Traps
- The picker's candidates (`groupCandidates`) leave out the Master and the viewer because the server refuses
  them (`SelfAdd`, `MasterNeverMember`); a client filter that drifts from the server offers acts that fail.
- Enter on the search adds only a typed, visible match; ignore IME composition (`isComposing`, keyCode 229);
  Escape focuses the search before hiding the list, since focusing it reopens the list.
- After a loca is opened on a floor, read `/groups` before `joinRoom` (`web/assets/extensions.js`): later, the
  profile is gone for a moment and a floor list drawn then closes the Floors tab; never, and the card is stale.
- Check `buildingStale(gen)` after every await: a sign-out may land between two.
- No visible text calls a floor a group (`tests/browser/floors-sidebar.spec.js` checks it); records and routes keep group.
- `crates/server/src/hub/groups.rs` and `web/assets/profile.js` are over 900 lines and may not grow; split.
