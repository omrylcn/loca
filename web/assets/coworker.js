"use strict";
// The coworker relation in the page: the person card's Coworker section, and Accept or Decline on a request's notice.
//
// An agent names its human from its kit; the named person hears it as a
// Building notice from Loca whose `action` is `coworker-request`, drawn here
// with Accept and Decline while the request waits (personemail.js
// `notifActionHtml` hands that notice over). The person card draws its
// sections through personsections.js, which asks this file for the
// Coworker one: it reads `GET /people/:id/coworker` when the card shows
// someone new and draws the section above the floors. Every name is put in
// as text. Recording the relation restricts nothing in the page. The Master
// also gets, on an agent's card, the floor card's add row to set its
// coworker directly (PUT /people/:id/coworker): an agent paused on a floor
// works there again once it has its coworker there.

// What a request's notice says once it no longer waits, by the state the
// server gives it (hub/coworkers.rs `notice_state`).
const COWORKER_NOTICE_DONE = {
  accepted: "You accepted: you are its coworker.",
  declined: "You declined.",
  declined_by_master: "You accepted, and the Master declined it: its coworker is unchanged.",
  closed: "This request is closed.",
  // While the coworker rules are on, a new coworker waits for the Master.
  awaiting_master: "You accepted. While the coworker rules are on, the Master approves a new coworker.",
};
// The same, to the Master, who approves rather than accepts.
const COWORKER_NOTICE_DONE_MASTER = {
  accepted: "The new coworker took effect.",
  // By the human, or by the Master before the server told the two apart.
  declined: "This request was declined: its coworker is unchanged.",
  declined_by_master: "You declined: its coworker is unchanged.",
};

// The notice's part under its body: the two answers while it waits, a line
// after. Nothing in it comes from a name.
function coworkerNoticeHtml(notice) {
  const request = notice.coworker_request;
  if (!request) return "";
  // The Master answers a change that waits for it (the human accepted).
  const masterAnswers = request.state === "awaiting_master" && state.profile?.building_role === "master";
  if (request.state !== "pending" && !masterAnswers) {
    // `said`: the server's own sentence for a button that came too late.
    const master = state.profile?.building_role === "master";
    const done = request.said || (master && COWORKER_NOTICE_DONE_MASTER[request.state])
      || COWORKER_NOTICE_DONE[request.state] || COWORKER_NOTICE_DONE.closed;
    return `<p class="notifcoworker done">${esc(done)}</p>`;
  }
  const id = Number(request.id);
  return `<div class="notifcoworker"><button type="button" class="btn primary" data-coworker-answer="accept" data-coworker-request="${id}">Accept</button>` +
    `<button type="button" class="btn" data-coworker-answer="decline" data-coworker-request="${id}">Decline</button>` +
    `<span class="notifcoworkererr" role="alert"></span></div>`;
}

// Answer a request from its notice; the notice then shows where it stands.
let coworkerAnswering = false;
async function answerCoworkerRequest(button) {
  if (coworkerAnswering) return;
  const id = Number(button.dataset.coworkerRequest);
  const verb = button.dataset.coworkerAnswer === "accept" ? "accept" : "decline";
  const row = button.closest(".notifcoworker");
  const said = row?.querySelector(".notifcoworkererr");
  const gen = state.buildingGen;
  coworkerAnswering = true;
  row?.querySelectorAll("button").forEach(b => { b.disabled = true; });
  try {
    const response = await requestJson("POST", `/coworker-requests/${id}/${verb}`);
    if (buildingStale(gen)) return;
    const notice = (state.notif.items || []).find(x => Number(x.coworker_request?.id) === id);
    if (response.ok || response.status === 404) {
      // 404: answered elsewhere, replaced or ended meanwhile; it waits no more.
      // Answered, the notice shows the state the answer says.
      const answered = response.ok ? (await response.json()).state : "closed";
      if (notice) notice.coworker_request.state = answered;
      renderNotifPanel();
      if (coworkerCardId) renderPersonCardCoworker(coworkerCardId, true);
      return;
    }
    // 409: it no longer waits (answered, ended, or the switch went off and
    // the accept was recorded); the server says how, and the notice keeps it.
    if (response.status === 409 && notice) {
      const text = await response.text();
      // The agent's Outbox is on: the request still waits, and the server
      // says what comes first; its buttons stay.
      if (/Outbox is on/i.test(text)) { if (said) said.textContent = text; return; }
      notice.coworker_request.state = "closed";
      notice.coworker_request.said = text;
      renderNotifPanel();
      return;
    }
    if (said) said.textContent = (await response.text()) || "Could not answer. Try again.";
  } catch (error) {
    if (!buildingStale(gen) && said) said.textContent = "Could not reach the Building. Try again.";
  } finally {
    coworkerAnswering = false;
    if (!buildingStale(gen)) row?.querySelectorAll("button").forEach(b => { b.disabled = false; });
  }
}
document.addEventListener("click", (event) => {
  const button = event.target.closest("[data-coworker-answer]");
  if (button) answerCoworkerRequest(button);
});

