"use strict";
// Building › Settings › Outbox: the Building's model (kind, address, model, key, Test), whether it may send, Building rules, the policies.
//
// buildingsettings.js gives it its section and calls `fetchBuildingOutbox`
// and `renderBuildingOutbox`. GET /building/outbox is the Master's and the
// Smasters'; only the Master changes anything (PUT /building/outbox, PUT and
// DELETE /building/outbox/key, POST /building/outbox/test), and a Smaster
// reads the same rows with nothing to change. A switch or a select saves as
// it is turned, once: a value the Building keeps already is not sent again,
// and a refused select goes back to what the Building keeps; an address or a
// model name saves when it is left; a rule when it is added or taken away. The key is typed into a password field, sent once
// in the body of its PUT and the field emptied before anything is drawn
// again: it is never shown, kept in a variable, put in a URL or in storage;
// the page says only that one is saved. A refusal is the server's own
// sentence under the row it came from. outboxCore says each line.

let boView = null;          // the last GET /building/outbox
let boGen = null;
let boError = false;
let boSaid = new Map();     // a row's key -> what its last change said
let boReplacing = false;    // the key's field is open over a saved key
let boTested = null;        // the last Test's answer on this page
let boTesting = false;
let boQueue = Promise.resolve();   // writes go one after another, none dropped

function boFresh() {
  if (boGen === state.buildingGen) return;
  boGen = state.buildingGen;
  boView = null;
  boError = false;
  boSaid = new Map();
  boReplacing = false;
  boTested = null;
  boTesting = false;
  boQueue = Promise.resolve();
}

async function fetchBuildingOutbox() {
  const role = state.profile?.building_role;
  if (role !== "master" && role !== "smaster") return;
  boFresh();
  const gen = state.buildingGen;
  try {
    const r = await requestJson("GET", "/building/outbox");
    if (buildingStale(gen)) return;
    boError = !r.ok;
    if (r.ok) boView = await r.json();
  } catch (error) {
    if (buildingStale(gen)) return;
    console.warn("building outbox: the settings could not be read", error);
    boError = true;
  }
  if (!buildingStale(gen)) renderBuildingOutbox();
}

function boSaidHtml(key) {
  const said = boSaid.get(key);
  return `<small class="bsnote${said?.bad ? " bad" : ""}" data-bo-said="${key}" role="status" aria-live="polite">${esc(said?.text || "")}</small>`;
}
function boOptions(options, chosen) {
  return options.map(o => `<option value="${o.value}"${o.value === chosen ? " selected" : ""}>${esc(o.label)}</option>`).join("");
}

function boKeyHtml(s, can) {
  const saved = outboxCore.keyLine(s, state.name);
  const field = `<input type="password" id="boKey" autocomplete="new-password" spellcheck="false" placeholder="Paste the key" aria-labelledby="boKeyH" />` +
    `<button type="button" class="btn" id="boKeySave" data-bo-act="key-save">Save</button>`;
  if (!can) return `<div class="boline">${s.key_set ? `${esc(saved)} <span class="botag">never shown again</span>` : `<span class="bsdim">No key saved.</span>`}</div>`;
  if (s.key_state === "enter_again") return `<div class="boline"><span>${esc(saved)}</span>${field}</div>`;
  if (!s.key_set) return `<div class="boline">${field}</div>`;
  if (boReplacing) return `<div class="boline">${field}<button type="button" class="btn" data-bo-act="key-cancel">Cancel</button></div>`;
  return `<div class="boline">${esc(saved)} <span class="botag">never shown again</span>` +
    `<button type="button" class="btn" data-bo-act="key-replace">Replace</button><button type="button" class="btn" data-bo-act="key-remove">Remove</button></div>`;
}

// What the least policy lets approvers choose: the server's `policies`.
function boLeastNote(s) {
  const may = (s.policies || []).map(p => p.label);
  const choose = may.length ? may.join(", ") : "nothing";
  return `${esc(outboxCore.policyLabel(s.least_policy, s.every_policy))}: approvers choose ${esc(choose)}. Raised, agents below it are raised too and their approvers are told.`;
}

