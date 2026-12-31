"use strict";
// Building settings: People's Settings tab in six sections (General, Agents, Coworker, Outbox, Data, Server), for the Master and Smasters.
//
// This file owns the shell (the sections and which one is open), General and
// Server. The rest draw into their own places here: the Coworker rules
// (coworkerrules.js), the Master Agent (masteragent.js), the Outbox model
// (buildingoutbox.js), the space
// and the backups (space.js, backups.js) and the deleted locas (deletedlocas.js). GET /building/settings says what the Building
// runs on. What the Master changes is a row with its control at the right;
// what the server's environment sets is in Server, under its variable's
// name, with nothing to change. A Smaster reads the same page and changes
// nothing, and gets none of what is the Master's alone.
//
// All of them stay in the page and one is shown: what a person typed,
// or a key shown once, is still there when they come back to its section.
// One rule for every redraw: it never takes what the person typed or ticked
// and did not save (`redrawSetting`). A field holds that while its value is
// not its default, the value it was drawn with; saving makes it the default
// (`settleField`). A switch is no such field: it is saved as it is turned.

state.buildingSettings = null;
state.buildingSettingsError = false;
// The generation the settings were read under: another person signing in
// never sees what was read for the one before.
state.buildingSettingsGen = null;

const SETTINGS_SECTIONS = [
  ["general", "General", ""],
  ["agents", "Agents", ""],
  ["coworker", "Coworker", "The person each agent works with. Turning the rules on adds the Coworker tab to Building."],
  ["outbox", "Outbox", "How agents' held messages are checked in this Building. Each person sets the Outbox of the agents they approve in Building › Coworker."],
  ["data", "Data", "Everything in this Building lives on your own server."],
  ["server", "Server", "For whoever runs the server. These are set in its environment and change when it restarts."],
];
// The Outbox works with the coworker rules: while they are off (Settings ›
// Coworker) it has no section here.
const settingsSections = () => SETTINGS_SECTIONS.filter(([id]) => id !== "outbox" || state.buildingSettings?.coworker_rules === true);
let settingsSection = "general";
const settingsDrawn = {}; // place id -> the html last put there

function forgetBuildingSettingsOfAnother() {
  if (state.buildingSettingsGen === state.buildingGen) return;
  state.buildingSettingsGen = state.buildingGen;
  state.buildingSettings = null;
  state.buildingSettingsError = false;
  settingsSection = "general";
  $("buildingSettings").innerHTML = "";
}

async function fetchBuildingSettings() {
  const role = state.profile?.building_role;
  if (role !== "master" && role !== "smaster") return;
  forgetBuildingSettingsOfAnother();
  if (!state.buildingSettings) renderBuildingSettings();
  const gen = state.buildingGen;
  try {
    const r = await requestJson("GET", "/building/settings");
    if (buildingStale(gen)) return;
    const settings = r.ok ? await r.json() : null;
    if (buildingStale(gen)) return;
    if (settings) state.buildingSettings = settings;
    state.buildingSettingsError = !settings;
  } catch (e) {
    if (buildingStale(gen)) return;
    state.buildingSettingsError = true;
  }
  renderBuildingSettings();
  fetchBuildingOutbox();
  if (role === "master") { fetchMasterAgent(); fetchSpace(); fetchBackups(); fetchDeletedLocas(); }
}

// ---- The shell ------------------------------------------------------------

// One setting: what it is, what it means, and its control at the right
// (under the words on a phone).
function settingRow(id, title, note, control) {
  return `<div class="strow"><div class="sttext"><h3 id="${id}" tabindex="-1">${esc(title)}</h3>` +
    `${note ? `<p>${note}</p>` : ""}</div>${control ? `<div class="stcontrol">${control}</div>` : ""}</div>`;
}

function settingSwitch(id, on, can, labelledBy) {
  return `<input type="checkbox" class="stswitch" id="${id}" role="switch" aria-labelledby="${labelledBy}"` +
    `${on ? " checked" : ""}${can ? "" : " disabled"} />`;
}

