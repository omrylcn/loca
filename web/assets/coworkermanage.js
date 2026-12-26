"use strict";
// Building › Coworker's management: the Master's filters, Set for several once confirmed, Set, Change, Hand back; a person's Hand back, Ask.
//
// coworkerrules.js reads GET /coworker/agents and draws the tab's list
// through `cwDeskHtml` here; coworkerCore decides what it says, this file
// paints it and sends what a button does: PUT /coworker/assign (Set, Set
// for several, Change), PUT /people/{id}/coworker null (the Master's Hand
// back to me), POST /coworker/agents/{id}/hand-back and /ask, POST
// /coworker-requests/{id}/accept with the Outbox chosen, or decline. Each
// agent is a card (agentwindow.js); its Set, Change and Hand back are drawn
// here for its window's Coworker tab. What a person picks here (the
// filter, the ticks, a person in a select, the first-time choice) is kept in
// this file between draws, never in `state`; a draw shows it. A refusal is
// the server's own sentence, shown in the row whose button was pressed.
// Every name is put in as text.

let cwmGen = null;
let cwmFilter = null;            // the Master's list: "mine", "none" or "everyone"
let cwmTicked = new Set();       // agents ticked in No coworker
let cwmBulkTo = "";              // the person chosen in the bar over them
let cwmConfirming = false;       // Set for several waits for its confirm
let cwmPick = new Map();         // agent id -> the person chosen on its card
let cwmSaid = new Map();         // a row's key -> what its last action said
let cwmAskAll = false;           // a person's "Show all" agents with no coworker
let cwmFirst = new Map();        // coworker request id -> {policy, check} before Accept
let cwmBusy = false;             // one action at a time

function cwmFresh() {
  if (cwmGen === state.buildingGen) return;
  cwmGen = state.buildingGen;
  cwmFilter = null;
  cwmTicked = new Set();
  cwmBulkTo = "";
  cwmConfirming = false;
  cwmPick = new Map();
  cwmSaid = new Map();
  cwmAskAll = false;
  cwmFirst = new Map();
  cwmBusy = false;
}

const cwmPlural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

// A row's sentence after its last action: what the server said, as text.
function cwmSaidHtml(key) {
  const said = cwmSaid.get(key);
  return said ? `<p class="cwsaid${said.bad ? " bad" : ""}" data-cw-said="${esc(key)}" role="${said.bad ? "alert" : "status"}">${esc(said.text)}</p>` : "";
}

// The people the Master may choose (the server's `candidates`), `chosen`
// selected; `none` the first option's words, or no such option.
function cwmPeopleOptions(view, chosen, none) {
  const people = view?.candidates || [];
  return (none ? `<option value=""${chosen ? "" : " selected"}>${esc(none)}</option>` : "") +
    people.map(p => `<option value="${esc(p.principal_id)}"${p.principal_id === chosen ? " selected" : ""}>@${esc(p.name)}</option>`).join("");
}
function cwmPersonName(view, id) {
  return (view?.candidates || []).find(p => p.principal_id === id)?.name || "";
}

// ---- The whole list under the head ----------------------------------------

function cwDeskHtml(view, master) {
  cwmFresh();
  return cwmWaitingHtml(view) + (master ? cwmMasterAgentsHtml(view) : cwmPersonAgentsHtml(view) + cwmAskableHtml(view));
}

// Waiting for an answer: an agent asking this person (with the question
// asked once), the Master's approvals, the entry requests.
function cwmWaitingHtml(view) {
  const asks = view.coworker_requests || [];
  const approvals = view.approvals || [];
  const requests = view.requests || [];
  if (!asks.length && !approvals.length && !requests.length) return "";
  return `<h3 class="cwlabel" id="cwWaitingHead" tabindex="-1">Waiting for an answer</h3><div class="grplist cwrequests">` +
    asks.map(r => cwmAskedHtml(r, view)).join("") + approvals.map(cwApprovalHtml).join("") + requests.map(cwRequestHtml).join("") + `</div>`;
}

