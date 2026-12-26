"use strict";
// The Coworker rules in the page: the Master's switch in Building settings, and the People panel's Coworker tab.
//
// buildingsettings.js gives the switch its place in Settings › Coworker; keys.js
// syncBuildingTabs shows the tab while `coworkerTabShown()`.
//
// The switch is the Master's: one click turns it (PUT /building/settings
// {"coworker_rules"}), nothing asks again; a Smaster sees where it stands.
// A refusal is the server's own sentence, shown under it. While it is on,
// the Master also sees the agents paused on a floor without their coworker
// (`coworker_paused`: agent, floor, why) and may let one stay (POST
// /coworker/agents/:id/stay), never entering the floor; a coworker is given
// in Building › Coworker, which the row opens. The agent then works there
// again by itself. Nothing here takes an agent off a floor.
//
// The tab reads GET /coworker/agents (the Master's with `?all=1`): the
// viewer's agents, where each sits (a seat outside the coworker's reach is
// marked), and the entry requests waiting (an approver's Accept may carry the
// agent's Outbox level there); coworkermanage.js draws the rest
// of it. The tab exists while the rules are on, and off only while a message
// held before still waits for its approver, with that list alone
// (coworkerCore.tabShown). A human who is no rank gets the Building button for this tab alone.
// The Outbox's held messages sit in their own place under the head
// (outboxpanel.js), which a redraw of the list never touches. The page opens no Lobby socket, so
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
let cwSetting = false;     // one Set coworker or Let it stay at a time
let cwDrawn = null;       // the pane's last html; null: draw it whatever it is

function cwForgetAnother() {
  if (cwGen === state.buildingGen) return;
  cwGen = state.buildingGen;
  cwView = null;
  cwError = false;
  cwNote = "";
  cwRulesNote = "";
}

function cwIsMaster() {
  return state.profile?.building_role === "master";
}

// The tab and the agent window (agentwindow.js) are one surface: each
// handler of the tab's controls listens on both.
const cwListeners = [];
function cwListen(type, handler) {
  cwListeners.push([type, handler]);
  $("coworkerPane").addEventListener(type, handler);
}
function cwListenOn(box) {
  for (const [type, handler] of cwListeners) box.addEventListener(type, handler);
}
// The controls of both, `selector` of them, as an action disables them: of
// the window its section's alone, so its Close and its tabs always work.
function cwControls(selector) {
  return [$("cwDesk"), $("agentWindowBody")].filter(Boolean).flatMap(box => [...box.querySelectorAll(selector)]);
}
// Both are drawn at the next draw even where nothing in them changed: a
// control an action disabled, or a select a refusal left on what was not
// saved, shows the server's again.
function cwDrawAfresh() {
  cwDrawn = null;
  agentWindowDrawAfresh();
}

// ---- The Building switch -------------------------------------------------

// Drawn into its place in Settings › Coworker (buildingsettings.js) each time
// the settings are. An older server, with no such setting, gets nothing.
function renderCoworkerRulesCard() {
  const s = state.buildingSettings;
  const card = $("cwRulesCard");
  if (!card || !s || typeof s.coworker_rules !== "boolean") return;
  cwForgetAnother();
  const can = cwIsMaster() && Array.isArray(s.editable) && s.editable.includes("coworker_rules");
  // The server says why the rules cannot be on here (the door is not
  // invite-only): then nobody turns them, and the row says why.
  const why = typeof s.coworker_rules_unavailable === "string" ? s.coworker_rules_unavailable : "";
  const on = s.coworker_rules;
  redrawSetting(card, settingRow("cwRulesH", "Coworker rules",
    "An agent sits only where its coworker is; other entries wait for the coworker's word.",
    settingSwitch("cwRules", on, can, "cwRulesH")) +
    (why ? `<small class="bsnote bad" id="cwRulesWhy">${esc(why)}</small>`
      : can ? "" : `<small class="bsnote">Only the Master turns it.</small>`) +
    `<small class="bsnote${cwRulesNoteBad ? " bad" : ""}" id="cwRulesNote" role="status" aria-live="polite">${esc(cwRulesNote)}</small>` +
    (on && can ? cwPausedHtml(s.coworker_paused) : ""));
}

