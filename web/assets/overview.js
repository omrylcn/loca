"use strict";
// The Loca Overview's welcome parts: Continue, Start and Learn, the brand that opens it, and showing it at start.
//
// The Overview (home.js) is the page's welcome screen, as VS Code's Welcome
// page is: it shows after every sign-in and every fresh load, a reload in a
// loca too (the loca is joined behind it and stays connected), unless the
// person turned "Show at start" off. That choice is kept in this browser per
// person and server; someone who has made none here takes this browser's last
// choice, and with none at all it is on. (The browser specs start with it off,
// playwright.config.js, so that they land where a sign-in lands without it.)
//
// Continue is the loca behind the Overview, else the last one this person was
// in, with the few before it: kept in this browser per person and server.
// Nothing here asks the server for anything: the version is the one
// kitversion.js reads from /health once per server.

const OVERVIEW_START_KEY = "loca-overview-start";
const OVERVIEW_RECENT_KEY = "loca-recent-locas";
const OVERVIEW_RECENT_MAX = 5;
const LOCA_REPOSITORY = "https://github.com/omrylcn/loca";

const OVERVIEW_ICONS = {
  newloca: '<path d="M12 5v14M5 12h14"/>',
  myloca: '<path d="M20 11.5a7.5 7.5 0 0 1-10.9 6.7L4 19.5l1.3-4.6A7.5 7.5 0 1 1 20 11.5z"/>',
  lobby: '<path d="M3 10l9-6 9 6v10H3z"/><path d="M9 20v-6h6v6"/>',
  guide: '<circle cx="12" cy="12" r="9"/><path d="M9.6 9.3a2.5 2.5 0 0 1 4.8 1c0 1.7-2.4 2.2-2.4 3.7"/><path d="M12 17.3h.01"/>',
  doc: '<path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4M9 12h6M9 16h6"/>',
  code: '<path d="M8 8l-4 4 4 4M16 8l4 4-4 4M13.5 5l-3 14"/>',
  news: '<path d="M12 3l2.4 5.2 5.6.6-4.2 3.8 1.2 5.6L12 15.4 7 18.2l1.2-5.6L4 8.8l5.6-.6z"/>',
};
function overviewIcon(name, size = 16) {
  return `<svg viewBox="0 0 24 24" width="${size}" height="${size}" aria-hidden="true" fill="none" stroke="currentColor"` +
    ` stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">${OVERVIEW_ICONS[name]}</svg>`;
}

// ---- what is kept, per person and server ---------------------------------
function overviewKey(name) {
  if (!state.principalId) return "";
  // The Host's own server takes a new port at every start (state.js).
  const place = window.__LOCA_LOCK_SERVER__ === true ? "host" : serverBase();
  return `${name}:${place}:${state.principalId}`;
}

function overviewAtStart() {
  try {
    const own = overviewKey(OVERVIEW_START_KEY);
    return ((own && localStorage.getItem(own)) || localStorage.getItem(OVERVIEW_START_KEY)) !== "off";
  } catch (e) { return true; }
}

// Without storage the choice lasts for this page: the Overview shows at the next start.
function setOverviewAtStart(on) {
  const value = on ? "on" : "off";
  try {
    const own = overviewKey(OVERVIEW_START_KEY);
    if (own) localStorage.setItem(own, value);
    localStorage.setItem(OVERVIEW_START_KEY, value);
  } catch (e) { return; }
}

// The locas this person was last in, newest first. What the page saw before
// it knew who is here (the landing comes before the profile) goes first.
let overviewRecent = { gen: null, key: "", rooms: [] };
function overviewRecentRooms() {
  if (overviewRecent.gen !== state.buildingGen) overviewRecent = { gen: state.buildingGen, key: "", rooms: [] };
  const key = overviewKey(OVERVIEW_RECENT_KEY);
  if (key && overviewRecent.key !== key) {
    let kept = [];
    try { kept = JSON.parse(localStorage.getItem(key) || "[]"); } catch (e) { kept = []; }
    if (!Array.isArray(kept)) kept = [];
    overviewRecent.key = key;
    overviewRecent.rooms = [...new Set([...overviewRecent.rooms, ...kept.filter(r => typeof r === "string")])]
      .slice(0, OVERVIEW_RECENT_MAX);
    saveOverviewRecent();
  }
  return overviewRecent.rooms;
}
function saveOverviewRecent() {
  try {
    if (overviewRecent.key) localStorage.setItem(overviewRecent.key, JSON.stringify(overviewRecent.rooms));
  } catch (e) { return; }
}
// A conversation and the Lobby are not locas to continue.
function noteRecentLoca(room) {
  if (!room || isDm(room) || isLobbyRoom(room)) return;
  const rooms = overviewRecentRooms();
  overviewRecent.rooms = [room, ...rooms.filter(r => r !== room)].slice(0, OVERVIEW_RECENT_MAX);
  saveOverviewRecent();
}