// An agent that asks this person. One they accepted is still listed while the
// Master's word is awaited (`state`): it says so, and nothing is asked again.
function cwmAskedHtml(request, view) {
  const id = esc(request.id);
  const head = `<article class="grpcard cwasked" data-cw-asked="${id}">` +
    `<div class="grphead"><span class="grpname">${kindMark("agent")}<b>${cwPersonHtml(request.agent)}</b><span class="cwtext">asks you to be its coworker</span></span></div>`;
  if (request.state === "awaiting_master" || coworkerRequestNotice(request.id)?.coworker_request.state === "awaiting_master") {
    return `${head}<p class="cwfoot">${esc(COWORKER_NOTICE_DONE.awaiting_master)}</p></article>`;
  }
  return head + cwFirstTimeHtml(request.id, request.agent?.name || "", "t", view) +
    `<div class="cwacts"><button type="button" class="btn primary" id="cwAskedAccept${id}" data-cw-asked-act="accept" data-cw-asked-id="${id}">Accept</button>` +
    `<button type="button" class="btn" id="cwAskedDecline${id}" data-cw-asked-act="decline" data-cw-asked-id="${id}">Decline</button></div>` +
    cwmSaidHtml(`asked:${request.id}`) + `</article>`;
}

// The question asked once, above Accept, in the tab and in the request's
// notice (`place` "t" or "n" keeps their ids apart): how the agent's
// messages go out, preselected from the person's own choice for agents that
// become theirs (else the Building's policy for a new agent, checked by
// them). Nothing until the tab's list was read: Accept then sends no
// choice and the person's saved one applies.
function cwFirstTimeHtml(id, name, place, view = cwView) {
  const out = view?.outbox;
  if (!out?.default || !outboxWorks(view)) return "";
  const building = out.building || {};
  const chosen = cwmFirst.get(String(id)) || { policy: out.default.policy, check: out.default.check };
  const key = `${place}${esc(String(id))}`;
  const policies = outboxCore.policyOptions(building.policies, chosen.policy, building.every_policy)
    .map(p => `<option value="${p.value}"${p.value === chosen.policy ? " selected" : ""}>${esc(p.label)}</option>`).join("");
  const checks = outboxCore.checkOptions(building.checks, chosen.check)
    .map(c => `<option value="${c.value}"${c.value === chosen.check ? " selected" : ""}>${esc(c.label)}</option>`).join("");
  const online = chosen.check === "me" ? "" : outboxCore.onlineLine(building);
  const preselected = out.default.set
    ? "Preselected: your choice for agents you become the coworker of. Change it any time in Building › Coworker."
    : "Preselected: the Building's policy for a new agent. Change it any time in Building › Coworker.";
  return `<div class="cwfirst" role="group" aria-labelledby="cwFirstQ${key}">` +
    `<p id="cwFirstQ${key}"><b>If you accept, how should @${esc(name)}'s messages go out?</b></p>` +
    `<select id="cwFirstPolicy${key}" data-cw-first="${esc(String(id))}" data-cw-first-part="policy" aria-label="Policy for @${esc(name)}">${policies}</select>` +
    `<select id="cwFirstCheck${key}" data-cw-first="${esc(String(id))}" data-cw-first-part="check" aria-label="How @${esc(name)}'s messages are checked">${checks}</select>` +
    (online ? `<small>${esc(online)}</small>` : "") + `<small>${preselected}</small></div>`;
}

// The Outbox chosen for request `id`, as Accept sends it; undefined while
// the question was not shown.
function cwFirstTimeChoice(id) {
  const out = cwView?.outbox;
  if (!out?.default || !outboxWorks(cwView)) return undefined;
  const chosen = cwmFirst.get(String(id)) || { policy: out.default.policy, check: out.default.check };
  return { outbox: { policy: chosen.policy, check: chosen.check } };
}

// ---- The Master's agents -------------------------------------------------

