"use strict";
// The Files tab: every file shared in this loca's messages, newest first.
// It is a view over the messages (GET /rooms/:id/attachments, behind the
// same door as the history), not a store of its own: a file is here exactly
// as long as its message is. It lists, finds and opens; nothing is uploaded,
// renamed or removed here. The list is read when the tab is opened, never at
// sign-in, and a file shared while the tab is open is added from the `msg`
// frame the page already receives. Every loca offers it, a direct message
// too (its two people read their conversation's files, as they read its
// messages; it is no extension), but the Lobby room, the Building's waiting
// room, does not.
//
// Names (of files and of people) are untrusted: they reach the page only as
// text nodes, never as markup. Bytes are opened and saved through Chat's own
// session-carrying path (chat.js openAttachment / saveAttachment), and an
// image's preview through the same typed object-URL fetch Chat draws images
// with.

const FILES_PAGE = 50;
const FILES_SEARCH_DELAY_MS = 250;
// A search reads a bounded part of the loca per request (the server's scan
// budget); this many requests follow on their own before Load more asks.
const FILES_AUTO_READS = 12;
// The longest name the server stores, and so the longest search it takes.
const FILES_MAX_QUERY_BYTES = 255;
// Images up to this size draw a preview by themselves, fetched when their row
// comes into view; a larger one is seen by opening it.
const FILES_PREVIEW_MAX_BYTES = 1024 * 1024;
// One view, for the loca it was read for. `seq` drops an answer that a newer
// request has overtaken; `gen` one asked for somebody who has signed out.
// `live` holds files heard while the first page was on its way.
const filesView = {
  room: null, gen: null, q: "", rows: [], next: null, status: "idle", more: false, seq: 0,
  reads: 0, live: [], refused: false, reason: "",
};
let filesSearchTimer = null;
const filesPreviewUrls = new Set();
const filesPreviewQueue = new IntersectionObserver(onFilesPreviewVisible, { rootMargin: "200px" });

/* ---- the markup this script owns: the tab and its panel ---- */
(function buildFilesTab() {
  const tab = document.createElement("button");
  tab.className = "tab";
  tab.id = "tabFiles";
  tab.type = "button";
  tab.dataset.tab = "files";
  // Files belongs to no extension: it is a view of Chat's own messages
  // (extensions.js leaves it alone).
  tab.dataset.core = "1";
  tab.setAttribute("role", "tab");
  tab.setAttribute("aria-selected", "false");
  tab.setAttribute("aria-controls", "filesPanel");
  tab.textContent = "Files";
  // Every tab but Chat keeps a dot's place, so the labels line up.
  const dot = document.createElement("span");
  dot.className = "dot";
  dot.setAttribute("aria-hidden", "true");
  tab.appendChild(dot);
  $("tabChat").after(tab);
  tab.addEventListener("click", () => switchTab("files"));

  const panel = document.createElement("div");
  panel.className = "notes pagecontent hidden";
  panel.id = "filesPanel";
  panel.setAttribute("role", "tabpanel");
  panel.setAttribute("aria-labelledby", "tabFiles");
  panel.innerHTML = `
    <p class="pageintro">Every file shared in <span id="filesPlace">this loca</span>'s messages, newest first, listed as long as its message is. Images open in a preview here and text files open in a viewer here (JSON, CSV, Markdown, HTML and plain text); other files download. Images up to 1 MB show a small preview, downloaded when their row comes into view.</p>
    <div class="filesbar" role="search">
      <input id="filesQuery" type="search" autocomplete="off" spellcheck="false"
        placeholder="Find a file by name" aria-label="Find a file by name" aria-controls="filesList">
      <button type="button" id="filesRefresh" class="pagebutton">Refresh</button>
    </div>
    <p id="filesStatus" class="filesstatus" role="status" aria-live="polite"></p>
    <ul id="filesList" class="fileslist" aria-label="Files shared in this loca"></ul>
    <button type="button" id="filesMore" class="pagebutton filesmore hidden">Load more</button>`;
  $("notesPanel").before(panel);

  $("filesQuery").addEventListener("input", () => {
    clearTimeout(filesSearchTimer);
    filesSearchTimer = setTimeout(() => loadFiles(), FILES_SEARCH_DELAY_MS);
  });
  $("filesQuery").addEventListener("keydown", (event) => {
    if (event.key === "Enter") { event.preventDefault(); clearTimeout(filesSearchTimer); loadFiles(); }
    if (event.key === "Escape" && event.target.value) {
      event.preventDefault();
      event.target.value = "";
      clearTimeout(filesSearchTimer);
      loadFiles();
    }
  });
  $("filesRefresh").addEventListener("click", () => loadFiles());
  $("filesMore").addEventListener("click", () => loadFiles({ more: true }));
})();

