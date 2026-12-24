"use strict";
// An agent's Outbox in Building › Coworker: its row on each card, Apply to all, later agents, a held message's verdict and Check again.
//
// coworkermanage.js puts `outboxRowHtml` under each agent's card and
// `outboxBarsHtml` over a person's agents; outboxpanel.js puts
// `outboxVerdictHtml` under each held message. outboxCore decides what each
// offers and says; this file paints it and sends what is changed: PUT
// /people/{id}/outbox-policy ({policy}, {check} or the whole {rules}), PUT
// /coworker/outbox (every agent the person approves, which the server
// finds), PUT /coworker/outbox-default, POST /outbox/{id}/check. A select
// saves as it is changed; what the server keeps is read again with the
// list. A refusal is the server's sentence, under the row it came from.
// What an approver may choose (policies, check steps), the rule limits and
// whether a check may be asked again are the server's answers.

let obpGen = null;
let obpOpen = new Set();       // agents whose rules are open
let obpDraft = new Map();      // agent id -> the rule being typed
let obpAll = null;             // {policy, check} chosen for Apply to all
let obpSaid = new Map();       // a row's key -> what its last change said
let obpQueue = Promise.resolve();   // changes go one after another, none dropped

function obpFresh() {
  if (obpGen === state.buildingGen) return;
  obpGen = state.buildingGen;
  obpOpen = new Set();
  obpDraft = new Map();
  obpAll = null;
  obpSaid = new Map();
  obpQueue = Promise.resolve();
}

// Whether the Outbox works in this Building now, as the tab's list says: off
// with the coworker rules, nothing of it is drawn anywhere.
function outboxWorks(view) { return view?.outbox?.building?.available === true; }

function obpSaidHtml(key) {
  const said = obpSaid.get(key);
  return said ? `<p class="cwsaid${said.bad ? " bad" : ""}" role="${said.bad ? "alert" : "status"}">${esc(said.text)}</p>` : "";
}
function obpOptions(options, chosen) {
  return options.map(o => `<option value="${o.value}"${o.value === chosen ? " selected" : ""}>${esc(o.label)}</option>`).join("");
}

// ---- The row under a card --------------------------------------------------

function outboxRowHtml(agent, view) {
  obpFresh();
  const out = agent.outbox;
  if (!out || !outboxWorks(view)) return "";
  const building = view.outbox.building;
  const id = esc(agent.id);
  const name = esc(agent.name);
  const rules = out.rules || [];
  const open = obpOpen.has(agent.id);
  const rulesMax = Number(building.rules_max) || 0;
  const list = open ? `<ul class="cwrules" aria-label="@${name}'s rules">` + rules.map((rule, i) =>
    `<li><span>${esc(rule)}</span><button type="button" class="cwx" id="obRuleRemove-${id}-${i}" data-ob-remove="${id}" data-ob-rule="${i}" aria-label="Remove the rule: ${esc(rule)}">✕</button></li>`).join("") + `</ul>` +
    (rules.length < rulesMax
      ? `<div class="cwacts cwruleadd"><input id="obRuleNew-${id}" data-ob-new="${id}" maxlength="${Number(building.rule_chars_max) || 0}" placeholder="Add a rule (one sentence)" aria-label="A rule for @${name}" value="${esc(obpDraft.get(agent.id) || "")}" />` +
        `<button type="button" class="btn" id="obRuleAdd-${id}" data-ob-add="${id}">Add</button></div>` : "") +
    ((building.rules || []).length ? `<p class="cwfoot">And the Building's ${(building.rules || []).length === 1 ? "rule" : `${building.rules.length} rules`} (Settings › Outbox).</p>` : "") : "";
  const free = outboxCore.checkOff(out.policy);
  const online = out.check === "me" || free ? "" : outboxCore.onlineLine(building);
  return `<div class="grpmembers cwoutbox"><span class="grplabel" id="obHead-${id}">Outbox</span><div class="cwacts">` +
    `<select id="obPolicy-${id}" data-ob-agent="${id}" data-ob-part="policy" aria-label="Policy for @${name}">${obpOptions(outboxCore.policyOptions(out.policies, out.policy, building.every_policy), out.policy)}</select>` +
    `<select id="obCheck-${id}" data-ob-agent="${id}" data-ob-part="check" aria-label="How @${name}'s messages are checked"${free ? ` disabled title="Nothing is held while its messages are sent freely"` : ""}>${obpOptions(outboxCore.checkOptions(out.checks, out.check), out.check)}</select>` +
    `<button type="button" class="btn" id="obRules-${id}" data-ob-rules="${id}" aria-expanded="${open}">Rules (${rules.length}) ${open ? "▾" : "▸"}</button></div>` +
    `<p class="cwfoot obsays" id="obSays-${id}">${esc(out.choice?.says || "")}</p>` +
    list + (online ? `<p class="cwfoot">${esc(online)}</p>` : "") +
    obpSaidHtml(`agent:${agent.id}`) + `</div>`;
}

