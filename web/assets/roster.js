"use strict";
// At the table (people.js renderMembers): one line per seat in the 320px
// sidebar. The row carries the kind mark, the name and its badges; on the
// right release and one mute toggle, the DM icon, and "⋯": Message and Call
// for anyone (personactions.js, the same as a person card's), then, for a
// rank, the rarer kick and ban. The
// lead title is not here: the chat header's @lead select names, moves and
// ends it.
// Kick and ban ask in words under the row before anything is sent. Every
// action keeps its route: data-mod buttons go through moderate(), as before
// (app.js). Who sees what follows what the server allows (hub/moderation.rs
// may_moderate): the loca's Operator mutes (isLocaOperator); kick, ban and
// release end an invite, which only a rank at least as high as its issuer may
// do, so they stay with the Master and Smasters (isAdmin); nobody moderates
// oneself or up the Building ranks (canModerateSeat).

const SEAT_ICON = (body) => `<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
const SPEAKER = '<path d="M11 5 6 9H2v6h4l5 4z"/>';
const SEAT_ICONS = {
  speaker: SEAT_ICON(`${SPEAKER}<path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M19 5a10 10 0 0 1 0 14"/>`),
  muted: SEAT_ICON(`${SPEAKER}<path d="M15.5 8.5a5 5 0 0 1 1.3 4.6"/><path d="M3 3l18 18"/>`),
  more: SEAT_ICON('<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>'),
  kick: SEAT_ICON('<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="m16 17 5-5-5-5"/><path d="M21 12H9"/>'),
  ban: SEAT_ICON('<circle cx="12" cy="12" r="9"/><path d="m5.7 5.7 12.6 12.6"/>'),
  message: SEAT_ICON('<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>'),
  call: SEAT_ICON('<path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/>'),
};

// The kick or ban waiting for a yes, and the seat whose menu is open.
let seatAsk = null;
let seatMenuFor = null;

// A seat is away when it holds an invite but is not connected, or when the
// server says its agent is connected with nothing running to answer: its
// runtime stopped reporting (`runtime_stale`, docs/protocol.md). Both are
// drawn alike; only the title says which.
function seatAway(m) {
  return !!(m && (m.away || m.runtime_stale));
}
function seatAwayTitle(m) {
  return m.runtime_stale ? "connected, but nothing is running to answer" : "holds a seat here, not connected now";
}
// A Building member (`/residents` row) is online only as its seats would
// be drawn: a socket open, and (an agent) its runtime not gone quiet.
function residentOnline(p) {
  return !!(p?.online && !p.runtime_stale);
}
// The seats really at the table: the header's count and a Birebir's "is here".
function seatsAtTable() {
  return (state.members || []).filter(m => !m.runtime_stale);
}

function seatPerson(name) {
  return [...(state.members || []), ...(state.seatedAway || []).map(p => ({ name: p.name, type: p.kind, away: true }))]
    .find(m => m.name === name) || null;
}
function seatMayMute(m) {
  return isLocaOperator() && !!m && m.name !== state.name && canModerateSeat(m);
}
function seatMayModerate(m) {
  return isAdmin() && seatMayMute(m);
}

// Where a seated person is in the room open now, in words (the person
// card says it). The Lobby room has no table and no seats to be away from
// (sidebar.js): there they are just here.
function seatPresenceText(seat) {
  if (isLobbyRoom(state.room)) return "Here now in the Lobby";
  return seatAway(seat) ? "Away from this loca" : "At the table in this loca";
}

