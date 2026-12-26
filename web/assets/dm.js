"use strict";
// Direct message: a private loca for exactly two people (PRINCIPLES "Birebir").
// The two see it under Messages; nobody else sees it at all. The Master sees
// only that it exists, in the Building view, and reads it only when one side
// calls the Master in.

const DM_PREFIX = "bb-";
state.dms = [];
state.dmOverview = [];

// The Lobby room: where everyone in the Building lands first and may talk
// (PRINCIPLES "Lobby"). It is no loca: no floor, no extensions, no invites.
const LOBBY_ROOM = "lobby";
function isLobbyRoom(room) {
  return room === LOBBY_ROOM;
}

// Pair and personal conversations share a private namespace and have no rank door or management panel.
function isPrivateParty(room) {
  return typeof room === "string" && room.startsWith(DM_PREFIX);
}

function isDm(room) { return isPrivateParty(room) && !isMyLoca(room); }

function dmOf(room) {
  return state.dms.find(b => b.room === room) || null;
}

// The other side's card (full name, icon and avatar), as the server describes them.
function dmPeerCard(b) {
  return b ? cardOf({ ...cardFields(b, "peer_"), name: b.peer }) : null;
}

// What the header and lists call a room: a direct message by the other
// person, a loca by its title when it has one (identity.js), else its id.
function roomLabel(room) {
  if (!room) return "—";
  if (isMyLoca(room)) return "Home";
  if (isLobbyRoom(room)) return "Lobby";
  const b = dmOf(room);
  if (b) return b.peer;
  return isDm(room) ? "private" : locaTitle(room) || room;
}