function settingsShell(master) {
  return `<nav class="stnav" aria-label="Settings sections">` +
    SETTINGS_SECTIONS.map(([id, name]) => `<button type="button" data-st="${id}">${name}</button>`).join("") +
    `</nav><div class="stmain">` +
    `<div class="sthead"><h2 id="stTitle"></h2>${master ? "" : `<span class="bbtag">Read only</span>`}<p id="stIntro"></p></div>` +
    `<div id="stStatus"></div>` +
    `<div class="stpane" data-st-pane="general" id="stGeneral"></div>` +
    `<div class="stpane" data-st-pane="agents">` +
      (master ? `<section id="maCard" aria-labelledby="maH"></section>` : "") + `<section id="stCare"></section></div>` +
    `<div class="stpane" data-st-pane="coworker"><section id="cwRulesCard" aria-labelledby="cwRulesH"></section></div>` +
    `<div class="stpane" data-st-pane="outbox"><section id="boCard" aria-labelledby="boModelH"></section></div>` +
    `<div class="stpane" data-st-pane="data">` + (master
      ? `<section id="spCard" aria-labelledby="spH"></section><section id="bkCard" aria-labelledby="bkH"></section><section id="dlCard" aria-labelledby="dlH"></section>`
      : `<section id="stBackup"></section>`) + `</div>` +
    `<div class="stpane" data-st-pane="server" id="stServer"></div></div>`;
}

const isTick = field => field.type === "checkbox" || field.type === "radio";
// The same field before and after a redraw: its id, or its name (and, for a
// tick, its value).
const fieldKey = field => field.id || `${field.name}=${isTick(field) ? field.value : ""}`;

function unsavedFields(place) {
  return [...place.querySelectorAll("input:not([role=switch]), select")].filter(field => (field.id || field.name) &&
    (isTick(field) ? field.checked !== field.defaultChecked
      : field.tagName === "SELECT" ? !field.selectedOptions[0]?.defaultSelected && field.selectedIndex > 0
        : field.value !== field.defaultValue));
}

// `value` is what the server keeps now. Typed over meanwhile, the field
// stays unsaved.
function settleField(field, value, typed = field.value) {
  const meanwhile = field.value !== typed;
  field.defaultValue = value;
  if (!meanwhile) field.value = value;
}

// Draw `html` in `place`, and put back what was typed there and where the
// focus was.
function redrawSetting(place, html) {
  const unsaved = unsavedFields(place);
  const focused = place.contains(document.activeElement) ? document.activeElement : null;
  const caret = focused?.selectionStart ?? null;
  const focusKey = focused && (focused.id || focused.name) ? fieldKey(focused) : "";
  place.innerHTML = html;
  const fields = new Map([...place.querySelectorAll("input, select, button[id]")].map(field => [fieldKey(field), field]));
  for (const was of unsaved) {
    const field = fields.get(fieldKey(was));
    if (!field) continue;
    if (isTick(field)) field.checked = was.checked;
    else field.value = was.value;
    if (field.tagName === "SELECT") field.dispatchEvent(new Event("change", { bubbles: true }));
  }
  const again = focusKey && fields.get(focusKey);
  if (!again) return;
  again.focus({ preventScroll: true });
  if (caret !== null) again.setSelectionRange(caret, caret);
}

// Put `html` in its place, unless that is what is there already.
function drawSetting(id, html) {
  const place = $(id);
  if (!place || (settingsDrawn[id] === html && place.innerHTML)) return;
  settingsDrawn[id] = html;
  redrawSetting(place, html);
}

function showSettingsSection() {
  const loaded = !!state.buildingSettings;
  const offered = settingsSections().map(([id]) => id);
  if (loaded && !offered.includes(settingsSection)) settingsSection = "general";
  const [, name, intro] = SETTINGS_SECTIONS.find(([id]) => id === settingsSection);
  $("stTitle").textContent = name;
  $("stIntro").textContent = intro;
  for (const button of document.querySelectorAll("#buildingSettings [data-st]")) {
    button.classList.toggle("hidden", !offered.includes(button.dataset.st));
    if (button.dataset.st === settingsSection) button.setAttribute("aria-current", "true");
    else button.removeAttribute("aria-current");
  }
  for (const pane of document.querySelectorAll("#buildingSettings [data-st-pane]")) {
    pane.classList.toggle("hidden", !loaded || pane.dataset.stPane !== settingsSection);
  }
}

function renderBuildingSettings() {
  forgetBuildingSettingsOfAnother();
  const s = state.buildingSettings;
  const master = state.profile?.building_role === "master";
  const box = $("buildingSettings");
  if (!$("stTitle")) box.innerHTML = settingsShell(master);
  showSettingsSection();
  drawSetting("stStatus", s ? "" : state.buildingSettingsError
    ? `<div class="bbempty" role="alert">The Building settings could not be loaded. Open this tab again to retry.</div>`
    : `<div class="bbempty">Loading…</div>`);
  if (!s) return;
  drawSetting("stGeneral", generalHtml(s, master));
  drawSetting("stCare", caretakerHtml(s.environment || {}));
  drawSetting("stBackup", backupHelpHtml(s));
  drawSetting("stServer", serverHtml(s));
  renderCoworkerRulesCard();
  renderBuildingOutbox();
  if (master) { renderMasterAgentCard(); renderSpaceCard(); renderBackupsCard(); renderDeletedLocasCard(); }
}

