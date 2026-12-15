"use strict";
// My loca, the room behind Home: the person's own loca opens through the shared chat, socket and composer.
let myLoca = null;
let myLocaRead = null;
let myLocaNone = false;
let myLocaGen = state.buildingGen;

// Home's own first tab, shown only in my loca (renderHomeLink). It is no
// extension's (`data-core`, as Files): extensions.js leaves it alone.
(function buildOverviewTab() {
  const tab = document.createElement("button");
  tab.className = "tab hidden";
  tab.id = "tabOverview";
  tab.type = "button";
  tab.dataset.tab = "home";
  tab.dataset.core = "1";
  tab.setAttribute("role", "tab");
  tab.setAttribute("aria-selected", "false");
  tab.setAttribute("aria-controls", "homePanel");
  tab.textContent = "Overview";
  $("tabChat").before(tab);
  tab.addEventListener("click", () => switchTab("home"));
})();

function isMyLoca(room) { return myLocaGen === state.buildingGen && !!myLoca && room === myLoca.room; }
// The room Home opens, once it is known for whoever is signed in now.
function myLocaRoom() { return myLocaGen === state.buildingGen && myLoca ? myLoca.room : null; }

function myLocaWhoText() {
  const agents = myLoca?.agents || [];
  return agents.length
    ? `Private · only you and ${agents.map(a => "@" + a).join(", ")} read this.`
    : "Only you read this. No agents yet: accept an agent's coworker request to bring it here.";
}

// In my loca the tab bar is Home's: Overview first, and Chat is called My loca.
// The Home entry is current on every tab of it, and on the Overview alone.
function renderHomeLink() {
  const mine = isMyLoca(state.room);
  const active = state.tab === "home" || (mine && !isBuildingView());
  $("tabOverview").classList.toggle("hidden", !mine);
  $("tabChat").textContent = mine ? "My loca" : "Chat";
  $("homeLink").classList.toggle("active", active);
  $("homeLink").setAttribute("aria-current", active ? "page" : "false");
}

// Room refresh reads the entry; a failed read is retried by the next refresh.
function ensureMyLoca() {
  const gen = state.buildingGen;
  if (myLocaGen !== gen) clearMyLoca();
  if (myLocaNone) return Promise.resolve();
  if (myLocaRead?.gen === gen) return myLocaRead.promise;
  const read = loadMyLoca(gen).catch(error => {
    if (!buildingStale(gen)) console.warn("my loca: could not read its entry; retrying on refresh", error);
  }).finally(() => { if (myLocaRead?.promise === read) myLocaRead = null; });
  myLocaRead = { gen, promise: read };
  return read;
}

async function loadMyLoca(gen) {
  const r = await requestJson("GET", "/profile?my_loca=true");
  if (buildingStale(gen)) return;
  if (r.status === 401) return;
  if (!r.ok) throw new Error(`profile returned ${r.status}`);
  const profile = await r.json();
  if (buildingStale(gen)) return;
  // A transient store failure can return null; it cannot turn a known personal room into a pair.
  if (profile.my_loca) myLoca = profile.my_loca;
  myLocaNone = !myLoca && profile.principal?.kind === "agent";
  renderHomeLink();
  if (isMyLoca(state.room)) {
    if (!isBuildingView()) $("curRoom").textContent = roomLabel(state.room);
    renderDmBar();
  }
}

document.addEventListener("loca-view", renderHomeLink);
document.addEventListener("loca-building-cleared", clearMyLoca);

// No metadata or pending read crosses an account or Building change.
function clearMyLoca() {
  myLocaGen = state.buildingGen;
  myLoca = null;
  myLocaRead = null;
  myLocaNone = false;
  renderHomeLink();
}
