"use strict";
// The floor window: one dialog for a floor's people, locas, settings and record, opened from Home's board or a sidebar heading.
// A floor's owners and the Master manage it here (PRINCIPLES "Groups"):
// add and remove people, make a Smaster on the floor an owner or end an
// ownership (one's own too), rename, archive and delete, and read who did
// what. Everyone else who sees the floor reads its people and locas. The
// server decides every act (the /groups routes); this window only leaves
// out what it would refuse. The acts are groups.js's own (groupsPaneClick,
// the add picker), so Building › Floors and this window do the same thing.

let floorWindowAt = null;   // { id, tab, gen } while open; id "" is the Ground floor
let floorWindowLog = null;  // { id, gen, entries, error } once read
const floorWindowDrawn = new WeakMap();
const FLOOR_WINDOW_CLOSE = '<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>';
const FLOOR_WINDOW_TABS = [["people", "People"], ["locas", "Locas"], ["settings", "Settings"], ["log", "Log"]];

/// The dialog, made once and kept: an overlay like the app's other dialogs.
function floorWindowEl() {
  let el = $("floorWindow");
  if (el) return el;
  el = document.createElement("div");
  el.className = "extoverlay hidden";
  el.id = "floorWindow";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-labelledby", "floorWindowTitle");
  el.innerHTML = `<button class="extbackdrop" type="button" aria-label="Close" tabindex="-1" data-floor-close></button>` +
    `<div class="extcard floorwin"><div class="fwhead"><div class="fwtitle"><h2 id="floorWindowTitle"></h2><p class="fwsub" id="floorWindowSub"></p></div>` +
    `<button type="button" class="fwclose" id="floorWindowClose" data-floor-close aria-label="Close">${FLOOR_WINDOW_CLOSE}</button></div>` +
    `<div class="fwtabs" id="floorWindowTabs" role="tablist" aria-label="Floor sections"></div>` +
    `<div class="fwbody" id="floorWindowBody" role="tabpanel"></div>` +
    `<p class="fwnotice" id="floorWindowNotice" role="status"></p></div>`;
  // Before the person card, so a name clicked in the window opens its card
  // over the window, not behind it (both are overlays of one layer).
  $("personCard").before(el);
  bindGroupAddPicker(el);
  el.addEventListener("click", floorWindowClick);
  el.addEventListener("submit", floorWindowSubmit);
  el.addEventListener("keydown", (event) => {
    // An Escape something inside already took (the add-person list) is not the window's.
    if (event.key === "Escape" && event.defaultPrevented) return;
    if (event.key === "Escape") { event.preventDefault(); closeFloorWindow(); }
    else if (event.key === "Tab") trapExtDialogFocus("floorWindow", event);
    else if (event.target.closest?.("[role=tab]") && (event.key === "ArrowRight" || event.key === "ArrowLeft")) {
      const tabs = [...el.querySelectorAll("[role=tab]")];
      const at = tabs.indexOf(event.target) + (event.key === "ArrowRight" ? 1 : -1);
      tabs[(at + tabs.length) % tabs.length]?.click();
    }
  });
  return el;
}

function floorWindowGroup() {
  return floorWindowAt && floorWindowAt.id ? groupById(floorWindowAt.id) : null;
}

/// Open a floor's window (`id` "" for the Ground floor) on a section.
async function openFloorWindow(id, tab = "people") {
  const gen = state.buildingGen;
  // Read afresh: a floor this person was put on, or taken off, since sign-in.
  if (id) await fetchGroups(false);
  // The people one may add: read afresh, as the Floors tab reads them.
  if (id && isAdmin()) await fetchProfilesList();
  if (buildingStale(gen)) return;
  floorWindowAt = { id: id || "", tab: id ? tab : "locas", gen };
  floorWindowLog = null;
  floorWindowEl();
  $("floorWindowNotice").textContent = "";
  renderFloorWindow();
  if (!floorWindowAt) return;   // the floor is gone, or no longer theirs
  openExtDialog("floorWindow", `floorWindowTab-${floorWindowAt.tab}`);
}

function closeFloorWindow() {
  if (!floorWindowAt) return;
  const id = floorWindowAt.id;
  floorWindowAt = null;
  floorWindowLog = null;
  closeExtDialog("floorWindow");
  // The card it was opened from may have been drawn again meanwhile: its
  // successor takes the focus back.
  if (document.activeElement !== document.body && !$("floorWindow").contains(document.activeElement)) return;
  const card = [...document.querySelectorAll("[data-floor-card]")]
    .find(el => el.dataset.floorCard === id && el.getClientRects().length);
  const heading = [...document.querySelectorAll("#roomList details.floor")].find(d => d.dataset.floor === id);
  (card || heading?.querySelector(".floormanage"))?.focus();
}

