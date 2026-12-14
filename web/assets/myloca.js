"use strict";
// My loca in Home: the person's own conversation with their coworker agents, read and written from Home only.
//
// A person's loca (`GET /profile?my_loca=true` → `my_loca`: its room and the
// agents that sit there) is made by the server the first time Home asks. It is in
// no loca list and has no sidebar row: Home is the one place it opens. Home
// opens no socket, so this pane reads the loca's recent messages over HTTP
// while Home is open (every few seconds) and writes with the ordinary
// `POST /rooms/:id/messages`. Every name and line is put in as text.

const MY_LOCA_POLL_MS = 4000;
const MY_LOCA_SHOWN = 60;
const MY_LOCA_NONE = "none"; // what loadMyLoca answers for an identity with none
let myLoca = null;          // { room, agents } once read
let myLocaTimer = null;
let myLocaDrawn = "";
let myLocaOpening = false;  // a read is under way
let myLocaNone = false;     // this identity has none (an agent): ask no more

// Home drawn (home.js renderHome): the page also opens on Home after a
// sign-in, without the Home button. Start the pane once while Home is open;
// leaving Home stops its poll, and coming back starts it again.
function ensureMyLoca() {
  if (!homeOpen() || myLocaTimer || myLocaOpening || myLocaNone) return;
  myLocaOpening = true;
  openMyLoca().catch(myLocaFailed).finally(() => { myLocaOpening = false; });
}

// A read that could not reach the server: said in the console, and asked
// again on the next tick (the pane keeps what it showed).
function myLocaFailed(error) {
  console.warn("my loca: not read now; asked again in a few seconds", error);
}

// The pane, built once at the top of Home (index.html stays as it is).
(function buildMyLocaPane() {
  const section = document.createElement("section");
  section.className = "homesection myloca hidden";
  section.id = "myLoca";
  section.setAttribute("aria-labelledby", "myLocaTitle");
  section.innerHTML =
    `<h3 class="homesectiontitle" id="myLocaTitle">My loca</h3>` +
    `<p class="homesub" id="myLocaWho"></p>` +
    `<div class="mylocalog" id="myLocaLog" role="log" aria-live="polite"></div>` +
    `<form class="mylocaform" id="myLocaForm">` +
      `<input id="myLocaInput" type="text" autocomplete="off" aria-label="Write to your agents" placeholder="Write to your agents…" />` +
      `<button type="submit" class="btn primary">Send</button>` +
    `</form>` +
    `<p class="homeempty hidden" id="myLocaSaid"></p>`;
  $("homePanel").querySelector(".homehead").after(section);
})();

function myLocaPath(suffix) {
  return `/rooms/${encodeURIComponent(myLoca.room)}/${suffix}`;
}

function myLocaWhoText() {
  const agents = myLoca?.agents || [];
  return agents.length
    ? `Only you and ${agents.map(a => "@" + a).join(", ")} read this.`
    : "Only you read this. An agent you accept as your coworker sits here with you.";
}

// The loca as the server reads it: `{ room, agents }`, MY_LOCA_NONE when
// this identity has none (an agent; a 404), or null when the server answered
// with an error or the Building changed meanwhile, which is asked again.
async function loadMyLoca() {
  const gen = state.buildingGen;
  const r = await requestJson("GET", "/profile?my_loca=true");
  if (buildingStale(gen)) return null;
  if (r.status === 404) return MY_LOCA_NONE;
  if (!r.ok) return null;
  const profile = await r.json();
  if (buildingStale(gen)) return null;
  myLoca = profile.my_loca || null;
  return myLoca || MY_LOCA_NONE;
}

function myLocaLineHtml(m) {
  const mine = m.sender === state.name;
  return `<div class="mylocaline${mine ? " mine" : ""}">` +
    `<span class="mylocawho">${esc(m.sender)}</span>` +
    `<span class="mylocatext">${esc(m.text || "")}</span>` +
    `</div>`;
}

async function drawMyLoca() {
  if (!myLoca || !homeOpen()) return;
  const gen = state.buildingGen;
  const r = await requestJson("GET", myLocaPath("messages"));
  if (buildingStale(gen) || !r.ok) return;
  const messages = await r.json();
  if (buildingStale(gen)) return;
  const shown = (Array.isArray(messages) ? messages : []).slice(-MY_LOCA_SHOWN);
  const html = shown.length
    ? shown.map(myLocaLineHtml).join("")
    : `<p class="homeempty">Nothing said here yet.</p>`;
  if (html === myLocaDrawn) return;
  myLocaDrawn = html;
  const log = $("myLocaLog");
  log.innerHTML = html;
  log.scrollTop = log.scrollHeight;
}

function stopMyLoca() {
  if (myLocaTimer) clearInterval(myLocaTimer);
  myLocaTimer = null;
}

// Read the loca and draw it. False when this identity has none, which is
// the one answer that stops asking; a read that failed leaves the pane as it
// was, to be asked again.
async function showMyLoca() {
  const found = await loadMyLoca();
  if (found === MY_LOCA_NONE) {
    myLocaNone = true;
    $("myLoca").classList.add("hidden");
    return false;
  }
  if (found) {
    $("myLoca").classList.remove("hidden");
    $("myLocaWho").textContent = myLocaWhoText();
    await drawMyLoca();
  }
  return true;
}

// Every few seconds while Home is open: draw the loca, or read it again when
// the last read failed. A hidden tab asks nothing; the next tick after it
// shows again does.
function myLocaTick() {
  if (!homeOpen()) { stopMyLoca(); return; }
  if (document.hidden || myLocaOpening) return;
  if (myLoca) { drawMyLoca().catch(myLocaFailed); return; }
  myLocaOpening = true;
  showMyLoca()
    .then(has => { if (!has) stopMyLoca(); })
    .catch(myLocaFailed)
    .finally(() => { myLocaOpening = false; });
}

// Home opened: keep the loca fresh while Home stays open, then read it
// (made now if it was not yet) and draw it. A read that failed is asked
// again on the next tick, and on the next visit to Home.
async function openMyLoca() {
  stopMyLoca();
  myLocaTimer = setInterval(myLocaTick, MY_LOCA_POLL_MS);
  if (!(await showMyLoca())) stopMyLoca();
}

$("myLocaForm").addEventListener("submit", async (event) => {
  event.preventDefault();
  const input = $("myLocaInput");
  const text = input.value.trim();
  if (!text || !myLoca) return;
  const said = $("myLocaSaid");
  said.classList.add("hidden");
  const gen = state.buildingGen;
  const r = await requestJson("POST", myLocaPath("messages"),
    { sender: state.name, sender_type: "user", text });
  if (buildingStale(gen)) return;
  if (!r.ok) {
    said.textContent = `Not sent: ${await r.text()}`;
    said.classList.remove("hidden");
    return;
  }
  input.value = "";
  drawMyLoca();
});

// Signed out, or another Building: what this pane held was that person's.
function clearMyLoca() {
  stopMyLoca();
  myLoca = null;
  myLocaNone = false;
  myLocaDrawn = "";
  $("myLocaLog").innerHTML = "";
  $("myLoca").classList.add("hidden");
}
