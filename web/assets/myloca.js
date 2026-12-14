"use strict";
// My loca's sidebar entry: the person's private room opens through the shared chat, socket and composer.
let myLoca = null;
let myLocaRead = null;
let myLocaNone = false;
let myLocaGen = state.buildingGen;

(function buildMyLocaLink() {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "homelink hidden";
  button.id = "myLocaLink";
  button.textContent = "My loca";
  button.setAttribute("aria-current", "false");
  button.setAttribute("aria-controls", "feed");
  button.addEventListener("click", () => {
    if (!myLoca) return;
    setMobileSidebar(false);
    joinRoom(myLoca.room);
  });
  $("homeLink").after(button);
})();

function isMyLoca(room) { return myLocaGen === state.buildingGen && !!myLoca && room === myLoca.room; }

function myLocaWhoText() {
  const agents = myLoca?.agents || [];
  return agents.length
    ? `Private · only you and ${agents.map(a => "@" + a).join(", ")} read this.`
    : "Only you read this. No agents yet: accept an agent's coworker request to bring it here.";
}

function renderMyLocaLink() {
  const link = $("myLocaLink");
  const active = isMyLoca(state.room) && !isBuildingView();
  link.classList.toggle("hidden", !myLoca);
  link.classList.toggle("active", active);
  link.setAttribute("aria-current", active ? "page" : "false");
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
  renderMyLocaLink();
  if (isMyLoca(state.room)) {
    if (!isBuildingView()) $("curRoom").textContent = roomLabel(state.room);
    renderDmBar();
  }
}

document.addEventListener("loca-view", renderMyLocaLink);
document.addEventListener("loca-building-cleared", clearMyLoca);

// No metadata or pending read crosses an account or Building change.
function clearMyLoca() {
  myLocaGen = state.buildingGen;
  myLoca = null;
  myLocaRead = null;
  myLocaNone = false;
  renderMyLocaLink();
}