function cwmMasterAgentsHtml(view) {
  const unclaimed = view.unclaimed || [];
  const filters = coworkerCore.filters(view);
  if (!filters.some(f => f.id === cwmFilter)) cwmFilter = coworkerCore.firstFilter(view);
  const n = unclaimed.length;
  const nudge = n ? `<div class="cwnudge" role="note"><b>${cwmPlural(n, "agent")} ${n === 1 ? "has" : "have"} no coworker.</b> ` +
    `Until each has one, you approve its Outbox and answer for it. Give each to the person it works with.</div>` : "";
  const chips = `<div class="cwfilters" role="group" aria-label="Which agents">` + filters.map(f =>
    `<button type="button" class="cwfilter" id="cwFilter-${f.id}" data-cw-filter="${f.id}" aria-pressed="${f.id === cwmFilter}">${esc(f.label)} (${f.count})</button>`).join("") + `</div>`;
  const body = cwmFilter === "none" ? cwmUnclaimedHtml(view)
    : cwmFilter === "everyone" ? cwmEveryoneHtml(view)
      : cwmMineHtml(view, "No agent has you as its coworker.");
  return `<h3 class="cwlabel" id="cwAgentsHead" tabindex="-1">Agents</h3>${nudge}${chips}${body}`;
}

function cwmMineHtml(view, empty) {
  const agents = view.agents || [];
  return agents.length ? `<div class="awcards">${agents.map(a => cwAgentCardHtml(a, view)).join("")}</div>`
    : `<div class="grplist"><div class="bbempty">${esc(empty)}</div></div>`;
}

// No coworker: a tick on each card, the bar over the ticked ones (or its
// confirm), and on each card its own Set.
function cwmUnclaimedHtml(view) {
  const unclaimed = view.unclaimed || [];
  const ids = new Set(unclaimed.map(a => a.id));
  for (const id of cwmTicked) if (!ids.has(id)) cwmTicked.delete(id);
  const ticked = unclaimed.filter(a => cwmTicked.has(a.id));
  if (!ticked.length) cwmConfirming = false;
  let bar = "";
  if (ticked.length && cwmConfirming) {
    const person = cwmPersonName(view, cwmBulkTo);
    const said = coworkerCore.assignSentences(ticked.map(a => a.name), person, coworkerCore.pausedFor(ticked, cwmBulkTo), outboxWorks(view));
    bar = `<div class="cwconfirm" role="group" aria-labelledby="cwConfirmHead"><b id="cwConfirmHead">${esc(said.head)}</b>` +
      `<ul>${said.lines.map(line => `<li>${esc(line)}</li>`).join("")}</ul>` +
      `<div class="cwacts"><button type="button" class="btn primary" id="cwBulkSet" data-cw-bulk="set">Set for ${cwmPlural(ticked.length, "agent")}</button>` +
      `<button type="button" class="btn" id="cwBulkCancel" data-cw-bulk="cancel">Cancel</button></div>${cwmSaidHtml("bulk")}</div>`;
  } else if (ticked.length) {
    bar = `<div class="cwbulk"><b>${ticked.length} selected:</b> <label for="cwBulkTo">Set coworker</label>` +
      `<select id="cwBulkTo" data-cw-bulk-to>${cwmPeopleOptions(view, cwmBulkTo, "Choose a person…")}</select>` +
      `<button type="button" class="btn" id="cwBulkAsk" data-cw-bulk="ask"${cwmBulkTo ? "" : " disabled"}>Set for ${cwmPlural(ticked.length, "agent")}</button>` +
      `<span>or one by one below</span>${cwmSaidHtml("bulk")}</div>`;
  }
  const list = unclaimed.length ? `<div class="awcards">${unclaimed.map(a => cwAgentCardHtml(a, view, {
    tick: `<input type="checkbox" class="cwtick" id="cwTick-${esc(a.id)}" data-cw-tick="${esc(a.id)}" aria-label="Select @${esc(a.name)}"${cwmTicked.has(a.id) ? " checked" : ""} />`,
  })).join("")}</div>` : `<div class="grplist"><div class="bbempty">Every agent has a coworker of its own.</div></div>`;
  return `${bar}${list}`;
}