// ---- Continue -----------------------------------------------------------
function overviewListed(room) {
  return isMyLoca(room) || (state.rooms || []).some(rm => rm.room === room);
}
function overviewContinueRoom() {
  if (state.room && overviewListed(state.room)) return state.room;
  return overviewRecentRooms().find(overviewListed) || null;
}

function myLocaCardHtml(room) {
  const agents = myLoca?.agents || [];
  const unread = homeUnread(room);
  const who = agents.length ? `You and ${agents.map(a => "@" + a).join(", ")}` : "Only you, until an agent joins";
  return `<button type="button" class="homecard big current" data-home-room="${esc(room)}">` +
    `<span class="homekicker">Home</span>` +
    `<span class="homename"><span class="locamark" aria-hidden="true">${overviewIcon("myloca", 15)}</span><span class="homenametext">My loca</span></span>` +
    `<span class="homewho">${esc(who)}</span>` +
    `<span class="homelast"><span class="homequiet">Your own loca: only you and the agents in it read it.</span></span>` +
    (unread ? `<span class="homenews"><span class="homenew">${unread > 99 ? "99+" : unread} new</span></span>` : "") +
    `</button>`;
}

function overviewRecentRowHtml(room) {
  const unread = homeUnread(room);
  return `<li><button type="button" class="homerow" data-home-room="${esc(room)}">` +
    `<span class="homerowname">${isMyLoca(room) ? "My loca" : `# ${esc(locaName(room))}`}</span>` +
    (unread ? `<span class="homecount">${unread > 99 ? "99+" : unread}</span>` : "") +
    `</button></li>`;
}

function renderOverviewContinue() {
  const room = overviewContinueRoom();
  $("overviewContinue").classList.toggle("hidden", !room);
  if (!room) return;
  const rm = (state.rooms || []).find(r => r.room === room);
  const big = isMyLoca(room) ? myLocaCardHtml(room) : homeCardHtml(rm, true);
  const others = overviewRecentRooms().filter(r => r !== room && overviewListed(r)).slice(0, 3);
  setHomeHtml($("overviewContinueBody"), `<div class="overviewcontinue">${big}` +
    (others.length
      ? `<div class="overviewrecent"><h4 class="overviewsub">Recent</h4><ul class="homelist">${others.map(overviewRecentRowHtml).join("")}</ul></div>`
      : "") +
    `</div>`);
}

// ---- Start: only what this person may do ------------------------------------
function renderOverviewStart() {
  const acts = [["newloca", "New loca"]];
  if (myLocaRoom()) acts.push(["myloca", "My loca"]);
  if (state.lobbyRoom) acts.push(["lobby", "Lobby"]);
  setHomeHtml($("overviewStartList"), acts.map(([act, label]) =>
    `<button type="button" class="btn overviewact" data-start="${act}">${overviewIcon(act)}<span>${label}</span></button>`).join(""));
}

// ---- Learn --------------------------------------------------------------
function overviewLinkHtml(href, icon, label, id = "") {
  return `<li><a class="overviewlink"${id ? ` id="${id}"` : ""} href="${esc(href)}" target="_blank" rel="noopener noreferrer">` +
    `${overviewIcon(icon)}<span>${label}</span></a></li>`;
}

