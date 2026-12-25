"use strict";
// Groups (PRINCIPLES "Groups") in the Building view: found a group, rename,
// archive or delete it, and add or remove its people. The server shows each
// viewer only the groups it may see and refuses every act it may not do, so
// this file only stops offering what would be refused.

state.groups = [];
state.groupsLoaded = false;
state.groupFilter = "all";
state.profilesList = null;

// A floor is drawn as layers: storeys of the Building, not a crowd of people.
const GROUP_ICON = '<svg class="grpicon" viewBox="0 0 24 24" width="13" height="13" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3 3 7.8l9 4.8 9-4.8z"/><path d="m3 12.4 9 4.8 9-4.8"/><path d="m3 17 9 4.8 9-4.8"/></svg>';
// A named floor's colour: one of six palette tokens (floors.css), chosen by
// its id so it is the same on every screen and after every reload. It shows
// on the sidebar heading, the floor's card and people's floor chips. The
// Ground floor (no id) has none and stays neutral.
const FLOOR_COLOURS = 6;
function floorColour(id) {
  if (!id) return "";
  let h = 0;
  for (const ch of String(id)) h = (h * 31 + ch.codePointAt(0)) >>> 0;
  return `var(--floor-${(h % FLOOR_COLOURS) + 1})`;
}
/// The class and style that give an element its floor's colour.
function floorColourAttrs(id) {
  const colour = floorColour(id);
  return colour ? { cls: " floorc", style: ` style="--floor: ${colour}"` } : { cls: "", style: "" };
}
const GROUP_REMOVE_ICON = '<svg viewBox="0 0 24 24" width="11" height="11" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>';

/// `people`: also read the people list for the add pickers (a rank's, once);
/// the sign-in read for the floor board and sidebar (floorboard.js) leaves
/// it for whoever opens a picker, so it is not read stale before then.
async function fetchGroups(render = true, people = true) {
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/groups`, { headers: adminHeaders({}) });
    if (buildingStale(gen)) return;
    if (r.ok) {
      const groups = await r.json();
      if (buildingStale(gen)) return;
      state.groups = groups; state.groupsLoaded = true;
      // The Home board, the floor window and the sidebar redraw (floorboard.js).
      document.dispatchEvent(new CustomEvent("loca-groups"));
    }
  } catch (e) { /* keep the last list; the health line owns transport errors */ }
  if (buildingStale(gen)) return;
  if (people && isAdmin() && !state.profilesList) await fetchProfilesList();
  if (buildingStale(gen)) return;
  syncBuildingTabs();
  if (!render) return;
  renderGroupsPane();
  if (state.tab === "people") renderPeople();
}

/// Every active person, for the add pickers. Building ranks only.
async function fetchProfilesList() {
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/profiles`, { headers: adminHeaders({}) });
    if (buildingStale(gen)) return;
    const list = r.ok ? await r.json() : [];
    if (buildingStale(gen)) return;
    state.profilesList = list;
    refreshPersonRefs();
  } catch (e) { if (!buildingStale(gen)) state.profilesList = []; }
}

/// The groups (visible to me) a person belongs to, by display name.
function groupsOfPerson(name) {
  return (state.groups || []).filter(g => (g.members || []).some(m => m.name === name));
}

function groupChipsHtml(name) {
  const mine = groupsOfPerson(name);
  if (!mine.length) return `<span class="pnowhere">ground floor</span>`;
  return mine.map(g => {
    const { cls, style } = floorColourAttrs(g.id);
    return `<span class="grpchip${cls}"${style} title="member of ${esc(g.name)}">${esc(g.name)}</span>`;
  }).join("");
}

/// Does a person pass the People tab's group filter?
function personInGroupFilter(name) {
  const f = state.groupFilter;
  if (!f || f === "all") return true;
  const mine = groupsOfPerson(name);
  if (f === "none") return !mine.length;
  return mine.some(g => g.id === f);
}