// The paused agents (the server's holds on floors), each with why; Let it
// stay where only the Master's hand is missing. A coworker is given in
// Building › Coworker, where the relation is made (design §13), and the row
// opens it.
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
    const why = (CW_PAUSED_WHY[p.reason] || CW_PAUSED_WHY.not_placed_by_master)(p);
    const data = `data-cw-paused="${esc(key)}"`;
    const stay = p.reason === "not_placed_by_master"
      ? `<button type="button" class="btn" ${data} data-cw-paused-act="stay">Let it stay</button>` : "";
    const give = `<button type="button" class="btn" ${data} data-cw-paused-act="coworker">Give it a coworker in Building › Coworker</button>`;
    return `<li class="cwpausedrow"><span class="bsnote">@${esc(name)} on the floor ${esc(p.floor?.name || "")}: ${esc(why)}</span>` +
      `<div class="grpadd">${give}${stay}</div></li>`;
  }).join("");
  return `<small class="bsnote">Paused agents: on these floors they neither read nor write until they have their coworker there.</small>` +
    `<ul class="bslist cwpaused" id="cwPaused">${rows}</ul>`;
}

// Let it stay, or Building › Coworker to give the agent a coworker. The list
// is then read again from the server.
async function cwPausedAct(button) {
  if (cwSetting) return;
  const key = button.dataset.cwPaused;
  const act = button.dataset.cwPausedAct;
  const row = (state.buildingSettings?.coworker_paused || []).find(p => cwPausedKey(p) === key);
  if (!row) return;
  if (act === "coworker") { openCoworkerDesk(); return; }
  const name = row.agent?.name || "";
  const gen = state.buildingGen;
  cwSetting = true;
  button.disabled = true;
  try {
    const r = await requestJson("POST", `/coworker/agents/${encodeURIComponent(row.agent.id)}/stay`, { floor: row.floor.id });
    if (buildingStale(gen)) return;
    if (r.ok) {
      cwRulesNote = `@${name} stays on the floor ${row.floor.name || ""}; the Master is still its coworker.`;
      cwRulesNoteBad = false;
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
});
$("buildingSettings").addEventListener("click", (event) => {
  const act = event.target.closest("[data-cw-paused-act]");
  if (act) cwPausedAct(act);
});

// ---- The Coworker tab ----------------------------------------------------

// Whether the coworker rules are on, as the tab's list says: off, nothing in
// the page speaks of them but their switch in Settings › Coworker.
function cwRulesOn() {
  return cwGen === state.buildingGen && cwView?.rules_on === true;
}

function coworkerTabShown() {
  return cwGen === state.buildingGen && coworkerCore.tabShown(cwView, cwIsMaster(), outbox.describe().holds.length);
}
// Off, the tab goes with the last waiting message, and is there while one waits.
document.addEventListener("loca-outbox", (event) => {
  if (event.detail?.what === "lines" || coworkerTabShown() === !$("btabCoworker").classList.contains("hidden")) return;
  syncBuildingTabs();
  syncPeopleButton();
});

// The Building button: a rank's always; anyone else's while their Coworker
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
  const were = cwRulesOn();
  try {
    const r = await requestJson("GET", cwIsMaster() ? "/coworker/agents?all=1" : "/coworker/agents");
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
  // The join requests offer a coworker, and the rows name one, only while they are on.
  if (were !== cwRulesOn() && state.tab === "people") renderPeople();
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
  if (request.can_choose_outbox === true && outboxWorks(cwView)) acts.push(cwLevelSelectHtml(request.id, request.outbox_levels));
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

// The agent's Outbox in the locas an Accept lets it into, chosen as its
// approver accepts (`can_choose_outbox`); "later" sends none and its
// default holds there. The levels offered are the server's (`outbox_levels`).
// Accept sends what the select shows (cwAct); a draw shows what was chosen.
const cwLevels = new Map();   // request id -> the level chosen for its Accept
function cwLevelSelectHtml(id, allowed) {
  const chosen = cwLevels.get(String(id)) || "";
  const options = [{ value: "", label: "Outbox: later" }, ...coworkerCore.levelOptions(allowed, "").map(l => ({ value: l.value, label: `Outbox: ${l.label}` }))];
  return `<select id="cwOutbox-${esc(id)}" data-cw-outbox="${esc(id)}" aria-label="Its Outbox where it enters: now, or later in its window" title="Its Outbox where it enters: now, or later in its window">` +
    options.map(o => `<option value="${o.value}"${o.value === chosen ? " selected" : ""}>${esc(o.label)}</option>`).join("") + `</select>`;
}

// A human's accept, or a person's own ask (`asked`), that waits for the
// Master (the Master's list only): Approve records the new coworker,
// Decline leaves the agent's as it is.
function cwApprovalHtml(approval) {
  const id = esc(approval.id);
  const what = approval.asked
    ? `<b>${cwPersonHtml(approval.human)}</b> asks to be <b>${cwPersonHtml(approval.agent)}</b>'s coworker`
    : `<b>${cwPersonHtml(approval.human)}</b> accepted to be <b>${cwPersonHtml(approval.agent)}</b>'s coworker`;
  const meta = [`${approval.asked ? "asked" : "accepted"} ${esc(cwWhen(approval.accepted_at))}`,
    `ends ${esc(cwWhen(approval.expires_at))} unanswered`].join(" · ");
  return `<div class="grpmember cwrequest cwapproval">` +
    `<span class="pname">${kindMark("agent")}<span class="cwtext">${what}` +
    `<small class="cwmeta">${meta}</small></span></span>` +
    `<span class="pacts"><button type="button" class="btn primary" data-cw-approval="${id}" data-cw-act="accept">Approve</button>` +
    `<button type="button" class="btn" data-cw-approval="${id}" data-cw-act="decline">Decline</button></span></div>`;
}

// A seat the coworker rules hold (`held`: the door refuses it there): the
// agent neither reads nor writes in it until it is let in again.
function cwPausedMark() {
  return `<span class="pstatus warn" title="It neither reads nor writes here until it is let in: someone there calls it in again, which asks its coworker; or take it out.">Paused</span>`;
}

// One seat of an agent as a row of its window's Locas shows it (agentlocas.js):
// its marks, and what the server offers this viewer there. A loca its
// coworker may not enter is not named (the server sends it unnamed); Take out
// works by the seat's handle, which names no loca. Otherwise `can_open` (the
// door lets them in) or `can_join` (only the coworker pass does, which gives a
// seat there); neither in a mentat room they are not in (Take out only).
// `beside`: the coworker's name when the viewer is the Master beside them.
// The seat is then told as the coworker's, and Join and Take out, which are
// the coworker's alone, are left out.
function cwSeatParts(agent, seat, beside = "") {
  const name = esc(agent.name);
  const who = beside ? `@${esc(beside)}` : "you";
  const mark = seat.held ? cwPausedMark() : seat.needs_attention
    ? `<span class="pstatus warn" title="${beside ? "It sits where its coworker is not." : seat.hidden ? "It sits where you are not and cannot go: take it out, or ask the Master."
      : "It sits where you are not: join it here, or take it out."}">Not with ${who}</span>` : "";
  if (seat.hidden) {
    const out = seat.seat && !beside
      ? `<button type="button" class="btn danger" data-cw-agent="${esc(agent.id)}" data-cw-seat="${esc(seat.seat)}" data-cw-act="leave" aria-label="Take @${name} out of a loca you cannot see">Take out</button>` : "";
    return { marks: (beside ? "" : `<span class="pkind">you cannot enter it</span>`) + mark, acts: out };
  }
  const here = seat.coworker_present ? `<span class="pkind">${beside ? `${who} is here` : "you are here"}</span>` : "";
  const named = `#${esc(seat.loca_name || seat.loca)}`;
  const open = `<button type="button" class="btn" data-cw-open="${esc(seat.loca)}" aria-label="Open ${named}">Open</button>`;
  // The Master enters every loca by rank.
  if (beside) return { marks: mark + here, acts: open };
  const join = seat.coworker_present ? "" : seat.can_open ? open
    : seat.can_join ? `<button type="button" class="btn" data-cw-agent="${esc(agent.id)}" data-cw-loca="${esc(seat.loca)}" data-cw-act="join" aria-label="Join @${name} in ${named}">Join</button>` : "";
  const out = `<button type="button" class="btn danger" data-cw-agent="${esc(agent.id)}" data-cw-loca="${esc(seat.loca)}" data-cw-act="leave" aria-label="Take @${name} out of ${named}">Take out</button>`;
  return { marks: mark + here, acts: join + out };
}

// Draw the list again only when it changed; the control that had the focus
// keeps it (keepfocus.js).
function setCoworkerHtml(box, html) {
  if (cwDrawn === html && box.innerHTML) return;
  cwDrawn = html;
  const held = heldFocus(box);
  box.innerHTML = html;
  giveFocusBack(box, held);
}

function renderCoworkerDesk() {
  const box = $("cwDesk");
  if (!box) return;
  cwForgetAnother();
  const master = cwIsMaster();
  // Off, the tab is there for the messages that still wait, and has them alone.
  if (cwView && !cwRulesOn()) {
    $("cwHead").innerHTML = "";
    setCoworkerHtml(box, "");
    document.dispatchEvent(new CustomEvent("loca-coworker-desk"));
    return;
  }
  // One line, then what waits, counted (agentwindow.js); each agent is a card.
  const head = `<div class="bbhead"><h2 class="bbtitle">Coworker</h2>` +
    `<small>${master ? "Each card is an agent. Open one to choose its Outbox in each loca, its rules, its waiting messages and its coworker."
      : "Each card is an agent you work with. Open it to choose its Outbox in each loca, its rules and its waiting messages."}</small>${cwView ? cwChipsHtml(cwView) : ""}</div>` +
    `<div class="cwnotice${cwNoteBad ? " bad" : ""}" id="cwNotice" role="status" aria-live="polite">${esc(cwNote)}</div>`;
  if ($("cwHead").innerHTML !== head) $("cwHead").innerHTML = head;
  if (!cwView) {
    setCoworkerHtml(box, cwError
      ? `<div class="bbempty" role="alert">The agents could not be loaded. <button type="button" class="btn" data-cw-retry>Try again</button></div>`
      : `<div class="bbempty">Loading…</div>`);
    return;
  }
  const stale = cwError ? `<div class="bbempty" role="alert">This may be out of date: the list could not be read again.</div>` : "";
  setCoworkerHtml(box, stale + cwDeskHtml(cwView, master));
  // An agent's window open over the tab is drawn from the same list.
  document.dispatchEvent(new CustomEvent("loca-coworker-desk"));
}

function cwSay(text, bad = false) {
  cwNote = text || "";
  cwNoteBad = bad;
  cwDrawAfresh();
  // The agent window says it too, where the button was pressed.
  document.dispatchEvent(new CustomEvent("loca-coworker-said", { detail: { text: cwNote, bad } }));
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
  const level = act === "accept" && button.dataset.cwRequest ? $(`cwOutbox-${button.dataset.cwRequest}`)?.value : "";
  const body = button.dataset.cwSeat ? { seat: button.dataset.cwSeat }
    : button.dataset.cwLoca ? { loca: button.dataset.cwLoca }
    : level ? { outbox: level } : undefined;
  cwBusy = true;
  cwControls("button").forEach(b => { b.disabled = true; });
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

cwListen("change", (event) => {
  const id = event.target.dataset.cwOutbox;
  if (id) cwLevels.set(id, event.target.value);
});
cwListen("click", (event) => {
  const act = event.target.closest("[data-cw-act]");
  if (act) { cwAct(act); return; }
  const message = event.target.closest("[data-cw-message]");
  if (message) { closeAgentWindow(); messagePerson(message.dataset.cwMessage); return; }
  const open = event.target.closest("[data-cw-open]");
  if (open) { closeAgentWindow(); joinRoom(open.dataset.cwOpen); return; }
  if (event.target.closest("[data-cw-retry]")) fetchCoworkerDesk();
});

// Read again whenever something may have changed it.
document.addEventListener("loca-notices", () => { fetchCoworkerDesk(); });
document.addEventListener("loca:seat-taken", () => { fetchCoworkerDesk(); });
document.addEventListener("loca-notices-read", () => { if (cwView) renderCoworkerDesk(); });
// The Building opened on the tab as it was left (a person who is no rank has
// no other): drawn with what the page knows now.
document.addEventListener("loca-view", (event) => {
  if (event.detail.tab === "people" && state.buildingTab === "coworker") renderCoworkerDesk();
});
document.addEventListener("loca-building-cleared", () => {
  cwView = null;
  cwError = false;
  cwNote = "";
  cwRulesNote = "";
  cwSetting = false;
  cwBusy = false;
  cwDrawn = null;
  cwLevels.clear();
  $("cwHead").innerHTML = "";
  $("cwDesk").innerHTML = "";
});