function buildingOutboxHtml(s, can) {
  const off = can ? "" : " disabled";
  const test = boTesting ? { tone: "", text: "Testing…" } : outboxCore.testLine(s, boTested);
  const online = outboxCore.onlineSettingsLine(s);
  const onlineLine = !online ? ""
    : online.online ? `<p class="bsnote"><b>Online:</b> held messages and the rules are sent to <b>${esc(online.host)}</b> to be checked. ` +
      `People who choose a model check for an agent are told this; a message it checked says so.</p>`
      : `<p class="bsnote"><b>On this machine:</b> held messages and the rules go to the model at this address and nowhere else.</p>`;
  const rules = s.rules || [];
  const unavailable = s.available === false ? `<small class="bsnote bad">${esc(OUTBOX_UNAVAILABLE)}</small>` : "";
  const policyOff = can && s.available !== false ? "" : " disabled";
  return settingRow("boModelH", "Outbox model",
    "Checks an agent's held message against the rules below in a second or two. It never discards: what it does not pass waits for a person, as today.",
    settingSwitch("boEnabled", s.enabled, can, "boModelH")) + boSaidHtml("enabled") +
    `<div class="bogrid">` +
      `<label for="boKind">Kind</label><select id="boKind" data-bo-field="kind"${off}>${boOptions(outboxCore.KINDS, s.kind)}</select>` +
      `<label for="boAddress">Address</label><input id="boAddress" data-bo-field="address" value="${esc(s.address || "")}" placeholder="https://openrouter.ai/api/v1" autocomplete="off" spellcheck="false"${off} />` +
      `<label for="boModel">Model</label><input id="boModel" data-bo-field="model" list="boModels" value="${esc(s.model || "")}" autocomplete="off" spellcheck="false"${off} />` +
      `<datalist id="boModels">${(s.suggested_models || []).map(m => `<option value="${esc(m)}"></option>`).join("")}</datalist>` +
      `<span class="bolabel" id="boKeyH">Key</span>${boKeyHtml(s, can)}` +
      (can ? `<span></span><div class="boline"><button type="button" class="btn" id="boTest" data-bo-act="test"${boTesting ? " disabled" : ""}>Test</button>` +
        `<span class="bosay ${test.tone}" id="boTestSaid" role="status">${esc(test.text)}</span></div>`
        : test.text ? `<span></span><div class="boline"><span class="bosay ${test.tone}" id="boTestSaid">${esc(test.text)}</span></div>` : "") +
    `</div>` + boSaidHtml("model") + onlineLine +
    settingRow("boSendH", "The model may send messages",
      "Off: the model only advises and a person approves every message. On: an approver may let it send what passes every rule. Never in a Birebir, never with files.",
      settingSwitch("boMaySend", s.may_send, can, "boSendH")) + boSaidHtml("may_send") +
    `<div class="bosub borules"><h3 id="boRulesH">Building rules</h3>` +
      `<p>Every check keeps these. Approvers add rules for the agents they approve; nobody removes these but you.</p>` +
      (rules.length ? `<ul aria-labelledby="boRulesH">${rules.map((rule, i) => `<li><span>${esc(rule)}</span>` +
        (can ? `<button type="button" class="cwx" data-bo-act="rule-remove" data-bo-rule="${i}" aria-label="Remove the rule: ${esc(rule)}">✕</button>` : "") + `</li>`).join("")}</ul>` : "") +
      (can && rules.length < (Number(s.rules_max) || 0) ? `<div class="boline"><input id="boRuleNew" maxlength="${Number(s.rule_chars_max) || 0}" placeholder="Add a rule (one sentence)" aria-labelledby="boRulesH" autocomplete="off" />` +
        `<button type="button" class="btn" data-bo-act="rule-add">Add</button></div>` : "") + boSaidHtml("rules") + `</div>` +
    settingRow("boNewH", "Policy for a new agent",
      "Given to an agent when it joins, and preselected when someone becomes its coworker. Agents already here keep theirs.",
      `<select id="boNewPolicy" data-bo-field="new_agent_policy" aria-labelledby="boNewH"${policyOff}>${boOptions(outboxCore.policyOptions(s.policies, s.new_agent_policy, s.every_policy), s.new_agent_policy)}</select>`) +
    `<p class="bsnote bosays" id="boNewSays">${esc(outboxCore.policyChoice(s.new_agent_policy, s.every_policy).says)}</p>` + boSaidHtml("new_agent_policy") +
    settingRow("boLeastH", "The least an approver may choose", boLeastNote(s),
      `<select id="boLeast" data-bo-field="least_policy" aria-labelledby="boLeastH"${policyOff}>${boOptions(outboxCore.policyOptions(s.least_choices, s.least_policy, s.every_policy), s.least_policy)}</select>`) + boSaidHtml("least_policy") + unavailable +
    (s.last_24h ? `<div class="bosub"><h3>Last 24 hours</h3><p id="boLast24">${esc(outboxCore.last24(s.last_24h))}</p></div>` : "");
}

