"use strict";
// Deleted locas: the Master's list in Building settings (Data) of the copies the server keeps of deleted locas.
// When the Master deletes a loca, the server keeps a zip of its records for
// `keep_days` (DELETED_LOCA_KEEP_DAYS, 30 unless set; 0 keeps none) and
// tells the Master where it is. Here the Master sees each one with the name
// people saw, who deleted it and when, the days left, its size and its file
// on the server, and can download it, keep it longer or delete it now (asked
// once: it is final). There is no restore. A Smaster never sees this list,
// and the server refuses it these routes. The delete window (locadelete.js)
// reads `keep_days` from here.

let deletedLocas = null; // { keep_days, copies } as last read
let deletedLocasError = false;
let deletedLocasGen = null;

function dlIsMaster() {
  return state.profile?.building_role === "master";
}

function dlForgetAnother() {
  if (deletedLocasGen === state.buildingGen) return;
  deletedLocasGen = state.buildingGen;
  deletedLocas = null;
  deletedLocasError = false;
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
  return `A zip copy stays on this server for ${days} days (Building → Settings → Data → Deleted locas); ` +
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

// The day, with its year when that is not this year's; the hover says the time.
function dlWhen(ms) {
  const at = new Date(ms);
  const day = { day: "numeric", month: "short" };
  if (at.getFullYear() !== new Date().getFullYear()) day.year = "numeric";
  return `<time title="${esc(at.toLocaleString())}">${esc(at.toLocaleDateString([], day))}</time>`;
}

function dlDaysLeft(days) {
  return days === 1 ? "1 day left" : `${days} days left`;
}

const deletedLocaPath = id => `/building/deleted-locas/${encodeURIComponent(id)}`;

const deletedLocaKept = keptList({
  card: "dlCard", note: "dlNote", heading: "dlH",
  read: fetchDeletedLocas, draw: renderDeletedLocasCard, url: deletedLocaPath,
  gone: "The copy was deleted from the server.",
  acts: {
    zip: { make: id => requestBytes(`${deletedLocaPath(id)}/zip`), done: saveZipResponse },
    keep: {
      make: id => requestJson("POST", `${deletedLocaPath(id)}/keep`),
      done: async (r) => {
        const { days_left: left } = await r.json();
        await fetchDeletedLocas();
        settingNote("dlNote", `Kept longer: ${dlDaysLeft(left)}.`);
      },
    },
  },
});

function deletedLocaRow(copy, keepDays) {
  const name = `<b>${esc(copy.title)}</b>` + (copy.title !== copy.loca ? ` <span class="matag">#${esc(copy.loca)}</span>` : "");
  const by = copy.deleted_by === state.profile?.principal?.display_name ? "you" : esc(copy.deleted_by);
  const actions = copy.missing ? [] : [["zip", "Download"]];
  if (!copy.missing && keepDays > 0) actions.push(["keep", "Keep longer", `Keep ${keepDays} more days`]);
  return deletedLocaKept({
    id: copy.id, name, path: copy.path, actions, drop: "Delete now",
    meta: `deleted by ${by} · ${dlWhen(copy.deleted_at)} · ` + (copy.missing
      ? `<b class="bswarn">file missing on the server</b>`
      : `<b>${esc(dlDaysLeft(copy.days_left))}</b> · ${esc(sizeWords(copy.bytes))}`),
    question: `Delete the copy of ${name} now? This is final: the zip is gone from the server.`,
    yes: "Yes, delete it now",
  });
}

function deletedLocasHtml() {
  if (!deletedLocas) {
    return settingRow("dlH", "Deleted locas", "") + (deletedLocasError
      ? `<small class="bsnote bad" role="alert">The deleted locas could not be loaded. Open this tab again to retry.</small>`
      : `<small class="bsnote">Loading…</small>`);
  }
  const days = Number(deletedLocas.keep_days);
  const intro = !deletedLocas.kept_on_disk
    ? "This server keeps everything in memory only (no DB_PATH), so it keeps no copy of a deleted loca."
    : days > 0
      ? `A deleted loca stays here as a zip for ${days} days. It is for reading; it cannot be restored.`
      : "This server keeps no copy of a deleted loca (DELETED_LOCA_KEEP_DAYS=0).";
  const copies = deletedLocas.copies || [];
  return settingRow("dlH", "Deleted locas", esc(intro)) +
    (copies.length
      ? `<ul class="malist">${copies.map(c => deletedLocaRow(c, days)).join("")}</ul>`
      : `<small class="bsnote">No copy is kept now.</small>`) +
    `<small class="bsnote" id="dlNote" role="status" aria-live="polite"></small>`;
}

function renderDeletedLocasCard() {
  const card = $("dlCard");
  if (!card || !dlIsMaster()) return;
  dlForgetAnother();
  card.innerHTML = deletedLocasHtml();
}
