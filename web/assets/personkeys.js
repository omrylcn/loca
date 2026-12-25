"use strict";
// A person's key, given by the Master: the same person, a new key. Two ways
// in, one operation (POST /people/:principal_id/keys): People, a row's ⋯ ›
// New key…, and the key desk's generator when the name typed is someone's
// already ("The same person? Give them a new key."). The key comes back once
// and lives only in the slot it is shown in (#peopleKeyIssued, #keyIssued),
// never in `state`. The key desk itself (keys.js) shows the ledger and the
// generator; this file is everything about giving one person a new key.

// ---- The name typed is someone's already -----------------------------------
// The generator never makes a second identity by accident. As the Master
// types, the name is checked against the people this page already lists;
// the server confirms on Generate (409 with `same_person`). The same person
// gets a new key (openNewKey); someone else needs another name.
let keySame = null;   // the person the question under the form is about

function samePersonTyped(name) {
  const folded = name.trim().toLowerCase();
  if (!folded) return null;
  const listed = [...(state.ranks || []), ...(state.people || [])];
  const found = listed.find(p => String(p.name || "").toLowerCase() === folded);
  if (!found?.principal_id) return null;
  return {
    principal_id: found.principal_id, name: found.name, full_name: found.full_name || "",
    kind: found.kind === "agent" ? "agent" : "human", role: found.role || "member", suspended: !!found.suspended,
  };
}

function samePersonHtml(same) {
  const who = same.full_name ? `<bdi>${esc(same.full_name)}</bdi>` : (same.kind === "agent" ? "an agent here" : "someone here");
  const head = `<b class="keyfor">@${esc(same.name)} is already ${who}.</b>`;
  if (same.role === "master") return `<div class="newkey samperson" role="alert">${head}<span class="keydim">That is your own name. Choose another username.</span></div>`;
  if (same.suspended) {
    return `<div class="newkey samperson" role="alert">${head}<span class="keydim">They are suspended. Resume them under Members first, then give them a new key there. Someone else? Choose another username.</span></div>`;
  }
  const ask = same.kind === "agent"
    ? "The same agent? Give it a new key. Another agent? Choose another name."
    : "The same person? Give them a new key. Someone else? Choose another username.";
  return `<div class="newkey samperson" role="alert">${head}<span class="keydim">${ask}</span>` +
    `<span class="newkeyacts"><button type="button" class="btn primary" data-same-newkey>Give @${esc(same.name)} a new key</button></span></div>`;
}

function askSamePerson(same) {
  keySame = same;
  newKey = null;
  showIssued(samePersonHtml(same));
}

// Checked on every keystroke against the lists the page holds. A question
// it put up goes when the name no longer matches; a key shown once stays.
// A key shown once stays until "I've sent it": typing or generating never
// takes it off the screen, and says so.
function keyStillShown() {
  const box = $("keyIssued");
  if (!box?.querySelector(".keysecret")) return false;
  if (!box.querySelector(".keywait")) {
    box.querySelector(".keydone")?.insertAdjacentHTML("afterbegin",
      `<span class="keydim keywait" role="status">Send this key first, then press “I've sent it”: it is shown only once.</span>`);
  }
  return true;
}

function checkTypedName() {
  if (!["smaster", "member"].includes($("keyKind")?.value) || keyStillShown()) return;
  const same = samePersonTyped($("keyName").value);
  if (same) { if (keySame?.principal_id !== same.principal_id) askSamePerson(same); return; }
  if (keySame) {
    keySame = null;
    const box = $("keyIssued");
    box.innerHTML = "";
    box.classList.add("hidden");
  }
}

// Copy the key shown once beside the Copy that was pressed.
async function copyShownKey(event) {
  const button = event.target.closest("[data-key-copy]");
  if (!button) return false;
  const code = button.closest(".keysecret")?.querySelector("code");
  button.textContent = await copyText(code?.textContent || "", code) ? "Copied" : "Selected — press Ctrl+C";
  return true;
}

// ---- A new key for a person (the Master) -----------------------------------
// One operation, POST /people/:principal_id/keys: the same person, a new key.
// Asked under the person's row in People (its ⋯ › New key), and in the key
// desk when the name typed is someone's already. Ending the person's other
// keys is a choice in the question itself, on by default, with what it does
// in one sentence; the key comes back once, with what ended.
let newKey = null;   // { id, name, card, kind, role, where, gen, end, busy, error }

function openNewKey(person, where) {
  forgetShownKeys();
  newKey = {
    id: person.principal_id, name: person.name || person.display_name, card: cardOf(person),
    kind: person.kind === "agent" ? "agent" : "human", role: person.role || "member",
    where, gen: state.buildingGen, end: true, busy: false, error: "",
  };
  drawNewKey();
}

// "1 key", "2 sessions".
function counted(n, noun) {
  return `${n} ${noun}${n === 1 ? "" : "s"}`;
}

function newKeyOpen(where, id) {
  const k = newKey;
  return !!k && k.gen === state.buildingGen && k.where === where && (id === undefined || k.id === id);
}

function closeNewKey() {
  const where = newKey?.where;
  newKey = null;
  if (where === "keys") { const box = $("keyIssued"); box.innerHTML = ""; box.classList.add("hidden"); }
  else renderPeople();
}

// An agent's seats come back by themselves only while the fresh invitations
// are owed to its Lobby line: the server's invite delivery window
// (INVITE_DELIVERY_WINDOW_MS). A person's browser has no such limit: a
// session taken with the new key enters every seat.
const AGENT_SEATS_BACK = "If whoever runs it puts the new key in and restarts it within 24 hours, it takes its seats back by itself; after that, call it into each loca again.";