// ---- The person card's Coworker section ---------------------------------
let coworkerCardKey = "";
let coworkerCardId = null;
let coworkerCardSequence = 0;

function coworkerCardSlot() {
  let slot = $("personCardCoworker");
  if (!slot) {
    slot = document.createElement("div");
    slot.id = "personCardCoworker";
    slot.className = "personcardcoworker";
    $("personCardBody").before(slot);
  }
  return slot;
}

// `person`: the principal the server named for the row, whose card its name
// opens (personref.js); none for the Master's line.
function coworkerRow(text, note, person = null) {
  const row = document.createElement("div");
  row.className = "grpmember";
  const name = document.createElement("span");
  name.className = "pname";
  const bold = document.createElement("b");
  bold.innerHTML = person ? personRefHtml(person.principal_id, person.name, esc(text)) : esc(text);
  name.append(bold);
  if (note) {
    const kind = document.createElement("span");
    kind.className = "pkind";
    kind.textContent = note;
    name.append(kind);
  }
  row.append(name);
  return row;
}

function coworkerSection(title, rows, empty) {
  const head = document.createElement("div");
  head.className = "extsectionhead";
  head.textContent = title;
  const list = document.createElement("div");
  list.className = "grpmembers";
  if (rows.length) list.append(...rows);
  else {
    const none = document.createElement("div");
    none.className = "bbempty";
    none.textContent = empty;
    list.append(none);
  }
  return [head, list];
}

// What the card shows: for an agent, its coworker (a person, or the Master)
// and, to its two sides and the Master, the request that waits; for a
// person, the agents whose coworker they are, when this viewer is given
// them (that person, the Master and the Smasters), and the requests waiting
// for them (that person and the Master).
function coworkerCardParts(view) {
  // Off, the relation decides nothing: the card does not show it. A
  // caretaker or a Master Agent has none (the rules never bind them).
  if (view.rules_on === false || view.exempt) return [];
  if (view.kind === "agent") {
    const c = view.coworker || {};
    const rows = [c.master
      ? coworkerRow("None (the Master)", "no other coworker has accepted")
      : coworkerRow(`@${c.name || ""}`, "", c)];
    if (view.pending) rows.push(coworkerRow(`@${view.pending.name || ""}`, "asked, not answered yet", view.pending));
    const parts = coworkerSection("Coworker", rows, "");
    if (state.profile?.building_role === "master") parts.push(...coworkerSetParts(view));
    return parts;
  }
  if (!Array.isArray(view.agents) && !Array.isArray(view.requests)) return [];
  const own = view.principal_id === state.principalId;
  const rows = (view.agents || []).map(a => coworkerRow(`@${a.name || ""}`, "", a));
  for (const r of view.requests || []) {
    rows.push(coworkerRow(`@${r.agent?.name || ""}`,
      own ? "asks you; answer in Notifications" : "asks them; not answered yet", r.agent));
  }
  const empty = view.master ? "Every agent has another coworker." : "No agent works with them yet.";
  const parts = coworkerSection("Agent coworkers", rows, empty);
  if (view.master && rows.length) {
    const note = document.createElement("p");
    note.className = "extnote";
    note.textContent = "The Master is the coworker of every agent with no other.";
    parts.push(note);
  }
  return parts;
}

// The Master's Set coworker row on an agent's card: a select of "None (the
// Master)", which clears a recorded coworker, then the Building's people
// (its coworker first, the one its request names next), and the button.
// Then a line for what the server said. Its coworker is chosen; while that
// is the Master, the one its request names: Set left as it opened never
// clears a coworker or drops a request. Both are offered by the names the
// card read, whether or not the Building's people are read yet.
function coworkerSetParts(view) {
  const current = view.coworker?.master ? "" : String(view.coworker?.principal_id || "");
  const pending = String(view.pending?.principal_id || "");
  const chosen = current || pending;
  const named = [current && view.coworker, pending && view.pending]
    .filter(Boolean).map(p => ({ principal_id: String(p.principal_id), name: p.name || "" }));
  const people = [...(state.ranks || []), ...(state.people || [])]
    .filter(p => p.principal_id && p.kind !== "agent" && p.role !== "master" && !p.suspended)
    .concat(named)
    .filter((p, i, all) => all.findIndex(q => q.principal_id === p.principal_id) === i)
    .sort((a, b) => String(a.name).localeCompare(String(b.name)));
  const first = id => people.findIndex(p => p.principal_id === id);
  for (const id of [pending, current]) {
    const at = first(id);
    if (at > 0) people.unshift(...people.splice(at, 1));
  }
  const row = document.createElement("div");
  row.className = "grpadd";
  const select = document.createElement("select");
  select.id = "personCardCoworkerPick";
  select.setAttribute("aria-label", `Coworker for @${view.name || ""}`);
  select.addEventListener("change", () => $("personCardCoworkerAsk")?.remove());
  const none = document.createElement("option");
  none.value = "";
  none.textContent = "None (the Master)";
  select.append(none);
  for (const p of people) {
    const option = document.createElement("option");
    option.value = p.principal_id;
    option.textContent = `@${p.name}`;
    option.selected = p.principal_id === chosen;
    select.append(option);
  }
  const button = document.createElement("button");
  button.type = "button";
  button.className = "btn primary";
  button.id = "personCardCoworkerSet";
  button.dataset.coworkerSet = view.principal_id || "";
  button.textContent = "Set coworker";
  row.append(select, button);
  const said = document.createElement("p");
  said.className = "extnote";
  said.id = "personCardCoworkerSaid";
  said.setAttribute("role", "status");
  return [row, said];
}

