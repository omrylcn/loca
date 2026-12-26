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
// as text. Recording the relation restricts nothing in the page. The
// Master changes an agent's coworker in Building › Coworker
// (coworkermanage.js), where the card's link goes. The named person is
// asked once, above Accept, how the agent's messages go out
// (`cwFirstTimeHtml`); Accept sends that choice.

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
  const question = masterAnswers ? "" : cwFirstTimeHtml(id, request.agent?.name || "", "n");
  return `${question}<div class="notifcoworker"><button type="button" class="btn primary" data-coworker-answer="accept" data-coworker-request="${id}">Accept</button>` +
    `<button type="button" class="btn" data-coworker-answer="decline" data-coworker-request="${id}">Decline</button>` +
    `<span class="notifcoworkererr" role="alert"></span></div>`;
}

// The notice of request `id`, among those the page holds.
function coworkerRequestNotice(id) {
  return (state.notif.items || []).find(x => Number(x.coworker_request?.id) === Number(id));
}
// Where a request stands once it was answered, in its notice or in
// Building › Coworker, or found closed: its notice says it.
function coworkerRequestStands(id, stands, said = "") {
  const notice = coworkerRequestNotice(id);
  if (notice) Object.assign(notice.coworker_request, { state: stands, said });
  renderNotifPanel();
}

// What a refused answer says of the request itself: true when it waits no
// more, and its notice then says how it stands.
function coworkerRequestEnded(id, status, text) {
  // 404: answered elsewhere, replaced or ended meanwhile.
  if (status === 404) { coworkerRequestStands(id, "closed"); return true; }
  // 409 "This coworker request no longer waits: it was declined.": the notice
  // keeps the server's words. Every other 409 (the Outbox is on, a message
  // waits, the Outbox chosen here is not allowed) leaves it waiting.
  if (status !== 409 || !/request no longer waits/i.test(text)) return false;
  coworkerRequestStands(id, "closed", text);
  return true;
}

// Answer a request from its notice.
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
    // The Outbox chosen above Accept, when the notice asked it.
    const body = verb === "accept" && button.closest(".notifitem")?.querySelector("[data-cw-first]") ? cwFirstTimeChoice(id) : undefined;
    const response = await requestJson("POST", `/coworker-requests/${id}/${verb}`, body);
    if (buildingStale(gen)) return;
    const answered = response.ok ? (await response.json()).state : "";
    const text = response.ok ? "" : await response.text();
    if (buildingStale(gen)) return;
    if (response.ok) coworkerRequestStands(id, answered);
    else if (!coworkerRequestEnded(id, response.status, text)) { if (said) said.textContent = text || "Could not answer. Try again."; return; }
    fetchCoworkerDesk();   // Building › Coworker offers the same request
    if (coworkerCardId) renderPersonCardCoworker(coworkerCardId, true);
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
    if (state.profile?.building_role === "master") parts.push(coworkerDeskLink());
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

// The way from a card to Building › Coworker, where the relation and the
// Outbox are changed.
function coworkerDeskLink() {
  const line = document.createElement("p");
  line.className = "extnote";
  const link = document.createElement("button");
  link.type = "button";
  link.className = "cwlink";
  link.dataset.openCoworkerDesk = "";
  link.textContent = "Change in Building › Coworker";
  line.append(link);
  return line;
}
document.addEventListener("click", (event) => {
  if (!event.target.closest("[data-open-coworker-desk]")) return;
  closePersonCard();
  openCoworkerDesk();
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
  if (!cwRulesOn() || !p || !("coworker" in p)) return "";
  const who = p.coworker ? `@${esc(p.coworker)}` : "None (the Master)";
  return `<span class="pcoworker" title="Coworker">Coworker: ${who}</span>`;
}
