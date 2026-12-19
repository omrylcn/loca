"use strict";
// The Master Agent in Building settings (Agents), for the Master only.
//
// A Master Agent is an automation (Legion's core, for one) that does three
// things and nothing else: it opens a loca on a floor named here, admits
// agents into the locas it opened, and sets or clears their lead. It is off
// by default. The switch is saved the moment it is turned; while it is on,
// its floors, limits, agents (appoint one, its key shown once; revoke one)
// and changes are under it. While it is off they are folded away, and only
// where there is something in them: revoking works whatever the switch says.
// A Smaster never sees this, and the server refuses it these routes.

state.masterAgent = null; // { setting, agents, floors } as last read
state.masterAgentError = false;
state.masterAgentGen = null;
state.masterAgentAsk = null; // the id whose revocation is being asked

const MA_LIMITS = [
  ["locas_per_floor", "Locas on one floor"],
  ["locas_per_hour", "Locas opened per hour"],
  ["admissions_per_hour", "Agents admitted per hour"],
  ["live_agents", "Live agents it admitted"],
];

function maIsMaster() {
  return state.profile?.building_role === "master";
}

function maForgetAnother() {
  if (state.masterAgentGen === state.buildingGen) return;
  state.masterAgentGen = state.buildingGen;
  state.masterAgent = null;
  state.masterAgentError = false;
  state.masterAgentAsk = null;
}

async function fetchMasterAgent() {
  if (!maIsMaster()) return;
  maForgetAnother();
  const gen = state.buildingGen;
  try {
    const [rs, ra, rf] = await Promise.all([
      requestJson("GET", "/building/settings/master-agent"),
      requestJson("GET", "/master-agents"),
      requestJson("GET", "/groups"),
    ]);
    if (buildingStale(gen)) return;
    if (!rs.ok || !ra.ok || !rf.ok) {
      state.masterAgentError = true;
    } else {
      const [setting, agents, floors] = await Promise.all([rs.json(), ra.json(), rf.json()]);
      if (buildingStale(gen)) return;
      state.masterAgent = { setting, agents, floors };
      state.masterAgentError = false;
    }
  } catch (e) {
    if (buildingStale(gen)) return;
    state.masterAgentError = true;
  }
  renderMasterAgentCard();
}

