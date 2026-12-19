"use strict";
// Space: what the Building takes on the server's disk, by part, and what is free there (Building settings, Data).
//
// The Master's alone (GET /building/space). The bar is the Building's own
// data, each part by its share of it; the room left on the disk is said in
// words, as one bar with both would show nothing but the room.

const SPACE_PARTS = [
  ["database", "Messages and settings"],
  ["files", "Files"],
  ["backups", "Backups"],
  ["deleted_locas", "Deleted locas"],
];
let spaceRead = null; // the last GET /building/space, for spaceGen
let spaceError = false;
let spaceGen = null;

function spaceForgetAnother() {
  if (spaceGen === state.buildingGen) return;
  spaceGen = state.buildingGen;
  spaceRead = null;
  spaceError = false;
}

async function fetchSpace() {
  if (state.profile?.building_role !== "master") return;
  spaceForgetAnother();
  const gen = state.buildingGen;
  try {
    const r = await requestJson("GET", "/building/space");
    const read = r.ok ? await r.json() : null;
    if (buildingStale(gen)) return;
    if (read) spaceRead = read;
    spaceError = !read;
  } catch (e) {
    if (buildingStale(gen)) return;
    spaceError = true;
  }
  renderSpaceCard();
}

function spaceHtml(space) {
  const parts = SPACE_PARTS.map(([key, label]) => ({ key, label, bytes: Number(space[key]) || 0 }))
    .filter(part => part.bytes > 0 || part.key === "database");
  const bar = parts.map(p => `<span class="sp-${p.key}" style="flex-grow:${p.bytes}"></span>`).join("");
  const legend = parts.map(p => `<li><i class="sp-${p.key}" aria-hidden="true"></i>${esc(p.label)} ${esc(sizeWords(p.bytes))}</li>`).join("");
  const free = space.free == null ? "" : `<li>${esc(sizeWords(space.free))} free on the server</li>`;
  return `<div class="spbar" aria-hidden="true">${bar}</div><ul class="splegend">${legend}${free}</ul>`;
}

function renderSpaceCard() {
  if (!$("spCard") || state.profile?.building_role !== "master") return;
  spaceForgetAnother();
  const head = note => settingRow("spH", "Space", note);
  drawSetting("spCard", !spaceRead
    ? head("") + (spaceError
      ? `<small class="bsnote bad" role="alert">The space could not be read. Open this tab again to retry.</small>`
      : `<small class="bsnote">Loading…</small>`)
    : spaceRead.kept_on_disk ? head("") + spaceHtml(spaceRead)
      : head("Nothing is on disk: this server keeps everything in memory only (no DB_PATH)."));
}