function groupFilterHtml() {
  const groups = state.groups || [];
  if (!groups.length) return "";
  const chips = [["all", "All floors"], ...groups.map(g => [g.id, g.name]), ["none", "Ground floor only"]];
  if (!chips.some(([v]) => v === state.groupFilter)) state.groupFilter = "all";
  return `<div class="keyfilters grpfilter" role="group" aria-label="Filter people by floor">` +
    chips.map(([v, l]) => `<button type="button" class="chip${state.groupFilter === v ? " on" : ""}" data-group-filter="${esc(v)}">${esc(l)}</button>`).join("") +
    `</div>`;
}

/// People the viewer may add to `g`: active, not already in it, never the
/// Master (it sees every group) and never the viewer (nobody adds themselves).
function groupCandidates(g) {
  const inGroup = new Set((g.members || []).map(m => m.principal_id));
  return (state.profilesList || []).filter(p =>
    p.role !== "master" && p.id !== state.principalId && !inGroup.has(p.id));
}

// Adding a person: a search field over the people the viewer may add, and a
// click on one adds them. A Building of dozens is too long for a <select>.
function groupAddHtml(g) {
  if (!groupCandidates(g).length) return `<div class="grpadd"><span class="pnowhere">Everyone is already on this floor.</span></div>`;
  return `<div class="grpadd">` +
    `<input type="search" class="grpaddsearch" data-group-add-search="${esc(g.id)}" placeholder="Add a person…" autocomplete="off"` +
      ` aria-label="Add a person to ${esc(g.name)}" aria-expanded="false" />` +
    `<div class="grpaddlist" role="listbox" aria-label="People to add to ${esc(g.name)}" hidden></div></div>`;
}

function showGroupAddList(input) {
  const g = groupById(input.dataset.groupAddSearch);
  const list = input.nextElementSibling;
  if (!g || !list) return;
  const fold = text => String(text).normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const q = fold(input.value.trim());
  const rows = groupCandidates(g).filter(p => !q || fold(p.display_name).includes(q));
  list.innerHTML = rows.length
    ? rows.map(p => {
      const kind = p.kind === "agent" ? "agent" : "human";
      return `<button type="button" class="grpaddopt" role="option" data-group-add="${esc(g.id)}" data-principal="${esc(p.id)}"` +
        ` data-member-name="${esc(p.display_name)}">${kindMark(kind)}<span class="grpaddname">${esc(p.display_name)}</span>` +
        `${p.role === "smaster" ? rankBadge("smaster") : `<span class="pkind">${kind}</span>`}</button>`;
    }).join("")
    : `<div class="grpaddnone">Nobody by that name.</div>`;
  list.hidden = false;
  input.setAttribute("aria-expanded", "true");
}

function hideGroupAddList(input) {
  if (input?.nextElementSibling) input.nextElementSibling.hidden = true;
  input?.setAttribute("aria-expanded", "false");
}

/// Is this principal one of the floor's owners?
function groupOwns(g, id) {
  return !!id && (g.owners || []).some(o => o.id === id);
}

function groupOwnerLine(g) {
  const owners = g.owners || [];
  return owners.length
    ? `${owners.length === 1 ? "owner" : "owners"} ${owners.map(o => personRefHtml(o.id, o.name)).join(", ")}`
    : "owned by the Master";
}

