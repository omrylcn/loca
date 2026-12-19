"use strict";
// Backups: the Master's switch, time and number of nights in Building settings (Data), and the list of those kept.
//
// The server takes them itself (GET, PUT and POST /building/backups); this
// page only says what it knows. The time is a minute of the day in UTC
// there, and the viewer's own time here. A change is saved as it is made:
// the time and the number together when both were typed, and one request at a
// time, so that an older answer never comes over a newer one.
// While a backup runs the page asks again every two seconds; it goes on
// when the page is left, and is found as it is on coming back. No backup is
// given out here: a row says where its file is on the server. A Smaster
// never sees this, and the server refuses it these routes.

const BACKUP_POLL_MS = 2000;
let backupsRead = null; // the last GET /building/backups, for backupsGen
let backupsError = false;
let backupsGen = null;
let backupsTimer = null;
let backupSave = null; // a typed time or number waiting to be sent
let backupAsked = Promise.resolve(); // the last change asked for
let backupActs = 0; // changes answered: a list read before one is old

function backupsForgetAnother() {
  if (backupsGen === state.buildingGen) return;
  backupsGen = state.buildingGen;
  backupsRead = null;
  backupsError = false;
  clearTimeout(backupSave);
}

async function fetchBackups() {
  if (state.profile?.building_role !== "master") return;
  backupsForgetAnother();
  const gen = state.buildingGen;
  const acts = backupActs;
  try {
    const r = await requestJson("GET", "/building/backups");
    const read = r.ok ? await r.json() : null;
    if (buildingStale(gen)) return;
    if (acts !== backupActs) { renderBackupsCard(); return; }
    // One that just ended changed what is on the disk.
    if (read && backupsRead?.running_since != null && read.running_since == null) fetchSpace();
    if (read) backupsRead = read;
    backupsError = !read;
  } catch (e) {
    if (buildingStale(gen)) return;
    backupsError = true;
  }
  renderBackupsCard();
}

// ---- The time, here and there ------------------------------------------------

const twoDigits = n => String(n).padStart(2, "0");

function localTimeOf(utcMinute) {
  const at = new Date();
  at.setUTCHours(0, utcMinute, 0, 0);
  return `${twoDigits(at.getHours())}:${twoDigits(at.getMinutes())}`;
}

function utcMinuteOf(localTime) {
  const [hours, minutes] = localTime.split(":").map(Number);
  const at = new Date();
  at.setHours(hours, minutes, 0, 0);
  return at.getUTCHours() * 60 + at.getUTCMinutes();
}

const timeWords = ms => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