function floorWindowNotice(text, gen = state.buildingGen) {
  if (!floorWindowAt || buildingStale(gen)) return;
  $("floorWindowNotice").textContent = text || "";
}

/// What names a control across a redraw: its id and data attributes.
function floorWindowFocusKey(el) {
  return [...el.attributes].filter(a => a.name === "id" || a.name.startsWith("data-"))
    .map(a => `${a.name}=${a.value}`).join("&");
}

/// Draw `html` into `el` only when it changed. Focus inside it stays on the
/// same control, or on the open section's tab, never outside the dialog.
function setFloorWindowHtml(el, html) {
  if (floorWindowDrawn.get(el) === html) return;
  floorWindowDrawn.set(el, html);
  const focused = el.contains(document.activeElement) ? document.activeElement : null;
  const key = focused && floorWindowFocusKey(focused);
  el.innerHTML = html;
  if (!focused) return;
  const same = key && [...el.querySelectorAll("*")].find(node => floorWindowFocusKey(node) === key);
  (same || $(`floorWindowTab-${floorWindowAt?.tab}`) || $("floorWindowClose"))?.focus({ preventScroll: true });
}

function floorWindowTabs(g) {
  if (!g) return [FLOOR_WINDOW_TABS[1]];
  return FLOOR_WINDOW_TABS.filter(([key]) => g.can_manage || key === "people" || key === "locas");
}

function renderFloorWindow() {
  const at = floorWindowAt;
  if (!at) return;
  if (buildingStale(at.gen)) { closeFloorWindow(); return; }
  const g = floorWindowGroup();
  // A floor that is gone (deleted, or no longer this viewer's) closes.
  if (at.id && !g) { closeFloorWindow(); return; }
  const tabs = floorWindowTabs(g);
  if (!tabs.some(([key]) => key === at.tab)) at.tab = tabs[0][0];
  const colour = floorColour(g?.id);
  const card = $("floorWindow").querySelector(".floorwin");
  card.classList.toggle("floorc", !!colour);
  if (colour) card.style.setProperty("--floor", colour); else card.style.removeProperty("--floor");
  setFloorWindowHtml($("floorWindowTitle"), `${GROUP_ICON}<span class="fwname">${esc(g ? g.name : "Ground floor")}</span>` +
    (g?.archived ? `<span class="pflag warn">Archived</span>` : ""));
  setFloorWindowHtml($("floorWindowSub"), g
    ? `${groupOwnerLine(g)} · ${homePlural((g.members || []).length, "person", "people")} · ${homePlural((g.locas || []).length, "loca", "locas")}`
    : "Everyone in the Building is on the Ground floor.");
  setFloorWindowHtml($("floorWindowTabs"), tabs.map(([key, label]) =>
    `<button type="button" role="tab" class="fwtab" id="floorWindowTab-${key}" data-floor-tab="${key}" aria-selected="${key === at.tab}"` +
    ` aria-controls="floorWindowBody" tabindex="${key === at.tab ? 0 : -1}">${label}</button>`).join(""));
  $("floorWindowBody").setAttribute("aria-labelledby", `floorWindowTab-${at.tab}`);
  const body = at.tab === "people" ? floorPeopleHtml(g)
    : at.tab === "locas" ? floorLocasHtml(g)
    : at.tab === "settings" ? floorSettingsHtml(g)
    : floorLogHtml(g);
  setFloorWindowHtml($("floorWindowBody"), body);
  if (at.tab === "log" && (!floorWindowLog || floorWindowLog.id !== g.id)) loadFloorLog(g.id);
}

// ---- People ---------------------------------------------------------------
function floorPersonActions(g, m) {
  if (!g.can_manage) return "";
  const owner = groupOwns(g, m.principal_id);
  const who = `data-group-id="${esc(g.id)}" data-principal="${esc(m.principal_id)}" data-member-name="${esc(m.name)}"`;
  const acts = [];
  if (m.role === "smaster" && m.kind !== "agent") {
    acts.push(owner
      ? `<button type="button" class="btn" data-group-owner="remove" ${who}>${m.principal_id === state.principalId ? "Step down" : "Remove as owner"}</button>`
      : `<button type="button" class="btn" data-group-owner="add" ${who}>Make owner</button>`);
  }
  if (!owner) {
    acts.push(`<button type="button" class="btn danger grpremove" data-group-remove="${esc(g.id)}" data-principal="${esc(m.principal_id)}" data-member-name="${esc(m.name)}"` +
      ` aria-label="Remove ${esc(m.name)} from ${esc(g.name)}" title="Remove from ${esc(g.name)}">${GROUP_REMOVE_ICON}<span>Remove</span></button>`);
  }
  return acts.join("");
}