async function fetchDms() {
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/birebirs`, { headers: adminHeaders({}) });
    if (buildingStale(gen)) return;
    const list = r.ok ? await r.json() : [];
    if (buildingStale(gen)) return;
    state.dms = list;
  } catch (e) {
    if (buildingStale(gen)) return;
    state.dms = [];
  }
  await ensureMyLoca();
  if (buildingStale(gen)) return;
  renderDmList();
  // A Birebir may have turned read-only (talk.js ends a talk in it).
  document.dispatchEvent(new CustomEvent("loca-dms"));
  if (isDm(state.room)) {
    // People and the Overview keep their own word in the header (focus.js switchTab).
    if (!isBuildingView()) $("curRoom").textContent = roomLabel(state.room);
    renderDmBar();
    // The other side's card is known now, seated here or not.
    if (typeof refreshSenderCards === "function") refreshSenderCards();
  }
}

const DM_ICON = '<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>';

// ---- folding Messages, as a floor folds ----------------------------------
// Its heading folds the conversations away with the floors' own functions
// (state.js sectionFolded, drawFold, watchFold), kept for this viewer
// with the floors' folds under a key no floor has. As with a floor, the
// conversation one goes into unfolds it (socket.js revealRoomFloor) and the
// sidebar's search draws it open. Its + picker lives inside it: + shows a
// folded Messages while the picker is open, and folding closes the picker.
const DM_FOLD_KEY = "@messages";
let dmFoldPeek = false;   // folded, but shown while the + picker is open

function drawDmFold(shown) {
  if (floorRevealFor && shown.some(b => b.room === floorRevealFor)) {
    floorRevealFor = null;
    setFloorCollapsed(DM_FOLD_KEY, false);
  }
  const folded = sectionFolded(DM_FOLD_KEY) && !dmFoldPeek;
  const unread = shown.reduce((n, b) => n + Number(state.unread[b.room] || 0), 0);
  const count = shown.length;
  $("dmHeadWords").innerHTML = foldHeadingHtml({
    name: "Messages", count, countLabel: `${count} conversation${count === 1 ? "" : "s"}`,
    unread, folded, unreadWhere: "in Messages",
  });
  drawFold($("dmFold"), folded, { label: "Messages", unread });
}

watchFold($("dmFold"), DM_FOLD_KEY, open => {
  dmFoldPeek = false;
  if (!open && !$("dmPicker").classList.contains("hidden")) openDmPicker(false);
  else renderDmList();
});

function renderDmList() {
  const list = $("dmList");
  if (!list) return;
  const prefs = loadRoomPreferences();
  // Hiding is one's own preference; a new word from the other side undoes it
  // for good. The row then stays after that word is read, until it is closed
  // again: a conversation that vanished the moment one read the reply could
  // not be answered.
  const returned = new Set(state.dms
    .filter(b => prefs.hidden.includes(b.room) && Number(state.unread[b.room] || 0) > 0)
    .map(b => b.room));
  if (returned.size) {
    prefs.hidden = prefs.hidden.filter(room => !returned.has(room));
    saveRoomPreferences();
  }
  const hidden = new Set(prefs.hidden);
  const shown = state.dms.filter(b => !hidden.has(b.room));
  drawDmFold(shown);
  // The sidebar's search (sidebar.js) narrows the list by name.
  const rows = shown
    .filter(b => sidebarMatches(b.peer, b.peer_full_name))
    .sort((a, b) => Number(state.roomLatest[b.room] || 0) - Number(state.roomLatest[a.room] || 0)
      // Nothing said in either (or the same last word): by name, not by chance.
      || a.peer.localeCompare(b.peer));
  $("dmSection").classList.toggle("empty", !rows.length);
  const held = heldLocaMenu(list);
  list.innerHTML = rows.length ? ""
    : shown.length ? `<div class="dmhint">No conversation matches “${esc(sidebarQueryText())}”.</div>`
    : `<div class="dmhint">Press + to write to someone privately.</div>`;
  for (const b of rows) {
    const unread = Number(state.unread[b.room] || 0);
    const el = document.createElement("button");
    el.type = "button";
    el.className = "room dm" + (unread ? " has-unread" : "") + (isSidebarCurrent(b.room) ? " active" : "");
    el.setAttribute("aria-current", isSidebarCurrent(b.room) ? "page" : "false");
    const badge = unread
      ? `<span class="unreadbadge" title="${unread} unread">${unread > 99 ? "99+" : unread}</span>`
      : "";
    const glyph = b.peer_kind === "agent" ? "*" : ".";
    const master = b.master_in ? `<span class="dmmaster" title="The Master is reading">Master in</span>` : "";
    // A call they made that you did not take, still unread: said in words.
    const missed = unread ? Number(state.unreadMissed[b.room] || 0) : 0;
    const call = missed ? `<span class="dmmissed" title="${missed} missed call${missed > 1 ? "s" : ""}">Missed call</span>` : "";
    el.innerHTML = `<div class="rrow"><span class="rname dmname"><span class="glyph ${esc(b.peer_kind)}">${glyph}</span>${personLabelHtml(b.peer, dmPeerCard(b))}</span>${master}${call}${badge}</div>`;
    el.onclick = () => { setMobileSidebar(false); joinRoom(b.room); };
    const item = document.createElement("div");
    item.className = "roomitem";
    const actions = document.createElement("details");
    actions.className = "roomprefs";
    actions.innerHTML = `<summary class="roompreftrigger" aria-label="More options for ${esc(b.peer)}" title="More options">⋯</summary>`;
    const menu = document.createElement("div");
    menu.className = "roomprefmenu";
    menu.dataset.room = b.room;
    menu.setAttribute("role", "menu");
    const del = document.createElement("button");
    del.type = "button";
    del.className = "roompref danger";
    del.setAttribute("role", "menuitem");
    del.dataset.dmDelete = b.room;
    del.dataset.dmPeer = b.peer;
    del.setAttribute("aria-label", `Close the conversation with ${b.peer}`);
    del.textContent = "Close";
    menu.append(del);
    actions.append(menu);
    item.append(el, actions);
    list.appendChild(item);
  }
  restoreLocaMenu(held, list);
}

async function openDm(name) {
  const gen = state.buildingGen;
  const r = await fetch(`${serverBase()}/birebirs`, {
    method: "POST",
    headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ name }),
  });
  if (buildingStale(gen)) return;
  if (!r.ok) {
    const text = await r.text();
    if (!buildingStale(gen)) addSys(`could not open a conversation with ${name}: ${text}`);
    return;
  }
  const { birebir: dm } = await r.json();
  if (buildingStale(gen)) return;
  await fetchDms();
  if (buildingStale(gen)) return;
  await refreshRooms();
  if (buildingStale(gen)) return;
  if (dm?.room) enterDm(dm.room);
}

// Go to a conversation asked for by name or by its call: a clear wish to see
// it, so one's own Hide is undone. The open tab stays (Files, Notes).
function enterDm(room) {
  if (loadRoomPreferences().hidden.includes(room)) updateRoomPreference("show", room);
  joinRoom(room);
}
// Its call's way there (audiocall.js): the Messages themselves, whatever tab,
// search or phone navigation was over them. Already in it, it is not joined anew.
function showMessages(room) {
  if (room !== state.room) enterDm(room);
  else if (loadRoomPreferences().hidden.includes(room)) updateRoomPreference("show", room);
  if (state.tab !== "chat") switchTab("chat");
  closeSearchView();
  setMobileSidebar(false);
  showInMessages(room);
}
// The sidebar shows the conversation too: Messages unfolded and its row in view, for it stands under every floor.
// A search there that leaves it out is cleared. A phone's sidebar is away then, and opens at its top as always.
function showInMessages(room) {
  const dm = dmOf(room);
  if (dm && !sidebarMatches(dm.peer, dm.peer_full_name)) { $("sideSearch").value = ""; setSidebarQuery(""); }
  revealRoomFloor(room);
  renderDmList();
  if (!matchMedia("(max-width: 760px)").matches) $("dmList").querySelector('[aria-current="page"]')?.scrollIntoView({ block: "nearest" });
}

// The line under the name: Care says whose loca it is and how the caretaker
// is asked there; a private conversation says who reads it. Whom a message
// reaches is the address line's to say (addressing.js).
function renderRoomNote(inside, care) {
  const note = $("roomNote");
  if (!note) return;
  const caretaker = (state.locaAgents || [])[0] || "";
  let html = "";
  if (inside) {
    const dm = dmOf(state.room);
    // The one place that says who reads it: with the Master called in, the
    // Master too. Their name opens their card (personref.js).
    const peer = dm?.peer ? personRefHtml(dm.peer_principal, dm.peer) : "";
    html = dm?.master_in ? `Private · you, ${peer} and the Master read this`
      : peer ? `Private · only you and ${peer} read this` : "Private · only the two of you read this";
  } else if (isMyLoca(state.room)) {
    html = esc(myLocaWhoText());
  } else if (care) {
    html = esc(caretaker ? `The ranks' own loca; @${caretaker} answers when named.` : "The ranks' own loca.");
  }
  if (note.innerHTML !== html) note.innerHTML = html;
  note.classList.toggle("hidden", !html);
  // A Birebir has no "who it reaches" line; another loca has (addressing.js).
  renderAddressLine();
}

