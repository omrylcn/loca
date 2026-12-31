"use strict";
// Room mode, properties, reminder policy, and operator controls.
async function fetchMode() {
  if (!state.room) return;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/mode`, { headers: adminHeaders({}) });
    state.mode = await r.json();
  } catch (e) { state.mode = { mode: "free" }; }
  renderMode();
}

function renderMode() {
  const m = state.mode || { mode: "free" };
  const pill = $("modePill");
  pill.className = "pill " + m.mode;
  pill.textContent = m.mode === "roundrobin" ? "round-robin" : m.mode;
  let detail = "";
  if (m.mode === "free") detail = "anyone can talk";
  else if (m.mode === "paused") detail = "the table is quiet — the host holds the floor";
  else if (m.mode === "restricted") detail = `only: <b>${(m.allow || []).map(esc).join(", ") || "(nobody)"}</b>`;
  else if (m.mode === "roundrobin") {
    const who = (m.order || [])[m.turn];
    detail = `turn: <b>${esc(who || "?")}</b> &nbsp; (${(m.order || []).map(esc).join(" → ")})`;
  }
  $("modeDetail").innerHTML = detail;
  // Free is how every loca starts: the header names the mode only when it
  // is another one (the status line under the name does the same).
  pill.classList.toggle("hidden", m.mode === "free");
  $("modeDetail").classList.toggle("hidden", m.mode === "free");
  pill.dataset.tip = `Speaking mode: ${pill.textContent}`;
  pill.dataset.tipDetail = {
    free: "Anyone at the table can talk.",
    paused: "The table is quiet; only the host holds the floor.",
    restricted: "Only the named seats can talk.",
    roundrobin: "Seats talk one at a time, in turn order.",
  }[m.mode] || "";
  refreshTip(pill);
  // gate the composer visually if this user can't talk right now
  $("composer").classList.toggle("gated", !canITalk());
  // reflect current mode in the Properties sheet (select and radios), unless
  // a change is being made there
  if (!modeDraftDirty) syncModeControls();
  renderTopStatus();   // mode also shows in the header subtitle
}

// Properties › Who can talk. The radios are a face on #modeSel, which stays
// the one value applyMode reads. A change made there is a draft until Save
// properties (or applyMode) sends it.
let modeDraftDirty = false;
function syncModeControls() {
  const m = state.mode || { mode: "free" };
  $("modeSel").value = m.mode;
  const names = m.mode === "restricted" ? m.allow || [] : m.mode === "roundrobin" ? m.order || [] : null;
  if (names && document.activeElement !== $("modeArg")) $("modeArg").value = names.join(", ");
  syncModeRadios();
}
function syncModeRadios() {
  const value = $("modeSel").value;
  for (const radio of document.querySelectorAll("#modeRadios input[name=modeRadio]")) {
    radio.checked = radio.value === value;
  }
  $("modeNames").classList.toggle("hidden", value !== "restricted" && value !== "roundrobin");
}
/// Properties opened afresh: the radios show the loca's mode, not an
/// unsaved draft from before.
function resetModeDraft() {
  modeDraftDirty = false;
  syncModeControls();
}
$("modeRadios").addEventListener("change", (event) => {
  const radio = event.target.closest("input[name=modeRadio]");
  if (!radio) return;
  $("modeSel").value = radio.value;
  $("modeSel").dispatchEvent(new Event("change", { bubbles: true }));
  modeDraftDirty = true;
  syncModeRadios();
});
$("modeArg").addEventListener("input", () => { modeDraftDirty = true; });

function canITalk() {
  // In a mentat room the line decides, for a rank too.
  if (state.settings?.mentat_room) return typeof mentatTurnIsMine === "function" && mentatTurnIsMine();
  if (isWatchingDoor()) return false;
  if (isAdmin()) return true;
  const m = state.mode || { mode: "free" };
  if (m.mode === "free") return true;
  if (m.mode === "paused") return false;
  if (m.mode === "restricted") return (m.allow || []).includes(state.name);
  if (m.mode === "roundrobin") return (m.order || [])[m.turn] === state.name;
  return true;
}

async function applyMode() {
  const sel = $("modeSel").value;
  const args = $("modeArg").value.split(",").map(s => s.trim()).filter(Boolean);
  let mode;
  if (sel === "free") mode = { mode: "free" };
  else if (sel === "paused") mode = { mode: "paused" };
  else if (sel === "restricted") mode = { mode: "restricted", allow: args };
  else if (sel === "roundrobin") mode = { mode: "roundrobin", order: args, turn: 0 };
  const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/mode`, {
    method: "PUT", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify({ mode }),
  });
  if (r.status === 401) { alert("admin token rejected"); return; }
  if (r.ok) modeDraftDirty = false;
  // live mode frame refreshes the banner.
}