function renderBuildingOutbox() {
  const card = $("boCard");
  if (!card) return;
  boFresh();
  if (!boView) {
    drawSetting("boCard", boError
      ? `<div class="bbempty" role="alert">The Outbox settings could not be loaded. Open this section again to retry.</div>`
      : `<div class="bbempty">Loading…</div>`);
    return;
  }
  const can = state.profile?.building_role === "master" && boView.editable === true;
  // Drawn whole each time, so a refused switch goes back; what was typed
  // and not saved stays (redrawSetting).
  redrawSetting(card, buildingOutboxHtml(boView, can));
}

// One write, after any still going; `key` is the row that says what came
// of it. The view the server answers is drawn; the key's answer is not a
// view, so the settings are read. `field` names the select or field the
// write came from: refused, it goes back to what the Building keeps.
function boSend(method, path, body, key, done, field = "") {
  boQueue = boQueue.then(() => boWrite(method, path, body, key, done, field));
  return boQueue;
}
async function boWrite(method, path, body, key, done, field) {
  const gen = state.buildingGen;
  const before = boView;
  boSaid.delete(key);
  let refused = true;
  try {
    const r = await requestJson(method, path, body);
    if (buildingStale(gen)) return;
    if (r.ok) {
      const answer = await r.json();
      if (path === "/building/outbox") boView = answer;
      boSaid.set(key, { text: done(answer, before), bad: false });
      refused = false;
    } else {
      boSaid.set(key, { text: (await r.text()) || `Could not change it (the Building answered ${r.status}). Try again.`, bad: true });
    }
  } catch (error) {
    if (buildingStale(gen)) return;
    console.warn("building outbox: a change did not reach the Building", error);
    boSaid.set(key, { text: "Could not reach the server. Nothing was changed.", bad: true });
  }
  if (buildingStale(gen)) return;
  if (refused && field) boKeep(field, body?.[field]);
  if (path === "/building/outbox") renderBuildingOutbox(); else await fetchBuildingOutbox();
}

// A refused select shows what the Building keeps again, unless another
// value was picked meanwhile: so the redraw does not take the refused pick
// for one still to save (redrawSetting) and send it again.
function boKeep(field, sent) {
  const select = document.querySelector(`select[data-bo-field="${field}"]`);
  const kept = boView?.[field];
  if (!select || kept === undefined || select.value !== String(sent)) return;
  select.value = String(kept);
}

// A key the server took away with a change of where the model is.
const boMoved = (v, before) => (before?.key_set && !v.key_set
  ? "Saved. The key was saved for the model's old address or kind: enter it again." : "Saved.");
