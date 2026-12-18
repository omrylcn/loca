"use strict";
// Deleted locas: the Master's card in Building settings listing the copies the server keeps of deleted locas.
// When the Master deletes a loca, the server keeps a zip of its records for
// `keep_days` (DELETED_LOCA_KEEP_DAYS, 30 unless set; 0 keeps none) and
// tells the Master where it is. Here the Master sees each one with the name
// people saw, who deleted it and when, the days left, its size and its file
// on the server, and can download it, keep it longer or delete it now (asked
// once: it is final). There is no restore. A Smaster never sees this card,
// and the server refuses it these routes. The delete window (locadelete.js)
// reads `keep_days` from here.

let deletedLocas = null; // { keep_days, copies } as last read
let deletedLocasError = false;
let deletedLocasGen = null;
let deletedLocaAsk = null; // the copy whose delete-now is being asked

function dlIsMaster() {
  return state.profile?.building_role === "master";
}

function dlForgetAnother() {
  if (deletedLocasGen === state.buildingGen) return;
  deletedLocasGen = state.buildingGen;
  deletedLocas = null;
  deletedLocasError = false;
  deletedLocaAsk = null;
}

// Days a copy is kept, or null while not known.
function deletedLocaKeepDays() {
  dlForgetAnother();
  return deletedLocas ? Number(deletedLocas.keep_days) : null;
}

// The delete window's sentence about the copy, before the name is typed.
function deletedLocaKeepSentence(days) {
  if (days === null) return deletedLocasError ? "Whether this server keeps a copy could not be read." : "";
  if (days === 0) return "This server keeps no copy: the delete is final.";
  return `A zip copy stays on this server for ${days} days (People → Settings → Deleted locas); ` +
    "nothing is restored from it.";
}

async function fetchDeletedLocas() {
  if (!dlIsMaster()) return;
  dlForgetAnother();
  const gen = state.buildingGen;
  try {
    const r = await requestJson("GET", "/building/deleted-locas");
    if (buildingStale(gen)) return;
    if (!r.ok) {
      deletedLocasError = true;
    } else {
      const list = await r.json();
      if (buildingStale(gen)) return;
      deletedLocas = list;
      deletedLocasError = false;
    }
  } catch (e) {
    if (buildingStale(gen)) return;
    deletedLocasError = true;
  }
  renderDeletedLocasCard();
}