// One agent's Set: the person chosen, and, before it is pressed, where
// the agent would be paused with that person (the server's `paused_with`).
function cwmSetRowHtml(view, agent) {
  const id = esc(agent.id);
  const pick = cwmPick.get(agent.id) || "";
  const paused = pick ? coworkerCore.pausedFor([agent], pick) : [];
  const seats = paused.length ? `<p class="cwfoot" id="cwSeats-${id}">${esc(coworkerCore.seatsLine(paused, cwmPersonName(view, pick)))}</p>` : "";
  return `<div class="grpmembers cwcoworker"><span class="grplabel">Coworker</span><div class="cwacts">` +
    `<select id="cwPick-${id}" data-cw-pick="${id}" aria-label="Coworker for @${esc(agent.name)}">${cwmPeopleOptions(view, pick, "Choose a person…")}</select>` +
    `<button type="button" class="btn" id="cwSet-${id}" data-cw-set="${id}"${pick ? "" : " disabled"}>Set</button></div>${seats}${cwmSaidHtml(`card:${agent.id}`)}</div>`;
}

// Works with others: agents under the person each works with; each card's window
// has Change (to the person chosen, said first) and Hand back to me.
function cwmEveryoneHtml(view) {
  const groups = view.everyone || [];
  if (!groups.length) return `<div class="grplist"><div class="bbempty">No agent has a coworker yet.</div></div>`;
  return groups.map(group => {
    const from = group.coworker?.name || "";
    return `<h3 class="cwlabel">Works with @${esc(from)}</h3><div class="awcards">` +
      (group.agents || []).map(agent => cwAgentCardHtml(agent, view, { coworker: from })).join("") + `</div>`;
  }).join("");
}

function cwmChangeRowHtml(view, agent, coworker) {
  const id = esc(agent.id);
  const current = String(coworker.principal_id || "");
  const pick = cwmPick.get(agent.id) || current;
  const sentence = pick !== current ? coworkerCore.changeSentence({
    agent: agent.name, from: coworker.name || "", to: cwmPersonName(view, pick),
    waiting: agent.outbox?.waiting, rules: agent.outbox?.rules?.length, rulesOn: !!view.rules_on,
    paused: coworkerCore.pausedFor([agent], pick),
  }) : "";
  return `<div class="grpmembers cwcoworker"><span class="grplabel">Coworker</span><div class="cwacts">` +
    `<select id="cwPick-${id}" data-cw-pick="${id}" aria-label="Coworker for @${esc(agent.name)}">${cwmPeopleOptions(view, pick, "")}</select>` +
    `<button type="button" class="btn" id="cwChange-${id}" data-cw-change="${id}"${pick !== current ? "" : " disabled"}>Change</button>` +
    `<button type="button" class="btn" id="cwBack-${id}" data-cw-back="${id}">Hand back to me</button></div>` +
    (sentence ? `<p class="cwfoot">${esc(sentence)}</p>` : "") + cwmSaidHtml(`card:${agent.id}`) + `</div>`;
}

// ---- A person's agents ---------------------------------------------------

function cwmPersonAgentsHtml(view) {
  const agents = view.agents || [];
  if (!agents.length) return `<h3 class="cwlabel" id="cwAgentsHead" tabindex="-1">Agents</h3><div class="grplist"><div class="bbempty">No agent works with you yet.</div></div>`;
  const bars = outboxBarsHtml(view);
  return `<h3 class="cwlabel" id="cwAgentsHead" tabindex="-1">Agents</h3><div class="awcards">${agents.map(a => cwAgentCardHtml(a, view)).join("")}</div>` +
    (bars ? `<h3 class="cwlabel">All the agents you work with, at once</h3>${bars}` : "");
}