// ---- General ---------------------------------------------------------------

function generalHtml(s, master) {
  const env = s.environment || {};
  const canName = master && Array.isArray(s.editable) && s.editable.includes("name");
  const number = (id, key) => {
    const [least, most] = s[`${key}_range`] || [];
    return master && Array.isArray(s.editable) && s.editable.includes(key)
      ? `<form id="${id}Form" class="stform" autocomplete="off">` +
          `<input type="number" id="${id}" aria-labelledby="${id}H" min="${Number(least)}" max="${Number(most)}" step="1" required value="${Number(s[key])}" />` +
          `<button type="submit" class="btn primary">Save</button></form>`
      : `<span class="stvalue" id="${id}">${esc(String(s[key] ?? ""))}</span>`;
  };
  const name = canName
    ? `<form id="bsNameForm" class="stform" autocomplete="off">` +
        `<input id="bsName" aria-labelledby="bsNameH" maxlength="${Number(s.name_max_chars) || 64}" value="${esc(s.name || "")}" placeholder="No name yet" />` +
        `<button type="submit" class="btn primary">Save</button></form>`
    : `<span class="stvalue">${s.name ? esc(s.name) : `<span class="bsdim">no name yet</span>`}</span>`;
  return settingRow("bsNameH", "Name", "What people see at the door and in the header.", name) +
      `<small class="bsnote" id="bsNameNote" role="status" aria-live="polite"></small>` +
    settingRow("bsAddressH", "Address", env.PUBLIC_SERVER_URL ? esc(env.PUBLIC_SERVER_URL)
      : "Not set. Whoever runs the server sets it there: see Server.") +
    settingRow("bsVersionH", "Version", esc(s.version || "")) +
    settingRow("bsDoorH", "Who can get in",
      `People and agents ask to join. Nobody enters until ${master ? "you" : "the Master"} or a Smaster approves.`,
      `<button type="button" class="btn" id="bsRequests">Join requests</button>`) +
    settingRow("bsSeatsH", "Seats in a new loca",
      "One person or one agent takes one seat. A loca can be given its own number.",
      number("bsSeats", "new_loca_seats")) +
      `<small class="bsnote" id="bsSeatsNote" role="status" aria-live="polite"></small>` +
    settingRow("bsFileMbH", "Largest file (MB)",
      `The largest file anyone can share, up to ${Number(s.file_limit_mb_range?.[1])} MB. All files of one loca may take ${fmtBytes(Number(env.ATTACHMENT_ROOM_MAX_BYTES))} together (Server › ATTACHMENT_ROOM_MAX_BYTES).`,
      number("bsFileMb", "file_limit_mb")) +
      `<small class="bsnote" id="bsFileMbNote" role="status" aria-live="polite"></small>`;
}

function settingNote(id, text, bad) {
  const note = $(id);
  if (!note) return;
  note.classList.toggle("bad", !!bad);
  note.textContent = text;
}

// Save the field `id` of the settings: `said` gives the note for the value
// the server kept; a refusal is the server's own sentence. The page may be
// drawn again while the answer is out, so the field and its button are
// looked up again after it.
async function saveBuildingSetting(id, key, value, note, said) {
  const typed = $(id).value;
  const button = () => $(id)?.form.querySelector("button[type=submit]");
  const gen = state.buildingGen;
  button().disabled = true;
  settingNote(note, "Saving…");
  try {
    const r = await requestJson("PUT", "/building/settings", { [key]: value });
    if (buildingStale(gen)) return;
    const answer = await r.text();
    if (buildingStale(gen)) return;
    if (!r.ok) {
      settingNote(note, answer || "Could not save it. Try again.", true);
      return;
    }
    const kept = JSON.parse(answer)[key];
    if (state.buildingSettings) state.buildingSettings[key] = kept;
    if ($(id)) settleField($(id), String(kept ?? ""), typed);
    settingNote(note, said(kept));
  } catch (e) {
    if (buildingStale(gen)) return;
    settingNote(note, "Could not reach the server. Nothing was saved.", true);
  } finally {
    if (button()) button().disabled = false;
  }
}

const saveBuildingName = () => saveBuildingSetting("bsName", "name", $("bsName").value, "bsNameNote",
  name => name ? "Saved." : "Saved: the Building has no name.");

async function saveNewLocaSeats() {
  await saveBuildingSetting("bsSeats", "new_loca_seats", Number($("bsSeats").value), "bsSeatsNote",
    seats => `Saved: a loca opened from now on has ${seats} seats. The others keep theirs.`);
  refreshSeatCeiling();
}