function dlWhen(ms) {
  return new Date(ms).toLocaleString([], { day: "2-digit", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

function dlDaysLeft(days) {
  return days === 1 ? "1 day left" : `${days} days left`;
}

function deletedLocaRow(copy, keepDays) {
  const name = `<b>${esc(copy.title)}</b>` + (copy.title !== copy.loca ? ` <span class="matag">#${esc(copy.loca)}</span>` : "");
  if (deletedLocaAsk === copy.id) {
    return `<li class="marow maask" data-dl-row="${esc(copy.id)}">` +
      `<span role="alert">Delete the copy of ${name} now? This is final: the zip is gone from the server.</span>` +
      `<span class="maactions"><button type="button" class="btn" data-dl-no="${esc(copy.id)}">No</button>` +
      `<button type="button" class="btn danger" data-dl-yes="${esc(copy.id)}">Yes, delete it now</button></span></li>`;
  }
  const state = copy.missing
    ? `<b class="bswarn">file missing on the server</b>`
    : `<b>${esc(dlDaysLeft(copy.days_left))}</b> · ${esc(fmtBytes(copy.bytes))}`;
  return `<li class="marow" data-dl-row="${esc(copy.id)}">` +
    `<span class="mawho">${name}</span>` +
    `<span class="mameta">deleted by ${esc(copy.deleted_by)} · ${esc(dlWhen(copy.deleted_at))} · ` +
      `${state}<br><code>${esc(copy.path)}</code></span>` +
    `<span class="maactions">` +
      (copy.missing ? "" : `<button type="button" class="btn" data-dl-zip="${esc(copy.id)}">Download</button>`) +
      (keepDays > 0 && !copy.missing ? `<button type="button" class="btn" data-dl-keep="${esc(copy.id)}">Keep ${keepDays} more days</button>` : "") +
      `<button type="button" class="btn danger" data-dl-drop="${esc(copy.id)}">Delete now</button></span></li>`;
}

function deletedLocasHtml() {
  const head = `<h3 id="dlH" tabindex="-1">Deleted locas</h3>`;
  if (!deletedLocas) {
    return head + (deletedLocasError
      ? `<p class="bstext" role="alert">The deleted locas could not be loaded.</p>`
      : `<p class="bstext">Loading…</p>`);
  }
  const days = Number(deletedLocas.keep_days);
  const intro = !deletedLocas.kept_on_disk
    ? "This server keeps everything in memory only (no <code>DB_PATH</code>), so it keeps no copy of a deleted loca."
    : days > 0
      ? `When you delete a loca, the server keeps a zip of its records for ${days} days, then removes it. Only you see this list.`
      : `This server keeps no copy of a deleted loca (<code>DELETED_LOCA_KEEP_DAYS=0</code>).`;
  const copies = deletedLocas.copies || [];
  const list = copies.length
    ? `<ul class="malist">${copies.map(c => deletedLocaRow(c, days)).join("")}</ul>`
    : `<p class="bsnote">No copy is kept now.</p>`;
  return head + `<p class="bstext">${intro} A zip is for reading and taking the files: there is no restore into a loca.</p>` +
    list + `<small class="bsnote" id="dlNote" role="status" aria-live="polite"></small>`;
}

// Redraw the card and put the focus back where the person was: `focus` is
// a selector inside the card, tried in order (the card is redrawn whole).
function renderDeletedLocasCard(...focus) {
  const grid = document.querySelector("#buildingSettings .bsgrid");
  if (!grid || !dlIsMaster()) return;
  dlForgetAnother();
  let card = $("dlCard");
  if (!card) {
    card = document.createElement("section");
    card.id = "dlCard";
    card.className = "bscard macard";
    card.setAttribute("aria-labelledby", "dlH");
    grid.appendChild(card);
  }
  card.innerHTML = deletedLocasHtml();
  for (const selector of focus) {
    const target = card.querySelector(selector);
    if (target) { target.focus(); break; }
  }
}

function dlRefocus(focus) {
  const card = $("dlCard");
  for (const selector of focus) {
    const target = card?.querySelector(selector);
    if (target) { target.focus(); return; }
  }
}

function dlNote(text, bad) {
  const note = $("dlNote");
  if (!note) return;
  note.classList.toggle("bad", !!bad);
  note.textContent = text;
}

// After a redraw, the focus goes to the first of `focus` still there.
async function dlAct(make, done, ...focus) {
  const gen = state.buildingGen;
  try {
    const r = await make();
    if (buildingStale(gen)) return;
    if (!r.ok) {
      const text = await r.text();
      if (buildingStale(gen)) return;
      await fetchDeletedLocas();
      dlNote(text || `The server answered ${r.status}.`, true);
      dlRefocus(focus);
      return;
    }
    if (done) await done(r);
    dlRefocus(focus);
    if (buildingStale(gen)) return;
  } catch (e) {
    if (buildingStale(gen)) return;
    dlNote("Could not reach the server.", true);
  }
}

$("buildingSettings").addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (!button || !$("dlCard")?.contains(button)) return;
  const { dlZip, dlKeep, dlDrop, dlNo, dlYes } = button.dataset;
  const path = id => `/building/deleted-locas/${encodeURIComponent(id)}`;
  const inRow = (id, what) => `[data-dl-row="${CSS.escape(id)}"] ${what}`;
  if (dlZip) {
    dlAct(() => requestBytes(`${path(dlZip)}/zip`), saveZipResponse);
  } else if (dlKeep) {
    dlAct(() => requestJson("POST", `${path(dlKeep)}/keep`), async () => {
      await fetchDeletedLocas();
      dlNote("Kept longer.");
    }, inRow(dlKeep, "[data-dl-keep]"), "#dlH");
  } else if (dlDrop) {
    deletedLocaAsk = dlDrop;
    renderDeletedLocasCard(inRow(dlDrop, "[data-dl-no]"));
  } else if (dlNo) {
    deletedLocaAsk = null;
    renderDeletedLocasCard(inRow(dlNo, "[data-dl-drop]"), "#dlH");
  } else if (dlYes) {
    deletedLocaAsk = null;
    dlAct(() => requestJson("DELETE", path(dlYes)), async () => {
      await fetchDeletedLocas();
      dlNote("The copy was deleted from the server.");
    }, "#dlH");
  }
});