// The bar is the conversation's, above its composer: it shows on the Chat
// tab of a direct message, not over its Files or Notes (switchTab asks too).
function dmBarShown() { return isDm(state.room) && state.tab === "chat"; }

// The bar above the composer in a direct message: who can read it, honestly, and
// the one way a third person ever does — the Master, called in by a side.
function renderDmBar() {
  const bar = $("dmBar");
  if (!bar) return;
  const inside = isDm(state.room);
  const main = document.querySelector(".main");
  main.classList.toggle("dm", inside);
  // Care (the Building's rank home) and a private conversation each wear
  // their own header (page-manage.css); the other side's kind shapes its face.
  main.classList.toggle("carehome", !inside && typeof isRankHome === "function" && isRankHome(state.room));
  main.dataset.dmPeer = inside ? (dmOf(state.room)?.peer_kind || "") : "";
  renderRoomNote(inside, main.classList.contains("carehome"));
  bar.classList.toggle("hidden", !dmBarShown());
  if (!inside) return;
  if ($("target")) $("target").value = "";
  const b = dmOf(state.room);
  // Nothing more can be said once a side has left the building, or after the
  // Master closed it; say so before anyone types, not after a refused send.
  const closed = !!state.settings?.archived;
  const gone = !!b?.read_only;
  if (gone || bar.dataset.gone === "1") {
    $("msg").disabled = gone || closed;
    for (const id of ["sendBtn", "attachBtn"]) $(id).disabled = gone;
    $("composer").classList.toggle("gated", gone || closed || !canITalk());
  }
  bar.dataset.gone = gone ? "1" : "";
  $("msg").placeholder = gone ? "read-only — the other person is no longer a member here"
    : closed ? "the Master closed this conversation — read-only"
    : `say it to ${b ? b.peer : "them"}…  (Enter = send · Shift+Enter = new line)`;
  if (!b) {
    bar.innerHTML = `<span><b>Private.</b> Only the two of you see this.</span>`;
    return;
  }
  const since = b.master_since ? fmtTime(b.master_since) : "";
  let status;
  let actions = "";
  const lifecycle = gone
    ? "<b>Read-only.</b> The other person is no longer a member of this building; what was said stays here. "
    : closed ? "<b>Closed by the Master.</b> Read-only until the Master reopens it. " : "";
  if (!b.master_in) {
    // PRINCIPLES "Private, not encrypted": said in three words; what
    // it means opens on a press, by mouse, touch or keyboard. With the Master
    // as a side there is no third person to speak of.
    const agent = b.peer_kind === "agent" ? ", and the agent keeps what it hears" : "";
    const master = b.master_is_a_side ? "" : " The Master sees only that it exists.";
    // Open stays open when this conversation redraws, not in the next one.
    const open = bar.dataset.room === state.room && bar.querySelector(".bbprivate")?.open ? " open" : "";
    status = `${lifecycle}<details class="bbprivate"${open}><summary>Private · not encrypted</summary>` +
      `Whoever runs the server can read its disk${agent}.${master}</details>`;
    if (!b.master_is_a_side) {
      actions = `<button type="button" class="btn" data-bb="call" title="Let the Master read from now on">Call the Master in</button>`;
    }
  } else {
    const history = b.history_open
      ? "everything, from the start"
      : `from then on${b.history_allowed_by_me ? " (you allowed earlier history; waiting for the other side)" : ""}`;
    // Who called is on the record (PRINCIPLES "Birebir"); both sides see it.
    const caller = b.master_called_by_me ? "You" : esc(b.peer);
    status = `${lifecycle}${caller} called the Master in at ${since}. <b>The Master is reading</b> ${history}.`;
    if (!b.history_allowed_by_me) {
      actions += `<button type="button" class="btn" data-bb="history" title="Earlier history opens only when both allow it">Allow earlier history</button>`;
    }
    if (b.master_called_by_me) {
      actions += `<button type="button" class="btn" data-bb="dismiss">Send the Master out</button>`;
    }
  }
  bar.dataset.room = state.room;
  bar.innerHTML = `<span class="bbstatus">${status}</span><span class="bbacts">${actions}</span>`;
}