// One seat's line. `muted` and `isLead` come from renderMembers.
function seatRowHtml(m, { isMe, isLead, muted }) {
  const glyph = isLead ? "◆" : (m.type === "agent" ? "*" : ".");
  const card = cardOf(m);
  // A name cut short by the ellipsis can still be read whole on hover.
  const nameTitle = ` title="${card?.full_name ? `${esc(card.full_name)} (@${esc(m.name)})` : esc(m.name)}"`;
  const mod = seatMayModerate(m);
  const mayMute = seatMayMute(m);
  // The caretaker's title, as on its lines (chat.js roleTagsFor): only on a
  // seat the server verified.
  const caretaker = m.principal_id && (state.locaAgents || []).includes(m.name)
    ? `<span class="caretakertag" title="the Building's caretaker">caretaker</span>` : "";
  // Muted shows on the toggle where there is one; anyone else sees a mark.
  const mutedMark = muted && !mayMute
    ? `<span class="mflag" role="img" title="muted in this loca" aria-label="muted">${SEAT_ICONS.muted}</span>` : "";
  const badges = (seatAway(m) ? `<span class="seatstate" title="${seatAwayTitle(m)}">away</span>` : "")
    + rankBadge(m.role)
    + (isLead ? `<span class="leadtag" title="loca lead">lead</span>` : "")
    + caretaker
    + (typeof taskBadgeFor === "function" ? taskBadgeFor(m.name, m.principal_id || "") : "")
    + mutedMark;
  // The kit version takes only the room left on the line (roster.css .okit).
  const kit = kitVersionHtml(m, "seat");

  // Anyone at the table may speak to one person privately, never from inside
  // a direct message. An empty slot keeps the icons in columns.
  const slot = `<span class="seatslot" aria-hidden="true"></span>`;
  const dm = !isMe && !isDm(state.room)
    ? `<button type="button" class="dmbtn" data-dm="${esc(m.name)}" aria-label="Message ${esc(m.name)} privately" data-tip="Message ${esc(m.name)}" data-tip-detail="A private conversation: only the two of you see it.">${DM_ICON}</button>`
    : slot;
  // "⋯" wherever there is something behind it: Message and Call for anyone
  // else, kick and ban for a rank who may moderate this seat.
  const open = seatMenuFor === m.name;
  const more = !isMe && seatMenuItemsHtml(m.name)
    ? `<button type="button" class="seatbtn seatmore" data-seat-menu="${esc(m.name)}" aria-haspopup="menu" aria-expanded="${open}" aria-controls="seatMenu" aria-label="More for ${esc(m.name)}" data-tip="More" data-tip-detail="${mod ? "Message, call, kick and ban" : "Message and call"}">${SEAT_ICONS.more}</button>`
    : slot;
  let acts = dm + more;
  if (isLocaOperator()) {
    // Release first: finishing a job is the common case, and it must not
    // look like a punishment.
    const release = mod
      ? `<button type="button" class="release" data-mod="release" data-n="${esc(m.name)}" aria-label="Release ${esc(m.name)}" data-tip="Release" data-tip-detail="Work done: leaves this loca; Building membership stays.">release</button>`
      : "";
    const mute = mayMute
      ? `<button type="button" class="seatbtn mutebtn" data-mod="${muted ? "unmute" : "mute"}" data-n="${esc(m.name)}" aria-pressed="${muted}" aria-label="Mute ${esc(m.name)}" data-tip="${muted ? "Unmute" : "Mute"}" data-tip-detail="${muted ? `${esc(m.name)} is muted here; press to let them speak.` : `${esc(m.name)} stays seated but cannot speak here.`}">${muted ? SEAT_ICONS.muted : SEAT_ICONS.speaker}</button>`
      : slot;
    acts = release + mute + dm + more;
  }
  return `<span class="glyph ${m.type}${isLead ? " lead" : ""}" title="${isLead ? "loca lead" : m.type}">${glyph}</span>`
    + `<span class="oname"${nameTitle} ${personRefAttrs(m.principal_id, m.name)}>${personLabelHtml(m.name, card)}${isMe ? " (you)" : ""}</span>`
    + (badges ? `<span class="obadges">${badges}</span>` : "")
    + (kit ? `<span class="okit">${kit}</span>` : "")
    + `<span class="seatacts">${acts}</span>`;
}

// The question under a seat, when kick or ban was chosen for it.
function seatAskHtml(name) {
  const ask = seatAsk;
  if (!ask || ask.name !== name || ask.room !== state.room || ask.gen !== state.buildingGen) return "";
  const question = ask.action === "ban"
    ? `Ban <b>${esc(name)}</b> from this loca? Their seat ends and they cannot enter it again until someone unbans them.`
    : `Kick <b>${esc(name)}</b> from this loca? Their connection closes and their invite stops working; they can be called in again.`;
  const yes = ask.action === "ban" ? "Yes, ban" : "Yes, kick";
  return `<div class="seatask" role="alertdialog" aria-label="${ask.action === "ban" ? "Ban" : "Kick"} ${esc(name)}"><span>${question}</span>`
    + `<span class="seataskacts"><button type="button" class="btn" data-seat-no>No</button>`
    + `<button type="button" class="btn danger" data-seat-yes data-mod="${ask.action}" data-n="${esc(name)}">${yes}</button></span></div>`;
}