/* ---- settings (rate limit) ---- */
let settingsFetchSequence = 0;
async function fetchSettings() {
  const room = state.room;
  if (!room) return;
  const sequence = ++settingsFetchSequence;
  let settings = null;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/settings`, { headers: adminHeaders({}) });
    if (r.ok) settings = await r.json();
  } catch (e) {}
  if (sequence !== settingsFetchSequence || room !== state.room) return;
  // Settings that could not be read stay unknown. An empty object marked
  // ready would read as a loca from before extensions and turn every one on.
  // Nothing is marked, so no extension is offered until a later load or a
  // settings frame says which exist here.
  if (!settings) return;
  state.settings = settings;
  markLocaContextReady("settings", room);
  renderSettings();
}
function renderSettings() {
  // What follows the loca's settings elsewhere (a closed loca takes no votes: pollview.js).
  document.dispatchEvent(new CustomEvent("loca-settings"));
  // The lead may have changed: relabel lines already in the feed.
  if (typeof refreshSenderTags === "function") refreshSenderTags();
  const s = state.settings || {};
  renderOperatorControls();
  if (isLocaOperator()) {
    if (document.activeElement !== $("rlLimit")) $("rlLimit").value = s.rate_limit ?? 10;
    if (document.activeElement !== $("rlWindow")) $("rlWindow").value = s.rate_window_secs ?? 30;
    if (document.activeElement !== $("liveTimeout")) $("liveTimeout").value = s.live_timeout_secs ?? 120;
    if (document.activeElement !== $("livePeopleIdle")) $("livePeopleIdle").value = s.live_people_idle_secs ?? 600;
    if (document.activeElement !== $("opsList")) $("opsList").value = (s.operators || []).join(", ");
    if (document.activeElement !== $("turnMax")) $("turnMax").value = s.turn_max_messages ?? 4;
    if (document.activeElement !== $("turnIdle")) $("turnIdle").value = s.turn_idle_ms ?? 1500;
    if (document.activeElement !== $("turnHard")) $("turnHard").value = s.turn_max_wait_ms ?? 15000;
    if (document.activeElement !== $("careMax")) $("careMax").value = s.care_max_attempts ?? 2;
    if (document.activeElement !== $("careCtx")) $("careCtx").value = s.care_context_messages ?? 8;
  }
  renderLiveSwitch();
  renderReminderSettings();
  renderLocaSidebar();
  // Live badge shows for EVERYONE (not just admin).
  $("liveBadge").classList.toggle("hidden", !s.live);
  // With Live on, a message nobody is named in asks every agent.
  renderAddressLine();
  // Archived rooms are read-only: say so and grey the composer.
  const arch = !!s.archived;
  $("archBadge").classList.toggle("hidden", !arch);
  $("closeLocaBtn").classList.toggle("hidden", arch);
  $("reopenLocaBtn").classList.toggle("hidden", !arch);
  renderMasterLifecycle();
  $("composer").classList.toggle("gated", arch || !canITalk());
  $("msg").disabled = arch;
  $("msg").placeholder = arch ? "this loca is closed — read-only" : "Message, @ to address someone";
  // Its notes are read-only with it (notes.js).
  refreshNotesReadOnly();
  renderDoor();
  applyLocaExtensions();
  applyLocaIdentity();
}

// The door bar: a Building rank watching a loca sees that it is outside the
// table and how to step in. The header carries one small icon beside
// Properties: a chair (take a seat) at the door, a door (step out) at the table.
const SEAT_ICON_CHAIR = '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 9V6a2 2 0 0 0-2-2H7a2 2 0 0 0-2 2v3"/><path d="M3 16a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-5a2 2 0 0 0-4 0v1.5a.5.5 0 0 1-.5.5h-9a.5.5 0 0 1-.5-.5V11a2 2 0 0 0-4 0z"/><path d="M5 18v2M19 18v2"/></svg>';
const SEAT_ICON_DOOR = '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3H6a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h8"/><path d="M15 12h6M18 9l3 3-3 3"/><circle cx="11" cy="12" r=".6" fill="currentColor"/></svg>';
function renderDoor() {
  if (!$("doorBar") || !$("seatToggle")) return;
  const mentatRoom = !!state.settings?.mentat_room;
  const rank = state.adminSession === true && !!state.room && !isPrivateParty(state.room) && !mentatRoom;
  const watching = isWatchingDoor();
  const myTurn = mentatRoom && typeof mentatTurnIsMine === "function" && mentatTurnIsMine();
  const archived = !!(state.settings && state.settings.archived);
  $("doorBar").classList.toggle("hidden", !watching || mentatRoom);
  const toggle = $("seatToggle");
  toggle.classList.toggle("hidden", !rank);
  toggle.classList.toggle("watching", watching);
  const label = watching ? "Take a seat at this table" : "Step out to the door";
  toggle.setAttribute("aria-label", label);
  toggle.dataset.tip = watching ? "Take a seat" : "Step out to the door";
  toggle.dataset.tipDetail = watching
    ? "You are watching from the door. Sit down to join the roster and speak."
    : "Leave the roster and keep watching; nothing you type reaches the table.";
  refreshTip(toggle);
  toggle.innerHTML = watching ? SEAT_ICON_CHAIR : SEAT_ICON_DOOR;
  $("composer").classList.toggle("gated", archived || !canITalk());
  const gated = mentatRoom ? !myTurn && state.name !== state.settings?.mentat : watching;
  $("msg").disabled = archived || gated;
  for (const id of ["sendBtn", "stopBtn", "attachBtn"]) $(id).disabled = gated;
  if (mentatRoom && gated && !archived) $("msg").placeholder = "a mentat room: ask in the line, and write when your turn comes";
  else if (watching && !archived) $("msg").placeholder = "watching from the door — take a seat to speak";
  else if (!archived) $("msg").placeholder = "Message, @ to address someone";
  renderDmBar();
}

function setSeat(seated) {
  if (!state.room) return;
  setSeatedHere(state.room, seated);
  saveRankSeat(state.room, seated);
  renderDoor();
  openWs();
}
const REMINDER_RULES = [
  ["careGoalOn", "careGoal", "care_goal_secs", 10, "Goal"],
  ["careTaskOn", "careTask", "care_task_secs", 10, "Task"],
  ["careWaitOn", "careWait", "care_wait_secs", 2, "Declared wait"],
  ["careSilenceOn", "careSilence", "care_silence_secs", 30, "Room silence"],
];
function minutesValue(seconds, fallback) {
  if (!seconds) return fallback;
  return Math.round((seconds / 60) * 10) / 10;
}
function humanDuration(seconds) {
  if (seconds < 60) return `${seconds} sec`;
  if (seconds % 3600 === 0) return `${seconds / 3600} hr`;
  return `${Math.round((seconds / 60) * 10) / 10} min`;
}
function renderReminderSettings() {
  const s = state.settings || {};
  const configuredRecipient = s.care_recipient || { kind: "lead" };
  const recipientKind = configuredRecipient.kind === "person" ? "person"
    : configuredRecipient.kind === "all" ? "all" : "lead";
  const selectedPerson = recipientKind === "person" ? String(configuredRecipient.name || "") : "";
  $("reminderRecipientKind").value = recipientKind;
  $("reminderLeadChoice").textContent = state.settings?.lead ? `Lead @${state.settings.lead}` : "Room lead";
  $("reminderLeadChoice").classList.toggle("selected", recipientKind === "lead");
  $("reminderPersonChoice").classList.toggle("selected", recipientKind === "person");
  $("reminderAllChoice").classList.toggle("selected", recipientKind === "all");
  $("reminderLeadChoice").setAttribute("aria-checked", String(recipientKind === "lead"));
  $("reminderPersonChoice").setAttribute("aria-checked", String(recipientKind === "person"));
  $("reminderAllChoice").setAttribute("aria-checked", String(recipientKind === "all"));
  $("reminderLeadChoice").disabled = !isAdmin();
  $("reminderPersonChoice").disabled = !isAdmin();
  $("reminderAllChoice").disabled = !isAdmin();
  const knownNames = new Set([
    ...state.members.map(member => member.name),
    ...(state.seatedAway || []).map(member => member.name),
    ...(state.settings?.lead ? [state.settings.lead] : []),
    ...(selectedPerson ? [selectedPerson] : []),
  ]);
  $("reminderPerson").innerHTML = `<option value="">Choose a person…</option>` +
    [...knownNames].filter(Boolean).sort().map(name => `<option value="${esc(name)}">@${esc(name)}</option>`).join("");
  $("reminderPerson").value = selectedPerson;
  $("reminderPerson").classList.toggle("hidden", recipientKind !== "person");
  $("reminderPerson").disabled = !isAdmin() || recipientKind !== "person";
  for (const [checkId, inputId, key, fallback] of REMINDER_RULES) {
    const seconds = Number(s[key] || 0);
    const check = $(checkId);
    const input = $(inputId);
    check.checked = seconds > 0;
    check.disabled = !isAdmin();
    if (document.activeElement !== input) input.value = minutesValue(seconds, fallback);
    input.disabled = !isAdmin() || !check.checked;
  }
  if (document.activeElement !== $("careCool")) $("careCool").value = minutesValue(Number(s.care_cooldown_secs ?? 300), 5);
  $("careCool").disabled = !isAdmin();
  $("careMax").disabled = !isAdmin();
  $("careCtx").disabled = !isAdmin();
  $("saveReminders").classList.toggle("hidden", !isAdmin());

  const lead = s.lead;
  // The caretaker the server declares (/health loca_agents), never a fixed name.
  const caretaker = (state.locaAgents || [])[0];
  const fallback = caretaker ? `@${caretaker}` : "the caretaker";
  // "all" does NOT broadcast: it lets any healthy runtime own the follow-up
  // (vs a fixed lead/person). Say that, not "everyone", so the summary matches
  // the one-owner delivery (a care signal wakes a single owner, never the room).
  $("reminderRecipient").textContent = recipientKind === "all" ? "any healthy coordinator"
    : recipientKind === "person" && selectedPerson ? `@${selectedPerson}`
    : lead ? `@${lead}` : fallback;
  $("reminderRecipientDetail").textContent = recipientKind === "all"
    ? "Visible to the whole room · one healthy runtime owns follow-up"
    : recipientKind === "person" && selectedPerson ? `Specific person · fallback ${fallback} if unavailable`
    : lead
      ? `Room lead · fallback ${fallback} if unavailable`
      : "No room lead is selected";
  const enabled = REMINDER_RULES.flatMap(([, , key, , label]) => {
    const seconds = Number(s[key] || 0);
    return seconds > 0 && reminderRuleServed(key) ? [`${label} after ${humanDuration(seconds)}`] : [];
  });
  const reminderOn = enabled.length > 0;
  const reminderUnavailable = reminderOn && recipientKind === "lead" && !lead;
  $("reminderStatus").classList.toggle("on", reminderOn && !reminderUnavailable);
  $("reminderMode").textContent = reminderUnavailable ? "Reminders unavailable"
    : reminderOn ? "Reminders active" : "Reminders off";
  $("reminderState").textContent = reminderUnavailable ? "NEEDS LEAD" : reminderOn ? "ON" : "OFF";
  $("reminderActiveSummary").textContent = enabled.length
    ? reminderUnavailable ? `Select a room lead or another recipient · ${enabled.join(" · ")}` : enabled.join(" · ")
    : "No signals selected.";
  $("reminderActiveSummary").title = enabled.join(" · ");

  const latest = shownReminders()
    .sort((a, b) => b.created_at - a.created_at)[0];
  if (!latest) {
    $("reminderLastDelivery").textContent = `No reminder has fired yet. Saving a rule does not fire it immediately; its timer starts from real ${reminderTimerSources()}.`;
  } else {
    const recipient = latest.owner ? `@${latest.owner}` : "a coordinator";
    const delivery = latest.delivered_at ? "delivered" : "waiting for delivery";
    const lifecycle = latest.status === "resolved" ? "resolved" : latest.status === "claimed" ? "being handled" : "open";
    $("reminderLastDelivery").textContent = `Last reminder: ${latest.subject} → ${recipient} · ${delivery} · ${lifecycle}`;
  }
}
function reminderSettingsBody() {
  const body = {};
  const recipientKind = $("reminderRecipientKind").value;
  const recipientName = $("reminderPerson").value.trim();
  if (recipientKind === "person" && !recipientName) {
    throw new Error("Choose the person who should receive reminders.");
  }
  body.care_recipient = recipientKind === "person" ? { kind: "person", name: recipientName }
    : recipientKind === "all" ? { kind: "all" } : { kind: "lead" };
  for (const [checkId, inputId, key] of REMINDER_RULES) {
    if (!$(checkId).checked) { body[key] = 0; continue; }
    const minutes = parseFloat($(inputId).value);
    body[key] = Number.isFinite(minutes) ? Math.max(1, Math.round(minutes * 60)) : 0;
  }
  const cooldownMinutes = parseFloat($("careCool").value);
  const maxAttempts = parseInt($("careMax").value, 10);
  const contextMessages = parseInt($("careCtx").value, 10);
  if (Number.isFinite(cooldownMinutes)) body.care_cooldown_secs = Math.max(0, Math.round(cooldownMinutes * 60));
  if (!Number.isNaN(maxAttempts)) body.care_max_attempts = maxAttempts;
  if (!Number.isNaN(contextMessages)) body.care_context_messages = contextMessages;
  return body;
}
async function applySettings() {
  const rl = parseInt($("rlLimit").value, 10);
  const w = parseInt($("rlWindow").value, 10);
  const body = {};
  if (!Number.isNaN(rl)) body.rate_limit = rl;
  if (!Number.isNaN(w)) body.rate_window_secs = w;
  const lt = parseInt($("liveTimeout").value, 10);
  if (!Number.isNaN(lt)) body.live_timeout_secs = lt;
  const lp = parseInt($("livePeopleIdle").value, 10);
  if (!Number.isNaN(lp)) body.live_people_idle_secs = lp;
  const tm = parseInt($("turnMax").value, 10);
  const ti = parseInt($("turnIdle").value, 10);
  const th = parseInt($("turnHard").value, 10);
  if (!Number.isNaN(tm)) body.turn_max_messages = tm;
  if (!Number.isNaN(ti)) body.turn_idle_ms = ti;
  if (!Number.isNaN(th)) body.turn_max_wait_ms = th;
  try { Object.assign(body, reminderSettingsBody()); }
  catch (error) { alert(error.message); return; }
  if (isAdmin()) body.operators = $("opsList").value.split(",").map(x => x.trim()).filter(Boolean);
  const saved = await putSettings(body);
  if (!saved.ok) alert(saved.error);
  // Who can talk is saved with the rest when it was changed (ManageLoca has
  // one Save); applyMode is the same call the mode's own button makes.
  if (modeDraftDirty) await applyMode();
}
async function applyReminderSettings() {
  const status = $("reminderSaveState");
  status.className = "remindersavestate";
  status.textContent = "Saving…";
  let body;
  try { body = reminderSettingsBody(); }
  catch (error) {
    status.classList.add("error"); status.textContent = error.message; return;
  }
  const hasActiveRule = REMINDER_RULES.some(([, , key]) => Number(body[key] || 0) > 0);
  const recoveredMissingLead = hasActiveRule
    && body.care_recipient?.kind === "lead"
    && !state.settings?.lead;
  if (recoveredMissingLead) {
    // A lead can be removed after a valid reminder was configured. Do not
    // leave the operator in an unsaveable form: use the explicit room-wide
    // recipient that is already part of the reminder contract.
    body.care_recipient = { kind: "all" };
    chooseReminderRecipient("all");
  }
  const gen = state.buildingGen;
  const result = await putSettings(body);
  // Its person has left: no verdict, and no "Saving…" left behind either.
  if (buildingStale(gen)) { status.className = "remindersavestate"; status.textContent = ""; return; }
  status.classList.add(result.ok ? "saved" : "error");
  status.textContent = result.ok
    ? recoveredMissingLead
      ? "Saved for everyone — no room lead is set"
      : "Saved — active rules are shown above"
    : result.error;
}
async function putSettings(body) {
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/settings`, {
      method: "PUT", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify(body),
    });
    const responseText = await r.text();
    if (!r.ok) {
      return { ok: false, error: responseText.trim() || `Could not save (HTTP ${r.status})` };
    }
    state.settings = JSON.parse(responseText);
    renderSettings();
    return { ok: true, error: "" };
  } catch (error) {
    return { ok: false, error: "Could not reach the Loca server. Your changes were not saved." };
  }
}
async function toggleLive() {
  const saved = await putSettings({ live: !state.settings.live });   // live frame refreshes UI
  if (!saved.ok) alert(saved.error);
}
/// Whether this loca can go live: every open one but the Lobby, a private
/// conversation and a mentat room, once its settings are read. Whoever runs
/// it always has the button in the top bar; turning Live on is all it takes
/// (the server adds it to the loca's set by itself).
function takesLive() {
  const room = state.room;
  return !!room && !isLobbyRoom(room) && !isPrivateParty(room)
    && isLocaContextReady("settings") && !state.settings?.mentat_room && !state.settings?.archived;
}