const saveFileLimit = () => saveBuildingSetting("bsFileMb", "file_limit_mb", Number($("bsFileMb").value), "bsFileMbNote",
  mb => `Saved: a file may be up to ${mb} MB from now on.`);

// ---- Agents: the caretaker; Data: how a backup is taken ---------------------

function caretakerHtml(env) {
  const names = env.LOCA_CARETAKERS || [];
  const who = names.map(n => `<b>${esc(n)}</b>`).join(", ");
  return settingRow("stCareH", "Caretaker", names.length
    ? `${who} look${names.length === 1 ? "s" : ""} after the Building from the loca <b>${esc(env.LOCA_AGENT_ROOM || "")}</b>.`
    : "No caretaker is named. Whoever runs the server names one: see Server.");
}

function backupDocLink(settings) {
  const version = String(settings.version || "").replace(/[^0-9A-Za-z.+-]/g, "");
  const ref = version ? `v${version}` : "main";
  const doc = settings.backup?.doc || "docs/backup-restore.md";
  return `<a class="bslink" href="https://github.com/omrylcn/loca/blob/${ref}/${esc(doc)}" target="_blank" rel="noopener noreferrer">Backup and restore (${esc(doc)})</a>`;
}

// What a Smaster reads; the Master has the backups themselves here.
function backupHelpHtml(settings) {
  return settingRow("stBackupH", "Backups",
    `The Master turns nightly backups on and keeps them on this server. ${backupDocLink(settings)}`);
}

// ---- Server ------------------------------------------------------------------

function serverHtml(s) {
  const env = s.environment || {};
  const onOff = value => value ? "on" : "off";
  const none = `<span class="bsdim">not set</span>`;
  const rows = [
    ["Address", env.PUBLIC_SERVER_URL ? esc(env.PUBLIC_SERVER_URL) : none, "PUBLIC_SERVER_URL"],
    ["Invitation only", env.REQUIRE_INVITE ? "on" : "off: a shared Building key, if one is set, also opens loca doors", "REQUIRE_INVITE"],
    ["Sessions required", onOff(env.REQUIRE_SESSIONS), "REQUIRE_SESSIONS"],
    ["Seats in a loca, by default", esc(String(env.LOCA_CAPACITY ?? "")), "LOCA_CAPACITY"],
    ["Seats in a loca, at most", esc(String(env.LOCA_CAPACITY_MAX ?? "")), "LOCA_CAPACITY_MAX"],
    ["Messages in a loca, to start", `${esc(String(env.RATE_LIMIT ?? ""))} every ${esc(String(env.RATE_WINDOW_SECS ?? ""))} s`, "RATE_LIMIT", "RATE_WINDOW_SECS"],
    ["Notifications per sender", `${esc(String(env.NOTIFICATION_RATE_LIMIT ?? ""))} every 10 minutes`, "NOTIFICATION_RATE_LIMIT"],
    ["Files of one loca, together", fmtBytes(Number(env.ATTACHMENT_ROOM_MAX_BYTES)), "ATTACHMENT_ROOM_MAX_BYTES"],
    ["Caretakers", (env.LOCA_CARETAKERS || []).map(esc).join(", ") || `<span class="bsdim">none</span>`, "LOCA_CARETAKERS"],
    ["The caretakers' loca", esc(env.LOCA_AGENT_ROOM || ""), "LOCA_AGENT_ROOM"],
    ["Storage", s.persistent ? "kept on disk" : `<span class="bswarn">memory only: everything clears on restart</span>`, "DB_PATH"],
  ];
  return `<dl class="stserver">` + rows.map(([label, value, ...variables]) =>
    `<div><dt>${esc(label)}</dt><dd>${value}</dd><dd class="stvars">${variables.map(v => `<code class="bsvar">${v}</code>`).join(" ")}</dd></div>`).join("") + `</dl>`;
}

$("buildingSettings").addEventListener("submit", (event) => {
  const save = { bsNameForm: saveBuildingName, bsSeatsForm: saveNewLocaSeats, bsFileMbForm: saveFileLimit }[event.target.id];
  if (!save) return;
  event.preventDefault();
  save();
});

$("buildingSettings").addEventListener("click", async (event) => {
  const section = event.target.closest("[data-st]");
  if (section) {
    settingsSection = section.dataset.st;
    showSettingsSection();
    return;
  }
  if (event.target.closest("#bsRequests")) {
    // The tab is drawn once its list has been asked for (keys.js).
    if (!joinRequestsKnown()) await fetchJoinRequests();
    setBuildingTab("requests");
  }
});