// Where the person uses the key: the same place they used the one they lost.
function newKeyUseHtml(k) {
  if (k.kind === "agent") {
    return `On the agent's machine run <code>connect.sh setup ${esc(serverBase() || window.location.origin)} ${esc(k.name)}</code> and give it this key, ` +
      (k.end ? `then restart that agent's runtime. ${AGENT_SEATS_BACK}` : "then restart that agent's runtime: its seats come back to it over the Lobby.");
  }
  if (k.role === "smaster") return "They choose Smaster at sign-in and paste it.";
  return "They sign in with it where they used their old key; their seats come back to them.";
}

function newKeyShownHtml(k, r) {
  const replaced = r.invites_replaced ? `, and ${counted(r.invites_replaced, "seat invitation")} replaced` : "";
  const ended = k.end
    ? `${counted(r.keys_ended, "key")} and ${counted(r.sessions_ended, "session")} ended${replaced}.`
    : "Their other keys still work.";
  return keyShownOnceHtml(r.secret, `New key for ${personLabelHtml(k.name, k.card)}`,
    `${esc(ended)} They were told in their notifications. ${newKeyUseHtml(k)}`);
}

function newKeyHtml() {
  const k = newKey;
  const who = personLabelHtml(k.name, k.card);
  const replaced = `Every other key of @${esc(k.name)} stops working now, anyone signed in with one is signed out, and their seat invitations are replaced: an old one opens nothing`;
  const what = !k.end ? "Their other keys keep working."
    : k.kind === "agent" ? `${replaced}. ${AGENT_SEATS_BACK}`
    : `${replaced}, and the new key brings their seats back.`;
  return `<div class="newkey" role="group" aria-label="New key for ${esc(k.name)}">` +
    `<b class="newkeyhead">New key for ${who}</b>` +
    `<label class="newkeyend"><input type="checkbox" data-newkey-end${k.end ? " checked" : ""} /> End their other keys</label>` +
    `<small class="newkeywhat">${what} Their name, floors, seats and conversations stay; they are told in their notifications.</small>` +
    (k.error ? `<span class="bad" role="alert">No key was given: ${esc(k.error)}</span>` : "") +
    `<span class="newkeyacts"><button type="button" class="btn" data-newkey-cancel>Cancel</button>` +
    `<button type="button" class="btn ${k.end ? "danger" : "primary"}" data-newkey-give${k.busy ? " disabled" : ""}>` +
    `${k.end ? "End other keys, give new key" : "Give new key"}</button></span></div>`;
}

// The question under a People row (renderPeople), or nothing.
function newKeyRowHtml(principalId) {
  return principalId && newKeyOpen("people", principalId) ? `<div class="newkeybox">${newKeyHtml()}</div>` : "";
}

function drawNewKey() {
  if (!newKey) return;
  if (newKey.where === "keys") showIssued(newKeyHtml());
  else renderPeople();
}

async function giveNewKey() {
  const k = newKey;
  if (!k || k.busy) return;
  const gen = state.buildingGen;
  k.busy = true; k.error = "";
  drawNewKey();
  let given = null;
  try {
    const r = await requestJson("POST", `/people/${encodeURIComponent(k.id)}/keys`, { revoke_others: k.end });
    if (buildingStale(gen) || newKey !== k) return;
    if (r.ok) given = await r.json();
    else k.error = (await r.text().catch(() => "")) || `error ${r.status}`;
  } catch (e) {
    k.error = "the server did not answer. Look at the key ledger before trying again.";
  }
  if (buildingStale(gen) || newKey !== k) return;
  k.busy = false;
  if (!given) { drawNewKey(); return; }
  // The question closes; the key is written once into its slot, and nowhere else.
  newKey = null;
  if (k.where === "keys") showIssued(`<div class="keyissued newkey">${newKeyShownHtml(k, given)}</div>`);
  else {
    const box = $("peopleKeyIssued");
    box.innerHTML = newKeyShownHtml(k, given);
    box.classList.remove("hidden");
    renderPeople();
  }
  fetchKeyLedger();
}

// The question's own controls, wherever it is drawn.
function newKeyClick(event, where) {
  if (newKey?.where !== where) return false;
  if (event.target.closest("[data-newkey-cancel]")) { closeNewKey(); return true; }
  if (event.target.closest("[data-newkey-give]")) { giveNewKey(); return true; }
  return false;
}
function newKeyChange(event) {
  if (!event.target.matches("[data-newkey-end]") || !newKey) return;
  newKey.end = event.target.checked;
  drawNewKey();
}

$("peopleKeyIssued").addEventListener("click", async (event) => {
  if (await copyShownKey(event)) return;
  if (event.target.closest("[data-key-done]")) forgetShownKeys();
});

// The generator's "same person?" answered yes: give that person a new key.
// `null` when no such question is open.
function takeSamePerson() {
  const same = keySame;
  keySame = null;
  return same;
}

// The question closes without a word: a tab switch, a sign-out.
function dropNewKeyQuestion() {
  newKey = null;
}
// Signing out, or someone else signing in, clears the Building (app.js).
document.addEventListener("loca-building-cleared", dropNewKeyQuestion);
// Leaving a Building tab does too (keys.js setBuildingTab).
document.addEventListener("loca-building-tab-left", dropNewKeyQuestion);