// ---- Over a person's agents: all of them at once, and later ones ----------

function outboxBarsHtml(view) {
  obpFresh();
  if (!outboxWorks(view)) return "";
  const agents = view.agents || [];
  const out = view.outbox;
  const building = out.building;
  const later = out.default;
  // What Apply to all offers first: what every agent has, else the
  // person's choice for later agents.
  const same = part => (agents.length && agents.every(a => a.outbox?.[part] === agents[0].outbox?.[part]) ? agents[0].outbox[part] : later?.[part]);
  const all = obpAll || { policy: same("policy"), check: same("check") };
  const policies = part => outboxCore.policyOptions(building.policies, part, building.every_policy);
  const checks = part => outboxCore.checkOptions(building.checks, part);
  const bar = `<div class="cwbulk"><b>Outbox of all ${agents.length === 1 ? "1 agent" : `${agents.length} agents`}:</b> ` +
    `<select id="obAllPolicy" data-ob-all="policy" aria-label="Policy for all your agents">${obpOptions(policies(all.policy), all.policy)}</select> ` +
    `<select id="obAllCheck" data-ob-all="check" aria-label="How all your agents' messages are checked">${obpOptions(checks(all.check), all.check)}</select> ` +
    `<button type="button" class="btn" id="obAllApply" data-ob-apply>Apply to all</button>${obpSaidHtml("all")}</div>`;
  const laterBar = later ? `<div class="cwbulk"><b>Agents that become mine later:</b> ` +
    `<select id="obLaterPolicy" data-ob-later="policy" aria-label="Policy for agents that become yours">${obpOptions(policies(later.policy), later.policy)}</select> ` +
    `<select id="obLaterCheck" data-ob-later="check" aria-label="How agents that become yours are checked">${obpOptions(checks(later.check), later.check)}</select> ` +
    `<span>asked once when one does; this is preselected</span>${obpSaidHtml("later")}</div>` : "";
  return `<div class="cwbars">${bar}${laterBar}</div>`;
}

// ---- A held message's verdict ------------------------------------------------

// The agent's check step, from the tab's list (a hold does not carry it).
function obpCheckOf(agentId) {
  const all = [...(cwView?.agents || []), ...(cwView?.unclaimed || [])];
  return all.find(a => a.id === agentId)?.outbox?.check || "me";
}

function outboxVerdictHtml(hold) {
  const said = outboxCore.verdict(hold.judge, obpCheckOf(hold.agent_principal));
  if (!said) return "";
  const id = Number(hold.id);
  return `<div class="obverdict ${said.tone}" data-ob-verdict="${id}"><b>${esc(said.text)}</b>` +
    (said.small ? ` <small>${esc(said.small)}</small>` : "") +
    (said.files ? ` <small class="obfiles">${esc(said.files)}</small>` : "") +
    (said.again ? ` <button type="button" class="obxbtn" id="obCheckAgain-${id}" data-ob-check="${id}">Check again</button>` : "") +
    obpSaidHtml(`hold:${id}`) + `</div>`;
}

// ---- What a change does -------------------------------------------------------

// One write after another; `key` is the row that says what came of it,
// `done` its line on a 2xx answer. The tab's list (and the Outbox) are read
// again.
function obpSend(method, path, body, key, done) {
  obpQueue = obpQueue.then(() => obpWrite(method, path, body, key, done));
  return obpQueue;
}
async function obpWrite(method, path, body, key, done) {
  const gen = state.buildingGen;
  obpSaid.delete(key);
  try {
    const r = await requestJson(method, path, body);
    if (buildingStale(gen)) return;
    if (r.ok) obpSaid.set(key, { text: await done(r), bad: false });
    else obpSaid.set(key, { text: (await r.text()) || `Could not change it (the Building answered ${r.status}). Try again.`, bad: true });
  } catch (error) {
    if (buildingStale(gen)) return;
    console.warn("outbox: a change did not reach the Building", error);
    obpSaid.set(key, { text: "Could not reach the Building. Nothing was changed.", bad: true });
  }
  if (buildingStale(gen)) return;
  cwDrawnAgain();
  await fetchCoworkerDesk();
  outbox.load();
}