// "today, 04:00", "Dec 18, 04:00": the day as a word when there is one.
function momentWords(ms, words = true) {
  const at = new Date(ms);
  const days = Math.round((new Date(ms).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 86400000);
  const day = (words && { "-1": "yesterday", 0: "today", 1: "tomorrow" }[days]) ||
    at.toLocaleDateString([], { month: "short", day: "numeric" });
  return `${day}, ${timeWords(ms)}`;
}

// ---- What is shown ---------------------------------------------------------

const keptBackup = keptList({
  card: "bkCard", note: "bkListNote", heading: "bkH",
  read: fetchBackups, draw: renderBackupsCard, url: id => `/building/backups/${encodeURIComponent(id)}`,
  gone: "The backup was deleted from the server.", acts: {},
});

function backupRow(backup) {
  const mine = backup.asked_by && backup.asked_by === state.profile?.principal?.display_name;
  const who = backup.kind === "nightly" ? "nightly" : mine ? "by you" : backup.asked_by ? `by ${backup.asked_by}` : "by hand";
  const name = `<b>${esc(momentWords(backup.at, false))}</b> <span class="matag">${esc(who)}</span>`;
  return keptBackup({
    id: backup.id, name, path: backup.path, actions: [], drop: "Delete",
    meta: (backup.missing ? `<b class="bswarn">file missing on the server</b>` : esc(sizeWords(backup.bytes))) +
      (backup.found ? " · found in the folder, not checked by this server" : ""),
    question: `Delete the backup of ${name}? This is final: the zip is gone from the server.`,
    yes: "Yes, delete it",
  });
}

function backupsSaid({ running_since: since, last, next_at: next, beyond, backups }) {
  if (since != null) {
    return `<b>Backing up now</b>, since ${esc(timeWords(since))}. It goes on if you leave this page.`;
  }
  const go = beyond === 1 ? "1 older night beyond that number goes" : `${beyond} older nights beyond that number go`;
  const goes = beyond > 0 ? ` ${go} just before the next nightly backup is taken.` : "";
  const then = (next == null ? "" : ` Next: ${esc(momentWords(next))}.`) + goes;
  if (!last) return `No backup has been taken ${backups.length ? "since these were found in the folder" : "yet"}.${then}`;
  if (last.state === "failed") {
    return `<b class="bkbad">The last backup failed: ${esc(momentWords(last.at))}.</b> ${esc(last.reason || "")} ` +
      (last.again_at ? `It is tried again: ${esc(momentWords(last.again_at))}.${goes}` : then.trim());
  }
  return `<b>Last backup: ${esc(momentWords(last.at))}.</b> Complete and checked.${then}`;
}

const BACKUPS_WORDS = "A whole copy of the Building: messages, notes, files, settings.";

// The places are made once and filled apart, so a list read again while a
// person types a time leaves it alone.
function renderBackupsCard() {
  const card = $("bkCard");
  if (!card || state.profile?.building_role !== "master") return;
  backupsForgetAnother();
  clearTimeout(backupsTimer);
  const b = backupsRead;
  if (!b || !b.kept_on_disk) {
    card.innerHTML = settingRow("bkH", "Back up every night", b
      ? "This server keeps everything in memory only (no DB_PATH), so there is nothing to back up." : BACKUPS_WORDS) +
      (b ? "" : backupsError
        ? `<small class="bsnote bad" role="alert">The backups could not be loaded. Open this tab again to retry.</small>`
        : `<small class="bsnote">Loading…</small>`);
    return;
  }
  if (!$("bkSet")) {
    card.innerHTML = settingRow("bkH", "Back up every night", BACKUPS_WORDS, settingSwitch("bkOn", b.on, true, "bkH")) +
      `<div class="bkline"><span class="bkset" id="bkSet">` +
        `<label>At <input type="time" id="bkTime" required /></label>` +
        `<label>Keep the last <input type="number" id="bkKeep" min="1" max="${Number(b.keep_max)}" step="1" required /> nights</label></span>` +
        `<button type="button" class="btn" id="bkNow">Back up now</button></div>` +
      `<small class="bsnote" id="bkNote" role="status" aria-live="polite"></small>` +
      `<p class="bksaid" id="bkSaid" role="status" aria-live="polite"></p>` +
      `<div id="bkList"></div><small class="bsnote" id="bkListNote" role="status" aria-live="polite"></small>` +
      `<small class="bsnote">Backups on this server do not help if the server itself is lost: copy one to another place now and then. ` +
        `It holds private messages too. ${backupDocLink(state.buildingSettings || {})}</small>`;
  }
  $("bkOn").checked = b.on;
  $("bkSet").classList.toggle("hidden", !b.on);
  showBackupValue("bkTime", b.minute == null ? "04:00" : localTimeOf(b.minute));
  showBackupValue("bkKeep", String(b.keep));
  backupNowBusy(b.running_since != null);
  drawSetting("bkSaid", backupsSaid(b));
  drawSetting("bkList", b.backups.length ? `<ul class="malist">${b.backups.map(backupRow).join("")}</ul>` : "<span></span>");
  const shown = state.tab === "people" && state.buildingTab === "settings";
  if (b.running_since != null && shown) backupsTimer = setTimeout(fetchBackups, BACKUP_POLL_MS);
}

// What the server keeps, under what the person is typing over it.
function showBackupValue(id, value) {
  const input = $(id);
  if (input.value === input.defaultValue) settleField(input, value);
  else input.defaultValue = value;
}

// Not `disabled`: the button keeps the keyboard's focus while a backup runs.
function backupNowBusy(busy) {
  $("bkNow").setAttribute("aria-disabled", String(busy));
}

// ---- What the Master does -----------------------------------------------------

// One request after the other; `said` when it worked, the server's own
// sentence when not.
function backupAct(method, body, said) {
  const gen = state.buildingGen;
  backupAsked = backupAsked.then(() => askBackups(gen, method, body, said));
  return backupAsked;
}

async function askBackups(gen, method, body, said) {
  // Signed out while it waited its turn: it was the last person's.
  if (buildingStale(gen) || !$("bkNote")) return;
  settingNote("bkNote", "");
  settingNote("bkListNote", "");
  try {
    const r = await requestJson(method, "/building/backups", body);
    const answer = await r.text();
    if (buildingStale(gen)) return;
    backupActs += 1;
    if (r.ok) {
      backupsRead = JSON.parse(answer);
      // What was sent is saved, and typed no more.
      if (body?.minute !== undefined) settleSent("bkTime", localTimeOf(body.minute));
      if (body?.keep !== undefined) settleSent("bkKeep", String(body.keep));
    }
    settingNote("bkNote", r.ok ? said : answer || "Nothing was changed. Try again.", !r.ok);
  } catch (e) {
    if (buildingStale(gen)) return;
    settingNote("bkNote", "Could not reach the server. Nothing was changed.", true);
  }
  renderBackupsCard();
}

function turnBackups(on) {
  const change = { on };
  // The first time, what the page offers is what it means: the viewer's 04:00.
  if (on && backupsRead.minute == null) change.minute = utcMinuteOf($("bkTime").value || "04:00");
  return backupAct("PUT", change, on ? "Nightly backups are on." : "Nightly backups are off. The backups stay.");
}

function settleSent(id, sent) {
  const input = $(id);
  if (input) input.defaultValue = sent;
}

// The browser says each step of typing a time: send what it comes to, with
// the number if that was typed too.
function saveBackupValues() {
  clearTimeout(backupSave);
  const gen = state.buildingGen;
  backupSave = setTimeout(() => {
    const time = $("bkTime");
    const keep = $("bkKeep");
    if (buildingStale(gen) || !time) return;
    const change = {};
    const said = [];
    const wrong = [];
    if (time.value !== time.defaultValue) {
      if (time.checkValidity()) { change.minute = utcMinuteOf(time.value); said.push(`every night at ${time.value}`); }
      else wrong.push("Choose a time.");
    }
    if (keep.value !== keep.defaultValue) {
      if (keep.checkValidity()) { change.keep = Number(keep.value); said.push(`the last ${keep.value} nights are kept`); }
      else wrong.push(`Keep from 1 to ${backupsRead.keep_max} nights.`);
    }
    if (said.length) backupAct("PUT", change, [`Saved: ${said.join(", and ")}.`, ...wrong].join(" "));
    else settingNote("bkNote", wrong.length ? `${wrong.join(" ")} Nothing was changed.` : "", wrong.length > 0);
  }, 500);
}

$("buildingSettings").addEventListener("change", (event) => {
  if (event.target.id === "bkOn") turnBackups(event.target.checked);
  if (event.target.id === "bkTime" || event.target.id === "bkKeep") saveBackupValues();
});
$("buildingSettings").addEventListener("click", (event) => {
  if (event.target.id === "bkNow" && event.target.getAttribute("aria-disabled") !== "true") {
    backupNowBusy(true);
    backupAct("POST", undefined, "");
  }
});