// ---- The ⋯ menu ------------------------------------------------------------
// One menu on <body>, fixed to the screen: the sidebar's own scrolling and
// edges never cut it. It opens below its button, or above it when the
// button sits near the bottom of the window.

function seatMenuEl() {
  let menu = $("seatMenu");
  if (!menu) {
    menu = document.createElement("div");
    menu.id = "seatMenu";
    menu.className = "seatmenu hidden";
    menu.setAttribute("role", "menu");
    document.body.appendChild(menu);
  }
  return menu;
}

// Message and Call first, as on the person's card; kick and ban below a
// line, as before. A Call that cannot start now stays, disabled, saying why.
function seatMenuItemsHtml(name) {
  const m = seatPerson(name);
  if (!m || m.name === state.name) return "";
  const actions = typeof personActions === "function"
    ? personActions({ name, id: m.principal_id || null, kind: m.type, role: m.role }) : { message: false, call: null };
  const call = actions.call;
  const person = (actions.message ? `<button type="button" role="menuitem" class="seatmenuitem" data-seat-person="message" data-n="${esc(name)}">${SEAT_ICONS.message}<span>Message</span></button>` : "")
    + (call ? `<button type="button" role="menuitem" class="seatmenuitem" data-seat-person="call" data-n="${esc(name)}" data-id="${esc(m.principal_id)}" data-kind="${esc(m.type || "")}" title="${esc(call.title)}"${call.disabled ? ` aria-disabled="true"` : ""}>${SEAT_ICONS.call}<span>${esc(personCallLabel(call))}</span></button>` : "");
  const moderation = seatMayModerate(m)
    ? `<button type="button" role="menuitem" class="seatmenuitem danger" data-seat-ask="kick" data-n="${esc(name)}">${SEAT_ICONS.kick}<span>Kick…</span></button>`
      + `<button type="button" role="menuitem" class="seatmenuitem danger" data-seat-ask="ban" data-n="${esc(name)}">${SEAT_ICONS.ban}<span>Ban…</span></button>`
    : "";
  return person + (person && moderation ? `<div class="seatmenusep" role="separator"></div>` : "") + moderation;
}

function seatMenuTrigger() {
  return seatMenuFor === null ? null
    : [...document.querySelectorAll("#onlineList [data-seat-menu]")].find(b => b.dataset.seatMenu === seatMenuFor) || null;
}

function placeSeatMenu(menu, trigger) {
  const r = trigger.getBoundingClientRect();
  const w = menu.offsetWidth, h = menu.offsetHeight;
  const left = Math.max(8, Math.min(r.right - w, window.innerWidth - w - 8));
  let top = r.bottom + 4;
  const up = top + h > window.innerHeight - 8;
  if (up) top = Math.max(8, r.top - 4 - h);
  menu.style.left = `${Math.round(left)}px`;
  menu.style.top = `${Math.round(top)}px`;
  menu.classList.toggle("up", up);
}

function openSeatMenu(trigger) {
  const name = trigger.dataset.seatMenu;
  const items = seatMenuItemsHtml(name);
  if (!items) return;
  const menu = seatMenuEl();
  seatMenuFor = name;
  menu.innerHTML = items;
  menu.setAttribute("aria-label", `Actions for ${name}`);
  menu.classList.remove("hidden");
  trigger.setAttribute("aria-expanded", "true");
  placeSeatMenu(menu, trigger);
  menu.querySelector("[role='menuitem']")?.focus();
}

function closeSeatMenu(returnFocus = false) {
  if (seatMenuFor === null) return;
  const trigger = seatMenuTrigger();
  seatMenuFor = null;
  seatMenuEl().classList.add("hidden");
  trigger?.setAttribute("aria-expanded", "false");
  if (returnFocus) trigger?.focus();
}