// The window's Coworker tab: who it is, and what this viewer may change.
function cwmCoworkerTabHtml(view, where) {
  const agent = where.agent;
  const message = `<div class="grpmembers"><span class="grplabel">Talk to it</span><div class="cwacts">` +
    `<button type="button" class="btn" data-cw-message="${esc(agent.name)}" aria-label="Message @${esc(agent.name)}">Message</button></div></div>`;
  if (where.list === "everyone") return cwmChangeRowHtml(view, agent, where.coworker) + message;
  if (where.list === "none") {
    const lead = `<p class="cwfoot">It has no coworker of its own: you approve its Outbox and answer for it. Give it to the person it works with.</p>`;
    return lead + cwmSetRowHtml(view, agent) + message;
  }
  if (cwIsMaster()) {
    return `<div class="grpmembers cwcoworker"><span class="grplabel">Coworker</span><div class="cwacts"><span class="cwyou">You, the Master</span></div></div>` + message;
  }
  return cwmYouRowHtml(agent) + message;
}

function cwmYouRowHtml(agent) {
  const id = esc(agent.id);
  return `<div class="grpmembers cwcoworker"><span class="grplabel">Coworker</span><div class="cwacts"><span class="cwyou">You</span>` +
    `<button type="button" class="btn" id="cwHandBack-${id}" data-cw-hand-back="${id}">Hand back to the Master</button></div>${cwmSaidHtml(`card:${agent.id}`)}</div>`;
}

// Agents with no coworker, to ask for: the first few, then Show all.
function cwmAskableHtml(view) {
  const askable = view.askable || [];
  if (!askable.length) return "";
  const { shown, more } = coworkerCore.askableShown(askable, cwmAskAll);
  const rows = shown.map(a => {
    const id = esc(a.id);
    const act = a.asked ? `<span class="pkind">Asked: the Master decides</span>`
      : `<button type="button" class="btn" id="cwAsk-${id}" data-cw-ask="${id}" aria-label="Ask to be @${esc(a.name)}'s coworker">Ask to be its coworker</button>`;
    return `<article class="grpcard cwaskable"><div class="grphead"><span class="grpname">${kindMark("agent")}<b>${cwPersonHtml(a)}</b></span>` +
      `<span class="pacts grpacts">${act}</span></div>${cwmSaidHtml(`ask:${a.id}`)}</article>`;
  }).join("");
  const rest = more ? `<p class="cwfoot">and ${more} more · <button type="button" class="cwlink" id="cwAskAll" data-cw-ask-all>Show all</button></p>` : "";
  return `<h3 class="cwlabel">Agents with no coworker</h3>` +
    `<p class="cwfoot">Working with one of these? Ask for it: the Master approves, the agent is told.</p>` +
    `<div class="grplist">${rows}</div>${rest}`;
}

// ---- A coworker at admission ------------------------------------------------

// The optional coworker in a join request's Approve row (people.js): the
// Master's, for an agent, from the same people the bar over several offers;
// while the coworker rules are off nothing is offered, and what was picked
// before is not sent.
// Approve sends it (app.js); the server writes it with the admission.
function jrCoworkerHtml(request) {
  if (!cwRulesOn() || !cwIsMaster() || request?.kind !== "agent" || !(cwView?.candidates || []).length) return "";
  const id = esc(String(request.id));
  return `<select class="jrcoworker" id="jrCoworker-${id}" data-jr-coworker="${id}" aria-label="Coworker for @${esc(request.name || "")}">` +
    `${cwmPeopleOptions(cwView, cwmPick.get(`jr:${request.id}`) || "", "No coworker yet")}</select>`;
}
// The coworker chosen for request `id` as Approve sends it: one who is no
// longer among the people the server offers is dropped (`dropped`), and
// Approve says so instead of sending it.
function jrCoworkerChosen(id) {
  if (!cwRulesOn()) cwmPick.delete(`jr:${id}`);
  const pick = cwmPick.get(`jr:${id}`) || "";
  if (!pick || (cwView?.candidates || []).some(p => p.principal_id === pick)) return { coworker: pick, dropped: false };
  cwmPick.delete(`jr:${id}`);
  return { coworker: "", dropped: true };
}
document.addEventListener("change", (event) => {
  const select = event.target.closest?.("[data-jr-coworker]");
  if (select) { cwmFresh(); cwmPick.set(`jr:${select.dataset.jrCoworker}`, select.value); }
});