async function dmMasterAction(action) {
  const gen = state.buildingGen;
  const r = await fetch(`${serverBase()}/birebirs/${encodeURIComponent(state.room)}/master`, {
    method: "POST",
    headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ action }),
  });
  if (buildingStale(gen)) return;
  if (!r.ok) {
    const text = await r.text();
    if (buildingStale(gen)) return;
    addSys(text);
  }
  await fetchDms();
}

// ---- The Master's view: existence only ----------------------------------

// The direct message the Master reads as a called-in witness (#bbWitness). It
// stands beside the list, so drawing the list again leaves it alone. It ends
// at Close, at another Read, with its tab or the Building view, and when the
// list says the Master may no longer read it. An answer still on its way then
// is for nobody: `witnessRead` has moved on.
let witnessRead = 0;
function endWitness() {
  witnessRead++;
  const panel = $("bbWitness");
  if (!panel) return;
  panel.classList.add("hidden");
  panel.textContent = "";
  delete panel.dataset.room; delete panel.dataset.history;
}
function witnessAllowed(rows) {
  const { room, history } = $("bbWitness").dataset;
  // The full history was allowed for one visit; a new one starts at its call.
  return !room || rows.some(b => b.room === room && b.master_in && (!history || b.history_open));
}

function openDmOverview() {
  endWitness();
  return fetchDmOverview();
}
document.addEventListener("loca-view", event => { if (event.detail?.tab !== "people") endWitness(); });
document.addEventListener("loca-building-tab-left", endWitness);

