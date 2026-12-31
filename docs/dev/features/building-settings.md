# Building settings and backups
Verified: 0.32.8

## What it is
Building › Settings, for the Master and Smasters: General, Agents, Outbox, Data, Server, one row a setting with its control at the right.
What the Master changes is saved once and says so; what the environment sets is in Server under its variable, read-only.
Data holds the Building's backups, which the server takes itself, and the copies kept of deleted locas.

## Sub-features
- General (name, address, version, who can get in, seats), Agents (the Coworker rules' switch, the Master Agent, the caretaker),
  Data (space, backups, deleted locas; the Master's), Server (every environment value). A Smaster reads, changes nothing.
- Backups: every night at a time, for 1 to 90 nights, or Back up now; the last result, the next time, Delete. No download, no restore.
- Deleted locas: download, keep longer, delete now. Master Agent: its switch, floors, limits, agents (a key shown once), changes.

## Where it lives
- `web/assets/buildingsettings.js` (the shell, General, Server; `settingRow`, `settingSwitch`, `settingNote`, `drawSetting`),
  `web/assets/buildingsettings.css`, `web/assets/masteragent.js`, `web/assets/masteragent.css`, `web/assets/backups.js`, `web/assets/space.js`,
  `web/assets/deletedlocas.js`, `web/assets/keptlist.js` (the rows both lists share: ask once, focus, notes).
- `crates/server/src/hub/backups.rs` (when one is due, the row's life, the repair at start), `crates/server/src/hub/backups/kept.rs` (order, the number, found zips), `crates/server/src/hub/backups/lost_file.rs` (what is told of a lost file), `crates/server/src/hub/backups/here.rs`, `crates/server/src/hub/backups/take.rs`
  (one zip; `Step` is where a test looks in), `crates/server/src/store/backups.rs`, `crates/server/src/store/backups/copy.rs`, `crates/server/src/store/backups/file_uses.rs`, `crates/server/src/routes/backups.rs`.
- `crates/server/src/kept_zips.rs`, `crates/server/src/kept_zips/space.rs` (a private folder of zips; free space), `crates/server/src/store/kept_folders.rs`, `crates/server/src/hub/space.rs`.
- `crates/server/src/hub/loca_removal/copies.rs`, `crates/server/src/store/loca_removal/copies.rs`, `crates/server/src/routes/loca_removal/copies.rs` (deleted locas).
- also uses: `web/assets/coworkerrules.js` (see `docs/dev/features/coworker-rules.md`), `web/assets/buildingoutbox.js` (Settings › Outbox;
  see `docs/dev/features/outbox-model.md`), `crates/server/src/hub/sweep.rs` (begins a due backup), `crates/server/src/hub/building_settings.rs` (no page)

## Wire
- REST: `GET/PUT /building/settings`, `GET/PUT/POST /building/backups`, `DELETE /building/backups/{id}`, `GET /building/space`, `/building/deleted-locas…`,
  `GET/PUT /building/settings/master-agent`. `docs/protocol.md` ("Building settings", "The Building's backups"). No frame: the page
  asks again every two seconds while a backup runs. A failed night is a Building notification (`MasterNotice`).

## How a user reaches it
- Building › Settings › Data: the switch; a time or a number saves half a second after it is typed; Back up now; Delete, then Yes.
- `GET /building/settings` is a Smaster's too: what is the Master's alone has its own route.

## How to drive it in a test
- `tests/browser/building-settings.spec.js`, `tests/browser/backups.spec.js` (real server, then made-up answers for one that runs or
  fails), `tests/browser/master-agent.spec.js`, `tests/browser/loca-delete.spec.js` (deleted locas). Open a section with `[data-st="data"]`.
- `crates/server/src/hub/tests/backups.rs` (on `TEST_NOW`; `take_with(&job, |step| …)` writes, sweeps, fails or copies the disk at a step),
  `crates/server/src/hub/tests/deleted_copies.rs`, `crates/server/tests/ws/backups.rs` (routes, memory): `cargo test -p server --bin room-server backups`.

## Invariants
- DATA-15 (a backup is whole before it has its name), DATA-14 (deleted locas), DATA-4, DATA-12; PRINCIPLES.md "Birebir": the Master has no
  path to a direct message's words, so no route gives out a backup's content.

## Traps
- A redraw never takes what was typed and not saved: draw through `redrawSetting`, and after a save make the value the field's default
  (`settleField`), or it counts as typed for ever. Nor the key shown once (`#maIssued`). `forgetShownKeys` (leaving
  the tab) and `clearBuildingData` (signing out) empty them.
- A switch is redrawn whole even when its html is the same: a refused turn must go back.
- Nothing on the way to serving may wait for the database to take a write (a full disk): `until_written` is for the backups' own threads.
- A found zip is listed by its name and never read (reading them held up the sweep, and once the whole server): no state of it but `found`.
- A zip no row names: in the backups' folder it is listed again, in the deleted locas' folder it is removed (its records are still there).
- A backup's rows are taken out of its own copy of the database; `since` is also the last night taken, so a deleted night is not due again.
- Seats in a new loca: the Master's number is written into each loca as it is opened (`open_loca`), so a change reaches no loca that is there;
  `loca_capacity` in `/health` stays the number of a loca that has none of its own, `new_loca_seats` is what the create panel offers.
- The file limit in force is `Hub::file_limit_bytes` (the Master's number, else `ATTACHMENT_MAX_BYTES`): the upload and the files list both ask it.

## Decisions
- The server takes the backups, not cron or a script: most Buildings have nobody who sets one up, and only the server can tell the
  Master. Off until turned on. `docs/backup-restore.md`; replaced a stopped server and `scripts/storage_snapshot.py`, still the tool that restores.
- Fewer nights make room just before the next night, never when the number changes: the field saves itself, and "1" on the way to "14" must
  not delete thirteen (the owner's lead, 2026-12-19). `crates/server/src/hub/backups/kept.rs`.
- One at a time is an index on the `running` row, not a lock in memory: it holds across a crash and adds no Hub field. `crates/server/src/store/backups.rs`.
- The order is the rows' (`seq`), never the clock's: a clock once set ahead must not make pruning take the newest. `crates/server/src/hub/tests/backups.rs`.
- The time is a UTC minute shown in the viewer's time, so daylight saving moves it by an hour (owner's brief, 2026-12-19).