function floorPeopleHtml(g) {
  const people = [...(g.members || [])].sort((a, b) =>
    Number(groupOwns(g, b.principal_id)) - Number(groupOwns(g, a.principal_id)) || a.name.localeCompare(b.name));
  const rows = people.map(m => {
    const kind = m.kind === "agent" ? "agent" : "human";
    const owner = groupOwns(g, m.principal_id);
    return `<div class="grpmember fwperson"><span class="pname">${kindMark(kind)}` +
      personRefHtml(m.principal_id, m.name, esc(m.name), "pnametext") + rankBadge(m.role) +
      (owner ? `<span class="fwowner">owner</span>` : `<span class="pkind">${kind}</span>`) + `</span>` +
      `<span class="pacts">${floorPersonActions(g, m)}</span></div>`;
  }).join("") || `<div class="bbempty">Nobody is on this floor yet.</div>`;
  const note = g.can_manage
    ? `<p class="fwnote">Owners manage this floor with the Master: its people, name and record. Any Smaster on it can be made an owner.</p>`
    : "";
  return `<div class="fwlist">${rows}</div>${g.can_manage ? groupAddHtml(g) : ""}${note}`;
}

// ---- Locas ----------------------------------------------------------------
function floorLocaRooms(g) {
  if (g) return (g.locas || []).map(room => ({ room, rm: (state.rooms || []).find(r => r.room === room) }));
  return (state.rooms || []).filter(rm => roomFloorKey(rm) === GROUND_FLOOR).map(rm => ({ room: rm.room, rm }));
}

function floorLocasHtml(g) {
  const rows = floorLocaRooms(g).map(({ room, rm }) => {
    const unread = Number(state.unread?.[room] || 0);
    const closed = rm?.archived || !rm ? `<span class="homeclosed">${rm ? "closed" : "not open to you"}</span>` : "";
    const badge = unread ? `<span class="unreadbadge">${unread > 99 ? "99+" : unread}</span>` : "";
    return `<div class="grpmember fwloca"><span class="pname">${rm ? locaMarkHtml(rm) || "#" : "#"}` +
      `<span class="pnametext">${esc(locaName(room))}</span>${closed}${badge}</span>` +
      `<span class="pacts">${rm ? `<button type="button" class="btn" data-floor-open-loca="${esc(room)}">Open</button>` : ""}</span></div>`;
  }).join("") || `<div class="bbempty">No locas on this floor yet.</div>`;
  const mayOpen = g ? g.can_create_loca : floorAcceptsNewLoca(GROUND_FLOOR);
  const open = mayOpen && !g?.archived
    ? `<div class="fwactions"><button type="button" class="btn primary" data-floor-new-loca>New loca on this floor</button></div>` : "";
  return `<div class="fwlist">${rows}</div>${open}`;
}

// ---- Settings -------------------------------------------------------------
function floorSettingsHtml(g) {
  return `<form class="fwrename" data-floor-rename="${esc(g.id)}" autocomplete="off">` +
      `<label class="fwfield"><span>Name</span><input name="name" maxlength="64" value="${esc(g.name)}" aria-label="Floor name" /></label>` +
      `<button type="submit" class="btn">Rename</button></form>` +
    `<div class="fwsetting"><div><b>${g.archived ? "Archived" : "Archive"}</b><p class="fwnote">${g.archived
      ? "Its locas are closed. Unarchiving reopens the floor, not its locas."
      : "Closes every loca on the floor (read-only). People stay on it."}</p></div>` +
      `<button type="button" class="btn" data-group-archive="${esc(g.id)}" data-archived="${g.archived ? "0" : "1"}">${g.archived ? "Unarchive" : "Archive"}</button></div>` +
    `<div class="fwsetting"><div><b>Delete</b><p class="fwnote">Only once none of its locas is open. Its people are removed; closed locas stay with the Master.</p></div>` +
      `<button type="button" class="btn danger" data-group-delete="${esc(g.id)}">Delete</button></div>`;
}

// ---- Log ------------------------------------------------------------------
const FLOOR_LOG_WORDS = {
  created: s => `created the floor${s ? ` ${s}` : ""}`,
  renamed: s => `renamed it ${s || ""}`,
  archived: () => "archived it",
  unarchived: () => "unarchived it",
  deleted: () => "deleted it",
  member_added: (s, by) => s && s === by ? "joined" : `added ${s || "someone"}`,
  member_removed: s => `removed ${s || "someone"}`,
  owner_added: (s, by) => s && s === by ? "became an owner" : `made ${s || "someone"} an owner`,
  owner_removed: (s, by) => s && s === by ? "stepped down as owner" : `ended the ownership of ${s || "someone"}`,
  owner_passed: s => `ownership of ${s || "a former Smaster"} ended with the rank`,
  loca_joined: s => `brought the loca ${s ? locaName(s) : ""} here`,
  loca_left: s => `moved the loca ${s ? locaName(s) : ""} away`,
};