// While the rules are on, a new coworker leaves its agent paused on every
// floor the coworker is not on (it stays a member; the server's holds): the
// floors this viewer sees where it would be paused.
function coworkerFloorsPaused(agent, human) {
  const on = state.buildingSettings?.coworker_rules === true || cwView?.rules_on === true;
  if (!on || !human) return [];
  const has = (g, id) => (g.members || []).some(m => m.principal_id === id);
  return (state.groups || []).filter(g => has(g, agent) && !has(g, human)).map(g => g.name);
}

// Before a Set that leaves the agent paused on floors: the floors, and two
// buttons.
function coworkerAskPause(agent, paused) {
  const ask = document.createElement("div");
  ask.id = "personCardCoworkerAsk";
  const text = document.createElement("p");
  text.className = "extnote";
  text.setAttribute("role", "alert");
  text.textContent = `It will be paused on the floors ${paused.join(", ")}, where that person is not.`;
  const row = document.createElement("div");
  row.className = "grpadd";
  const go = document.createElement("button");
  go.type = "button";
  go.className = "btn primary";
  go.dataset.coworkerSet = agent;
  go.dataset.coworkerConfirmed = "1";
  go.textContent = "Set anyway";
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.className = "btn";
  cancel.textContent = "Cancel";
  cancel.addEventListener("click", () => ask.remove());
  row.append(go, cancel);
  ask.append(text, row);
  return ask;
}

let coworkerSetting = false;
async function setCoworkerFromCard(button) {
  if (coworkerSetting) return;
  const agent = button.dataset.coworkerSet;
  const select = $("personCardCoworkerPick");
  if (!agent || !select) return;
  const paused = coworkerFloorsPaused(agent, select.value);
  if (paused.length && !button.dataset.coworkerConfirmed) {
    $("personCardCoworkerAsk")?.remove();
    $("personCardCoworkerSaid")?.after(coworkerAskPause(agent, paused));
    return;
  }
  const gen = state.buildingGen;
  coworkerSetting = true;
  button.disabled = true;
  let said = "";
  try {
    const response = await requestJson("PUT", `/people/${encodeURIComponent(agent)}/coworker`,
      { principal_id: select.value || null });
    if (buildingStale(gen)) return;
    said = response.ok ? "" : (await response.text()) || "Could not set the coworker. Try again.";
  } catch (error) {
    if (buildingStale(gen)) return;
    said = "Could not reach the Building. Nothing was changed.";
  } finally {
    coworkerSetting = false;
  }
  if (said) {
    button.disabled = false;
    const line = $("personCardCoworkerSaid");
    if (line) line.textContent = said;
    return;
  }
  if (coworkerCardId) await renderPersonCardCoworker(coworkerCardId, true);
}
document.addEventListener("click", (event) => {
  const button = event.target.closest("[data-coworker-set]");
  if (button) setCoworkerFromCard(button);
});

// The Coworker section of the card that shows `id` now (personsections.js
// calls it, as registered below, each time the card is drawn): read again only when the card
// shows someone else, a new viewer or Building, or `force` (an answer
// changed it).
async function renderPersonCardCoworker(id, force = false) {
  const key = id ? `${state.buildingGen}|${state.principalId}|${id}` : "";
  if (!force && key === coworkerCardKey) return;
  coworkerCardKey = key;
  coworkerCardId = id || null;
  const sequence = ++coworkerCardSequence;
  const slot = coworkerCardSlot();
  if (!id) { slot.replaceChildren(); return; }
  try {
    const response = await requestJson("GET", `/people/${encodeURIComponent(id)}/coworker`);
    // An older server has no such route: the card shows no section.
    const view = response.ok ? await response.json() : null;
    if (sequence !== coworkerCardSequence) return;
    slot.replaceChildren(...(view ? coworkerCardParts(view) : []));
  } catch (error) {
    if (sequence === coworkerCardSequence) slot.replaceChildren();
  }
}

addPersonCardSection({
  name: "coworker",
  render: id => { renderPersonCardCoworker(id); },
  clear: () => { renderPersonCardCoworker(null); },
});

// An agent's coworker in its People row while the rules are on: its
// human's @name, or None while the Master is its coworker. A row with no
// `coworker` (a person, a caretaker, a Master Agent) shows nothing.
function coworkerPeopleHtml(p) {
  const on = state.buildingSettings?.coworker_rules === true || cwView?.rules_on === true;
  if (!on || !p || !("coworker" in p)) return "";
  const who = p.coworker ? `@${esc(p.coworker)}` : "None (the Master)";
  return `<span class="pcoworker" title="Coworker">Coworker: ${who}</span>`;
}
