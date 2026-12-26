# People and floors
Verified: 0.33.0

## What it is
Who is in the Building and where: People (a rank's Building view), the floors, a loca's table with who is away, and the
person card any name on screen opens. Floors are groups of people with their own locas; the interface says Floor (Ground
floor for the default), the code says group. A floor's owners (Smasters on it; the founder is the first) or the Master manage it.

## Sub-features
- People (Members tab): search, People · Agents, the floor filter, sortable columns kept per browser; whatever the coworker
  rules say, anyone with agents or a waiting request (and the Master) has Building › Coworker (`docs/dev/features/coworker-rules.md`).
- Floors tab: create (a rank), and a short card per floor (owners, how many people and locas), one of six colours (by id), that opens the floor window; everything done to a floor is in that window, with the add-person picker; the sidebar's floor headings only fold; moving a loca between floors (the Master, after a preview).
- Owners: several per floor, each a Smaster on it (`group_owners`), made or ended by an owner or the Master; none left = the Master's. The Loca Overview's Floors board (Ground floor first), the floor window (People, Locas, Settings, Log) and the sidebar's floor picker.
- The table: one line per seat; away when not connected, or (an agent) when its runtime stopped reporting for 60 s.
- The person card (Contact info): name, About, kind and rank, Message, Call, Talk, Coworker and Floors sections.

## Where it lives
- `crates/server/src/hub/groups.rs` (the group book, `group_gate`, moving a loca), `crates/server/src/hub/groups/owners.rs` (owners and every who-may rule: `manages`, `may_own`, `may_open_loca`), `crates/server/src/routes/groups.rs`,
  `crates/server/src/store/groups.rs` (tables, members, `group_rooms`, the log), `crates/server/src/store/groups/owners.rs` (`group_owners`), `crates/server/src/store/directory.rs` (Joined), `crates/server/src/routes/members.rs` (`/members`, `/residents`, `/profiles`, ranks and Smasters for People).
- `crates/server/src/hub/roster.rs`, `web/assets/roster.js`, `web/assets/roster.css`: the table, `runtime_stale`, `seatAway`, `seatsAtTable`.
- `web/assets/people.js` (`fetchPeople`, `renderPeople`, the lobby, `renderMembers`), `web/assets/groups.js` (Floors, the picker, `floorColour`, the loca move), `web/assets/floorwindow.js` (the floor window), `web/assets/floorboard.js` (a floor's card, on the Overview's board and in the Floors tab, the sidebar's floor picker), `web/assets/page-people.css`, `web/assets/floors.css`; `web/assets/keepfocus.js` (the focus stays on its control when a list is drawn again).
- `web/assets/profile.js` (the person card, `openPersonCardById`; also the Profile panel), `web/assets/personsections.js`,
  `web/assets/coworker.js` (its Coworker section), `web/assets/personref.js`, `web/assets/personref.css` (any name opens it).
- also uses: `web/assets/state.js`, `web/assets/sidebar.js` (floor headings, folding), `web/assets/keys.js` (`syncBuildingTabs`),
  `web/assets/extensions.js`, `web/assets/personal.css`, `web/assets/mylocaagents.js` (My loca's Agents tab: away too),
  `crates/server/src/hub/attention/runtime_health.rs` (`report_runtime`), `crates/server/src/hub/sweep.rs`, `web/assets/locamenu.js`
  (the loca row menu: Rename, Close, Delete; a loca's own life has no page) (no page)
- also uses: `web/assets/coworkerrules.js` (Building › Coworker; see `docs/dev/features/coworker-rules.md`); Building › Settings has its own page (`docs/dev/features/building-settings.md`)

## Wire
- REST: `GET/POST /groups`, `GET/PATCH/DELETE /groups/{id}`, `GET /groups/{id}/log`, `PUT/DELETE /groups/{id}/members/{principal_id}`, `PUT/DELETE /groups/{id}/owners/{principal_id}`,
  `PUT /rooms/{id}/group`, `GET /rooms/{id}/group/preview`; People reads `/residents`, `/profiles`, `/building/ranks`, `/building/bans`, `/join-requests`, `/admission-stock`. `docs/concepts.md` (Groups).
- No group frame: a write reads `/groups` again (`groupWrite`; the `loca-groups` event redraws board, window, sidebar); losing a floor closes sockets there (`kicked`). `members` and `GET /rooms/{id}/members` carry `runtime_stale` (`docs/protocol.md` "Runtime stale").

## How a user reaches it
- A rank presses Building in the header: Members lists everyone; the floor chips filter it. Building › Floors: Create floor; a
  card opens the floor window: People (Remove beside a person; "Add a person…" lists, narrows, adds on a click or Enter), Locas, Settings (Rename, Archive, Delete), Log.
- In the sidebar, locas sit under floor headings; a heading folds; the picker above shows one floor, and a new loca from the box below is offered that floor. This Loca › Floor › Change (the Master).
- The `loca` brand › Loca Overview › Floors: a card opens the floor window; People › Make owner / Remove as owner / Step down.
- A seat's line, a chat writer, People, a floor's people, a task's holder, the call panel: the name opens the person card.

## How to drive it in a test
- `tests/browser/groups.spec.js`: found, add, picker keys, People filter, loca move. Helpers: `rankSession`, `openAs`, `openGroupsTab`,
  `sidebarGroup`. `tests/browser/floors-sidebar.spec.js`: floor headings and folding, and no visible "group" (`GROUP_WORD`). Helpers: `masterSession`,
  `building` (two floors, four locas, a member on one), `openAsMaster`, `openAsMember`, `floors`, `floorOf`.
- `tests/browser/floor-owners.spec.js`: the board, the window, a second owner who adds a person, the picker. Owners: `crates/server/src/hub/tests/group_owners.rs` (`cargo test -p server --bin room-server group_owners`), `several_owners_share_a_floor_over_http` in `crates/server/tests/ws/groups.rs`.
- `tests/browser/person-ref.spec.js` (every name that opens a card), `tests/browser/runtime-stale-seat.spec.js` (away); also
  `floor-colours`, `floor-card-new-loca`, `sidebar-groups`, `people-sort`, `people-actions-layout`, `building-members` specs.
- Run (npm, cargo; no Docker): `npx playwright test tests/browser/groups.spec.js tests/browser/floors-sidebar.spec.js`. Server: `crates/server/tests/ws/groups.rs`: `cargo test -p server --test ws_roundtrip groups::`; the stale mark on a clock:
  `crates/server/src/hub/tests/roster_runtime.rs`; for wiring, `crates/server/tests/ws/roster_runtime.rs` (about 75 s).

## Invariants
- WEB-6, PROTO-11 (away is display only), SEC-3, SEC-4, DATA-10 (`rooms` then `groups`), AUTH-11; PRINCIPLES.md "Groups—a group's own locas", "Authority and departure matrix".

## Traps
- The picker's candidates (`groupCandidates`) leave out the Master and the viewer because the server refuses them
  (`SelfAdd`, `MasterNeverMember`); Enter adds only a typed, visible match; ignore IME composition (`isComposing`, 229).
- After a loca is opened on a floor, read `/groups` before `joinRoom` (`web/assets/extensions.js`): the profile is gone for a
  moment. Check `buildingStale(gen)` after every await: a sign-out may land between two.
- Presence is said in the table, the header, the person card, My loca's Agents tab, Talk, the kit's `members`, People (row, header, pickers), Building › Coworker and the mentat directory: change all. The server reads the mark through `Hub::runtime_stale` (`roster.rs`), the web through `seatAway` and `residentOnline`.

## Decisions
- A floor has several owners, each a Smaster on it; the founder is the first, none left = the Master's. `group_owners` is the record and `groups.owner` mirrors its first owner,
  so seeding from it at load is idempotent; each who-may rule is one function (`crates/server/src/hub/groups/owners.rs`). Replaced one owner (the founder) doing all of a floor's work.
- A name opens its card by principal id through one opener (`personref.js`), and is a control only while the id resolves.
  WEB-6, 18738569. Replaced three ways, one by name (`openPersonCard(name)`, gone), where a namesake opened the wrong person.
- A seat is away when its runtime stopped reporting, from the age of the last report only; delivery never reads the mark.
  PROTO-11, de20f06c, 207020e0. Replaced a seat shown at the table for up to 15 minutes after its session ended.
- The interface says Floor, the code group; a spec fails on the word on screen (b9e4bdc9). Replaced "group" said to people.
- The Master sees every floor and is never a member; nobody adds themselves (`add_group_member`); a group loca's gate is asked
  before any rank bypass (`group_gate`, SEC-3). PRINCIPLES "Groups", `crates/server/tests/ws/groups.rs`; the first rule, not a change.