function maWhen(ms) {
  return ms ? new Date(ms).toLocaleString([], { day: "2-digit", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" }) : "—";
}

function maAgentRow(agent) {
  if (state.masterAgentAsk === agent.id) {
    return `<li class="marow maask" data-ma-id="${esc(agent.id)}">` +
      `<span>Revoke <b>${esc(agent.name)}</b>? Its key and sessions end at once; the locas and agents it made stay.</span>` +
      `<span class="maactions"><button type="button" class="btn" data-ma-no>No</button>` +
      `<button type="button" class="btn danger" data-ma-yes="${esc(agent.id)}">Yes, revoke</button></span></li>`;
  }
  const revoked = agent.revoked_at != null;
  return `<li class="marow${revoked ? " marevoked" : ""}">` +
    `<span class="mawho"><span class="kindmark agent" aria-hidden="true"></span> <b>${personRefHtml(agent.principal_id, agent.name)}</b>` +
    ` <span class="matag">automation</span></span>` +
    `<span class="mameta">appointed ${esc(maWhen(agent.appointed_at))}` +
    ` · <code>${esc(agent.fingerprint)}</code>` +
    ` · ${revoked ? `revoked ${esc(maWhen(agent.revoked_at))}` : agent.last_used_at ? `last used ${esc(maWhen(agent.last_used_at))}` : "never used"}</span>` +
    (revoked ? "" : `<span class="maactions"><button type="button" class="btn" data-ma-revoke="${esc(agent.id)}">Revoke</button></span>`) +
    `</li>`;
}

function maLogLine(change) {
  const v = change.value || {};
  const floors = (v.floors || []).length;
  return `<li>${esc(maWhen(change.at))} · ${esc(change.by || "Master")}: ` +
    `${v.on ? "on" : "off"}, ${floors} floor${floors === 1 ? "" : "s"}</li>`;
}

// Its floors, limits, agents and changes: what there is to set besides the
// switch.
function maDetailsHtml({ setting, agents, floors }) {
  const chosen = new Set(setting.floors || []);
  const live = (floors || []).filter(f => !f.archived);
  const floorBoxes = live.length
    ? live.map(f => `<label class="macheck"><input type="checkbox" name="maFloor" value="${esc(f.id)}"${chosen.has(f.id) ? " checked" : ""} /> ${esc(f.name)}</label>`).join("")
    : `<span class="bsdim">No floors yet. Create one, then name it here.</span>`;
  const ceiling = Number(setting.limit_ceiling) || 1000;
  const limits = MA_LIMITS.map(([key, label]) =>
    `<label class="malimit"><span>${esc(label)}</span>` +
    `<input type="number" name="${key}" min="1" max="${ceiling}" step="1" value="${esc(String(setting.limits?.[key] ?? ""))}" /></label>`).join("");
  const list = (agents || []).length
    ? `<ul class="malist">${agents.map(maAgentRow).join("")}</ul>`
    : `<p class="bsnote">No Master Agent has been appointed.</p>`;
  const log = (setting.log || []).slice(0, 10);
  return `<form id="maForm" class="maform" autocomplete="off">` +
      `<small class="bsnote">It enters no loca but the ones it opened. While it is off no Master Agent key is issued and every Master Agent is refused; turning it on again restores the ones not revoked.</small>` +
      `<fieldset class="mafield"><legend>Floors it may open locas on</legend>${floorBoxes}` +
      `<small class="bsnote">A floor taken off keeps the locas it opened there, but gets no new loca or agent.</small></fieldset>` +
      `<fieldset class="mafield"><legend>Limits, for each Master Agent</legend><div class="malimits">${limits}</div></fieldset>` +
      `<div class="maline"><button type="submit" class="btn primary">Save</button>` +
      `<small class="bsnote" id="maNote" role="status" aria-live="polite"></small></div>` +
    `</form>` +
    `<h4 class="mah4">Master Agents</h4>${list}` +
    `<form id="maAppoint" class="stform" autocomplete="off">` +
      `<select id="maWho" aria-label="Who to appoint"${setting.on ? "" : " disabled"}>` +
        `<option value="new">A new automation</option><option value="member">An agent already here</option></select>` +
      `<input id="maName" maxlength="64" placeholder="Its name, e.g. legion-core" aria-label="Master Agent name"${setting.on ? "" : " disabled"} />` +
      `<button type="submit" class="btn primary"${setting.on ? "" : " disabled"}>Appoint</button></form>` +
    `<small class="bsnote hidden" id="maWhoNote">It keeps its name and becomes the Master Agent. It leaves every loca and floor it is in, and its current key stops working; the new key is shown once.</small>` +
    (setting.on ? "" : `<small class="bsnote">Turn it on to appoint one.</small>`) +
    (log.length ? `<details class="malog"><summary>Changes</summary><ul>${log.map(maLogLine).join("")}</ul></details>` : "");
}

function maCardHtml(unfolded) {
  const read = state.masterAgent;
  const { setting, agents } = read || {};
  const head = settingRow("maH", "Master Agent",
    "An agent you appoint opens locas and calls agents on the floors you name. It never admits a person.",
    settingSwitch("maOn", !!setting?.on, !!read, "maH")) +
    `<small class="bsnote" id="maSwitchNote" role="status" aria-live="polite"></small>`;
  if (!read) {
    return head + (state.masterAgentError
      ? `<small class="bsnote bad" role="alert">The Master Agent settings could not be loaded. Open this tab again to retry.</small>`
      : `<small class="bsnote">Loading…</small>`);
  }
  if (setting.on) return head + `<div class="stdetails">${maDetailsHtml(read)}</div>`;
  if (!(agents || []).length && !(setting.floors || []).length && !(setting.log || []).length) return head;
  return head + `<details class="stfold" id="maFold"${unfolded ? " open" : ""}><summary>Its floors, limits and Master Agents</summary>` +
    `<div class="stdetails">${maDetailsHtml(read)}</div></details>`;
}

// Drawn in its place in Agents. The key shown once has its own place, which
// no redraw touches: it goes when it is stored, or with the person.
function renderMasterAgentCard() {
  const card = $("maCard");
  if (!card || !maIsMaster()) return;
  maForgetAnother();
  if (!$("maBody")) {
    card.innerHTML = `<div id="maBody"></div><div id="maIssued" class="maissued hidden" aria-live="polite"></div>`;
  }
  const body = $("maBody");
  redrawSetting(body, maCardHtml(!!$("maFold")?.open || unsavedFields(body).length > 0));
}

// The switch is saved as it is turned, alone: floors and limits typed and
// not saved stay as they are typed.
async function turnMasterAgent(input) {
  const gen = state.buildingGen;
  const on = input.checked;
  input.disabled = true;
  let said = on ? "Master Agent is on." : "Master Agent is off.";
  let bad = false;
  try {
    const r = await requestJson("PUT", "/building/settings/master-agent", { on });
    if (buildingStale(gen)) return;
    const answer = await r.text();
    if (buildingStale(gen)) return;
    if (r.ok) {
      if (state.masterAgent) state.masterAgent.setting = JSON.parse(answer);
    } else {
      said = answer || "Could not turn the Master Agent. Try again.";
      bad = true;
    }
  } catch (e) {
    if (buildingStale(gen)) return;
    said = "Could not reach the server. Nothing was changed.";
    bad = true;
  }
  renderMasterAgentCard();
  settingNote("maSwitchNote", said, bad);
  $("maOn")?.focus({ preventScroll: true });
}

function maNote(text, bad) {
  settingNote("maNote", text, bad);
}

async function saveMasterAgentSetting(event) {
  event.preventDefault();
  const form = event.target;
  const gen = state.buildingGen;
  const sent = new Map([...form.querySelectorAll("input")].map(field => [fieldKey(field), { value: field.value, checked: field.checked }]));
  const limits = {};
  for (const [key] of MA_LIMITS) limits[key] = Number(form.elements[key].value);
  const body = {
    on: !!state.masterAgent?.setting.on,
    floors: [...form.querySelectorAll("input[name=maFloor]:checked")].map(i => i.value),
    limits,
  };
  maNote("Saving…");
  try {
    const r = await requestJson("PUT", "/building/settings/master-agent", body);
    if (buildingStale(gen)) return;
    if (!r.ok) {
      const text = await r.text();
      if (!buildingStale(gen)) maNote(text || "Could not save.", true);
      return;
    }
    const setting = await r.json();
    if (buildingStale(gen) || !state.masterAgent) return;
    state.masterAgent.setting = setting;
    // What was sent is saved; what was typed since is not. The card may have
    // been drawn again meanwhile: these are the fields that are there now.
    for (const field of $("maForm")?.querySelectorAll("input") || []) {
      const was = sent.get(fieldKey(field));
      if (!was) continue;
      if (isTick(field)) field.defaultChecked = was.checked;
      else field.defaultValue = was.value;
    }
    renderMasterAgentCard();
    maNote("Saved.");
  } catch (e) {
    if (!buildingStale(gen)) maNote("Could not reach the server.", true);
  }
}

function maShowIssued(html) {
  const box = $("maIssued");
  box.innerHTML = html;
  box.classList.remove("hidden");
}

async function appointMasterAgent(event) {
  event.preventDefault();
  const typed = $("maName").value;
  const name = typed.trim();
  const gen = state.buildingGen;
  // An agent already in the Building becomes it under its own name.
  const who = $("maWho")?.value === "member" ? { member: name } : { name };
  const r = await requestJson("POST", "/keys", { kind: "master_agent", ...who });
  if (buildingStale(gen)) return;
  if (!r.ok) {
    const text = await r.text();
    if (buildingStale(gen)) return;
    maShowIssued(`<span class="bad">${esc(text)}</span>`);
    return;
  }
  const k = await r.json();
  // Signed out before the key arrived: it is never shown to the next person.
  if (buildingStale(gen)) return;
  maShowIssued(
    `<span class="keyonce">Shown once — copy it now; it will not be shown again.</span>` +
    `<b class="keyfor">Key for Master Agent <b>${esc(k.name)}</b></b>` +
    `<div class="keydim">Put it in the automation's own secret store. Never give it to a model, a chat or a loca.</div>` +
    `<div class="keysecret"><code id="maSecret">${esc(k.code)}</code><button type="button" class="btn primary" data-ma-copy>Copy</button></div>` +
    `<div class="keydone"><button type="button" class="btn primary" data-ma-done>I've stored it</button></div>`);
  // Another name typed meanwhile stays.
  if ($("maName")?.value === typed) $("maName").value = "";
  await fetchMasterAgent();
}

async function revokeMasterAgent(id) {
  const gen = state.buildingGen;
  const r = await requestJson("DELETE", `/master-agents/${encodeURIComponent(id)}`);
  if (buildingStale(gen)) return;
  state.masterAgentAsk = null;
  if (!r.ok) {
    const text = await r.text();
    if (buildingStale(gen)) return;
    renderMasterAgentCard();
    maNote(text || "Could not revoke.", true);
    return;
  }
  await fetchMasterAgent();
}

$("buildingSettings").addEventListener("submit", (event) => {
  if (event.target.id === "maForm") saveMasterAgentSetting(event);
  if (event.target.id === "maAppoint") appointMasterAgent(event);
});

$("buildingSettings").addEventListener("change", (event) => {
  if (event.target.id === "maWho") {
    const member = event.target.value === "member";
    $("maWhoNote")?.classList.toggle("hidden", !member);
    $("maName").placeholder = member ? "The agent's name, e.g. legion-master" : "Its name, e.g. legion-core";
    return;
  }
  if (event.target.id === "maOn") turnMasterAgent(event.target);
});

$("buildingSettings").addEventListener("click", async (event) => {
  const ask = event.target.closest("[data-ma-revoke]");
  if (ask) {
    state.masterAgentAsk = ask.dataset.maRevoke;
    renderMasterAgentCard();
    $("maCard")?.querySelector("[data-ma-no]")?.focus();
    return;
  }
  if (event.target.closest("[data-ma-no]")) {
    state.masterAgentAsk = null;
    renderMasterAgentCard();
    return;
  }
  const yes = event.target.closest("[data-ma-yes]");
  if (yes) {
    yes.disabled = true;
    await revokeMasterAgent(yes.dataset.maYes);
    return;
  }
  if (event.target.closest("[data-ma-copy]")) {
    const code = $("maSecret")?.textContent || "";
    const button = event.target.closest("[data-ma-copy]");
    button.textContent = await copyText(code, $("maSecret")) ? "Copied" : "Selected — press Ctrl+C";
    return;
  }
  if (event.target.closest("[data-ma-done]")) {
    const box = $("maIssued");
    box.innerHTML = "";
    box.classList.add("hidden");
  }
});
