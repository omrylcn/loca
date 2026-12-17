"use strict";
// The Coworker rules in the page: the Master's switch in Building settings, and the People panel's Coworker tab.
//
// buildingsettings.js draws the switch's card with its own; keys.js
// syncBuildingTabs shows the tab while `coworkerTabShown()`.
//
// The switch is the Master's: one click turns it (PUT /building/settings
// {"coworker_rules"}), nothing asks again; a Smaster sees where it stands.
// A refusal is the server's own sentence, shown under it. While it is on,
// the Master also sees the agents paused on a floor without their coworker
// (`coworker_paused`: agent, floor, why, that floor's humans) and may set
// each one's coworker from them (PUT /people/:id/coworker) or let it stay
// (POST /coworker/agents/:id/stay), never entering the floor; the agent
// then works there again by itself. Nothing here takes an agent off a
// floor: a new coworker who is not on another of its floors leaves it
// paused there too, which the row says before the Set.
//
// The tab reads GET /coworker/agents: the viewer's agents, where each sits
// (a seat outside the coworker's reach is marked), and the entry requests
// waiting. It exists only while the rules are on, for a human who has
// agents or requests there, and for the Master. A human who is no rank gets
// the People button for this tab alone. The page opens no Lobby socket, so
// the `coworker_changed` frame is not heard as such: the list is read again
// when a notice arrives on the notification poll (every change a person
// must act on sends one), when the tab opens, at sign-in, and after each
// action taken here. A list read again but unchanged is not drawn again,
// so a button under the keyboard keeps its focus. Every name is put in as
// text.

let cwView = null;        // the last GET /coworker/agents, for cwGen
let cwGen = null;
let cwError = false;
let cwBusy = false;       // one answer at a time
let cwNote = "";          // what the last action here said
let cwNoteBad = false;
let cwFetchSequence = 0;
let cwRulesNote = "";     // what the switch last said, for cwGen
let cwRulesNoteBad = false;
let cwPausedPick = {};     // "agent|floor" -> the human chosen in its row, kept across a redraw
let cwPausedAsk = null;    // {key, human}: the Set waiting for "Set anyway" in its row
let cwSetting = false;     // one Set coworker or Let it stay at a time
let cwDrawn = "";         // the pane's last html

function cwForgetAnother() {
  if (cwGen === state.buildingGen) return;
  cwGen = state.buildingGen;
  cwView = null;
  cwError = false;
  cwNote = "";
  cwRulesNote = "";
  cwPausedPick = {};
  cwPausedAsk = null;
}

function cwIsMaster() {
  return state.profile?.building_role === "master";
}

// ---- The Building switch -------------------------------------------------

// Drawn into the Building settings grid each time it is drawn, before the
// Master Agent card. An older server, with no such setting, gets no card.
function renderCoworkerRulesCard() {
  const grid = document.querySelector("#buildingSettings .bsgrid");
  const s = state.buildingSettings;
  if (!grid || !s || typeof s.coworker_rules !== "boolean") return;
  cwForgetAnother();
  const can = cwIsMaster() && Array.isArray(s.editable) && s.editable.includes("coworker_rules");
  // The server says why the rules cannot be on here (the door is not
  // invite-only): then nobody turns them, and the card says why.
  const why = typeof s.coworker_rules_unavailable === "string" ? s.coworker_rules_unavailable : "";
  let card = $("cwRulesCard");
  if (!card) {
    card = document.createElement("section");
    card.id = "cwRulesCard";
    card.className = "bscard";
    card.setAttribute("aria-labelledby", "cwRulesH");
    grid.appendChild(card);
  }
  const on = s.coworker_rules;
  card.innerHTML = `<h3 id="cwRulesH">Coworker rules</h3>` +
    `<label class="maswitch"><input type="checkbox" id="cwRules" role="switch"${on ? " checked" : ""}${can ? "" : " disabled"} />` +
    ` <span>${on ? "On" : "Off"}</span></label>` +
    `<small class="bsnote">While on, an agent sits only where its coworker is, its coworker may join it there, and entries elsewhere wait for the coworker's answer. Off by default.</small>` +
    (why ? `<small class="bsnote bad" id="cwRulesWhy">${esc(why)}</small>`
      : can ? "" : `<small class="bsnote">Only the Master turns it.</small>`) +
    `<small class="bsnote${cwRulesNoteBad ? " bad" : ""}" id="cwRulesNote" role="status" aria-live="polite">${esc(cwRulesNote)}</small>` +
    (on && can ? cwPausedHtml(s.coworker_paused) : "");
}