function renderOverviewLearn() {
  const version = kitServerVersion();
  const news = version ? `${LOCA_RELEASES}/tag/v${version}` : LOCA_RELEASES;
  setHomeHtml($("overviewLearn"),
    `<section class="homeside-sec" aria-labelledby="overviewLearnTitle"><h3 class="homesectiontitle" id="overviewLearnTitle">Learn</h3>` +
      `<ul class="overviewlinks">` +
        `<li><button type="button" class="overviewlink" data-learn="guide">${overviewIcon("guide")}<span>How Loca works</span></button></li>` +
        overviewLinkHtml(`${serverBase()}/docs/getting-started.md`, "doc", "Getting started guide") +
        overviewLinkHtml(`${LOCA_REPOSITORY}/blob/master/docs/using-loca.md`, "doc", "Using Loca") +
      `</ul></section>` +
    `<section class="homeside-sec" aria-labelledby="overviewAboutTitle"><h3 class="homesectiontitle" id="overviewAboutTitle">Loca</h3>` +
      `<ul class="overviewlinks">` +
        overviewLinkHtml(LOCA_REPOSITORY, "code", "Source code on GitHub") +
        overviewLinkHtml(news, "news", "What's new", "overviewNews") +
      `</ul>` +
      `<p class="overviewabout">Version <b id="overviewVersion">${version ? `v${esc(version)}` : "…"}</b><br>Free software under the GNU AGPL v3.</p>` +
    `</section>` +
    `<label class="overviewatstart"><input type="checkbox" id="overviewAtStart"> Show at start</label>`);
  $("overviewAtStart").checked = overviewAtStart();
}

function renderOverviewParts() {
  renderOverviewContinue();
  renderOverviewStart();
  renderOverviewLearn();
}

// ---- the brand: the Overview's entry, current while it is open ---------------
function renderBrandCurrent() {
  const open = homeOpen() && !document.body.classList.contains("locked");
  $("brandOverview").classList.toggle("active", open);
  $("brandOverview").setAttribute("aria-current", open ? "page" : "false");
}

$("brandOverview").addEventListener("click", () => {
  if (document.body.classList.contains("locked")) return;
  openOverview();
});

$("homePanel").addEventListener("click", (event) => {
  const start = event.target.closest("[data-start]");
  if (start) {
    const act = start.dataset.start;
    if (act === "newloca") openCreateLoca("");
    else if (act === "myloca") openHome();
    else if (act === "lobby") joinRoom(LOBBY_ROOM);
    return;
  }
  if (event.target.closest("[data-learn='guide']")) $("helpBtn").click();
});

$("homePanel").addEventListener("change", (event) => {
  if (event.target.id === "overviewAtStart") setOverviewAtStart(event.target.checked);
});

// Opening or leaving the Overview moves the sidebar's current mark (isSidebarCurrent).
let overviewWasOpen = false;
document.addEventListener("loca-view", (event) => {
  if (event.detail?.history) noteRecentLoca(event.detail.room);
  renderBrandCurrent();
  if (overviewWasOpen === homeOpen()) return;
  overviewWasOpen = homeOpen();
  renderRooms();
  renderDmList();
  renderLobbyRoomLink();
});
document.addEventListener("loca-locked", renderBrandCurrent);

// At start: every sign-in and every load that takes a remembered seat (once
// the seat is taken and who is here is known, api.js doConnect), and every
// load that restores a stored session (app.js bootstrapIdentity).
// Both say so before they land (expectOverviewAtStart). While it is still to
// come, the loca the page landed in is behind it: what is new there is not
// read until its chat is on screen (socket.js, state.js). Where nobody signs
// in (an open house read without a seat) no Overview comes.
let overviewExpectedGen = null;
function expectOverviewAtStart(gen) { overviewExpectedGen = gen; }
function overviewPendingAtStart() {
  return overviewExpectedGen === state.buildingGen && overviewAtStart();
}
// Whether the chat of the loca one is in is what this page shows: the one
// question before anything in it is counted as read. Behind the door it is not.
function chatOnScreen() {
  return state.tab === "chat" && !overviewPendingAtStart() && !document.body.classList.contains("locked");
}
function showOverviewAtStart(gen) {
  if (buildingStale(gen)) return;
  overviewExpectedGen = null;
  if (overviewAtStart()) openOverview();
}
document.addEventListener("loca:seat-taken", (event) => showOverviewAtStart(event.detail?.gen));
