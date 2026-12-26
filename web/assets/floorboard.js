"use strict";
// Floors at a glance: a card per floor (Home's board, Building › Floors) and the sidebar's floor picker.
// The board shows a card per floor this viewer sees, the Ground floor first:
// its colour, name, owners, people, locas and what is unread there. A card
// opens the floor window (floorwindow.js). The picker narrows Your Locas to
// one floor and is kept per person and server in this browser. Like Home,
// all of it reads what the page already holds: the room summaries (GET
// /rooms) and the floor list groups.js fetches (GET /groups), asked for once
// per sign-in here so that a floor's owners and acts are known.

let floorsAskedGen = null;
let floorsAskedSig = "";   // the floors the loca list named when the floor list was last asked for

// ---- the floors this viewer sees ----------------------------------------
/// Does this loca keep its floor on the page? The closed loca of a deleted
/// floor still names it: that floor is gone all the same.
function locaHoldsFloor(rm) {
  return roomFloorKey(rm) !== GROUND_FLOOR && (!rm.archived || !!groupById(roomFloorKey(rm)));
}

/// Every floor to draw: the Ground floor, then each named floor by name, from
/// the floor list where it is known and from the room summaries otherwise.
function boardFloors() {
  const named = new Map();
  for (const g of state.groups || []) named.set(g.id, { id: g.id, name: g.name, g, rooms: new Set(g.locas || []) });
  for (const rm of state.rooms || []) {
    if (!locaHoldsFloor(rm)) continue;
    const key = roomFloorKey(rm);
    if (!named.has(key)) named.set(key, { id: key, name: rm.group, g: null, rooms: new Set() });
    named.get(key).rooms.add(rm.room);
  }
  const ground = { id: "", name: "Ground floor", g: null,
    rooms: new Set((state.rooms || []).filter(rm => roomFloorKey(rm) === GROUND_FLOOR).map(rm => rm.room)) };
  return [ground, ...[...named.values()].sort((a, b) => a.name.localeCompare(b.name))];
}

// ---- Home's board -------------------------------------------------------
function homeFloorsSection() {
  let section = $("homeFloors");
  if (section || !$("homeLocas")) return section;
  section = document.createElement("section");
  section.className = "homesection hidden";
  section.id = "homeFloors";
  section.setAttribute("aria-labelledby", "homeFloorsTitle");
  section.innerHTML = `<h3 class="homesectiontitle" id="homeFloorsTitle">Floors</h3><div class="floorboard" id="homeFloorCards"></div>`;
  $("homeLocas").closest("section").before(section);
  return section;
}

/// One floor's card. `news`: with what is unread there; Building › Floors,
/// where floors are managed and nothing redraws for a message, leaves it out.
function floorCardHtml(floor, news = true) {
  const rooms = [...floor.rooms];
  const unread = !news ? 0 : rooms.reduce((n, room) => n + homeUnread(room), 0);
  const mentions = rooms.reduce((n, room) => n + homeMentions(room), 0);
  const g = floor.g;
  const colour = floorColourAttrs(floor.id);
  const who = !floor.id ? "Everyone in the Building"
    : !g ? "You are on it"
    : (g.owners || []).length ? `${(g.owners.length === 1 ? "Owner " : "Owners ")}${g.owners.map(o => esc(o.name)).join(", ")}`
    : "The Master's floor";
  const facts = [
    g ? homePlural((g.members || []).length, "person", "people") : "",
    homePlural(g ? (g.locas || []).length : rooms.length, "loca", "locas"),
  ].filter(Boolean).join(" · ");
  const newsHtml = unread
    ? `<span class="homenews"><span class="homenew">${unread > 99 ? "99+" : unread} new</span>` +
      (mentions ? `<span class="homementioned">${mentions === 1 ? "@ you" : `@ you ×${mentions}`}</span>` : "") + `</span>`
    : "";
  return `<button type="button" class="floorcard${colour.cls}${g?.archived ? " archived" : ""}" data-floor-card="${esc(floor.id)}"${colour.style}` +
    ` aria-label="${esc(floor.name)}: ${esc(facts)}${unread ? `, ${unread} unread` : ""}">` +
    `<span class="fchead">${GROUP_ICON}<span class="fcname">${esc(floor.name)}</span>` +
      (g?.archived ? `<span class="homeclosed">archived</span>` : "") + `</span>` +
    `<span class="fcwho">${who}</span><span class="fcfacts">${esc(facts)}</span>${newsHtml}</button>`;
}

/// Home's Floors board. Shown once the viewer sees a floor besides the
/// Ground floor; drawn only when what it shows changed.
function renderHomeFloors() {
  const section = homeFloorsSection();
  if (!section) return;
  const floors = boardFloors();
  section.classList.toggle("hidden", floors.length < 2);
  if (floors.length < 2) return;
  setHomeHtml($("homeFloorCards"), floors.map(floor => floorCardHtml(floor)).join(""));
}