/// Both of Live's controls say whether it is on: the button in the top bar and
/// Properties › Live (toggleLive). Painted whoever looks: the button may be
/// shown later, when the profile says this person runs the loca.
function renderLiveSwitch() {
  const on = !!state.settings?.live;
  const button = $("liveToggle");
  button.classList.toggle("on", on);
  button.setAttribute("aria-pressed", String(on));
  button.dataset.tip = on ? "Live mode is on" : "Live mode is off";
  button.dataset.tipDetail = on
    ? "Every message reaches everyone, no @ needed. Click to turn off."
    : "Turn on so every message reaches everyone, no @ needed.";
  refreshTip(button);
  const sw = $("liveSwitch");
  sw.setAttribute("aria-checked", String(on));
  sw.classList.toggle("on", on);
  $("liveSection").classList.toggle("hidden", !takesLive());
}

/* ---- tasks: declaration, not a queue ---- */
function isLocaOperator() {
  return !isPrivateParty(state.room) && (isAdmin() || (state.profile?.loca?.room === state.room
    && ["human", "user"].includes(state.profile?.principal?.kind)
    && state.profile?.loca?.roles?.includes("operator")));
}

/// Seal and Delete are the Master's alone: nobody else is shown them.
function renderMasterLifecycle() {
  const offered = !!state.settings?.archived && isBuildingMaster();
  for (const id of ["sealLocaBtn", "deleteLocaBtn"]) $(id).classList.toggle("hidden", !offered);
}