const BO_SAVED = {
  enabled: v => (v.enabled ? "The Outbox model is on." : "The Outbox model is off."),
  may_send: v => (v.may_send ? "The model may send what passes every rule." : "The model only advises."),
  kind: boMoved,
  address: boMoved,
  model: () => "Saved.",
  new_agent_policy: () => "Saved: an agent that joins from now on starts with it.",
  least_policy: () => "Saved.",
};
// A change of one field, sent once: a value the Building keeps already is
// not sent again (a select a redraw put back fires its change).
function boSave(field, value) {
  if (boView && String(boView[field] ?? "") === String(value)) return Promise.resolve();
  const key = ["kind", "address", "model"].includes(field) ? "model" : field;
  return boSend("PUT", "/building/outbox", { [field]: value }, key, BO_SAVED[field], field);
}

function boSaveKey() {
  const field = $("boKey");
  const key = field?.value.trim() || "";
  if (!field || !key) return;
  // The field is emptied before the request goes: nothing draws it again.
  field.value = "";
  boReplacing = false;
  boSend("PUT", "/building/outbox/key", { key }, "model", () => "Key saved.");
}

$("buildingSettings").addEventListener("change", (event) => {
  const target = event.target;
  if (target.id === "boEnabled") boSave("enabled", target.checked);
  else if (target.id === "boMaySend") boSave("may_send", target.checked);
  else if (target.dataset.boField) boSave(target.dataset.boField, target.value.trim());
});

$("buildingSettings").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  if (event.target.id === "boKey") { event.preventDefault(); boSaveKey(); }
  if (event.target.id === "boRuleNew") { event.preventDefault(); boAddRule(); }
});

function boAddRule() {
  const rule = $("boRuleNew")?.value.trim();
  if (!rule || !boView) return;
  boSend("PUT", "/building/outbox", { rules: [...(boView.rules || []), rule] }, "rules", () => "Rule added.").then(() => {
    if (!boSaid.get("rules")?.bad && $("boRuleNew")) { $("boRuleNew").value = ""; $("boRuleNew").defaultValue = ""; $("boRuleNew").focus(); }
  });
}

async function boTest() {
  if (boTesting) return;
  const gen = state.buildingGen;
  boTesting = true;
  renderBuildingOutbox();
  try {
    const r = await requestJson("POST", "/building/outbox/test");
    if (buildingStale(gen)) return;
    boTested = r.ok ? await r.json() : { ok: false, error: (await r.text()) || `the Building answered ${r.status}` };
  } catch (error) {
    if (buildingStale(gen)) return;
    console.warn("building outbox: Test did not reach the Building", error);
    boTested = { ok: false, error: "the Building could not be reached" };
  } finally {
    if (!buildingStale(gen)) boTesting = false;
  }
  if (!buildingStale(gen)) await fetchBuildingOutbox();
}

$("buildingSettings").addEventListener("click", (event) => {
  const button = event.target.closest("[data-bo-act]");
  if (!button) return;
  const act = button.dataset.boAct;
  if (act === "key-save") boSaveKey();
  else if (act === "key-replace") { boReplacing = true; renderBuildingOutbox(); $("boKey")?.focus(); }
  else if (act === "key-cancel") { $("boKey").value = ""; boReplacing = false; renderBuildingOutbox(); }
  else if (act === "key-remove") boSend("DELETE", "/building/outbox/key", undefined, "model", () => "Key removed.");
  else if (act === "test") boTest();
  else if (act === "rule-add") boAddRule();
  else if (act === "rule-remove" && boView) {
    const kept = (boView.rules || []).filter((_, i) => i !== Number(button.dataset.boRule));
    boSend("PUT", "/building/outbox", { rules: kept }, "rules", () => "Rule removed.");
  }
});

// The Master's notice that the model paused (`action: outbox-model`): read again.
document.addEventListener("loca-notices", (e) => {
  if ((e.detail || []).some(n => n?.action === "outbox-model")) fetchBuildingOutbox();
});
document.addEventListener("loca-building-cleared", () => { boGen = null; boFresh(); });
