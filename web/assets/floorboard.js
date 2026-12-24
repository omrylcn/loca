"use strict";
// Floors at a glance: Home's floor board, the sidebar's floor picker and a floor heading's manage button.
// The board shows a card per floor this viewer sees, the Ground floor first:
// its colour, name, owners, people, locas and what is unread there. A card
// opens the floor window (floorwindow.js). The picker narrows Your Locas to
// one floor and is kept per person and server in this browser. Like Home,
// all of it reads what the page already holds: the room summaries (GET
// /rooms) and the floor list groups.js fetches (GET /groups), asked for once
// per sign-in here so that a floor's owners and acts are known.

const FLOOR_MANAGE_ICON = '<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/></svg>';
let floorsAskedGen = null;
let floorsAskedSig = "";   // the floors the loca list named when the floor list was last asked for

// ---- the floors this viewer sees ----------------------------------------
/// Every floor to draw: the Ground floor, then each named floor by name, from
/// the floor list where it is known and from the room summaries otherwise.
function boardFloors() {
  const named = new Map();
  for (const g of state.groups || []) named.set(g.id, { id: g.id, name: g.name, g, rooms: new Set(g.locas || []) });
  for (const rm of state.rooms || []) {
    const key = roomFloorKey(rm);
    if (key === GROUND_FLOOR) continue;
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

function floorCardHtml(floor) {
  const rooms = [...floor.rooms];
  const unread = rooms.reduce((n, room) => n + homeUnread(room), 0);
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
  const news = unread
    ? `<span class="homenews"><span class="homenew">${unread > 99 ? "99+" : unread} new</span>` +
      (mentions ? `<span class="homementioned">${mentions === 1 ? "@ you" : `@ you ×${mentions}`}</span>` : "") + `</span>`
    : "";
  return `<button type="button" class="floorcard${colour.cls}${g?.archived ? " archived" : ""}" data-floor-card="${esc(floor.id)}"${colour.style}` +
    ` aria-label="${esc(floor.name)}: ${esc(facts)}${unread ? `, ${unread} unread` : ""}">` +
    `<span class="fchead">${GROUP_ICON}<span class="fcname">${esc(floor.name)}</span>` +
      (g?.archived ? `<span class="homeclosed">archived</span>` : "") + `</span>` +
    `<span class="fcwho">${who}</span><span class="fcfacts">${esc(facts)}</span>${news}</button>`;
}

/// Home's Floors board. Shown once the viewer sees a floor besides the
/// Ground floor; drawn only when what it shows changed.
function renderHomeFloors() {
  const section = homeFloorsSection();
  if (!section) return;
  const floors = boardFloors();
  section.classList.toggle("hidden", floors.length < 2);
  if (floors.length < 2) return;
  setHomeHtml($("homeFloorCards"), floors.map(floorCardHtml).join(""));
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

/// Does this loca show under the picked floor? A floor no longer listed
/// shows everything (its choice stays for when it is back).
function floorPicked(rm) {
  const pick = floorPick();
  if (pick === "all") return true;
  const key = roomFloorKey(rm);
  if (pick === "ground") return key === GROUND_FLOOR;
  if (!(state.rooms || []).some(r => roomFloorKey(r) === pick)) return true;
  return key === pick;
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
  const pick = floorPick();
  const options = [["all", "All floors"], ["ground", "Ground floor"], ...floors.map(f => [f.id, f.name])];
  const shown = options.some(([value]) => value === pick) ? pick : "all";
  const html = options.map(([value, label]) =>
    `<option value="${esc(value)}"${value === shown ? " selected" : ""}>${esc(label)}</option>`).join("");
  const select = box.querySelector("select");
  if (select.innerHTML !== html) select.innerHTML = html;
  select.value = shown;
  const colour = shown !== "all" && shown !== "ground" ? floorColour(shown) : "";
  box.classList.toggle("floorc", !!colour);
  if (colour) box.style.setProperty("--floor", colour); else box.style.removeProperty("--floor");
}

// ---- a floor heading's buttons ------------------------------------------
/// The buttons at a floor heading's end: its + (sidebar.js), and for an
/// owner or the Master the window that manages it.
function floorHeadButtons(floor) {
  const buttons = [];
  const g = floor.key === GROUND_FLOOR ? null : floorGroup(floor.key);
  if (g?.can_manage) {
    const manage = document.createElement("button");
    manage.type = "button";
    manage.className = "floornew floormanage";
    manage.setAttribute("aria-label", `Manage ${floor.name}`);
    manage.dataset.tip = "Manage floor";
    manage.dataset.tipDetail = `People, owners, locas and settings of ${floor.name}.`;
    manage.innerHTML = FLOOR_MANAGE_ICON;
    manage.addEventListener("click", event => {
      event.preventDefault();
      event.stopPropagation();
      openFloorWindow(g.id);
    });
    buttons.push(manage);
  }
  if (floorAcceptsNewLoca(floor.key)) buttons.push(floorNewLocaButton(floor));
  return buttons;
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
$("homePanel").addEventListener("click", (event) => {
  const card = event.target.closest("[data-floor-card]");
  if (card) openFloorWindow(card.dataset.floorCard, "people");
});