function obpAgent(id) {
  return [...(cwView?.agents || []), ...(cwView?.unclaimed || [])].find(a => a.id === id) || null;
}

function obpRules(id, rules, said) {
  return obpSend("PUT", `/people/${encodeURIComponent(id)}/outbox-policy`, { rules }, `agent:${id}`, async () => said);
}

$("coworkerPane").addEventListener("change", (event) => {
  const target = event.target;
  if (target.dataset.obAgent) {
    const id = target.dataset.obAgent;
    const part = target.dataset.obPart;
    obpSend("PUT", `/people/${encodeURIComponent(id)}/outbox-policy`, { [part]: target.value }, `agent:${id}`, async () => "Saved.");
  } else if (target.dataset.obAll) {
    const all = obpAll || { policy: $("obAllPolicy").value, check: $("obAllCheck").value };
    obpAll = { ...all, [target.dataset.obAll]: target.value };
  } else if (target.dataset.obLater) {
    const body = { policy: $("obLaterPolicy").value, check: $("obLaterCheck").value };
    obpSend("PUT", "/coworker/outbox-default", body, "later", async () => "Saved: an agent that becomes yours starts with this.");
  }
});

$("coworkerPane").addEventListener("input", (event) => {
  const id = event.target.dataset.obNew;
  if (id) obpDraft.set(id, event.target.value);
});

function obpAddRule(id) {
  const agent = obpAgent(id);
  const rule = (obpDraft.get(id) || "").trim();
  if (!agent || !rule) return;
  obpRules(id, [...(agent.outbox?.rules || []), rule], "Rule added.").then(() => {
    if (!obpSaid.get(`agent:${id}`)?.bad) { obpDraft.delete(id); cwDrawnAgain(); $(`obRuleNew-${id}`)?.focus(); }
  });
}

$("coworkerPane").addEventListener("keydown", (event) => {
  const id = event.target.dataset?.obNew;
  if (id && event.key === "Enter" && !event.isComposing) { event.preventDefault(); obpAddRule(id); }
});

$("coworkerPane").addEventListener("click", (event) => {
  const target = event.target;
  const rules = target.closest("[data-ob-rules]");
  if (rules) {
    const id = rules.dataset.obRules;
    if (obpOpen.has(id)) obpOpen.delete(id); else obpOpen.add(id);
    cwDrawnAgain();
    return;
  }
  const add = target.closest("[data-ob-add]");
  if (add) { obpAddRule(add.dataset.obAdd); return; }
  const remove = target.closest("[data-ob-remove]");
  if (remove) {
    const id = remove.dataset.obRemove;
    const agent = obpAgent(id);
    if (!agent) return;
    const kept = (agent.outbox?.rules || []).filter((_, i) => i !== Number(remove.dataset.obRule));
    obpRules(id, kept, "Rule removed.");
    return;
  }
  if (target.closest("[data-ob-apply]")) {
    const body = { policy: $("obAllPolicy").value, check: $("obAllCheck").value };
    obpSend("PUT", "/coworker/outbox", body, "all", async (r) => {
      const n = ((await r.json()).agents || []).length;
      obpAll = null;
      return `Applied to ${n === 1 ? "1 agent" : `${n} agents`}.`;
    });
  }
});

// Check again, from a held message in the Outbox list.
document.addEventListener("click", (event) => {
  const again = event.target.closest("[data-ob-check]");
  if (!again) return;
  const id = Number(again.dataset.obCheck);
  obpFresh();
  const gen = state.buildingGen;
  again.disabled = true;
  obpSaid.delete(`hold:${id}`);
  requestJson("POST", `/outbox/${id}/check`).then(async (r) => {
    if (buildingStale(gen)) return;
    if (!r.ok) obpSaid.set(`hold:${id}`, { text: (await r.text()) || `Could not ask again (the Building answered ${r.status}).`, bad: true });
    outbox.load();
  }, (error) => {
    if (buildingStale(gen)) return;
    console.warn("outbox: Check again did not reach the Building", error);
    obpSaid.set(`hold:${id}`, { text: "Could not reach the Building. Try again.", bad: true });
    outbox.load();
  });
});