function groupCardHtml(g) {
  const manage = !!g.can_manage;
  const archivedTag = g.archived ? `<span class="pflag warn">Archived</span>` : "";
  const acts = manage
    ? `<button type="button" class="btn" data-group-rename="${esc(g.id)}">Rename</button>` +
      `<button type="button" class="btn" data-group-archive="${esc(g.id)}" data-archived="${g.archived ? "0" : "1"}">${g.archived ? "Unarchive" : "Archive"}</button>` +
      `<button type="button" class="btn danger" data-group-delete="${esc(g.id)}">Delete</button>`
    : "";
  const locas = (g.locas || []).length
    ? g.locas.map(l => `<span class="locachip" title="${esc(locaIdNote(l))}">#${esc(locaName(l))}</span>`).join("")
    : `<span class="pnowhere">no locas yet</span>`;
  const members = (g.members || []).map(m => {
    const kind = m.kind === "agent" ? "agent" : "human";
    const owner = groupOwns(g, m.principal_id);
    const remove = manage && !owner
      ? `<button type="button" class="btn danger grpremove" data-group-remove="${esc(g.id)}" data-principal="${esc(m.principal_id)}" data-member-name="${esc(m.name)}" aria-label="Remove ${esc(m.name)} from ${esc(g.name)}" title="Remove from ${esc(g.name)}">${GROUP_REMOVE_ICON}<span>Remove</span></button>`
      : "";
    return `<div class="grpmember"><span class="pname">${kindMark(kind)}` +
      personRefHtml(m.principal_id, m.name, esc(m.name), "pnametext") +
      `${rankBadge(m.role)}${owner ? `<span class="pkind">owner</span>` : `<span class="pkind">${kind}</span>`}</span>` +
      `<span class="pacts">${remove}</span></div>`;
  }).join("") || `<div class="bbempty">No members yet.</div>`;
  const add = manage ? groupAddHtml(g) : "";
  const colour = floorColourAttrs(g.id);
  return `<article class="grpcard${colour.cls}${g.archived ? " archived" : ""}" data-group="${esc(g.id)}"${colour.style}>` +
    `<div class="grphead"><span class="grpname">${GROUP_ICON}<b title="${esc(g.name)}">${esc(g.name)}</b>${archivedTag}</span>` +
      `<span class="pacts grpacts">${acts}</span>` +
      `<small class="grpowner">${groupOwnerLine(g)} · ${(g.members || []).length} ${(g.members || []).length === 1 ? "person" : "people"}</small></div>` +
    `<div class="grplocas"><span class="grplabel">Locas</span>${locas}</div>` +
    `<div class="grpmembers"><span class="grplabel">People</span>${members}</div>` +
    add + `</article>`;
}

function renderGroupsPane() {
  const box = $("groupsPane");
  if (!box) return;
  const keepNotice = $("groupNotice")?.textContent || "";
  const groups = state.groups || [];
  const form = isAdmin()
    ? `<form class="keyform grpform" id="groupForm" autocomplete="off">` +
        `<input id="groupName" maxlength="64" placeholder="new floor name, e.g. backend" aria-label="New floor name" />` +
        `<button type="submit" class="btn primary">Create floor</button></form>`
    : "";
  const list = groups.length
    ? groups.map(groupCardHtml).join("")
    : `<div class="bbempty">${state.groupsLoaded ? "No floors yet. Everyone is on the Ground floor." : "Loading floors…"}</div>`;
  // Not a text field: it is drawn empty, and the rest of a name typed into it
  // could match someone else.
  const held = document.activeElement?.tagName === "INPUT" ? null : heldFocus(box);
  box.innerHTML =
    `<div class="bbhead"><h2 class="bbtitle">Floors</h2>` +
    `<small>A floor is a team: its people see its locas and nobody else does. Everyone is on the Ground floor; its owners (or the Master) add and remove people.</small></div>` +
    form + `<div class="grpnotice" id="groupNotice" role="status">${esc(keepNotice)}</div>` +
    `<div class="grplist">${list}</div>`;
  giveFocusBack(box, held);
}

/// `gen`: the generation the action began in; a notice from before a
/// sign-out is not shown to whoever signed in after it.
function groupNotice(text, gen = state.buildingGen) {
  const n = $("groupNotice");
  if (n && !buildingStale(gen)) n.textContent = text || "";
}

