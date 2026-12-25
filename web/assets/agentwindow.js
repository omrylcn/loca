"use strict";
// Building › Coworker's agent cards, the counts over them, and an agent's window: Locas, Check & rules, Waiting and Coworker tabs.
//
// Each agent the viewer may see in the tab is a card (coworkermanage.js
// lays them out): marked an agent, online or not, its coworker in the
// Master's lists, its default Outbox in words, how its locas stand and what
// waits. A card opens the agent's window, a dialog like the others whose
// head and tabs stay put while only its section scrolls: Locas
// (agentlocas.js; its default from outboxpolicy.js), Check & rules (the
// agent's rules, outboxpolicy.js), Waiting (its held messages, drawn as the
// Outbox list draws them, outboxpanel.js) and Coworker (coworkermanage.js).
// The tabs the viewer has no part in are left out. Everything in it is drawn
// from GET /coworker/agents as the tab is (`loca-coworker-desk`), and its
// controls are the tab's own (cwListen). It comes before the person card in
// the page, so a name clicked in it opens that card over it; Escape closes
// what is on top, and the focus goes back to the card that opened it.
// openAgentWindow(id, {tab}) is the way in from elsewhere: the notice of
// locas to choose opens its Locas, and has that button only while the Outbox
// works. Closed, it holds nothing of the agent; signed out, it is gone.
// Every name is put in as text.

let awAt = null;   // { id, tab, gen } while open
const awDrawn = new WeakMap();
const AW_CLOSE = '<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>';

// ---- The cards ------------------------------------------------------------------

// The agent's waiting messages: the Outbox list once read, else the tab's count.
function awWaiting(agent) {
  const model = outbox.describe();
  if (model.status === "ready") return model.holds.filter(h => h.agent_principal === agent.id).length;
  return Number(agent.outbox?.waiting) || 0;
}

// One agent's card; `parts.tick` before its name (the Master's selection),
// `parts.coworker` the name of its coworker when it is someone else.
function cwAgentCardHtml(agent, view, parts = {}) {
  const id = esc(agent.id);
  const status = agent.online ? `<span class="pstatus ok">online</span>` : `<span class="pstatus off">offline</span>`;
  const facts = [];
  if (parts.coworker) facts.push(`Coworker @${esc(parts.coworker)}`);
  else if (parts.tick) facts.push("No coworker: you approve it");
  if (outboxWorks(view)) {
    const words = coworkerCore.defaultWords(agent.outbox);
    if (words) facts.push(`Default: ${esc(words)}`);
    const summary = awSummary(agent, view);
    if (summary) facts.push(`${cwmPlural(summary.count, "loca")}: ${summary.ask} ask · ${summary.free} free`);
  }
  const seats = (agent.seats || []).filter(s => s.held || s.needs_attention).length;
  if (seats) facts.push(`<span class="awwarn">${cwmPlural(seats, "loca")} to look at: paused, or not with ${parts.coworker ? "its coworker" : "you"}</span>`);
  const badges = [];
  const waiting = awApproves(agent, view) ? awWaiting(agent) : 0;
  if (waiting) badges.push(`<span class="awbadge wait">${waiting} waiting</span>`);
  const choose = awApproves(agent, view) ? agent.to_choose : 0;
  if (choose) badges.push(`<span class="awbadge choose">${choose} to choose</span>`);
  return `<article class="awcard cwagent" data-cw-card="${id}">` +
    `<div class="awcardhead">${parts.tick || ""}<button type="button" class="awopen" data-aw-open="${id}" aria-haspopup="dialog">` +
      `<span class="grpname">${kindMark("agent")}<b>@${esc(agent.name)}</b></span></button>` +
      `<span class="awkind">agent</span>${status}</div>` +
    `<div class="awfacts">${facts.map(f => `<span>${f}</span>`).join("")}</div>` +
    (badges.length ? `<div class="awbadges">${badges.join("")}</div>` : "") + `</article>`;
}

// The counts in the tab's head: messages waiting, locas to choose, entry
// requests and coworker asks; each a way to them.
function cwChipsHtml(view) {
  const chips = [];
  if (outboxWorks(view)) {
    const waiting = outbox.describe().count;
    if (waiting) chips.push(["waiting", `Messages waiting ${waiting}`]);
    if (view.to_choose) chips.push(["choose", `Locas to choose ${view.to_choose}`]);
  }
  const requests = (view.requests || []).length;
  if (requests) chips.push(["answers", `Entry requests ${requests}`]);
  const asks = (view.coworker_requests || []).length + (view.approvals || []).length;
  if (asks) chips.push(["answers", `Coworker asks ${asks}`]);
  if (!chips.length) return "";
  // The cards come under what waits: a way past it.
  chips.push(["agents", `Agents ${coworkerCore.filters(view).reduce((n, f) => n + f.count, 0)}`]);
  return `<div class="awchips" role="group" aria-label="On this tab">` +
    chips.map(([to, text]) => `<button type="button" class="awchip" data-aw-chip="${to}">${esc(text)}</button>`).join("") + `</div>`;
}