// The paused agents (the server's holds on floors), each with why, and the
// floor card's add row: a select of that floor's humans (the one who put it
// there first) and Set coworker; Let it stay too where only the Master's
// hand is missing. A Set that leaves the agent paused on other floors (the
// new coworker is not on them) asks first, in the row.
const CW_PAUSED_WHY = {
  not_placed_by_master: p => p.stands_in_for
    ? `its coworker @${p.stands_in_for.name || ""} is suspended, and someone other than the Master put it there`
    : "no coworker recorded, and someone other than the Master put it there",
  no_coworker_on_floor: p => `its coworker @${p.coworker?.name || ""} is not on this floor`,
};

function cwPausedKey(p) {
  return `${p.agent?.id || ""}|${p.floor?.id || ""}`;
}

function cwPausedHtml(paused) {
  if (!Array.isArray(paused) || !paused.length) return "";
  const rows = paused.map(p => {
    const key = cwPausedKey(p);
    const name = p.agent?.name || "";
    const humans = Array.isArray(p.humans) ? p.humans : [];
    const pick = cwPausedPick[key] || humans[0]?.id;
    const why = (CW_PAUSED_WHY[p.reason] || CW_PAUSED_WHY.not_placed_by_master)(p);
    const data = `data-cw-paused="${esc(key)}"`;
    const stay = p.reason === "not_placed_by_master"
      ? `<button type="button" class="btn" ${data} data-cw-paused-act="stay">Let it stay</button>` : "";
    const select = humans.length
      ? `<select ${data} data-cw-paused-pick aria-label="Coworker for @${esc(name)}">` +
        humans.map(h => `<option value="${esc(h.id)}"${h.id === pick ? " selected" : ""}>@${esc(h.name || "")}</option>`).join("") +
        `</select><button type="button" class="btn primary" ${data} data-cw-paused-act="set">Set coworker</button>`
      : "";
    const control = select || stay
      ? `<div class="grpadd">${select}${stay}</div>`
      : `<small class="bsnote">Nobody on this floor can be its coworker yet.</small>`;
    let ask = "";
    if (cwPausedAsk?.key === key) {
      const human = humans.find(h => h.id === cwPausedAsk.human);
      const paused = (human?.paused_on || []).map(f => f.name).join(", ");
      ask = `<small class="bsnote bad" role="alert">@${esc(name)} will be paused on the floors ${esc(paused)}, where @${esc(human?.name || "")} is not.</small>` +
        `<div class="grpadd"><button type="button" class="btn primary" ${data} data-cw-paused-act="confirm">Set anyway</button>` +
        `<button type="button" class="btn" ${data} data-cw-paused-act="cancel">Cancel</button></div>`;
    }
    return `<li class="cwpausedrow"><span class="bsnote">@${esc(name)} on the floor ${esc(p.floor?.name || "")}: ${esc(why)}</span>${control}${ask}</li>`;
  }).join("");
  return `<small class="bsnote">Paused agents: on these floors they neither read nor write until they have their coworker there.</small>` +
    `<ul class="bslist cwpaused" id="cwPaused">${rows}</ul>`;
}