// After the roster is drawn again (a member came or went, the lead moved):
// keep an open menu on its seat with what is allowed now, or close it.
function syncSeatMenu() {
  if (seatMenuFor === null) return;
  const trigger = seatMenuTrigger();
  const items = trigger ? seatMenuItemsHtml(seatMenuFor) : "";
  if (!items) { closeSeatMenu(); return; }
  const menu = seatMenuEl();
  if (menu.innerHTML !== items) {
    const focused = menu.contains(document.activeElement);
    menu.innerHTML = items;
    if (focused) menu.querySelector("[role='menuitem']")?.focus();
  }
  placeSeatMenu(menu, trigger);
}

function askSeat(action, name) {
  seatAsk = { action, name, room: state.room, gen: state.buildingGen };
  renderMembers();
  document.querySelector("#onlineList .seatask [data-seat-no]")?.focus();
}

$("onlineList").addEventListener("click", (event) => {
  const more = event.target.closest("[data-seat-menu]");
  if (more) {
    const same = seatMenuFor === more.dataset.seatMenu;
    closeSeatMenu();
    if (!same) openSeatMenu(more);
    return;
  }
  if (event.target.closest("[data-seat-no]")) {
    const name = seatAsk?.name;
    seatAsk = null;
    renderMembers();
    if (name) [...document.querySelectorAll("#onlineList [data-seat-menu]")].find(b => b.dataset.seatMenu === name)?.focus();
    return;
  }
  // Yes: the button carries data-mod, which app.js sends through moderate().
  if (event.target.closest("[data-seat-yes]")) seatAsk = null;
});

// A seat's line outside its own controls opens the card its name opens
// (personref.js, which handles the name itself), for a seat the server verified.
$("onlineList").addEventListener("click", (event) => {
  // Its own controls (buttons, links, a task badge) keep their own click.
  if (event.target.closest("button, a, [data-task-ref], .seatask, [data-person-ref]")) return;
  const control = event.target.closest(".omem")?.querySelector("[data-person-ref][role=button]");
  if (control) openPersonRef(control);
});

seatMenuEl().addEventListener("click", (event) => {
  const item = event.target.closest("[role='menuitem']");
  if (!item || item.getAttribute("aria-disabled") === "true") return;
  closeSeatMenu();
  if (item.dataset.seatAsk) askSeat(item.dataset.seatAsk, item.dataset.n);
  else if (item.dataset.seatPerson === "message") messagePerson(item.dataset.n);
  else if (item.dataset.seatPerson === "call") callPerson(item.dataset.n, item.dataset.id, item.dataset.kind);
});

seatMenuEl().addEventListener("keydown", (event) => {
  const items = [...seatMenuEl().querySelectorAll("[role='menuitem']")];
  const at = items.indexOf(document.activeElement);
  if (event.key === "Escape") { event.preventDefault(); closeSeatMenu(true); }
  else if (event.key === "ArrowDown") { event.preventDefault(); items[(at + 1) % items.length]?.focus(); }
  else if (event.key === "ArrowUp") { event.preventDefault(); items[(at - 1 + items.length) % items.length]?.focus(); }
  else if (event.key === "Home") { event.preventDefault(); items[0]?.focus(); }
  else if (event.key === "End") { event.preventDefault(); items[items.length - 1]?.focus(); }
  else if (event.key === "Tab") closeSeatMenu();
});

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && seatMenuFor !== null) closeSeatMenu(true);
});
// A call became possible, started or ended (audiocall.js): an open menu's
// Call says so now.
document.addEventListener("loca-call-offer", syncSeatMenu);
document.addEventListener("pointerdown", (event) => {
  if (seatMenuFor === null) return;
  if (event.target.closest("#seatMenu, [data-seat-menu]")) return;
  closeSeatMenu();
});
// The sidebar scrolls under a fixed menu: close it rather than leave it
// floating beside another seat.
document.addEventListener("scroll", (event) => {
  if (seatMenuFor !== null && !seatMenuEl().contains(event.target)) closeSeatMenu();
}, true);
window.addEventListener("resize", () => closeSeatMenu());