// ---- the sidebar's picker ---------------------------------------------------
let floorPickKey = "";
let floorPickValue = "all";

/// The floor this person keeps Your Locas on: "all", "ground" or a floor id.
function floorPick() {
  const principal = state.principalId;
  if (!principal) return "all";
  // The Host's own server takes a new port at every start (state.js).
  const place = window.__LOCA_LOCK_SERVER__ === true ? "host" : serverBase();
  const key = `loca-floor-pick:${place}:${principal}`;
  if (key !== floorPickKey) {
    floorPickKey = key;
    try { floorPickValue = localStorage.getItem(key) || "all"; } catch (e) { floorPickValue = "all"; }
  }
  return floorPickValue;
}

function setFloorPick(value) {
  floorPick();
  floorPickValue = value || "all";
  saveFloorPick();
  renderRooms();
}

// Without storage the choice lasts for this page.
function saveFloorPick() {
  try { if (floorPickKey) localStorage.setItem(floorPickKey, floorPickValue); } catch (e) { return; }
}

/// The floor the sidebar shows alone now: the kept choice while a loca of it
/// is listed, "all" otherwise (the choice stays for when it is back).
function shownFloorPick() {
  const pick = floorPick();
  if (pick === "all" || pick === "ground") return pick;
  return (state.rooms || []).some(rm => roomFloorKey(rm) === pick && locaHoldsFloor(rm)) ? pick : "all";
}

/// The floor a new loca is offered first: the one the sidebar shows alone,
/// "" (the Ground floor) otherwise. The create panel may choose another.
function floorForNewLoca() {
  const pick = shownFloorPick();
  return pick === "all" || pick === "ground" ? "" : pick;
}

/// A loca just opened on `group` ("" the Ground floor) is not hidden behind
/// the picker: another floor picked gives way to all of them.
function showFloorOfNewLoca(group) {
  const pick = shownFloorPick();
  if (pick !== "all" && pick !== (group || "ground")) setFloorPick("all");
}

/// Does this loca show under the picked floor?
function floorPicked(rm) {
  const pick = shownFloorPick();
  if (pick === "all") return true;
  const key = roomFloorKey(rm);
  return pick === "ground" ? key === GROUND_FLOOR : key === pick;
}

function renderFloorPicker() {
  const list = $("roomList");
  if (!list) return;
  let box = $("floorPick");
  if (!box) {
    box = document.createElement("div");
    box.className = "floorpick hidden";
    box.id = "floorPick";
    box.innerHTML = `${GROUP_ICON}<select id="floorPickSelect" aria-label="Show the locas of"></select>`;
    list.before(box);
    box.querySelector("select").addEventListener("change", event => setFloorPick(event.target.value));
  }
  const floors = boardFloors().filter(f => f.id && [...f.rooms].some(room => (state.rooms || []).some(rm => rm.room === room)));
  box.classList.toggle("hidden", !floors.length);
  const shown = shownFloorPick();
  const options = [["all", "All floors"], ["ground", "Ground floor"], ...floors.map(f => [f.id, f.name])];
  const html = options.map(([value, label]) =>
    `<option value="${esc(value)}"${value === shown ? " selected" : ""}>${esc(label)}</option>`).join("");
  const select = box.querySelector("select");
  if (select.innerHTML !== html) select.innerHTML = html;
  select.value = shown;
  const colour = shown !== "all" && shown !== "ground" ? floorColour(shown) : "";
  box.classList.toggle("floorc", !!colour);
  if (colour) box.style.setProperty("--floor", colour); else box.style.removeProperty("--floor");
}

// ---- wiring -------------------------------------------------------------
document.addEventListener("loca-rooms", () => {
  renderFloorPicker();
  // The floor list, once per sign-in: owners and acts come with it.
  // And again when the loca list names a floor the floor list does not hold
  // (this person was put on it since), or no longer names one it holds.
  const named = new Set((state.rooms || []).map(roomFloorKey).filter(key => key !== GROUND_FLOOR));
  const held = new Set((state.groups || []).filter(g => (g.locas || []).length).map(g => g.id));
  const sig = `${state.buildingGen}|${[...named].sort().join(",")}`;
  const differs = [...named].some(key => !held.has(key)) || [...held].some(key => !named.has(key));
  if (state.principalId && (floorsAskedGen !== state.buildingGen || (differs && sig !== floorsAskedSig))) {
    floorsAskedGen = state.buildingGen;
    floorsAskedSig = sig;
    fetchGroups(false, false);
  }
});
document.addEventListener("loca-groups", () => {
  renderRooms();
  refreshHome();
});
for (const id of ["homePanel", "groupsPane"]) {
  $(id).addEventListener("click", (event) => {
    const card = event.target.closest("[data-floor-card]");
    if (card) openFloorWindow(card.dataset.floorCard, "people");
  });
}