/// One write, then a fresh list everywhere it shows. Returns the error text
/// on failure ("" on success), and for a floor add the coworker rules hold
/// (202) the line saying whom it waits for: nothing changed yet.
async function groupWrite(method, path, body) {
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}${path}`, {
      method,
      headers: adminHeaders(body ? { "content-type": "application/json" } : {}),
      body: body ? JSON.stringify(body) : undefined,
    });
    if (!r.ok) return (await r.text()) || `HTTP ${r.status}`;
    if (r.status === 202) return coworkerWaitText(r);
  } catch (e) {
    return "could not reach the server — nothing was changed";
  }
  if (buildingStale(gen)) return "";
  await fetchGroups();
  if (typeof refreshRooms === "function") refreshRooms();
  return "";
}

async function createGroup(event) {
  event.preventDefault();
  const name = $("groupName").value.trim();
  if (!name) { $("groupName").focus(); return; }
  const gen = state.buildingGen;
  const error = await groupWrite("POST", "/groups", { name });
  if (buildingStale(gen)) return;
  groupNotice(error || `Floor ${name} created.`);
  if (!error) $("groupName").value = "";
}

async function addToGroup(groupId, principalId) {
  if (!principalId) return "pick a person first";
  return groupWrite("PUT", `/groups/${encodeURIComponent(groupId)}/members/${encodeURIComponent(principalId)}`);
}

async function removeFromGroup(groupId, principalId) {
  return groupWrite("DELETE", `/groups/${encodeURIComponent(groupId)}/members/${encodeURIComponent(principalId)}`);
}

function groupById(id) {
  return (state.groups || []).find(g => g.id === id);
}

/// The acts on a floor, wherever they are drawn (Building › Floors here, the
/// floor window in floorwindow.js): `notice(text, gen)` says how one went.
async function groupsPaneClick(event, notice = groupNotice) {
  const gen = state.buildingGen;
  const rename = event.target.closest("[data-group-rename]");
  if (rename) {
    const g = groupById(rename.dataset.groupRename);
    const name = prompt("New name for this floor?", g?.name || "");
    if (!name || name.trim() === g?.name) return;
    const error = await groupWrite("PATCH", `/groups/${encodeURIComponent(rename.dataset.groupRename)}`, { name: name.trim() });
    notice(error || "Renamed.", gen);
    return;
  }
  const archive = event.target.closest("[data-group-archive]");
  if (archive) {
    const archived = archive.dataset.archived === "1";
    const g = groupById(archive.dataset.groupArchive);
    if (archived && !confirm(`Archive ${g?.name}? Its locas close (read-only).`)) return;
    const error = await groupWrite("PATCH", `/groups/${encodeURIComponent(archive.dataset.groupArchive)}`, { archived });
    notice(error || (archived ? "Archived; its locas are closed." : "Unarchived; its locas stay closed until reopened."), gen);
    return;
  }
  const del = event.target.closest("[data-group-delete]");
  if (del) {
    const g = groupById(del.dataset.groupDelete);
    if (!confirm(`Delete ${g?.name}? Its people are removed; closed locas stay with the Master.`)) return;
    const error = await groupWrite("DELETE", `/groups/${encodeURIComponent(del.dataset.groupDelete)}`);
    notice(error || "Deleted.", gen);
    return;
  }
  const remove = event.target.closest("[data-group-remove]");
  if (remove) {
    const g = groupById(remove.dataset.groupRemove);
    if (!confirm(`Remove ${remove.dataset.memberName} from ${g?.name}? Their access to its locas ends now.`)) return;
    const error = await removeFromGroup(remove.dataset.groupRemove, remove.dataset.principal);
    notice(error || `${remove.dataset.memberName} removed.`, gen);
    return;
  }
  const add = event.target.closest("[data-group-add]");
  if (add) {
    const groupId = add.dataset.groupAdd;
    const root = add.closest(".grpaddroot");
    const error = await addToGroup(groupId, add.dataset.principal);
    notice(error || `${add.dataset.memberName} added.`, gen);
    // Ready for the next one, unless the person has moved on meanwhile.
    const away = document.activeElement && document.activeElement !== document.body && document.activeElement.isConnected;
    if (!away) [...(root || document).querySelectorAll("[data-group-add-search]")].find(i => i.dataset.groupAddSearch === groupId)?.focus();
  }
}

/// The add-a-person search inside `root` (Building › Floors, the floor
/// window): it opens on focus, narrows as one types, and is driven from the
/// keyboard. The add itself is the root's click (`groupsPaneClick`).
function bindGroupAddPicker(root) {
  root.classList.add("grpaddroot");
  const groupAddInput = event => event.target.closest?.("[data-group-add-search]");
  root.addEventListener("focusin", (event) => { const input = groupAddInput(event); if (input) showGroupAddList(input); });
  root.addEventListener("input", (event) => { const input = groupAddInput(event); if (input) showGroupAddList(input); });
  // A press on a person keeps focus in the search (Safari does not focus a
  // pressed button, so the list would close before the click lands).
  root.addEventListener("mousedown", (event) => { if (event.target.closest?.(".grpaddopt")) event.preventDefault(); });
  // The list closes when focus leaves the search and its people.
  root.addEventListener("focusout", (event) => {
    const box = event.target.closest?.(".grpadd");
    if (box && !box.contains(event.relatedTarget)) hideGroupAddList(box.querySelector("[data-group-add-search]"));
  });
  // Keyboard: Down into the list, Up and Down through it, Enter on the search
  // adds the first one, Escape closes it (and stays inside a dialog).
  root.addEventListener("keydown", (event) => {
    const box = event.target.closest?.(".grpadd");
    if (!box || event.isComposing || event.keyCode === 229) return;
    const input = box.querySelector("[data-group-add-search]");
    const stops = [input, ...box.querySelectorAll("[data-group-add]")];
    const at = stops.indexOf(document.activeElement);
    // Focus first: focusing the search opens the list, which must stay closed.
    if (event.key === "Escape") {
      const open = !input.nextElementSibling.hidden;
      if (!open && root !== $("groupsPane")) return;   // the dialog's own Escape closes it
      event.preventDefault();
      if (open) event.stopPropagation();
      input.focus(); hideGroupAddList(input); return;
    }
    // Enter adds only a match the person typed for and can see.
    if (event.key === "Enter" && event.target === input) {
      event.preventDefault();
      if (input.value.trim() && !input.nextElementSibling.hidden) stops[1]?.click();
      return;
    }
    if ((event.key !== "ArrowDown" && event.key !== "ArrowUp") || at < 0) return;
    event.preventDefault();
    stops[Math.min(stops.length - 1, Math.max(0, at + (event.key === "ArrowDown" ? 1 : -1)))].focus();
  });
}
bindGroupAddPicker($("groupsPane"));

$("groupsPane").addEventListener("click", (event) => groupsPaneClick(event));
$("groupsPane").addEventListener("submit", (event) => createGroup(event));
$("peopleList").addEventListener("click", (event) => {
  const filter = event.target.closest("[data-group-filter]");
  if (filter) { state.groupFilter = filter.dataset.groupFilter; renderPeople(); }
});


// ---- A loca's group, under This Loca -----------------------------------
// The Master moves a loca between the default group and a group (or between
// groups). Before anything changes, the server says who would lose access,
// who is carried over by invite, and which titles end; the Master confirms.
state.groupMove = null;   // { room, target, preview, error, busy }

function currentLocaGroup() {
  const rm = (state.rooms || []).find(r => r.room === state.room);
  return rm ? { id: rm.group_id || "", name: rm.group || "" } : { id: "", name: "" };
}

function locaGroupFact() {
  if (!state.room || isDm(state.room) || state.room === state.homeRoom) return "";
  const g = currentLocaGroup();
  const master = state.profile?.building_role === "master";
  const change = master && !state.groupMove
    ? `<button type="button" class="extlink" data-loca-group-change>Change</button>` : "";
  return `<div><dt>Floor</dt><dd>${esc(g.name || "Ground floor")}${change}</dd></div>`;
}

function locaGroupMoveHtml() {
  const m = state.groupMove;
  if (!m || m.room !== state.room) return "";
  const current = currentLocaGroup().id;
  const options = [`<option value="">Ground floor</option>`]
    .concat((state.groups || []).filter(g => !g.archived)
      .map(g => `<option value="${esc(g.id)}"${m.target === g.id ? " selected" : ""}>${esc(g.name)}</option>`));
  let body = "";
  if (m.error) body = `<div class="gmerror">${esc(m.error)}</div>`;
  else if (m.preview) {
    const p = m.preview;
    const list = (title, names, cls) => names.length
      ? `<div class="gmline ${cls}"><b>${title}</b> ${names.map(esc).join(", ")}</div>` : "";
    body = list(`${p.losing.length} will lose access:`, p.losing, "bad") +
      list("Kept by invite:", p.carried_by_davet, "") +
      (p.lead_ends ? `<div class="gmline bad"><b>Lead ends:</b> ${esc(p.lead_ends)}</div>` : "") +
      (p.operator_ends ? `<div class="gmline bad"><b>Operator appointment ends:</b> ${esc(p.operator_ends)}</div>` : "") +
      (p.blocked ? `<div class="gmline bad"><b>Not enough seats:</b> ${Number(p.seats_needed)} people need an invite to stay, ${Number(p.seats_free)} seats are free. Release seats or remove people from the floor first.</div>` : "") +
      (!p.blocked && !p.losing.length && !p.lead_ends && !p.operator_ends ? `<div class="gmline">Nobody loses access.</div>` : "");
  } else if (m.target !== current) body = `<div class="gmline">checking…</div>`;
  const same = m.target === current;
  return `<div class="groupmove" role="group" aria-label="Move this loca to another floor">` +
    `<label class="gmfield"><span>Move to</span><select data-loca-group-target>${options.join("")}</select></label>` +
    (same ? `<div class="gmline">Choose another floor.</div>` : body) +
    `<div class="gmacts"><button type="button" class="btn" data-loca-group-cancel>Cancel</button>` +
    `<button type="button" class="btn primary" data-loca-group-confirm${same || !m.preview || m.preview.blocked || m.busy ? " disabled" : ""}>Move</button></div></div>`;
}

async function loadGroupMovePreview() {
  const m = state.groupMove;
  if (!m) return;
  m.preview = null; m.error = "";
  renderLocaSidebar();
  if (m.target === currentLocaGroup().id) return;
  try {
    const q = m.target ? `?group=${encodeURIComponent(m.target)}` : "";
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(m.room)}/group/preview${q}`, { headers: adminHeaders({}) });
    if (state.groupMove !== m) return;
    if (r.ok) m.preview = await r.json(); else m.error = await r.text();
  } catch (e) {
    m.error = "could not reach the server";
  }
  // Sign-out drops state.groupMove: a stale answer lands on nothing.
  if (state.groupMove !== m) return;
  renderLocaSidebar();
}