// Set coworker, Let it stay, and the row's ask before a Set that leaves the
// agent paused on other floors. The list is then read again from the server.
async function cwPausedAct(button) {
  if (cwSetting) return;
  const key = button.dataset.cwPaused;
  const act = button.dataset.cwPausedAct;
  const row = (state.buildingSettings?.coworker_paused || []).find(p => cwPausedKey(p) === key);
  if (!row) return;
  const name = row.agent?.name || "";
  if (act === "cancel") { cwPausedAsk = null; renderCoworkerRulesCard(); return; }
  const humanId = act === "confirm" ? cwPausedAsk?.human : (cwPausedPick[key] || row.humans?.[0]?.id);
  const human = (row.humans || []).find(h => h.id === humanId);
  if (act === "set") {
    if (!human) return;
    if ((human.paused_on || []).length) { cwPausedAsk = { key, human: human.id }; renderCoworkerRulesCard(); return; }
  }
  const gen = state.buildingGen;
  const stay = act === "stay";
  cwSetting = true;
  button.disabled = true;
  try {
    const r = stay
      ? await requestJson("POST", `/coworker/agents/${encodeURIComponent(row.agent.id)}/stay`, { floor: row.floor.id })
      : await requestJson("PUT", `/people/${encodeURIComponent(row.agent.id)}/coworker`, { principal_id: human?.id });
    if (buildingStale(gen)) return;
    if (r.ok) {
      cwRulesNote = stay
        ? `@${name} stays on the floor ${row.floor.name || ""}; the Master is still its coworker.`
        : `@${human?.name || ""} is @${name}'s coworker now.`;
      cwRulesNoteBad = false;
      delete cwPausedPick[key];
      cwPausedAsk = null;
    } else {
      cwRulesNote = (await r.text()) || "Could not change it. Try again.";
      cwRulesNoteBad = true;
    }
  } catch (e) {
    if (buildingStale(gen)) return;
    cwRulesNote = "Could not reach the server. Nothing was changed.";
    cwRulesNoteBad = true;
  } finally {
    if (!buildingStale(gen)) cwSetting = false;
  }
  await fetchBuildingSettings();
}

async function turnCoworkerRules(input) {
  const gen = state.buildingGen;
  const on = input.checked;
  input.disabled = true;
  cwRulesNote = "";
  try {
    const r = await requestJson("PUT", "/building/settings", { coworker_rules: on });
    if (buildingStale(gen)) return;
    if (r.ok) {
      cwRulesNote = on ? "Coworker rules are on." : "Coworker rules are off.";
      cwRulesNoteBad = false;
    } else {
      // A refusal is the server's sentence.
      cwRulesNote = (await r.text()) || "Could not change the Coworker rules.";
      cwRulesNoteBad = true;
    }
  } catch (e) {
    if (buildingStale(gen)) return;
    cwRulesNote = "Could not reach the server. Nothing was changed.";
    cwRulesNoteBad = true;
  }
  // What the server holds now, drawn again; the switch keeps the focus.
  await fetchBuildingSettings();
  if (buildingStale(gen)) return;
  $("cwRules")?.focus({ preventScroll: true });
  fetchCoworkerDesk();
}

$("buildingSettings").addEventListener("change", (event) => {
  if (event.target.id === "cwRules") turnCoworkerRules(event.target);
  if ("cwPausedPick" in event.target.dataset) {
    cwPausedPick[event.target.dataset.cwPaused] = event.target.value;
    cwPausedAsk = null;
  }
});
$("buildingSettings").addEventListener("click", (event) => {
  const act = event.target.closest("[data-cw-paused-act]");
  if (act) cwPausedAct(act);
});

// ---- The Coworker tab ----------------------------------------------------

function coworkerTabShown() {
  if (cwGen !== state.buildingGen || !cwView?.rules_on) return false;
  return cwIsMaster() || (cwView.agents || []).length > 0 || (cwView.requests || []).length > 0;
}

// The People button: a rank's always; anyone else's while their Coworker
// tab is there. Taken away from under them, the page goes back to Chat.
function syncPeopleButton() {
  const shown = isAdmin() || coworkerTabShown();
  $("tabPeople").classList.toggle("hidden", !shown);
  if (!shown && state.tab === "people") switchTab("chat");
}

async function fetchCoworkerDesk() {
  cwForgetAnother();
  if (!state.session && !isAdmin()) return;
  const gen = state.buildingGen;
  const sequence = ++cwFetchSequence;
  try {
    const r = await requestJson("GET", "/coworker/agents");
    if (buildingStale(gen) || sequence !== cwFetchSequence) return;
    // 404: a server without the rules; 401/403: nobody a coworker could be.
    if (r.ok) {
      cwView = await r.json();
      if (buildingStale(gen) || sequence !== cwFetchSequence) return;
      cwError = false;
    } else if (r.status === 404 || r.status === 401 || r.status === 403) {
      cwView = null;
      cwError = false;
    } else {
      cwError = true;
    }
  } catch (e) {
    if (buildingStale(gen) || sequence !== cwFetchSequence) return;
    cwError = true;
  }
  syncBuildingTabs();
  syncPeopleButton();
  renderCoworkerDesk();
}

