"use strict";
// The Notes tab: a loca's notes, editing them with kept drafts, and live note
// frames.
const noteDrafts = new Map();
const noteSaves = new Set();
function noteDraftKey(room, key) { return JSON.stringify([room, key]); }
function captureNoteDraft() {
  const editor = $("ed-body");
  if (!editor) return;
  noteDrafts.set(noteDraftKey(editor.dataset.room, editor.dataset.key), {
    title: $("ed-title").value, body: $("ed-body").value,
    write: $("ed-write")?.value,
  });
}
function cancelNoteEdit() {
  noteDrafts.delete(noteDraftKey(state.room, state.editing));
  state.editing = null;
  renderNotes();
}
function noteWriteError(error) {
  $("notesError").textContent = String(error.message || error);
  $("notesError").classList.remove("hidden");
}
// Durable shared notes and note-frame updates. Notes are not loca memory.
function onNoteFrame(note) {
  const isNew = !state.notes[note.key];
  state.notes[note.key] = note;
  if (state.tab === "notes") renderNotes(note.key);
  else { $("notesDot").classList.add("on"); }  // unseen change indicator
}

/// The lobby: building members with no active loca invitation. It lives beside
/// the roster but is not a room — there is no chat, history or task surface.
async function fetchNotes() {
  if (!state.room || !extensionOn("notes")) return;
  const room = state.room;
  const context = state.locaContext;
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes`, { headers: adminHeaders({}) });
    if (!r.ok) throw new Error(await r.text() || `HTTP ${r.status}`);
    const list = await r.json();
    if (state.room !== room || state.locaContext !== context) return;
    state.notes = {};
    for (const n of list) state.notes[n.key] = n;
    if (state.tab === "notes") renderNotes();
  } catch (e) { if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteWriteError(e); }
}

// Operator authority (can_write assignment) tracks admin authority: the
// server derives it from the admin token, not from the username or body.
function isOperator() { return isAdmin(); }

function renderNotes(flashKey) {
  captureNoteDraft();
  const box = $("noteList");
  const keys = Object.keys(state.notes).sort();
  if (!keys.length) { $("noteReader")?.close(); box.innerHTML = `<div class="sysline notesempty">no notes yet — create one below</div>`; return; }
  box.innerHTML = "";
  for (const key of keys) {
    const n = state.notes[key];
    const editing = state.editing === key;
    const el = document.createElement("article");
    el.className = "note notecard" + (editing ? " editing" : "") + (key === flashKey ? " flash" : "");
    const cw = n.can_write && n.can_write.length ? `assigned: <b>${n.can_write.map(esc).join(", ")}</b>` : "anyone may write";
    if (editing) {
      const draft = noteDrafts.get(noteDraftKey(state.room, key));
      el.innerHTML = `
        <div class="nhead"><h3 class="nkey">${esc(key)}</h3></div>
        <input class="nedit" id="ed-title" value="${esc(draft?.title ?? n.title)}" />
        <textarea id="ed-body" data-room="${esc(state.room)}" data-key="${esc(key)}">${esc(draft?.body ?? n.body)}</textarea>
        ${isOperator() ? `<input class="nedit" id="ed-write" value="${esc(draft?.write ?? (n.can_write||[]).join(", "))}" placeholder="can_write (comma), blank = anyone" />` : ""}
        <div class="nactions">
          <button data-save="${esc(key)}">Save</button>
          <button data-cancel="1">Cancel</button>
        </div>`;
    } else {
      // The title is shown only when it says more than the key.
      const title = n.title && n.title !== key ? `<span class="ntitle">${esc(n.title)}</span>` : "";
      const star = nameIsAgent(n.updated_by) ? `<span class="pagestar" aria-hidden="true">*</span> ` : "";
      el.innerHTML = `
        <div class="nhead">
          <h3 class="nkey">${esc(key)}</h3>
          ${title}
        </div>
        <div class="nbody markdown">${renderMarkdown(n.body)}</div>
        <button type="button" class="nmore hidden" data-read="${esc(key)}">Read more</button>
        <div class="nmeta" title="${esc(`revision ${n.rev} · ${fmtFull(n.updated_at)}`)}">${star}${esc(n.updated_by)} · ${esc(relativeTime(n.updated_at))}<span class="nrev"> · rev ${n.rev}</span></div>
        <div class="nwrite">${cw}</div>
        <div class="nactions"><button data-edit="${esc(key)}">Edit</button><button data-hist="${esc(key)}">History</button><button data-del="${esc(key)}">Delete</button></div>
        <div class="nhist hidden" id="nhist-${esc(key)}"></div>`;
    }
    box.appendChild(el);
  }
  measureReadMore();
  // A reader open over the list shows the note as it is now, or closes.
  const reader = $("noteReader");
  if (reader?.open) state.notes[reader.dataset.key] ? fillNoteReader(reader, reader.dataset.key) : reader.close();
}

// A card shows the start of a long note; Read more opens all of it. Measured
// again when the list's width changes (a narrower window wraps more lines).
function measureReadMore() {
  for (const more of $("noteList").querySelectorAll("[data-read]")) {
    const body = more.previousElementSibling;
    more.classList.toggle("hidden", body.scrollHeight <= body.clientHeight + 1);
  }
}
new ResizeObserver(measureReadMore).observe($("noteList"));

// A whole note to read: over the page, closed by ✕, Esc or a click outside it.
function openNoteReader(key) {
  if (!state.notes[key]) return;
  let reader = $("noteReader");
  if (!reader) {
    reader = document.createElement("dialog");
    reader.id = "noteReader";
    reader.className = "notereader";
    reader.setAttribute("aria-labelledby", "noteReaderKey");
    // Outside means pressed and let go on the backdrop: a drag that selects
    // text and ends outside the note does not close it.
    let pressed = null;
    reader.addEventListener("mousedown", e => { pressed = e.target; });
    reader.addEventListener("click", e => {
      if ((e.target === reader && pressed === reader) || e.target.closest("[data-reader-close]")) reader.close();
    });
    // Back to its Read more, which a redraw of the list may have replaced.
    reader.addEventListener("close", () => $("noteList").querySelector(`[data-read="${CSS.escape(reader.dataset.key)}"]`)?.focus());
    document.body.appendChild(reader);
  }
  fillNoteReader(reader, key);
  if (!reader.open) reader.showModal();
}
function fillNoteReader(reader, key) {
  const n = state.notes[key];
  const title = n.title && n.title !== key ? `<span class="ntitle">${esc(n.title)}</span>` : "";
  reader.dataset.key = key;
  reader.innerHTML = `<div class="readerbox">
    <div class="readerhead"><div><h2 class="nkey" id="noteReaderKey">${esc(key)}</h2>${title}</div>
      <button type="button" class="iconbtn" data-reader-close aria-label="Close">✕</button></div>
    <div class="nbody markdown">${renderMarkdown(n.body)}</div>
    <div class="nmeta">${esc(n.updated_by)} · ${esc(relativeTime(n.updated_at))} · rev ${n.rev}</div></div>`;
}

// "New note" beside the explanation: the form is always open below the
// notes; the button only brings it into view.
$("notesNewJump").addEventListener("click", () => {
  const key = $("nnKey");
  if (typeof key.scrollIntoView === "function") key.scrollIntoView({ block: "center", behavior: "smooth" });
  key.focus();
});

// The one request that creates a note: the form below and Save to Notes on a
// message (msgactions.js) both send it. The server refuses a key in use.
function postNote(room, body) {
  return fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes`, {
    method: "POST", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify(body),
  });
}

