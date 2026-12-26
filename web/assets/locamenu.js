// What a loca's ⋯ menu offers to the people who run it, under the personal
// Pin, Move and Hide (sidebar.js): Rename, Close or Reopen, Delete. Each shows
// only to whoever the server would let do it, and the server decides anyway.
// Rename sets the loca's title; its id, the address, never changes.

const LOCA_TITLE_NOTE = "This is the name people see. The address stays the same, so invites and agents keep working. Leave it empty to show the address.";

function isBuildingMaster() { return state.profile?.building_role === "master"; }

/// [act, label] pairs for one row of the loca list, for this viewer now.
/// Care and the Lobby are the Building's own: nothing is offered there. An
/// Operator without a rank is known only in the loca that is open.
function locaManageActs(rm) {
  if (!rm || rm.special || isRankHome(rm.room) || isLobbyRoom(rm.room) || isDm(rm.room)) return [];
  const acts = [];
  const operator = rm.room === state.room && !!state.locaExtensions?.can_manage;
  if (!rm.archived && (isAdmin() || operator)) acts.push(["rename", "Rename…"]);
  if (isAdmin()) acts.push(rm.archived ? ["reopen", "Reopen"] : ["close", "Close"]);
  if (isBuildingMaster()) acts.push(["delete", "Delete…"]);
  return acts;
}

/// Filled each time the menu opens: the viewer's rank may be read after the
/// list was drawn.
function fillLocaManage(menu, room) {
  const rm = state.rooms.find(candidate => candidate.room === room), acts = locaManageActs(rm);
  const shown = [...menu.querySelectorAll("[data-loca-act]")];
  // Already right: left as it is, with the focus that may be on it.
  if (shown.length && shown.map(old => old.dataset.locaAct).join() === acts.map(([act]) => act).join()) { placeLocaMenu(menu); return; }
  for (const old of shown) old.remove();
  for (const [act, label] of acts) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = `roompref manage${act === "delete" ? " danger" : ""}`;
    button.dataset.locaAct = act;
    button.dataset.room = room;
    button.setAttribute("aria-label", `${label.replace("…", "")} ${locaName(room)}`);
    button.textContent = label;
    menu.append(button);
  }
  placeLocaMenu(menu);
}

/// Below its row, or above it where the sidebar ends before the menu does.
function placeLocaMenu(menu) {
  menu.classList.remove("up");
  const list = $("sideBuildingView").getBoundingClientRect(), box = menu.getBoundingClientRect();
  const row = menu.parentElement.getBoundingClientRect();
  menu.classList.toggle("up", box.bottom > list.bottom && row.top - box.height >= list.top);
}

function locaMenuTrigger(room, list = $("roomList")) {
  return list.querySelector(`.roomprefmenu[data-room="${CSS.escape(room)}"]`)?.parentElement.querySelector("summary");
}

/// Both lists are drawn again whenever something is said (renderRooms and
/// renderDmList): the ⋯ menu a person has open, or the focus on it, stays.
function heldLocaMenu(list = $("roomList")) {
  const focused = document.activeElement?.closest?.(`#${list.id} .roomprefs`);
  const menu = focused || list.querySelector(".roomprefs[open]");
  if (!menu) return null;
  return { room: menu.querySelector(".roomprefmenu").dataset.room, open: menu.open,
    label: focused ? document.activeElement.getAttribute("aria-label") : "" };
}
function restoreLocaMenu(held, list = $("roomList")) {
  const trigger = held && locaMenuTrigger(held.room, list);
  if (!trigger) return;
  const menu = trigger.parentElement;
  if (held.open) {
    menu.open = true;
    fillLocaManage(menu.querySelector(".roomprefmenu"), held.room);
  }
  if (held.label) ([...menu.querySelectorAll("button")].find(b => b.getAttribute("aria-label") === held.label) || trigger).focus({ preventScroll: true });
}