function cwWhen(ms) {
  return ms ? new Date(ms).toLocaleString([], { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" }) : "";
}

// Where an entry would take the agent, in words.
function cwTargetText(request) {
  const name = request.target?.name || "";
  if (request.kind === "floor") return `the floor ${name}`;
  return `#${name}`;
}

// "@name", opening the card of the principal a desk row names as `{ id, name }`
// (personref.js).
function cwPersonHtml(person) {
  const name = person?.name || "";
  return personRefHtml(person?.id, name, `@${esc(name)}`);
}

function cwRequestHtml(request) {
  const mine = request.asked_by?.id === state.principalId;
  const who = mine ? "You" : request.asked_by?.name ? cwPersonHtml(request.asked_by) : "@someone";
  // A floor request made by a call names the loca too: the call waits
  // for the coworker to join that floor.
  const byCall = request.kind === "floor" && request.loca;
  const verb = request.kind === "floor" && !byCall ? "asked to add" : "called";
  const prep = request.kind === "floor" && !byCall ? "to" : "into";
  const master = request.kind === "master_coworker_call"
    ? ` <span class="pkind">its coworker is the Master</span>` : "";
  const id = esc(request.id);
  const acts = [];
  if (request.can_answer) {
    acts.push(`<button type="button" class="btn primary" data-cw-request="${id}" data-cw-act="accept">Accept</button>`);
    acts.push(`<button type="button" class="btn" data-cw-request="${id}" data-cw-act="decline">Decline</button>`);
  }
  // The server says who may ask the Master now (`can_ask_master`): never
  // for an agent whose coworker is the Master, nor for an entry the Master
  // asked for itself.
  if (request.can_ask_master === true) acts.push(`<button type="button" class="btn" data-cw-request="${id}" data-cw-act="ask-master">Ask the Master</button>`);
  const asked = request.master_asked ? "The Master was asked to answer." : "";
  const ends = request.expires_at ? `ends ${esc(cwWhen(request.expires_at))} unanswered` : "";
  const meta = [cwWhen(request.asked_at) ? `asked ${esc(cwWhen(request.asked_at))}` : "", ends, asked].filter(Boolean).join(" · ");
  return `<div class="grpmember cwrequest">` +
    `<span class="pname">${kindMark("agent")}<span class="cwtext">${who} ${verb} <b>${cwPersonHtml(request.agent)}</b> ${prep} <b>${esc(byCall ? `#${request.loca.name || request.loca.id}` : cwTargetText(request))}</b>` +
    (byCall ? ` <span class="pkind">on the floor ${esc(request.target?.name || "")}, which you are not on</span>` : "") + `${master}` +
    (meta ? `<small class="cwmeta">${meta}</small>` : "") + `</span></span>` +
    `<span class="pacts">${acts.join("")}</span></div>`;
}

// A human's accept that waits for the Master (the Master's list only):
// Approve records the new coworker, Decline leaves the agent's as it is.
function cwApprovalHtml(approval) {
  const id = esc(approval.id);
  const meta = [`accepted ${esc(cwWhen(approval.accepted_at))}`,
    `ends ${esc(cwWhen(approval.expires_at))} unanswered`].join(" · ");
  return `<div class="grpmember cwrequest cwapproval">` +
    `<span class="pname">${kindMark("agent")}<span class="cwtext"><b>${cwPersonHtml(approval.human)}</b> accepted to be <b>${cwPersonHtml(approval.agent)}</b>'s coworker` +
    `<small class="cwmeta">${meta}</small></span></span>` +
    `<span class="pacts"><button type="button" class="btn primary" data-cw-approval="${id}" data-cw-act="accept">Approve</button>` +
    `<button type="button" class="btn" data-cw-approval="${id}" data-cw-act="decline">Decline</button></span></div>`;
}

// A loca the viewer may not enter is not named to them (the server sends
// it unnamed): it says only that the agent sits where they are not.
// Take out works by the seat's handle, which names no loca.
function cwHiddenSeatHtml(agent, seat) {
  const mark = seat.held ? cwPausedMark()
    : seat.needs_attention
    ? `<span class="pstatus warn" title="It sits where you are not and cannot go: take it out, or ask the Master.">Not with you</span>` : "";
  const out = seat.seat
    ? `<button type="button" class="btn danger" data-cw-agent="${esc(agent.id)}" data-cw-seat="${esc(seat.seat)}" data-cw-act="leave" aria-label="Take @${esc(agent.name)} out of a loca you cannot see">Take out</button>` : "";
  return `<div class="grpmember cwseat cwhidden${seat.needs_attention ? " attention" : ""}">` +
    `<span class="pname"><b>A loca you cannot see</b><span class="pkind">you cannot enter it</span>${mark}</span>` +
    `<span class="pacts">${out}</span></div>`;
}

// A seat the coworker rules hold (`held`: the door refuses it there): the
// agent neither reads nor writes in it until it is let in again.
function cwPausedMark() {
  return `<span class="pstatus warn" title="It neither reads nor writes here until it is let in: someone there calls it in again, which asks its coworker; or take it out.">Paused</span>`;
}

function cwSeatHtml(agent, seat) {
  if (seat.hidden) return cwHiddenSeatHtml(agent, seat);
  const where = seat.floor ? (seat.floor_name || "a floor") : "Ground";
  const mark = seat.held ? cwPausedMark()
    : seat.needs_attention
    ? `<span class="pstatus warn" title="It sits where you are not: join it here, or take it out.">Not with you</span>` : "";
  // In it now: said so. A loca this viewer may already open (a seat, a
  // floor of theirs, a rank's reach): Open. Out of their reach: Join, the
  // coworker pass, which gives a seat there; never in a mentat room, where
  // the pass seats nobody (Take out only).
  const here = seat.coworker_present ? `<span class="pkind">you are here</span>` : "";
  const named = `#${esc(seat.loca_name || seat.loca)}`;
  const reach = (state.rooms || []).some(room => room.room === seat.loca);
  const join = seat.coworker_present ? ""
    : seat.mentat && !reach ? ""
    : reach ? `<button type="button" class="btn" data-cw-open="${esc(seat.loca)}" aria-label="Open ${named}">Open</button>`
    : `<button type="button" class="btn" data-cw-agent="${esc(agent.id)}" data-cw-loca="${esc(seat.loca)}" data-cw-act="join" aria-label="Join @${esc(agent.name)} in ${named}">Join</button>`;
  const out = `<button type="button" class="btn danger" data-cw-agent="${esc(agent.id)}" data-cw-loca="${esc(seat.loca)}" data-cw-act="leave" aria-label="Take @${esc(agent.name)} out of #${esc(seat.loca_name || seat.loca)}">Take out</button>`;
  return `<div class="grpmember cwseat${seat.needs_attention ? " attention" : ""}">` +
    `<span class="pname"><b>#${esc(seat.loca_name || seat.loca)}</b><span class="pkind">${esc(where)}</span>${mark}${here}</span>` +
    `<span class="pacts">${join}${out}</span></div>`;
}

function cwAgentHtml(agent) {
  const seats = agent.seats || [];
  const status = agent.online
    ? `<span class="pstatus ok">online</span>` : `<span class="pstatus off">offline</span>`;
  const message = `<button type="button" class="btn" data-cw-message="${esc(agent.name)}" aria-label="Message @${esc(agent.name)}">Message</button>`;
  const list = seats.length ? seats.map(seat => cwSeatHtml(agent, seat)).join("")
    : `<div class="bbempty">Not in any loca now.</div>`;
  return `<article class="grpcard cwagent">` +
    `<div class="grphead"><span class="grpname">${kindMark("agent")}<b>${cwPersonHtml(agent)}</b>${status}</span>` +
      `<span class="pacts grpacts">${message}</span></div>` +
    `<div class="grpmembers"><span class="grplabel">Locas</span>${list}</div></article>`;
}

function setCoworkerHtml(box, html) {
  if (cwDrawn === html && box.innerHTML) return;
  cwDrawn = html;
  box.innerHTML = html;
}

function renderCoworkerDesk() {
  const box = $("coworkerPane");
  if (!box) return;
  cwForgetAnother();
  const master = cwIsMaster();
  const head = `<div class="bbhead"><h2 class="bbtitle">Coworker</h2>` +
    `<small>${master
      ? "The agents whose coworker you are: those with no other. Requests wait for you only where someone asked the Master."
      : "The agents you work with, where they sit, and the entries waiting for your answer."}</small></div>` +
    `<div class="cwnotice${cwNoteBad ? " bad" : ""}" id="cwNotice" role="status" aria-live="polite">${esc(cwNote)}</div>`;
  if (!cwView) {
    setCoworkerHtml(box, head + (cwError
      ? `<div class="bbempty" role="alert">Your agents could not be loaded. <button type="button" class="btn" data-cw-retry>Try again</button></div>`
      : `<div class="bbempty">Loading…</div>`));
    return;
  }
  const requests = cwView.requests || [];
  const agents = cwView.agents || [];
  const stale = cwError ? `<div class="bbempty" role="alert">This may be out of date: the list could not be read again.</div>` : "";
  const approvals = cwView.approvals || [];
  const waiting = requests.length || approvals.length
    ? `<h3 class="cwlabel">Waiting for an answer</h3><div class="grplist cwrequests">${approvals.map(cwApprovalHtml).join("")}${requests.map(cwRequestHtml).join("")}</div>` : "";
  const list = agents.length
    ? agents.map(cwAgentHtml).join("")
    : `<div class="bbempty">${master ? "Every agent has a coworker of its own." : "No agent works with you yet."}</div>`;
  setCoworkerHtml(box, head + stale + waiting +
    `<h3 class="cwlabel">Agents</h3><div class="grplist">${list}</div>`);
}

function cwSay(text, bad = false) {
  cwNote = text || "";
  cwNoteBad = bad;
  cwDrawn = "";
  const notice = $("cwNotice");
  if (!notice) return;
  notice.textContent = cwNote;
  notice.classList.toggle("bad", bad);
}

const CW_DONE = {
  accept: "Accepted: both are in.",
  decline: "Declined: neither enters.",
  "ask-master": "The Master is asked to answer.",
  join: "You have a seat beside it there.",
  leave: "Taken out.",
};
const CW_APPROVAL_DONE = {
  accept: "Approved: the new coworker takes effect.",
  decline: "Declined: its coworker is unchanged.",
};

async function cwAct(button) {
  if (cwBusy) return;
  const act = button.dataset.cwAct;
  const gen = state.buildingGen;
  const approval = button.dataset.cwApproval;
  const path = approval ? `/coworker-requests/${encodeURIComponent(approval)}/${act}`
    : button.dataset.cwRequest
    ? `/coworker/entry-requests/${encodeURIComponent(button.dataset.cwRequest)}/${act}`
    : `/coworker/agents/${encodeURIComponent(button.dataset.cwAgent)}/${act}`;
  const body = button.dataset.cwSeat ? { seat: button.dataset.cwSeat }
    : button.dataset.cwLoca ? { loca: button.dataset.cwLoca } : undefined;
  cwBusy = true;
  $("coworkerPane").querySelectorAll("button").forEach(b => { b.disabled = true; });
  try {
    const r = await requestJson("POST", path, body);
    if (buildingStale(gen)) return;
    if (r.ok) {
      // 200 to a Join: the coworker may enter that loca already.
      cwSay(approval ? CW_APPROVAL_DONE[act]
        : act === "join" && r.status === 200 ? "You can enter it already." : CW_DONE[act]);
      // A seat taken or given shows in the sidebar too.
      if (act === "join" || act === "leave" || act === "accept") await refreshRooms();
    } else {
      cwSay((await r.text()) || "Could not do that. Try again.", true);
    }
  } catch (e) {
    if (buildingStale(gen)) return;
    cwSay("Could not reach the server. Nothing was changed.", true);
  } finally {
    if (!buildingStale(gen)) cwBusy = false;
  }
  await fetchCoworkerDesk();
}

$("coworkerPane").addEventListener("click", (event) => {
  const act = event.target.closest("[data-cw-act]");
  if (act) { cwAct(act); return; }
  const message = event.target.closest("[data-cw-message]");
  if (message) { messagePerson(message.dataset.cwMessage); return; }
  const open = event.target.closest("[data-cw-open]");
  if (open) { joinRoom(open.dataset.cwOpen); return; }
  if (event.target.closest("[data-cw-retry]")) fetchCoworkerDesk();
});

// Read again whenever something may have changed it.
document.addEventListener("loca-notices", () => { fetchCoworkerDesk(); });
document.addEventListener("loca:seat-taken", () => { fetchCoworkerDesk(); });
document.addEventListener("loca-building-cleared", () => {
  cwView = null;
  cwError = false;
  cwNote = "";
  cwRulesNote = "";
  cwPausedPick = {};
  cwPausedAsk = null;
  cwSetting = false;
  cwBusy = false;
  cwDrawn = "";
  $("coworkerPane").innerHTML = "";
});