function renderOperatorControls() {
  const allowed = !!state.room && isLocaOperator();
  $("adminbar").classList.toggle("on", allowed);
  $("adminRoom").textContent = state.room ? `# ${state.room}` : "";
  $("adminToggle").classList.toggle("hidden", !allowed);
  $("liveToggle").classList.toggle("hidden", !allowed || !takesLive());
  $("opsList").closest(".propertyfield").classList.toggle("hidden", !isAdmin());
  for (const id of ["closeLocaBtn", "reopenLocaBtn"]) $(id).disabled = !isAdmin();
  renderMasterLifecycle();
  if (!allowed) closeProperties();
  renderLeadControl();
  if (typeof renderMentatUI === "function") renderMentatUI();
}
// The properties sheet's own close button: the same as clicking outside it.
$("adminClose").addEventListener("click", () => closeProperties());

/// Who holds an invite for this loca but is not connected right now. They still
/// occupy a seat, so the master must be able to see and release them. My loca
/// lists its own agents, to its person too (mylocaagents.js).
let seatedFetchSequence = 0;
async function fetchSeated() {
  const room = state.room;
  const sequence = ++seatedFetchSequence;
  if (room && isMyLoca(room)) {
    const away = await myLocaSeatedAway();
    if (sequence !== seatedFetchSequence || room !== state.room) return;
    state.seatedAway = away;
    renderMembers();
    return;
  }
  if (!room || !isAdmin()) {
    state.seatedAway = [];
    renderMembers();
    return;
  }
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/invites`, { headers: adminHeaders({}) });
    if (sequence !== seatedFetchSequence || room !== state.room) return;
    if (!r.ok) {
      state.seatedAway = [];
      renderMembers();
      return;
    }
    const invites = await r.json();
    if (sequence !== seatedFetchSequence || room !== state.room) return;
    const online = new Set(state.members.map(m => m.name));
    const seen = new Set();
    state.seatedAway = invites.filter(i => {
      if (online.has(i.name) || seen.has(i.name)) return false;
      seen.add(i.name);
      return true;
    });
    renderMembers();
  } catch (e) {
    if (sequence !== seatedFetchSequence || room !== state.room) return;
    state.seatedAway = [];
    renderMembers();
  }
}