function awChip(to) {
  if (to === "waiting") {
    $("obxPanel")?.scrollIntoView({ block: "start" });
    $("obxTitle")?.focus({ preventScroll: true });
  } else if (to === "answers" || to === "agents") {
    const head = $(to === "agents" ? "cwAgentsHead" : "cwWaitingHead");
    head?.scrollIntoView({ block: "start" });
    head?.focus({ preventScroll: true });
  } else if (to === "choose") {
    const agents = [...(cwView?.agents || []), ...(cwView?.unclaimed || [])];
    const first = agents.find(a => a.to_choose);
    if (first) openAgentWindow(first.id, { tab: "locas" });
  }
}

// ---- The window -------------------------------------------------------------------

function agentWindowEl() {
  let el = $("agentWindow");
  if (el) return el;
  el = document.createElement("div");
  el.className = "extoverlay hidden";
  el.id = "agentWindow";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-labelledby", "agentWindowTitle");
  el.innerHTML = `<button class="extbackdrop" type="button" aria-label="Close" tabindex="-1" data-aw-close></button>` +
    `<div class="extcard agentwin"><div class="awhead"><div class="awtitle"><h2 id="agentWindowTitle"></h2><p class="awsub" id="agentWindowSub"></p></div>` +
    `<button type="button" class="awclose" id="agentWindowClose" data-aw-close aria-label="Close">${AW_CLOSE}</button></div>` +
    `<div class="awtabs" id="agentWindowTabs" role="tablist" aria-label="Agent sections"></div>` +
    `<div class="awbody" id="agentWindowBody" role="tabpanel"></div>` +
    `<p class="awnotice" id="agentWindowNotice" role="status"></p></div>`;
  // Before the person card: a name clicked in the window opens over it.
  $("personCard").before(el);
  cwListenOn(el);
  outboxAgentRows.bind($("agentWindowBody"));
  el.addEventListener("click", (event) => {
    if (event.target.closest("[data-aw-close]")) { closeAgentWindow(); return; }
    const tab = event.target.closest("[data-aw-tab]");
    if (tab && awAt) { awAt.tab = tab.dataset.awTab; renderAgentWindow(); $(`agentWindowTab-${awAt.tab}`)?.focus(); }
  });
  el.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && event.defaultPrevented) return;
    if (event.key === "Escape") { event.preventDefault(); closeAgentWindow(); }
    else if (event.key === "Tab") trapExtDialogFocus("agentWindow", event);
    else if (event.target.closest?.("[role=tab]") && (event.key === "ArrowRight" || event.key === "ArrowLeft")) {
      const tabs = [...el.querySelectorAll("[role=tab]")];
      const at = tabs.indexOf(event.target) + (event.key === "ArrowRight" ? 1 : -1);
      tabs[(at + tabs.length) % tabs.length]?.click();
    }
  });
  return el;
}

/// Open agent `id`'s window on a tab ("locas", "rules", "waiting",
/// "coworker"), over Building › Coworker.
async function openAgentWindow(id, { tab = "locas" } = {}) {
  const gen = state.buildingGen;
  if (state.tab !== "people" || state.buildingTab !== "coworker") await openCoworkerDesk();
  // One that became this person's since the list was read.
  if (!buildingStale(gen) && !coworkerCore.where(cwView, id)) await fetchCoworkerDesk();
  // Off, there is no agent to open: the tab, if there, is its waiting messages.
  if (buildingStale(gen) || !cwRulesOn()) return;
  const where = coworkerCore.where(cwView, id);
  if (!where) { cwSay("That agent is not in your list now.", true); return; }
  // The Master's cards behind it are the list its own card is in.
  if (cwIsMaster()) cwmShowList(where.list);
  awAt = { id, tab, gen };
  awSaidForget(id);
  agentWindowEl();
  $("agentWindowNotice").textContent = "";
  renderAgentWindow();
  if (!awAt) return;
  openExtDialog("agentWindow", `agentWindowTab-${awAt.tab}`);
  if (awApproves(where.agent, cwView)) awReadLocas(id, true);
}

function closeAgentWindow() {
  if (!awAt) return;
  const id = awAt.id;
  awAt = null;
  closeExtDialog("agentWindow");
  for (const part of ["Title", "Sub", "Tabs", "Body", "Notice"]) {
    const el = $(`agentWindow${part}`);
    el.innerHTML = "";
    awDrawn.delete(el);
  }
  // The card it was opened from may have been drawn again meanwhile.
  if (document.activeElement !== document.body && !$("agentWindow").contains(document.activeElement)) return;
  [...document.querySelectorAll("[data-aw-open]")].find(el => el.dataset.awOpen === id && el.getClientRects().length)?.focus();
}

// Its section is drawn at the next draw even where nothing in it changed
// (cwDrawAfresh).
function agentWindowDrawAfresh() {
  const body = $("agentWindowBody");
  if (body) awDrawn.delete(body);
}

/// Draw `html` into `el` only when it changed; the control that had the
/// focus keeps it (keepfocus.js), or the open tab takes it.
function setAgentWindowHtml(el, html) {
  if (awDrawn.get(el) === html) return;
  awDrawn.set(el, html);
  const held = heldFocus(el);
  el.innerHTML = html;
  if (!held || giveFocusBack(el, held)) return;
  ($(`agentWindowTab-${awAt?.tab}`) || $("agentWindowClose"))?.focus({ preventScroll: true });
}