// ---- The way in ------------------------------------------------------------

// Building › Coworker, from a card's link or the Outbox's notice: its list is
// read first when the page has none, so the tab is there to open.
async function openCoworkerDesk() {
  if (!coworkerTabShown()) await fetchCoworkerDesk();
  if (!coworkerTabShown()) return;
  switchTab("people");
  setBuildingTab("coworker");
}

// Signed in (the locas are listed): the tab, and the Building button of a
// person who is no rank, are known from the start.
let cwmReadFor = null;
document.addEventListener("loca-rooms", () => {
  if (cwmReadFor === state.buildingGen) return;
  cwmReadFor = state.buildingGen;
  fetchCoworkerDesk();
});

// ---- What the buttons do -------------------------------------------------

// One request at a time; the list is read again after it. `key` is the row
// that says what came of it; `done` turns a 2xx answer into the tab's line,
// `refused` hears any other one.
async function cwmSend(method, path, body, key, done, refused = null) {
  if (cwmBusy) return;
  const gen = state.buildingGen;
  cwmBusy = true;
  cwmSaid.delete(key);
  cwControls("button, select, input").forEach(b => { b.disabled = true; });
  try {
    const r = await requestJson(method, path, body);
    if (buildingStale(gen)) return;
    if (r.ok) {
      cwSay(await done(r));
    } else {
      const text = await r.text();
      if (buildingStale(gen)) return;
      refused?.(r.status, text);
      cwmSaid.set(key, { text: text || `Could not do that (the Building answered ${r.status}). Try again.`, bad: true });
    }
  } catch (error) {
    if (buildingStale(gen)) return;
    console.warn("coworker: an action did not reach the Building", error);
    cwmSaid.set(key, { text: "Could not reach the Building. Nothing was changed.", bad: true });
  } finally {
    if (!buildingStale(gen)) cwmBusy = false;
  }
  if (buildingStale(gen)) return;
  cwDrawnAgain();
  await fetchCoworkerDesk();
  if (buildingStale(gen)) return;
  // A refusal whose row is no longer listed is said over the list.
  const said = cwmSaid.get(key);
  if (said && !cwControls(`[data-cw-said="${CSS.escape(key)}"]`).length) {
    cwmSaid.delete(key);
    cwSay(said.text, said.bad);
  }
}

// The tab's list drawn again from what is kept here (a pick, a tick).
function cwDrawnAgain() {
  cwDrawAfresh();
  renderCoworkerDesk();
}
// The Master's list that holds an agent, chosen for whoever comes to it from
// elsewhere (agentwindow.js).
function cwmShowList(filter) {
  cwmFresh();
  if (cwmFilter === filter) return;
  cwmFilter = filter;
  cwDrawnAgain();
}

function cwmAssign(agents, person, key) {
  return cwmSend("PUT", "/coworker/assign", { agents, principal_id: person }, key, async (r) => {
    const body = await r.json();
    for (const id of agents) { cwmTicked.delete(id); cwmPick.delete(id); }
    cwmConfirming = false;
    return `@${body.coworker?.name || ""} is the coworker of ${coworkerCore.names((body.agents || []).map(a => a.name))} now.`;
  });
}

function cwmAgentName(id) {
  const all = [...(cwView?.agents || []), ...(cwView?.unclaimed || []), ...(cwView?.everyone || []).flatMap(g => g.agents || []),
    ...(cwView?.askable || [])];
  return all.find(a => a.id === id)?.name || "";
}

function cwmAnswerAsked(button) {
  const id = button.dataset.cwAskedId;
  const verb = button.dataset.cwAskedAct === "accept" ? "accept" : "decline";
  const body = verb === "accept" ? cwFirstTimeChoice(id) : undefined;
  return cwmSend("POST", `/coworker-requests/${encodeURIComponent(id)}/${verb}`, body, `asked:${id}`, async (r) => {
    cwmFirst.delete(String(id));
    const answered = (await r.json()).state;
    coworkerRequestStands(id, answered);
    if (verb === "decline") return COWORKER_NOTICE_DONE.declined;
    return COWORKER_NOTICE_DONE[answered] || COWORKER_NOTICE_DONE.accepted;
  }, (status, text) => coworkerRequestEnded(id, status, text));
}