/* ---- the tab's life: opened, a loca changed, a frame heard ---- */

// Where Files is offered: every loca but the Lobby room, a direct message
// included.
function filesOffered(room) { return !!room && !isLobbyRoom(room); }

// What the tab's words call the place whose files it lists.
function filesPlace(room) { return isDm(room) ? "this conversation" : "this loca"; }

// switchTab (focus.js) shows the panel; this reads the list the first time,
// or again when the loca or the person changed since.
function filesTabShown() {
  if (!filesOffered(state.room)) return;
  if (filesView.room !== state.room || filesView.gen !== state.buildingGen || filesView.status === "error") {
    loadFiles();
  } else {
    renderFiles();
  }
}

// Another loca opened (socket.js joinRoom), or the person's time at this page
// ended (app.js clearPersonWords): nothing of the last list stays.
function resetFilesForRoom() {
  filesView.seq++;
  Object.assign(filesView, {
    room: null, gen: null, rows: [], next: null, status: "idle", more: false, reads: 0, live: [],
    refused: false, reason: "",
  });
  clearTimeout(filesSearchTimer);
  $("filesQuery").value = "";
  clearFilePreviews();
  $("filesList").replaceChildren();
  $("filesStatus").textContent = "";
  $("filesMore").classList.add("hidden");
  const offered = filesOffered(state.room);
  $("filesPlace").textContent = filesPlace(state.room);
  $("filesList").setAttribute("aria-label", `Files shared in ${filesPlace(state.room)}`);
  $("tabFiles").classList.toggle("hidden", !offered);
  // The reader goes back to Chat when its history arrives (filesHearFrame).
  if (!offered) $("filesPanel").classList.add("hidden");
}

// Every frame of the loca's socket passes here once Chat has drawn it
// (socket.js openWs). A history frame is a (re)connect: what was missed is
// read again if the tab is open. A message with files adds them at the top,
// when they match the filter; a rename relabels its sender.
function filesHearFrame(frame) {
  if (frame.t === "history") {
    if (state.tab === "files" && !filesOffered(state.room)) switchTab("chat");
    else if (state.tab === "files") loadFiles();
    else filesView.room = null;
    return;
  }
  if (frame.t === "relabelled") { relabelFiles(frame.to, frame.ids); return; }
  if (frame.t !== "msg" || !frame.message?.attachments?.length) return;
  if (filesView.room !== state.room) return;
  const m = frame.message;
  const heard = m.attachments
    .map(a => ({ ...a, message_id: Number(m.id), sender: m.sender, sender_type: m.sender_type, ts: m.ts }))
    .filter(row => fileNameMatches(row.name, filesView.q));
  // The first page is on its way: keep these until it lands (loadFiles).
  if (filesView.status === "loading") { filesView.live.push(...heard); return; }
  if (filesView.status !== "ready") return;
  const fresh = heard.filter(row => !filesView.rows.some(old => fileKey(old) === fileKey(row)));
  if (!fresh.length) return;
  filesView.rows = [...fresh, ...filesView.rows];
  if (state.tab === "files") renderFiles();
}

function relabelFiles(to, ids) {
  if (!to || !Array.isArray(ids)) return;
  const written = new Set(ids.map(Number));
  for (const row of [...filesView.rows, ...filesView.live]) {
    if (written.has(Number(row.message_id))) row.sender = to;
  }
  for (const li of $("filesList").children) {
    if (!written.has(Number(li.dataset.message))) continue;
    const row = filesView.rows.find(r => fileKey(r) === li.dataset.key);
    if (row) fillWho(li.querySelector(".filewho"), row);
  }
}

