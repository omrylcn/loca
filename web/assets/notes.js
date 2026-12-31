"use strict";
// The Notes tab: a loca's notes, editing them with kept drafts, and live note
// frames. A direct message has Notes too, its one extension: its two people
// write them alike (a note there names no writers) and nobody else reads
// them. The tab says when the notes are loading, could not be read, or are
// read-only; the server refuses a write there either way.
const noteDrafts = new Map();
const noteSaves = new Set();
// Which loca's list was last asked for, and how that went: "loading",
// "ready" or "error". A list for another loca is not shown.
let notesLoad = { room: null, status: "loading" };
// The read-only sentence the tab was last drawn with ("" when writable),
// and for which loca.
let notesReadOnlyDrawn = "";
let notesDrawnRoom = null;

// The line that says the notes are read-only, above the list. Its words
// are set as text (renderNotesFrame).
(function buildNotesReadOnlyLine() {
  const line = document.createElement("div");
  line.id = "notesReadOnly";
  line.className = "sysline hidden";
  line.setAttribute("role", "status");
  $("notesError").before(line);
})();

// What the tab's words call the place whose notes it shows.
function notesPlace(room = state.room) { return isDm(room) ? "this conversation" : "this loca"; }

// Why no note can be written here now, or "" when one can: the loca or the
// conversation is closed, or the other side of a direct message left the
// Building (the server's `Hub::notes_read_only`).
function notesReadOnly(room = state.room) {
  if (!room) return "";
  const dm = isDm(room);
  if (state.settings?.archived) {
    return dm ? "This conversation is closed: its notes are read-only." : "This loca is closed: its notes are read-only.";
  }
  if (dm && dmOf(room)?.read_only) return "The other person is no longer a member here: these notes are read-only.";
  return "";
}
// What the tab itself says and stops offering. In a direct message it
// follows `notesReadOnly`: no New note, Edit or Delete, and an open editor
// stays with its draft while its Save waits. A loca keeps every button and
// shows the server's refusal when a write meets a closed loca.
function notesReadOnlyShown() { return isDm(state.room) ? notesReadOnly() : ""; }
// Writing is offered once the list is read, and never while read-only.
function newNoteOffered() { return notesLoad.room === state.room && notesLoad.status === "ready" && !notesReadOnlyShown(); }
// A draft belongs to one note, never to a key: [room, key, id]. The server
// gives every note its id once, so a note made again under a key is another
// one, and refuses a Save that names a note which is gone. `state.editing` is
// the open editor's draft. Words whose note is gone are no draft any more:
// `keptWords` holds them, by a number of their own, each shown as a card. Only
// the person takes them from there, into an empty New note form or away; the
// page never moves them, and no answer can end them.
function noteDraftKey(room, key, id) { return JSON.stringify([room, key, id]); }
const DRAFT_WORDS = ["title", "body", "write"];
const keptWords = new Map();
let keptCount = 0;
function sameWords(a, b) { return DRAFT_WORDS.every(field => a[field] === b[field]); }
// New note fields by loca: what was typed there comes back with its loca.
const newNoteDrafts = new Map();
const NEW_NOTE_FIELDS = ["nnKey", "nnTitle", "nnBody", "nnWrite"];
function newNoteFields() { return NEW_NOTE_FIELDS.map(id => $(id).value); }
function fillNewNote(values) { NEW_NOTE_FIELDS.forEach((id, i) => { $(id).value = values[i] || ""; }); }
// The form shows this loca's words: the last one's are put by for it. Called
// before anything reads or fills the form, drawn or not.
function newNoteFormHere() {
  if (notesDrawnRoom === state.room) return;
  if (notesDrawnRoom !== null) newNoteDrafts.set(notesDrawnRoom, newNoteFields());
  fillNewNote(newNoteDrafts.get(state.room) || []);
  newNoteDrafts.delete(state.room);
  notesDrawnRoom = state.room;
}
// The note the form asked for exists: its words leave the form, on screen or
// put by, unless they were changed since.
function newNoteMade(room, sent) {
  const drawn = notesDrawnRoom === room;
  if (JSON.stringify(drawn ? newNoteFields() : newNoteDrafts.get(room)) !== JSON.stringify(sent)) return;
  if (drawn) fillNewNote([]);
  else newNoteDrafts.delete(room);
}
function writerNames(text) { return text.split(",").map(name => name.trim()).filter(Boolean); }
function editNote(key) {
  captureNoteDraft();
  const n = state.notes[key];
  if (!n) return;
  const at = noteDraftKey(state.room, key, n.id), kept = noteDrafts.get(at);
  const fresh = !kept || sameWords(kept, kept.start);
  const draft = fresh ? { room: state.room, key, id: n.id, title: n.title, body: n.body, write: (n.can_write || []).join(", ") } : kept;
  noteDrafts.set(at, draft);
  state.editing = at;
  renderNotes();
  // What the fields made of the note (a textarea has its own line ends) is
  // what "nothing typed" is measured by.
  if (fresh) { captureNoteDraft(); draft.start = { ...draft }; }
}
// The open editor into its draft. Only the open editor writes: one left in
// the page after its note went is not the open one, and writes nothing.
function captureNoteDraft() {
  const editor = $("ed-body"), draft = noteDrafts.get(state.editing);
  if (!draft || editor?.dataset.draft !== state.editing) return;
  Object.assign(draft, { title: $("ed-title").value, body: editor.value, write: $("ed-write")?.value ?? draft.write });
}
function cancelNoteEdit() {
  noteDrafts.delete(state.editing);
  state.editing = null;
  renderNotes();
}
function noteWriteError(error) {
  $("notesError").textContent = String(error.message || error);
  $("notesError").classList.remove("hidden");
  delete $("notesError").dataset.read;
}
// Notes this page is deleting itself, so that nobody else is named for it.
const ownNoteDeletes = new Set();
// Drafts of `key` whose note is gone (none under the key now, or another):
// their words leave every note, and typed ones are kept as a card. The line
// says so when an editor closed, words were kept, or `told` (the person
// acted on the note and found it gone).
function retireDrafts(key, told = false) {
  const note = state.notes[key];
  let open = false, kept = false;
  for (const [at, d] of noteDrafts) {
    if (d.room !== state.room || d.key !== key || note?.id === d.id) continue;
    noteDrafts.delete(at);
    if (at === state.editing) { state.editing = null; open = true; }
    if (sameWords(d, d.start)) continue;
    keptWords.set(String(++keptCount), d);
    kept = true;
  }
  const who = ownNoteDeletes.has(JSON.stringify([state.room, key])) ? "" : " by someone else";
  if (open || kept || told) noteWriteError(`Note "${key}" was deleted${who}.${kept ? " What you wrote is kept above the notes." : ""}`);
}
// A note deleted: a live `note-deleted:` control, or a 404 answering this
// page's own Delete, Save or History. An answer names the note it was asked
// about (`id`): one made under the key since is not touched. `told`: the
// line says so even with no editor open.
function noteGone(key, id = state.notes[key]?.id, told = false) {
  if (state.notes[key]?.id !== id) return;
  noteHeard.set(key, ++noteNews);
  captureNoteDraft();
  delete state.notes[key];
  retireDrafts(key, told);
  if (state.tab === "notes") renderNotes();
}
// The kept words of this loca, each set as a card that offers no Save: only
// moving them to an empty New note form where one is offered, or discarding them.
function goneDraftCards() {
  const cards = [], move = newNoteOffered();
  for (const [id, kept] of keptWords) {
    if (kept.room !== state.room) continue;
    const el = document.createElement("article");
    el.className = "note notecard gonedraft";
    el.innerHTML = `
      <div class="nhead"><h3 class="nkey">${esc(kept.key)}</h3><span class="ntitle">${kept.title && kept.title !== kept.key ? `${esc(kept.title)} · ` : ""}your words, not saved in any note</span></div>
      <textarea readonly aria-label="${esc(`Your unsaved words for ${kept.key}`)}">${esc(kept.body)}</textarea>
      <div class="nactions">${move ? `<button data-gone-move="${id}">Move to New note</button>` : ""}<button data-gone-drop="${id}">Discard</button></div>`;
    cards.push(el);
  }
  return cards;
}
function moveGoneDraft(id) {
  const kept = keptWords.get(id);
  if (!kept || !newNoteOffered()) return;
  if (newNoteFields().some(Boolean)) {
    noteWriteError(`Empty the New note form first: it holds other words, and these would replace them.`);
    return;
  }
  fillNewNote([kept.key, kept.title, kept.body, kept.write]);
  keptWords.delete(id);
  $("notesError").classList.add("hidden");
  renderNotes();
  $("nnBody").focus();
}
function dropGoneDraft(id) {
  const kept = keptWords.get(id);
  if (!kept || !confirm(`Discard what you wrote for "${kept.key}"?`)) return;
  keptWords.delete(id);
  renderNotes();
  // The next kept card, else the New note form, else (none offered) a note's card.
  const next = $("noteList").querySelector(newNoteOffered() ? ".gonedraft button" : "button:not(.hidden)");
  (next || $("nnKey")).focus();
}
// Every word typed in Notes is the signed-out person's: drafts, kept cards,
// the New note form of every loca. Heard from `clearBuildingData`.
function forgetNotesWords() {
  noteDrafts.clear();
  keptWords.clear();
  noteHeard.clear();
  newNoteDrafts.clear();
  state.editing = null;
  fillNewNote([]);
  notesDrawnRoom = null;
  $("notesError").classList.add("hidden");
  $("noteList").replaceChildren();
}
document.addEventListener("loca-building-cleared", forgetNotesWords);
// A list that could not be read: said in the same place, and taken away by
// the next good read. A write's error stays until the person acts again.
function noteReadError(error) {
  noteWriteError(error);
  $("notesError").dataset.read = "1";
}
// What this page heard of single notes, counted, and each key's latest: a list
// asked for before that may be older, and is not believed about those keys.
let noteNews = 0;
const noteHeard = new Map();
// The reads of the list, counted, and the latest one shown: of two that
// cross, the one asked for first is not used once the other was shown.
let notesAsked = 0, notesShown = 0;
// Durable shared notes and note-frame updates. Notes are not loca memory.
function onNoteFrame(note) {
  noteHeard.set(note.key, ++noteNews);
  captureNoteDraft();
  state.notes[note.key] = note;
  retireDrafts(note.key);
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
  // A list already shown stays while it is read again.
  if (notesLoad.room !== room) {
    notesLoad = { room, status: "loading" };
    if (state.tab === "notes") renderNotes();
  }
  const news = noteNews, asked = ++notesAsked;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes`, { headers: adminHeaders({}) });
    if (!r.ok) throw new Error(await r.text() || `HTTP ${r.status}`);
    const list = await r.json();
    if (state.room !== room || state.locaContext !== context || asked < notesShown) return;
    notesShown = asked;
    captureNoteDraft();
    const heard = n => (noteHeard.get(n.key) || 0) > news;
    const now = [...list.filter(n => !heard(n)), ...Object.values(state.notes).filter(heard)];
    state.notes = Object.fromEntries(now.map(n => [n.key, n]));
    notesLoad = { room, status: "ready" };
    for (const key of new Set([...noteDrafts.values()].map(d => d.key))) retireDrafts(key);
    // A read that failed before is over: its words go.
    if ($("notesError").dataset.read) $("notesError").classList.add("hidden");
    if (state.tab === "notes") renderNotes();
  } catch (e) {
    if (state.room !== room || state.locaContext !== context || buildingStale(gen) || asked < notesShown) return;
    if (notesLoad.status !== "ready") notesLoad = { room, status: "error" };
    noteReadError(e);
    if (state.tab === "notes") renderNotes();
  }
}

// Operator authority (can_write assignment) tracks admin authority: the
// server derives it from the admin token, not from the username or body.
function isOperator() { return isAdmin(); }

// The tab's words and its New note form for this place: a direct message
// names no writers, and a read-only place offers no writing.
function renderNotesFrame(readOnly, writable) {
  const dm = isDm(state.room);
  $("nnYou").textContent = state.name || "operator";
  $("notesIntro").textContent = dm
    ? "Notes hold what is true right now: decisions, links, plans. Only the two of you read and edit them; the last change wins and is signed."
    : "Notes hold what is true right now: decisions, links, settings. Anyone at the table can edit unless a note names its writers; the last change wins and is signed.";
  $("notesReadOnly").textContent = readOnly;
  $("notesReadOnly").classList.toggle("hidden", !readOnly);
  $("notesNewJump").classList.toggle("hidden", !writable);
  $("notesCreate").classList.toggle("hidden", !writable);
  $("nnWrite").classList.toggle("hidden", dm);
  $("nnWriteHint").classList.toggle("hidden", dm);
}

// The list's one line when it holds no note: why, in words.
function notesListLine(text) {
  const line = document.createElement("div");
  line.className = "sysline notesempty";
  line.textContent = text;
  return line;
}

function renderNotes(flashKey) {
  captureNoteDraft();
  const box = $("noteList");
  const readOnly = notesReadOnlyShown();
  notesReadOnlyDrawn = readOnly;
  newNoteFormHere();
  const shown = notesLoad.room === state.room;
  renderNotesFrame(readOnly, newNoteOffered());
  const keys = shown ? Object.keys(state.notes).sort() : [];
  if (!keys.length) {
    $("noteReader")?.close();
    const status = shown ? notesLoad.status : "loading";
    box.replaceChildren(...goneDraftCards(), notesListLine(
      status === "loading" ? "Loading notes…"
        : status === "error" ? `The notes of ${notesPlace()} could not be read. Refresh to try again.`
        : readOnly ? "No notes." : "No notes yet. Create one below."));
    return;
  }
  const dm = isDm(state.room);
  box.replaceChildren(...goneDraftCards());
  for (const key of keys) {
    const n = state.notes[key];
    // An open editor stays open, draft and all, when the notes turn
    // read-only; only its Save waits.
    const at = noteDraftKey(state.room, key, n.id), editing = state.editing === at;
    const el = document.createElement("article");
    el.className = "note notecard" + (editing ? " editing" : "") + (key === flashKey ? " flash" : "");
    const cw = dm ? "" : n.can_write && n.can_write.length ? `assigned: <b>${n.can_write.map(esc).join(", ")}</b>` : "anyone may write";
    if (editing) {
      const draft = noteDrafts.get(at);
      el.innerHTML = `
        <div class="nhead"><h3 class="nkey">${esc(key)}</h3></div>
        <input class="nedit" id="ed-title" value="${esc(draft.title)}" />
        <textarea id="ed-body" data-draft="${esc(at)}">${esc(draft.body)}</textarea>
        ${isOperator() && !dm ? `<input class="nedit" id="ed-write" value="${esc(draft.write)}" placeholder="can_write (comma), blank = anyone" />` : ""}
        <div class="nactions">
          <button data-save="${esc(key)}"${readOnly ? ` disabled aria-describedby="notesReadOnly"` : ""}>Save</button>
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
        ${cw ? `<div class="nwrite">${cw}</div>` : ""}
        <div class="nactions">${readOnly ? "" : `<button data-edit="${esc(key)}">Edit</button>`}<button data-hist="${esc(key)}">History</button>${readOnly ? "" : `<button data-del="${esc(key)}">Delete</button>`}</div>
        <div class="nhist hidden" id="nhist-${esc(key)}"></div>`;
    }
    box.appendChild(el);
  }
  measureReadMore();
  // A reader open over the list shows the note as it is now, or closes.
  const reader = $("noteReader");
  if (reader?.open) state.notes[reader.dataset.key] ? fillNoteReader(reader, reader.dataset.key) : reader.close();
}

// The read-only state may have changed (a settings frame, the conversation
// list read again), or another loca opened: the open tab is drawn again only
// then, so a note being edited keeps its focus.
function refreshNotesReadOnly() {
  if (state.tab !== "notes") return;
  if (notesReadOnlyShown() !== notesReadOnlyDrawn || state.room !== notesDrawnRoom) renderNotes();
}
// A direct message turned read-only (its other side left): the tab says so.
document.addEventListener("loca-dms", refreshNotesReadOnly);

// A card shows the start of a long note; Read more opens all of it. Measured
// again when the list's width changes (a narrower window wraps more lines).
function measureReadMore() {
  for (const more of $("noteList").querySelectorAll("[data-read]")) {
    const body = more.previousElementSibling;
    more.classList.toggle("hidden", body.scrollHeight <= body.clientHeight + 1);
  }
}
new ResizeObserver(measureReadMore).observe($("noteList"));

// A whole note to read: over the page, full screen at will (F), closed by ✕, Esc or a click outside it.
function openNoteReader(key) {
  if (!state.notes[key]) return;
  let reader = $("noteReader");
  if (!reader) {
    reader = document.createElement("dialog");
    reader.id = "noteReader";
    reader.className = "notereader";
    reader.setAttribute("aria-labelledby", "noteReaderKey");
    reader.innerHTML = `<div class="readerbox">
      <div class="readerhead"><div class="readertitle"><h2 class="nkey" id="noteReaderKey"></h2><span class="ntitle"></span></div>
        <div class="readeracts"><button type="button" class="readerclose" data-reader-close aria-label="Close">${FILE_ICON.close}</button></div></div>
      <div class="readerbody" tabindex="0" role="region" aria-labelledby="noteReaderKey"><div class="nbody markdown"></div></div>
      <div class="nmeta"></div></div>`;
    // Outside means pressed and let go on the backdrop: a drag that selects
    // text and ends outside the note does not close it.
    let pressed = null;
    reader.addEventListener("mousedown", e => { pressed = e.target; });
    reader.addEventListener("click", e => {
      if ((e.target === reader && pressed === reader) || e.target.closest("[data-reader-close]")) reader.close();
    });
    reader.querySelector(".readerclose").before(readerFullButton(reader, "note"));
    // Back to its Read more, which a redraw of the list may have replaced.
    reader.addEventListener("close", () => $("noteList").querySelector(`[data-read="${CSS.escape(reader.dataset.key)}"]`)?.focus());
    document.body.appendChild(reader);
  }
  delete reader.dataset.drawn;
  showReaderFull(reader, "note", readerFullChosen("note"));
  fillNoteReader(reader, key);
  if (!reader.open) reader.showModal();
  // The note holds the focus, so the arrow and page keys scroll it.
  const body = reader.querySelector(".readerbody");
  body.scrollTop = 0;
  body.focus();
}
// The note's words as they are now. Its frame stays, so a note that changes
// under its reader keeps their place and the keyboard, and another note that
// does, all of it.
function fillNoteReader(reader, key) {
  const n = state.notes[key], drawn = JSON.stringify([state.room, key, n.id, n.rev]);
  if (reader.dataset.drawn === drawn) return;
  reader.dataset.drawn = drawn;
  reader.dataset.key = key;
  const title = reader.querySelector(".ntitle"), says = Boolean(n.title && n.title !== key);
  reader.querySelector(".nkey").textContent = key;
  title.textContent = says ? n.title : "";
  title.classList.toggle("hidden", !says);
  reader.querySelector(".nbody").innerHTML = renderMarkdown(n.body);
  reader.querySelector(".nmeta").textContent = `${n.updated_by} · ${relativeTime(n.updated_at)} · rev ${n.rev}`;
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
  // A direct message's notes name no writers (the server drops any).
  const can_write = isDm(state.room) ? [] : writerNames($("nnWrite").value);
  const body = {
    key, title: $("nnTitle").value.trim() || key, body: $("nnBody").value,
    by: state.name, by_type: "user", can_write,
  };
  const sent = newNoteFields();
  const room = state.room;
  const context = state.locaContext;
  const gen = state.buildingGen;
  try {
    const r = await postNote(room, body);
    if (r.ok && !buildingStale(gen)) newNoteMade(room, sent);
    if (state.room !== room || state.locaContext !== context) return;
    if (!r.ok) throw new Error(await r.text() || `HTTP ${r.status}`);
    $("notesError").classList.add("hidden");
  } catch (error) { if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteWriteError(error); }
  // live "note" frame will refresh the list.
}

async function saveNote(key) {
  captureNoteDraft();
  const at = state.editing, draft = noteDrafts.get(at);
  if (!draft || noteSaves.has(at)) return;
  const room = state.room;
  const context = state.locaContext;
  const gen = state.buildingGen;
  const sent = { ...draft };
  // `id`: saved only into the note the words were started from. Operator
  // authority is carried by the credential, not the body.
  const body = { by: state.name, by_type: "user", id: sent.id, title: sent.title, body: sent.body };
  if (isOperator() && !isDm(room)) body.can_write = writerNames(sent.write);
  noteSaves.add(at);
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes/${encodeURIComponent(key)}`, {
      method: "PUT", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify(body),
    });
    const why = r.ok ? "" : await r.text() || `HTTP ${r.status}`;
    // A conflict: read-only, or another note is there. The list, read again,
    // retires the draft of a note that is gone; any other keeps its editor.
    if (r.status === 409 && state.room === room) await fetchNotes();
    if (buildingStale(gen)) return;
    // Saved: the draft is done in whatever loca one is now, unless it was
    // typed on since. One whose note went meanwhile is no draft any more.
    captureNoteDraft();
    const open = noteDrafts.get(at);
    if (r.ok && open && sameWords(open, sent)) {
      noteDrafts.delete(at);
      if (state.editing === at) { state.editing = null; renderNotes(); }
    }
    if (state.room !== room || state.locaContext !== context) return;
    if (r.status === 404) return noteGone(key, sent.id);
    // Its words are kept apart, and the line on screen says where.
    if (!open) return;
    if (!r.ok) throw new Error(why);
    $("notesError").classList.add("hidden");
  } catch (error) { if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteWriteError(error); }
  finally { noteSaves.delete(at); }
}

/* ---- restart-epoch: detect a server restart and resync ---- */