cwListen("click", (event) => {
  const target = event.target;
  const filter = target.closest("[data-cw-filter]");
  if (filter) { cwmFilter = filter.dataset.cwFilter; cwDrawnAgain(); return; }
  const bulk = target.closest("[data-cw-bulk]");
  if (bulk) {
    const act = bulk.dataset.cwBulk;
    if (act === "ask" && cwmBulkTo) { cwmConfirming = true; cwDrawnAgain(); $("cwBulkSet")?.focus(); }
    if (act === "cancel") { cwmConfirming = false; cwDrawnAgain(); $("cwBulkAsk")?.focus(); }
    if (act === "set") {
      const ticked = (cwView?.unclaimed || []).filter(a => cwmTicked.has(a.id)).map(a => a.id);
      if (ticked.length && cwmBulkTo) cwmAssign(ticked, cwmBulkTo, "bulk");
    }
    return;
  }
  const set = target.closest("[data-cw-set], [data-cw-change]");
  if (set) {
    const id = set.dataset.cwSet || set.dataset.cwChange;
    const person = cwmPick.get(id);
    if (person) cwmAssign([id], person, `card:${id}`);
    return;
  }
  const back = target.closest("[data-cw-back]");
  if (back) {
    const id = back.dataset.cwBack;
    cwmSend("PUT", `/people/${encodeURIComponent(id)}/coworker`, { principal_id: null }, `card:${id}`, async () => {
      cwmPick.delete(id);
      return `@${cwmAgentName(id)} has no coworker now${outboxWorks(cwView) ? ": you approve its Outbox" : ""}.`;
    });
    return;
  }
  const handBack = target.closest("[data-cw-hand-back]");
  if (handBack) {
    const id = handBack.dataset.cwHandBack;
    const name = cwmAgentName(id);
    cwmSend("POST", `/coworker/agents/${encodeURIComponent(id)}/hand-back`, undefined, `card:${id}`,
      async () => `@${name} is back with the Master.`);
    return;
  }
  const ask = target.closest("[data-cw-ask]");
  if (ask) {
    const id = ask.dataset.cwAsk;
    const name = cwmAgentName(id);
    cwmSend("POST", `/coworker/agents/${encodeURIComponent(id)}/ask`, undefined, `ask:${id}`,
      async () => `Asked: the Master decides, and @${name} is told.`);
    return;
  }
  if (target.closest("[data-cw-ask-all]")) { cwmAskAll = true; cwDrawnAgain(); return; }
  const asked = target.closest("[data-cw-asked-act]");
  if (asked) cwmAnswerAsked(asked);
});

cwListen("change", (event) => {
  const target = event.target;
  if ("cwTick" in target.dataset) {
    if (target.checked) cwmTicked.add(target.dataset.cwTick); else cwmTicked.delete(target.dataset.cwTick);
    cwDrawnAgain();
  } else if ("cwBulkTo" in target.dataset) {
    cwmBulkTo = target.value;
    cwDrawnAgain();
  } else if ("cwPick" in target.dataset) {
    cwmPick.set(target.dataset.cwPick, target.value);
    cwDrawnAgain();
  }
});

// The first-time choice, from the tab or from the request's notice: kept
// for both, and both drawn again.
document.addEventListener("change", (event) => {
  const select = event.target.closest("[data-cw-first]");
  if (!select) return;
  const id = select.dataset.cwFirst;
  const chosen = cwFirstTimeChoice(id)?.outbox;
  if (!chosen) return;
  cwmFirst.set(String(id), { ...chosen, [select.dataset.cwFirstPart]: select.value });
  cwDrawnAgain();
  renderNotifPanel();
});