async function loadFloorLog(id) {
  const at = floorWindowAt;
  floorWindowLog = { id, gen: at.gen, entries: null, error: "" };
  const mine = floorWindowLog;
  try {
    const r = await requestJson("GET", `/groups/${encodeURIComponent(id)}/log`);
    if (floorWindowLog !== mine) return;
    if (r.ok) mine.entries = await r.json(); else mine.error = (await r.text()) || `HTTP ${r.status}`;
  } catch (e) {
    mine.error = "could not reach the server";
  }
  if (floorWindowLog === mine && floorWindowAt === at) renderFloorWindow();
}

function floorLogHtml(g) {
  const log = floorWindowLog;
  if (!log || log.id !== g.id || (!log.entries && !log.error)) return `<p class="fwnote">Reading the record…</p>`;
  if (log.error) return `<p class="gmerror">${esc(log.error)}</p>`;
  if (!log.entries.length) return `<p class="fwnote">Nothing recorded yet.</p>`;
  // Newest first, under a line for each day.
  let day = "";
  return `<ol class="fwlog">${[...log.entries].reverse().map(e => {
    const words = (FLOOR_LOG_WORDS[e.action] || (() => e.action))(e.subject, e.by);
    const label = dayLabel(e.at);
    const head = label === day ? "" : `<li class="fwday">${esc(label)}</li>`;
    day = label;
    const time = new Date(e.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    return head + `<li><time datetime="${new Date(e.at).toISOString()}" title="${esc(fmtFull(e.at))}">${esc(time)}</time>` +
      `<span><b>${esc(e.by)}</b> ${esc(words)}</span></li>`;
  }).join("")}</ol>`;
}

// ---- acts -------------------------------------------------------------------
async function floorWindowClick(event) {
  if (event.target.closest("[data-floor-close]")) { closeFloorWindow(); return; }
  const tab = event.target.closest("[data-floor-tab]");
  if (tab && floorWindowAt) {
    floorWindowAt.tab = tab.dataset.floorTab;
    renderFloorWindow();
    $(`floorWindowTab-${floorWindowAt.tab}`)?.focus();
    return;
  }
  const open = event.target.closest("[data-floor-open-loca]");
  if (open) { closeFloorWindow(); setMobileSidebar(false); joinRoom(open.dataset.floorOpenLoca); return; }
  if (event.target.closest("[data-floor-new-loca]")) {
    const id = floorWindowAt?.id || "";
    closeFloorWindow();
    openCreateLoca("", id);
    return;
  }
  const owner = event.target.closest("[data-group-owner]");
  if (owner) { await groupOwnerClick(owner, floorWindowNotice); return; }
  await groupsPaneClick(event, floorWindowNotice);
}

/// Make a Smaster on the floor an owner, or end an ownership.
async function groupOwnerClick(button, notice) {
  const gen = state.buildingGen;
  const make = button.dataset.groupOwner === "add";
  const name = button.dataset.memberName;
  const g = groupById(button.dataset.groupId);
  const self = button.dataset.principal === state.principalId;
  if (!make && self && !confirm(`Stop owning ${g?.name}? ${(g?.owners || []).length > 1
    ? "The other owners keep managing it." : "It becomes the Master's."}`)) return;
  const path = `/groups/${encodeURIComponent(button.dataset.groupId)}/owners/${encodeURIComponent(button.dataset.principal)}`;
  const error = await groupWrite(make ? "PUT" : "DELETE", path);
  notice(error || (make ? `${name} is an owner now.` : self ? "You no longer own this floor." : `${name} is no longer an owner.`), gen);
}

async function floorWindowSubmit(event) {
  const form = event.target.closest("[data-floor-rename]");
  if (!form) return;
  event.preventDefault();
  const gen = state.buildingGen;
  const name = form.elements.name.value.trim();
  const g = groupById(form.dataset.floorRename);
  if (!name || name === g?.name) return;
  const error = await groupWrite("PATCH", `/groups/${encodeURIComponent(form.dataset.floorRename)}`, { name });
  floorWindowNotice(error || "Renamed.", gen);
}

// A fresh floor list (after any write here or elsewhere) and new room
// summaries redraw what is open.
document.addEventListener("loca-groups", () => { if (floorWindowAt) renderFloorWindow(); });
// Escape closes it even when the focus was lost to the page behind.
document.addEventListener("keydown", (event) => {
  // Not the Escape that closed a card or a picture over the window.
  if (event.key === "Escape" && !event.defaultPrevented && floorWindowAt && !$("floorWindow").contains(event.target)) closeFloorWindow();
});
// Signed out, or someone else signed in: nothing of the last person's floor stays.
document.addEventListener("loca-building-cleared", () => {
  closeFloorWindow();
  $("floorWindow")?.remove();
});
document.addEventListener("loca-rooms", () => { if (floorWindowAt?.tab === "locas") renderFloorWindow(); });