/* ---- reading the list ---- */

async function loadFiles({ more = false, auto = false } = {}) {
  const room = state.room;
  if (!filesOffered(room)) return;
  const gen = state.buildingGen;
  // More of the same list keeps its filter, whatever is being typed.
  const q = more ? filesView.q : $("filesQuery").value.trim();
  const seq = ++filesView.seq;
  if (more) {
    filesView.more = true;
    filesView.reads = auto ? filesView.reads : 0;
  } else {
    Object.assign(filesView, {
      room, gen, q, rows: [], next: null, status: "loading", more: false, reads: 0, live: [],
      refused: false, reason: "",
    });
    clearFilePreviews();
    if (new TextEncoder().encode(q).length > FILES_MAX_QUERY_BYTES) {
      Object.assign(filesView, { status: "error", reason: "A file name is at most 255 bytes long; shorten the search." });
      renderFiles();
      return;
    }
  }
  renderFiles();
  const params = new URLSearchParams({ limit: String(FILES_PAGE) });
  if (q) params.set("q", q);
  if (more && filesView.next) params.set("before", filesView.next);
  let answer = null, body = null, reason = "";
  try {
    answer = await requestJson("GET", `/rooms/${encodeURIComponent(room)}/attachments?${params}`);
    if (answer.ok) body = await answer.json();
    else if (answer.status === 400) reason = (await answer.text()).slice(0, 200);
  } catch (_) {
    answer = null;
  }
  if (seq !== filesView.seq || buildingStale(gen) || state.room !== room) return;
  filesView.more = false;
  if (!answer || !answer.ok || !Array.isArray(body?.files)) {
    filesView.status = "error";
    filesView.refused = !!answer && [401, 403, 404].includes(answer.status);
    filesView.reason = reason;
    renderFiles();
    return;
  }
  // Files heard while this page was on its way join it, once each.
  const merged = [...filesView.live, ...filesView.rows, ...body.files];
  const seen = new Set();
  filesView.rows = merged
    .filter(row => !seen.has(fileKey(row)) && seen.add(fileKey(row)))
    .sort((a, b) => Number(b.message_id) - Number(a.message_id));
  filesView.live = [];
  filesView.next = typeof body.next === "string" ? body.next : null;
  filesView.status = "ready";
  filesView.reads += 1;
  renderFiles();
  // A search that matches little reads on by itself until a page is full,
  // only while the tab is in view: leaving it, another loca or a sign-out
  // (resetFilesForRoom) stops the reading; Search further takes it up.
  if (state.tab === "files" && q && filesView.next && filesView.rows.length < FILES_PAGE
      && filesView.reads < FILES_AUTO_READS) {
    loadFiles({ more: true, auto: true });
  }
}

function fileKey(row) { return `${Number(row.message_id)}:${row.id}`; }

// The server's match (store.rs search_fold): a literal part of the name, in
// any case, the dotted capital I read as i.
function fileNameMatches(name, q) {
  if (!q) return true;
  const fold = text => String(text || "").replace(/İ/g, "i").toLowerCase();
  return fold(name).includes(fold(q));
}

/* ---- drawing it ---- */