async function fetchDmOverview() {
  const box = $("dmOverview");
  if (!box) return;
  syncBuildingTabs();
  if (state.profile?.building_role !== "master") return;
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/building/birebirs`, { headers: adminHeaders({}) });
    if (buildingStale(gen)) return;
    const rows = r.ok ? await r.json() : [];
    if (buildingStale(gen)) return;
    state.dmOverview = rows;
  } catch (e) {
    if (buildingStale(gen)) return;
    state.dmOverview = [];
  }
  renderDmOverview();
}

function renderDmOverview() {
  const box = $("dmOverview");
  if (!box) return;
  const rows = state.dmOverview;
  const body = rows.length
    ? rows.map(b => {
      const last = b.last_at ? fmtFull(b.last_at) : "no messages yet";
      // A person's own loca: that it exists and whose; nobody reads, closes or seals it.
      if (b.my_loca) {
        return `<div class="bbrow"><span class="bbpair">${esc(b.between[0])} <span class="bbamp">·</span> my loca</span>` +
          `<span class="bbwhen">${esc(last)}</span></div>`;
      }
      const state_ = b.archived ? `<span class="pflag">closed</span>` : "";
      const reading = b.master_in
        ? `<button type="button" class="btn primary" data-bbread="${esc(b.room)}" title="You were called in">Read</button>`
        : "";
      const close = b.archived
        ? `<button type="button" class="btn" data-bbclose="${esc(b.room)}" data-archived="false">Reopen</button>` +
          `<button type="button" class="btn danger" data-bbseal="${esc(b.room)}" title="Permanently; the two cannot open a new one">Seal</button>`
        : `<button type="button" class="btn" data-bbclose="${esc(b.room)}" data-archived="true">Close</button>`;
      return `<div class="bbrow"><span class="bbpair">${esc(b.between[0])} <span class="bbamp">&amp;</span> ${esc(b.between[1])}</span>` +
        `<span class="bbwhen">${esc(last)}</span>${state_}<span class="pacts">${reading}${close}</span></div>`;
    }).join("")
    : `<div class="bbempty">No private messages yet.</div>`;
  if (!$("bbWitness")) box.innerHTML = `<div data-bblist></div><div class="bbwitness hidden" id="bbWitness"></div>`;
  box.querySelector("[data-bblist]").innerHTML = `<div class="bbhead"><b>Private messages</b> <span>${rows.length}</span>` +
    `<small>You see only that they exist, never what is said. You can read one only when one of the two calls you in.</small></div>${body}`;
  if (!witnessAllowed(rows)) endWitness();
}

async function dmOverviewClick(event) {
  const read = event.target.closest("[data-bbread]");
  const close = event.target.closest("[data-bbclose]");
  const seal = event.target.closest("[data-bbseal]");
  if (read) {
    const room = read.dataset.bbread;
    const gen = state.buildingGen;
    endWitness();
    const panel = $("bbWitness");
    panel.dataset.room = room;
    const mine = witnessRead;
    const left = () => buildingStale(gen) || mine !== witnessRead;
    // Page the durable archive from the start: the bare route answers only
    // the server's bounded hot tail and would cut a long conversation short.
    const pageSize = 1000;
    const messages = [];
    let data;
    do {
      const since = messages.length ? messages[messages.length - 1].id : 0;
      const r = await fetch(`${serverBase()}/building/birebirs/${encodeURIComponent(room)}/messages?since=${since}&limit=${pageSize}`, { headers: adminHeaders({}) });
      // Signed out meanwhile: the private text is not for whoever sits here now.
      if (left()) return;
      panel.classList.remove("hidden");
      if (!r.ok) { const text = await r.text(); if (!left()) panel.textContent = text; return; }
      data = await r.json();
      if (left()) return;
      messages.push(...data.messages);
    } while (data.messages.length === pageSize);
    const lines = messages.map(m =>
      `<div class="bbline"><span class="bbtime">${esc(fmtTime(m.ts))}</span><b>${esc(m.sender)}</b> ${esc(m.text)}</div>`).join("");
    if (data.history_open) panel.dataset.history = "open";
    panel.innerHTML = `<div class="bbwhead">${data.history_open ? "Full history (both allowed)" : "From the moment you were called in"}` +
      `<button type="button" class="btn" data-bbwclose>Close</button></div>${lines || '<div class="bbempty">Nothing said since you were called in.</div>'}`;
    return;
  }
  if (event.target.closest("[data-bbwclose]")) { endWitness(); return; }
  if (close) {
    await fetch(`${serverBase()}/building/birebirs/${encodeURIComponent(close.dataset.bbclose)}/close`, {
      method: "POST",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ archived: close.dataset.archived === "true" }),
    });
    fetchDmOverview();
    return;
  }
  if (seal) {
    if (!confirm("Seal this conversation for good? The two cannot start a new one, and you still cannot read it.")) return;
    await fetch(`${serverBase()}/building/birebirs/${encodeURIComponent(seal.dataset.bbseal)}/seal`, {
      method: "POST",
      headers: adminHeaders({}),
    });
    fetchDmOverview();
  }
}

// Close removes the conversation from one's own Messages (yes/no first).
// The other side keeps theirs; a new word from them brings it back.
function deleteDm(room, peer) {
  if (!confirm(`Close your conversation with ${peer}?\n\nIt leaves your Messages. ${peer} keeps theirs; if they write again, it comes back.`)) return;
  // Closing answers for everything said so far: only a word that comes after
  // this brings the conversation back, not one that was already waiting.
  markRoomRead(room, Number(state.roomLatest[room] || 0));
  updateRoomPreference("hide", room);
  if (state.room === room) leaveFor(room, locaToReturnTo(room));
  renderDmList();
}

// Wired with late-bound calls: sidebar.js loads after this file.
$("dmList").onclick = (event) => {
  const del = event.target.closest("[data-dm-delete]");
  if (del) {
    del.closest("details")?.removeAttribute("open");
    deleteDm(del.dataset.dmDelete, del.dataset.dmPeer);
    return;
  }
  roomPreferenceClick(event);
};
$("dmBar").addEventListener("click", (event) => {
  const button = event.target.closest("[data-bb]");
  if (button) dmMasterAction(button.dataset.bb);
});
$("dmOverview").addEventListener("click", dmOverviewClick);

// "New message": pick a person and open (or return to) the pair's direct message,
// without going through the Building view. The server decides who is
// eligible: ranks reach anyone, members their tablemates.
let dmCandidatesCache = [];
// The picker, under the Messages heading: built here, where it is used.
(function buildDmPicker() {
  const picker = document.createElement("div");
  picker.className = "dmpicker hidden";
  picker.id = "dmPicker";
  picker.innerHTML = `<input id="dmSearch" type="search" placeholder="who?" aria-label="Find a person" autocomplete="off" />`
    + `<div id="dmCandidates" role="listbox" aria-label="People you can write to"></div>`;
  $("dmHead").after(picker);
})();
async function openDmPicker(open) {
  const picker = $("dmPicker");
  const show = open ?? picker.classList.contains("hidden");
  picker.classList.toggle("hidden", !show);
  $("dmNew").setAttribute("aria-expanded", String(show));
  // The picker is inside Messages: a folded Messages shows while it is open.
  dmFoldPeek = show;
  renderDmList();
  if (!show) return;
  $("dmSearch").value = "";
  $("dmCandidates").innerHTML = `<div class="dmhint">loading…</div>`;
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/birebirs/candidates`, { headers: adminHeaders({}) });
    if (buildingStale(gen)) return;
    const candidates = r.ok ? await r.json() : [];
    if (buildingStale(gen)) return;
    dmCandidatesCache = candidates;
  } catch (e) {
    if (buildingStale(gen)) return;
    dmCandidatesCache = [];
  }
  renderDmCandidates();
  $("dmSearch").focus();
}