/// A row's menu, in either list, closes at a press outside it and at Escape,
/// which gives the focus back to the row's ⋯.
function closeRowMenus(kept) {
  for (const menu of document.querySelectorAll("#roomList .roomprefs[open], #dmList .roomprefs[open]")) {
    if (menu === kept) continue;
    if (menu.contains(document.activeElement)) menu.querySelector("summary").focus({ preventScroll: true });
    menu.open = false;
  }
}
document.addEventListener("pointerdown", event => closeRowMenus(event.target.closest?.(".roomprefs")));
document.addEventListener("keydown", event => { if (event.key === "Escape") closeRowMenus(); });

function locaRenameDialog() {
  const made = $("locaRename");
  if (made) return made;
  const dialog = document.createElement("dialog");
  dialog.id = "locaRename";
  dialog.className = "locarename";
  dialog.setAttribute("aria-labelledby", "locaRenameHead");
  dialog.innerHTML = `<form method="dialog"><h2 id="locaRenameHead">Rename loca <small id="locaRenameId"></small></h2>` +
    `<label for="locaRenameTitle">Name</label><input id="locaRenameTitle" maxlength="${LOCA_TITLE_MAX}" autocomplete="off" aria-describedby="locaRenameNote">` +
    `<p id="locaRenameNote">${LOCA_TITLE_NOTE}</p><p class="exterror" id="locaRenameError" role="alert"></p>` +
    `<div class="locarenameacts"><button type="button" class="btn" data-rename-cancel>Cancel</button><button type="submit" class="btn primary" id="locaRenameSave">Save</button></div></form>`;
  dialog.addEventListener("click", event => {
    if (event.target === dialog || event.target.closest("[data-rename-cancel]")) dialog.close();
  });
  // Back to the row's ⋯, also when the list was drawn again meanwhile.
  dialog.addEventListener("close", () => locaMenuTrigger(dialog.dataset.room)?.focus());
  dialog.querySelector("form").addEventListener("submit", event => { event.preventDefault(); saveLocaRename(); });
  document.body.append(dialog);
  return dialog;
}

function openLocaRename(room) {
  const dialog = locaRenameDialog();
  dialog.dataset.room = room;
  $("locaRenameId").textContent = `# ${room}`;
  $("locaRenameTitle").value = locaTitle(room);
  $("locaRenameTitle").placeholder = room;
  $("locaRenameError").textContent = "";
  $("locaRenameSave").disabled = false;
  dialog.showModal();
  $("locaRenameTitle").select();
}

/// A refused name stays in the field, under the server's sentence.
async function saveLocaRename() {
  const dialog = $("locaRename"), room = dialog.dataset.room, gen = state.buildingGen;
  const title = $("locaRenameTitle").value.trim();
  if (title === locaTitle(room)) { dialog.close(); return; }
  $("locaRenameSave").disabled = true;
  $("locaRenameError").textContent = "";
  const error = await putLocaSettings(room, { title });
  if (buildingStale(gen) || !dialog.open || dialog.dataset.room !== room) return;
  $("locaRenameSave").disabled = false;
  if (error) { $("locaRenameError").textContent = `Not saved: ${error}`; return; }
  dialog.close();
}

function locaManageClick(event) {
  const button = event.target.closest("[data-loca-act]");
  if (!button) return;
  event.stopPropagation();
  const { room, locaAct } = button.dataset;
  // The window that opens gives the focus back to what had it: the row's ⋯,
  // not a button of the menu that is closing.
  locaMenuTrigger(room)?.focus();
  button.closest("details")?.removeAttribute("open");
  if (locaAct === "rename") openLocaRename(room);
  else if (locaAct === "delete") openLocaDelete(room);
  else archiveRoom(room, locaAct === "close");
}

$("roomList").addEventListener("click", locaManageClick);
// `toggle` does not bubble: it is caught on the way down.
$("roomList").addEventListener("toggle", event => {
  const menu = event.target.open && event.target.querySelector?.(".roomprefmenu");
  if (menu) fillLocaManage(menu, menu.dataset.room);
}, true);
document.addEventListener("loca-locked", () => $("locaRename")?.close());
