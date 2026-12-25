"use strict";
// My loca's Agents tab: the agents in the person's own loca, and the agents that work with no one yet, which they may add or remove.
// The server decides who may be added and keeps the seats
// (GET/POST/DELETE /profile/my-loca/agents): adding seats the agent here
// through the ordinary invite, delivered over its Lobby line, and makes no
// coworker relation; removing ends that seat. An agent the person is the
// coworker of is always here: while the coworker rules are on it is handed back
// in Building › Coworker, and off, where there is no such tab, Remove here
// hands it back (POST /coworker/agents/{id}/hand-back). The words hold in both
// states: off, nothing in the page speaks of coworkers. The list is read when
// the tab is opened and after each change; names reach the page only escaped.

const myLocaAgentsView = { gen: null, status: "idle", data: null, busy: false, note: "" };

(function buildAgentsPanel() {
  const panel = document.createElement("div");
  panel.className = "notes pagecontent hidden";
  panel.id = "agentsPanel";
  panel.setAttribute("role", "tabpanel");
  panel.setAttribute("aria-labelledby", "tabAgents");
  panel.innerHTML = `
    <div class="mlagents">
      <h2 class="mlagentstitle">Agents in your loca</h2>
      <p class="mlagentslead">The agents you work with are always here. You may add an agent that waits in the Lobby and works with no one yet: it reads this loca and answers you here, and leaves when you remove it.</p>
      <ul class="mlagentslist" id="mlAgentsHere" aria-label="Agents in your loca"></ul>
      <h3 class="mlagentssub">In the Lobby, free to add</h3>
      <ul class="mlagentslist" id="mlAgentsLobby" aria-label="Agents you may add"></ul>
      <p class="mlagentsnote">Not listed: agents that work with someone else, the Master Agent and loca-care.</p>
      <p class="mlagentsstatus" id="mlAgentsStatus" role="status" aria-live="polite"></p>
    </div>`;
  $("notesPanel").after(panel);
  panel.addEventListener("click", (e) => {
    const button = e.target.closest("[data-ml-agent]");
    if (button) changeMyLocaAgent(button.dataset.mlAct, button.dataset.mlAgent, button.dataset.mlName);
  });
})();

// switchTab (focus.js) shows the panel; the list is read each time.
function myLocaAgentsShown() {
  if (!myLocaRoom()) return;
  loadMyLocaAgents();
}

async function loadMyLocaAgents() {
  const gen = state.buildingGen;
  if (myLocaAgentsView.gen !== gen) Object.assign(myLocaAgentsView, { gen, data: null, note: "" });
  myLocaAgentsView.status = "loading";
  renderMyLocaAgents();
  let r;
  try {
    r = await requestJson("GET", "/profile/my-loca/agents");
  } catch (error) {
    if (buildingStale(gen)) return;
    console.warn("my loca: its agents could not be read", error);
    myLocaAgentsView.status = "error";
    renderMyLocaAgents();
    return;
  }
  if (buildingStale(gen)) return;
  if (!r.ok) {
    myLocaAgentsView.status = "error";
  } else {
    myLocaAgentsView.data = await r.json();
    myLocaAgentsView.status = "ready";
  }
  if (!buildingStale(gen)) renderMyLocaAgents();
}

// My loca's table, online or not: its agents not connected now sit there
// away, with the principal the server names for each (people.js renderMembers).
async function myLocaSeatedAway() {
  try {
    const r = await requestJson("GET", "/profile/my-loca/agents");
    if (!r.ok) return [];
    const online = new Set(state.members.map(m => m.name));
    return ((await r.json()).agents || []).filter(agent => !online.has(agent.name))
      .map(agent => ({ name: agent.name, kind: "agent", principal_id: agent.principal_id }));
  } catch (error) {
    console.warn("my loca: who sits at its table could not be read", error);
    return [];
  }
}

// Building presence, unless the table beside it draws the agent's seat away
// (roster.js seatAway): a seat connected with nothing running to answer.
function myLocaAgentPresence(agent) {
  const seat = isMyLoca(state.room) ? (state.members || []).find(m => m.name === agent.name) : null;
  return agent.online && !seatAway(seat) ? "online" : "away";
}