function renderFiles() {
  const list = $("filesList"), status = $("filesStatus"), more = $("filesMore");
  const v = filesView;
  const searching = v.more && v.reads > 0 && !!v.q;
  status.classList.toggle("fileserror", v.status === "error");
  more.classList.toggle("hidden", v.status !== "ready" || !v.next);
  more.disabled = v.more;
  more.textContent = v.more ? "Loading…" : v.q ? "Search further" : "Load more";
  if (v.status === "loading") {
    status.textContent = v.q ? "Looking for files…" : "Loading files…";
    list.replaceChildren();
    return;
  }
  if (v.status === "error") {
    status.textContent = v.reason || (v.refused
      ? `You cannot read ${filesPlace(filesView.room)}'s files.`
      : "The files could not be read. Refresh to try again.");
    if (!v.rows.length) list.replaceChildren();
    return;
  }
  if (v.status !== "ready") { status.textContent = ""; return; }
  if (!v.rows.length) {
    status.textContent = searching ? "Looking for files…"
      : v.q && v.next ? `No file name contains “${v.q}” in the part read so far.`
      : v.q ? `No file name here contains “${v.q}”.`
      : "No files have been shared here yet. A file attached to a message in Chat appears here.";
    list.replaceChildren();
    return;
  }
  const count = `${v.rows.length}${v.next ? "+" : ""} file${v.rows.length === 1 && !v.next ? "" : "s"}`;
  status.textContent = v.q ? `${count} matching “${v.q}”` : count;
  // Rows already drawn keep their element (and a preview already shown).
  const drawn = new Map([...list.children].map(li => [li.dataset.key, li]));
  list.replaceChildren(...v.rows.map(row => drawn.get(fileKey(row)) || fileRow(row)));
}

// The file's kind, in words, from the type the server sniffed.
function fileKindLabel(mime, ext) {
  const kinds = {
    "image/png": "PNG image", "image/jpeg": "JPEG image", "image/webp": "WebP image",
    "application/pdf": "PDF document", "application/zip": "ZIP archive",
  };
  if (kinds[mime]) return kinds[mime];
  if (mime === "text/plain") return ext && ext !== "file" ? `${ext.toUpperCase()} text file` : "Text file";
  return "File";
}

function fillWho(who, row) {
  who.className = row.sender_type === "agent" ? "filewho agent" : "filewho";
  who.textContent = row.sender_type === "agent" ? `* ${row.sender}` : row.sender;
}

function fileRow(row) {
  const room = state.room;
  const name = row.name || "attachment";
  const ext = fileTile(name);
  const viewable = attachmentViewable(row.mime);
  const li = document.createElement("li");
  li.className = "filerow";
  li.dataset.key = fileKey(row);
  li.dataset.message = String(Number(row.message_id));

  const tile = document.createElement("span");
  tile.className = "filetile";
  tile.dataset.ext = ext;
  tile.setAttribute("aria-hidden", "true");
  tile.textContent = ext.toUpperCase();
  if (String(row.mime || "").startsWith("image/") && Number(row.size) <= FILES_PREVIEW_MAX_BYTES) {
    tile.dataset.preview = row.id;
    tile.dataset.mime = row.mime;
    filesPreviewQueue.observe(tile);
  }

  const main = document.createElement("div");
  main.className = "filemain";
  // The name uses Chat's own image preview, file viewer or download path.
  const open = document.createElement("button");
  open.type = "button";
  open.className = "filename";
  const label = document.createElement("bdi");
  label.textContent = name;
  open.appendChild(label);
  open.title = ATTACHMENT_IMAGE_TYPES.includes(attachmentBlobType(row.mime)) ? `Preview ${name}`
    : viewable ? `View ${name}` : `Download ${name}`;
  open.setAttribute("aria-label", viewable ? `Open ${name}` : `Save ${name}`);
  const meta = document.createElement("span");
  meta.className = "filemeta";
  const who = document.createElement("bdi");
  fillWho(who, row);
  const when = document.createElement("time");
  when.dateTime = new Date(Number(row.ts)).toISOString();
  when.title = fmtFull(Number(row.ts));
  when.textContent = `${dayLabel(Number(row.ts))}, ${fmtTime(Number(row.ts))}`;
  const size = Number.isFinite(Number(row.size)) ? fmtBytes(Number(row.size)) : "";
  meta.append(
    document.createTextNode([fileKindLabel(row.mime, ext), size].filter(Boolean).join(" · ") + " · shared by "),
    who, document.createTextNode(" · "), when,
  );
  const said = document.createElement("span");
  said.className = "filerowstatus";
  said.setAttribute("role", "status");
  said.setAttribute("aria-live", "polite");
  main.append(open, meta, said);

  const acts = document.createElement("div");
  acts.className = "fileacts";
  // Open, for a file the page shows (an image's preview, a text file's viewer).
  const view = fileViewerButton("open", "Open", `Open ${name} here`);
  view.classList.add("pagebutton");
  const save = fileViewerButton("download", "Download", `Download ${name}`);
  save.classList.add("pagebutton");
  const show = document.createElement("button");
  show.type = "button";
  show.className = "pagebutton";
  show.textContent = "Show in chat";
  show.setAttribute("aria-label", `Show the message with ${name} in Chat`);
  acts.append(...(viewable ? [view] : []), save, show);

  open.addEventListener("click", () => fileAct(li, open, viewable ? "Opening…" : "Downloading…",
    report => openAttachment(room, row, report)));
  view.addEventListener("click", () => fileAct(li, view, "Opening…", report => openAttachment(room, row, report)));
  save.addEventListener("click", () => fileAct(li, save, "Downloading…", report =>
    saveAttachment(room, row).then(() => true, () => { report(`could not download ${name}`); return false; })));
  show.addEventListener("click", () => showFileInChat(li, row));

  li.append(tile, main, acts);
  return li;
}