function awTabs(agent, view) {
  const approves = awApproves(agent, view);
  const waiting = approves ? awWaiting(agent) : 0;
  return [["locas", "Locas"], approves && ["rules", "Check & rules"], approves && ["waiting", waiting ? `Waiting ${waiting}` : "Waiting"],
    ["coworker", "Coworker"]].filter(Boolean);
}

function renderAgentWindow() {
  const at = awAt;
  if (!at) return;
  if (buildingStale(at.gen) || !cwRulesOn()) { closeAgentWindow(); return; }
  const where = coworkerCore.where(cwView, at.id);
  // An agent no longer in this viewer's lists (handed back, gone) closes.
  if (!where) { closeAgentWindow(); return; }
  const agent = where.agent;
  const tabs = awTabs(agent, cwView);
  if (!tabs.some(([key]) => key === at.tab)) at.tab = tabs[0][0];
  const status = agent.online ? `<span class="pstatus ok">online</span>` : `<span class="pstatus off">offline</span>`;
  setAgentWindowHtml($("agentWindowTitle"), `${kindMark("agent")}<span class="awname">${personRefHtml(agent.id, agent.name, `@${esc(agent.name)}`)}</span>` +
    `<span class="awkind">agent</span>${status}`);
  const coworker = where.list === "everyone" ? `Coworker @${esc(where.coworker?.name || "")}`
    : where.list === "none" ? "No coworker: you approve it" : cwIsMaster() ? "Coworker: you, the Master" : "Coworker: you";
  const words = outboxWorks(cwView) ? coworkerCore.defaultWords(agent.outbox) : "";
  setAgentWindowHtml($("agentWindowSub"), [coworker, words ? `Default: ${esc(words)}` : ""].filter(Boolean).join(" · "));
  setAgentWindowHtml($("agentWindowTabs"), tabs.map(([key, label]) =>
    `<button type="button" role="tab" class="awtab" id="agentWindowTab-${key}" data-aw-tab="${key}" aria-selected="${key === at.tab}"` +
    ` aria-controls="agentWindowBody" tabindex="${key === at.tab ? 0 : -1}">${esc(label)}</button>`).join(""));
  $("agentWindowBody").setAttribute("aria-labelledby", `agentWindowTab-${at.tab}`);
  const body = at.tab === "locas" ? awLocasHtml(agent, cwView, where)
    : at.tab === "rules" ? outboxRulesHtml(agent, cwView)
    : at.tab === "waiting" ? outboxAgentRows.html(agent.id)
    : cwmCoworkerTabHtml(cwView, where);
  setAgentWindowHtml($("agentWindowBody"), body);
}

// ---- A notice's way in ----------------------------------------------------------

// An agent came into locas whose Outbox its approver has not chosen
// (`action: outbox-locas`): the notice opens the agent's window on Locas.
function agentWindowNoticeHtml(notice) {
  const agent = notice.outbox_locas?.agent;
  if (!agent?.id || !outboxWorks(cwView)) return "";
  return `<button type="button" class="btn primary notifaction" data-notif-agent-window="${esc(agent.id)}">Choose its Outbox</button>`;
}

document.addEventListener("click", (event) => {
  const notice = event.target.closest("[data-notif-agent-window]");
  if (notice) { closeNotifPanel(); openAgentWindow(notice.dataset.notifAgentWindow, { tab: "locas" }); return; }
  const chip = event.target.closest("[data-aw-chip]");
  if (chip) { awChip(chip.dataset.awChip); return; }
  // A card opens its window wherever it is clicked, but on its tick.
  const card = event.target.closest("#cwDesk .awcard");
  if (card && !event.target.closest("input, select, a, [data-person-ref]")) openAgentWindow(card.dataset.cwCard);
});

document.addEventListener("loca-coworker-desk", renderAgentWindow);
document.addEventListener("loca-coworker-said", (event) => {
  if (!awAt) return;
  $("agentWindowNotice").textContent = event.detail.text;
  $("agentWindowNotice").classList.toggle("bad", event.detail.bad);
  // A seat taken or ended: its locas are read again.
  const where = event.detail.bad ? null : coworkerCore.where(cwView, awAt.id);
  if (where && awApproves(where.agent, cwView)) awReadLocas(awAt.id, true);
});
// The Outbox read again: its counts on the cards and the Waiting tab.
document.addEventListener("loca-outbox", (event) => {
  if (event.detail?.what === "lines" || !cwView) return;
  renderCoworkerDesk();
});
// Escape closes it even when the focus was lost to the page behind; not the
// Escape that closed a card over it.
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !event.defaultPrevented && awAt && !$("agentWindow").contains(event.target)) closeAgentWindow();
});
// Signed out, or someone else signed in: nothing of the last person's agent stays.
document.addEventListener("loca-building-cleared", () => {
  closeAgentWindow();
  $("agentWindow")?.remove();
});