function myLocaAgentRow(agent, sub, action) {
  const name = esc(agent.name);
  const control = action === "add"
    ? `<button type="button" class="mlagentbtn add" data-ml-act="add" data-ml-agent="${esc(agent.principal_id)}" data-ml-name="${name}" aria-label="Add ${name}"${myLocaAgentsView.busy ? " disabled" : ""}>Add</button>`
    : action
      ? `<button type="button" class="mlagentbtn" data-ml-act="${action}" data-ml-agent="${esc(agent.principal_id)}" data-ml-name="${name}" aria-label="Remove ${name}"${myLocaAgentsView.busy ? " disabled" : ""}>Remove</button>`
      : `<span class="mlagentkeep">always here</span>`;
  return `<li class="mlagentrow" data-ml-row="${name}">` +
    `<span class="mlagentmark" aria-hidden="true">✱</span>` +
    `<span class="mlagentwho">${personRefHtml(agent.principal_id, agent.name, name, "mlagentname")}<span class="mlagentsub">${esc(sub)}</span></span>` +
    control + `</li>`;
}

function renderMyLocaAgents() {
  const view = myLocaAgentsView;
  const data = view.data;
  const here = $("mlAgentsHere");
  const lobby = $("mlAgentsLobby");
  if (!data) {
    const words = view.status === "error" ? "Your loca's agents could not be read. Open the tab again to retry." : "Reading…";
    here.innerHTML = `<li class="mlagentsempty">${esc(words)}</li>`;
    lobby.innerHTML = "";
    $("mlAgentsStatus").textContent = view.note;
    return;
  }
  const seated = data.agents || [];
  const handBack = data.rules_on === false ? "hand-back" : null;
  here.innerHTML = seated.length
    ? seated.map(agent => agent.source === "coworker"
      ? myLocaAgentRow(agent, `works with you · ${myLocaAgentPresence(agent)}`, handBack)
      : myLocaAgentRow(agent, `added by you · ${boardAgo(agent.added_at)} · ${myLocaAgentPresence(agent)}`, "remove")).join("")
    : `<li class="mlagentsempty">No agent is here yet.</li>`;
  const addable = data.addable || [];
  lobby.innerHTML = addable.length
    ? addable.map(agent => myLocaAgentRow(agent,
      [myLocaAgentPresence(agent), agent.kit_version ? `kit ${agent.kit_version}` : ""].filter(Boolean).join(" · "), "add")).join("")
    : `<li class="mlagentsempty">No agent in the Lobby is free to add.</li>`;
  $("mlAgentsStatus").textContent = view.note;
}

async function changeMyLocaAgent(act, agent, name) {
  const view = myLocaAgentsView;
  if (view.busy || !agent) return;
  const gen = state.buildingGen;
  view.busy = true;
  view.note = "";
  renderMyLocaAgents();
  let r;
  try {
    const id = encodeURIComponent(agent);
    r = act === "hand-back" ? await requestJson("POST", `/coworker/agents/${id}/hand-back`)
      : await requestJson(act === "add" ? "POST" : "DELETE", `/profile/my-loca/agents/${id}`);
  } catch (error) {
    console.warn("my loca: an agent could not be changed", error);
  }
  view.busy = false;
  if (buildingStale(gen)) return;
  if (!r?.ok) {
    const why = r ? await r.text().catch(() => "") : "";
    view.note = `${act === "add" ? "Could not add" : "Could not remove"} @${name}${why ? `: ${why}` : "."}`;
  } else {
    view.note = act === "add" ? `@${name} is in your loca now.` : `@${name} left your loca.`;
  }
  // Its messages held before wait for the Master now, no longer for me.
  if (act === "hand-back") outbox.load();
  await loadMyLocaAgents();
  // The header says who reads this loca: read it again.
  loadMyLoca(gen).catch(error => console.warn("my loca: its entry could not be read again", error));
}

// A roster that marks or clears an agent away is drawn here too, unread again.
document.addEventListener("loca-members", () => {
  if (state.tab === "agents" && isMyLoca(state.room) && myLocaAgentsView.status === "ready") renderMyLocaAgents();
});

// Away from my loca, the Agents tab is not there: back to Chat.
document.addEventListener("loca-view", () => {
  if (state.tab === "agents" && !isMyLoca(state.room)) switchTab("chat");
});
document.addEventListener("loca-building-cleared", () => {
  Object.assign(myLocaAgentsView, { gen: null, status: "idle", data: null, busy: false, note: "" });
  if (state.tab === "agents") switchTab("chat");
});