// One act on a row's file: busy while its bytes load, and what went wrong
// said at the row (not in the hidden Chat feed). `run` gets the reporter and
// is called first, while the button still has the focus a viewer gives back.
async function fileAct(li, button, busy, run) {
  const gen = state.buildingGen;
  let trouble = "";
  rowNotice(li, busy, false);
  const done = run(text => { trouble = text; });
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    await done;
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
  }
  if (buildingStale(gen)) return;
  rowNotice(li, trouble ? trouble.charAt(0).toUpperCase() + trouble.slice(1) + "." : "", !!trouble);
}

function rowNotice(li, text, error) {
  const said = li.querySelector(".filerowstatus");
  said.textContent = text;
  said.classList.toggle("error", !!error);
}

// Chat holds the loca's recent messages; the message is brought into view
// there with the jump search and pins use (api.js gotoMsg). One older than
// what Chat has loaded is said so at the row, and the file stays here.
function showFileInChat(li, row) {
  const id = Number(row.message_id);
  if (!document.querySelector(`#feed .row[data-id="${id}"]`)) {
    rowNotice(li, "That message is older than what Chat has loaded; the file stays here to open.", true);
    return;
  }
  switchTab("chat");
  // Coming back to Chat scrolls to the bottom over a few frames; go after.
  setTimeout(() => {
    const found = document.querySelector(`#feed .row[data-id="${id}"]`);
    if (!found || state.tab !== "chat") return;
    gotoMsg(id);
    found.classList.add("searchfound");
    setTimeout(() => found.classList.remove("searchfound"), 4000);
  }, 300);
}

/* ---- image previews: Chat's typed fetch, only for small images in view ---- */

function onFilesPreviewVisible(entries) {
  for (const entry of entries) {
    if (!entry.isIntersecting) continue;
    const tile = entry.target;
    filesPreviewQueue.unobserve(tile);
    const room = state.room, gen = state.buildingGen;
    fetchAttachmentBlob(room, tile.dataset.preview, tile.dataset.mime)
      .then((url) => {
        if (!tile.isConnected || state.room !== room || buildingStale(gen)) { URL.revokeObjectURL(url); return; }
        filesPreviewUrls.add(url);
        const img = document.createElement("img");
        img.alt = "";
        const free = () => { URL.revokeObjectURL(url); filesPreviewUrls.delete(url); };
        img.addEventListener("load", free, { once: true });
        img.addEventListener("error", () => { free(); img.remove(); tile.classList.remove("haspreview"); }, { once: true });
        img.src = url;
        tile.classList.add("haspreview");
        tile.appendChild(img);
      })
      // A preview that cannot be fetched leaves the kind on the tile.
      .catch(() => tile.classList.remove("haspreview"));
  }
}

function clearFilePreviews() {
  filesPreviewQueue.disconnect();
  for (const url of filesPreviewUrls) URL.revokeObjectURL(url);
  filesPreviewUrls.clear();
  for (const img of $("filesList").querySelectorAll(".filetile img")) img.remove();
}