function renderDmCandidates() {
  // By @name, or by any word of a full name (accents aside), as @ completion.
  const fold = text => String(text).normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const q = fold($("dmSearch").value.trim());
  const rows = dmCandidatesCache.filter(c => !q || c.name.toLowerCase().includes(q)
    || fold(c.full_name || "").split(" ").some(word => word.startsWith(q)));
  $("dmCandidates").innerHTML = rows.length
    ? rows.map(c => {
      const glyph = c.kind === "agent" ? "*" : ".";
      const badge = c.role === "member" ? "" : rankBadge(c.role);
      return `<button type="button" class="dmcand" role="option" data-dm-pick="${esc(c.name)}">` +
        `<span class="glyph ${esc(c.kind)}">${glyph}</span><span class="dmcandname">${personLabelHtml(c.name, cardOf(c))}</span>${badge}</button>`;
    }).join("")
    : `<div class="dmhint">${dmCandidatesCache.length ? "nobody by that name" : "nobody to write to yet — sit at a loca with someone first"}</div>`;
}

// Inside the heading: the click opens the picker, not the fold.
$("dmNew").addEventListener("click", (event) => { event.preventDefault(); openDmPicker(); });
$("dmSearch").addEventListener("input", () => renderDmCandidates());
$("dmSearch").addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    const first = $("dmCandidates").querySelector("[data-dm-pick]");
    if (first) first.click();
  }
});
// Keyboard in the picker: Up and Down move between the search and the people
// offered; Escape anywhere in it closes it, back on its button.
$("dmPicker").addEventListener("keydown", (event) => {
  if (event.key === "Escape") { event.preventDefault(); openDmPicker(false); $("dmNew").focus(); return; }
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const stops = [$("dmSearch"), ...$("dmCandidates").querySelectorAll("[data-dm-pick]")];
  const at = stops.indexOf(document.activeElement);
  if (at < 0) return;
  event.preventDefault();
  const next = Math.min(stops.length - 1, Math.max(0, at + (event.key === "ArrowDown" ? 1 : -1)));
  stops[next].focus();
});
$("dmCandidates").addEventListener("click", (event) => {
  const pick = event.target.closest("[data-dm-pick]");
  if (!pick) return;
  openDmPicker(false);
  setMobileSidebar(false);
  openDm(pick.dataset.dmPick);
});