async function locaGroupClick(event) {
  const gen = state.buildingGen;
  if (event.target.closest("[data-loca-group-change]")) {
    if (!state.groupsLoaded) await fetchGroups(false);
    if (buildingStale(gen)) return;
    state.groupMove = { room: state.room, target: currentLocaGroup().id, preview: null, error: "", busy: false };
    renderLocaSidebar();
    return;
  }
  if (event.target.closest("[data-loca-group-cancel]")) { state.groupMove = null; renderLocaSidebar(); return; }
  if (event.target.closest("[data-loca-group-confirm]")) {
    const m = state.groupMove;
    if (!m || !m.preview || m.preview.blocked) return;
    m.busy = true; renderLocaSidebar();
    const err = await groupWrite("PUT", `/rooms/${encodeURIComponent(m.room)}/group`, { group: m.target || null });
    if (buildingStale(gen)) return;
    if (err) { m.busy = false; m.error = err; renderLocaSidebar(); return; }
    state.groupMove = null;
    renderLocaSidebar();
  }
}

$("locaSummary").addEventListener("click", (event) => locaGroupClick(event));
$("locaSummary").addEventListener("change", (event) => {
  const sel = event.target.closest("[data-loca-group-target]");
  if (!sel || !state.groupMove) return;
  state.groupMove.target = sel.value;
  loadGroupMovePreview();
});