async function createNote() {
  const key = $("nnKey").value.trim();
  if (!key || !state.room) return;
  const can_write = $("nnWrite").value.split(",").map(s => s.trim()).filter(Boolean);
  const body = {
    key, title: $("nnTitle").value.trim() || key, body: $("nnBody").value,
    by: state.name, by_type: "user", can_write,
  };
  const room = state.room;
  const context = state.locaContext;
  const gen = state.buildingGen;
  try {
    const r = await postNote(room, body);
    if (state.room !== room || state.locaContext !== context) return;
    if (!r.ok) throw new Error(await r.text() || `HTTP ${r.status}`);
    $("notesError").classList.add("hidden");
    if ($("nnKey").value.trim() === key && $("nnBody").value === body.body
        && ($("nnTitle").value.trim() || key) === body.title
        && JSON.stringify($("nnWrite").value.split(",").map(s => s.trim()).filter(Boolean)) === JSON.stringify(can_write)) {
      $("nnKey").value = $("nnTitle").value = $("nnBody").value = $("nnWrite").value = "";
    }
  } catch (error) { if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteWriteError(error); }
  // live "note" frame will refresh the list.
}

async function saveNote(key) {
  const room = state.room;
  const context = state.locaContext;
  const operation = noteDraftKey(room, key);
  if (noteSaves.has(operation)) return;
  captureNoteDraft();
  const body = { by: state.name, by_type: "user" };
  body.title = $("ed-title").value;
  body.body = $("ed-body").value;
  if (isOperator() && $("ed-write")) {
    body.can_write = $("ed-write").value.split(",").map(s => s.trim()).filter(Boolean);
  }
  // Operator authority is carried by the x-admin-token header, not the body.
  noteSaves.add(operation);
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes/${encodeURIComponent(key)}`, {
      method: "PUT", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify(body),
    });
    if (state.room !== room || state.locaContext !== context) return;
    if (!r.ok) throw new Error(await r.text() || `HTTP ${r.status}`);
    $("notesError").classList.add("hidden");
    if (state.editing === key && $("ed-body")?.value === body.body && $("ed-title")?.value === body.title
        && (!body.can_write || JSON.stringify($("ed-write").value.split(",").map(s => s.trim()).filter(Boolean)) === JSON.stringify(body.can_write))) {
      noteDrafts.delete(operation);
      state.editing = null;
      renderNotes();
    }
  } catch (error) { if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteWriteError(error); }
  finally { noteSaves.delete(operation); }
}

/* ---- restart-epoch: detect a server restart and resync ---- */
