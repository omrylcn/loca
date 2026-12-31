"use strict";
// The file viewer: a text file shared in a loca, opened in a dialog of the page, drawn for its kind with its plain text a tab away.
// Chat's file chips and the Files tab open it (chat.js openAttachment), and so
// does an approver's held file (outboxpanel.js). JSON and CSV are drawn by
// fileviews.js, Markdown by chat.js renderMarkdown (every character escaped),
// HTML in an iframe sandboxed with no permission at all, cleared of what could
// reach outside (safeHtmlDocument), so it runs no script, asks no address for
// anything and reads neither this page nor the session; anything else is plain
// text with its lines numbered. It is closed wherever the reader leaves the
// loca (closeReaders). It is a part of the page for people: agents read files
// their own way.

// Larger files are not drawn: they are downloaded.
const FILE_VIEWER_MAX_BYTES = 2 * 1024 * 1024;
// Plain text and Markdown draw this many lines; Download has the rest.
const FILE_VIEWER_MAX_LINES = 20000;
// First in an HTML file's head: it may load nothing but its own inline styles
// and data: pictures, and no name in it is looked up ahead.
const FILE_VIEWER_HTML_HEAD = `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">`
  + '<meta http-equiv="x-dns-prefetch-control" content="off">';
// What an HTML file loses before it is drawn: a <link> can open a connection
// no policy covers (preconnect, dns-prefetch), a frame holds a page of its
// own, and a <template> or a <noscript>, which one reading takes for text and
// another for markup, can hide any of them until the frame reads it.
const FILE_VIEWER_HTML_DROPPED = "script, noscript, link, base, meta[http-equiv], iframe, frame, frameset, object, embed, portal, template";
// Reading an HTML file is given this long and this much markup: a small file
// can nest so deeply, or be written out so large, that the page would stand still.
const FILE_VIEWER_HTML_MS = 2000;
const FILE_VIEWER_HTML_CHUNK = 1024;
// The clock is read after this many elements and attributes. An element with
// more attributes than the second number was made to hold the page: looking
// through them takes time with their square, and a real page has some twenty.
const FILE_VIEWER_HTML_NODES = 1024;
const FILE_VIEWER_HTML_ATTRIBUTES = 1000;
const FILE_VIEWER_HTML_MAX = 4 * FILE_VIEWER_MAX_BYTES;
const FILE_VIEWER_HTML_ROUNDS = 5;
const FILE_VIEWER_HTML_OWN = 2; // the <meta>s of FILE_VIEWER_HTML_HEAD

const FILE_ICON = {
  open: '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>',
  download: '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11M7 10l5 5 5-5M5 20h14"/></svg>',
  copy: '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h9"/></svg>',
  close: '<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>',
  expand: '<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg>',
  shrink: '<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/></svg>',
};

// Each kind: its name in words and its views, the first shown at open.
const FILE_VIEWER_KINDS = {
  json: { label: "JSON", views: [["tree", "Tree"], ["plain", "Plain text"]] },
  csv: { label: "CSV", views: [["table", "Table"], ["plain", "Plain text"]] },
  tsv: { label: "TSV", views: [["table", "Table"], ["plain", "Plain text"]] },
  markdown: { label: "Markdown", views: [["rendered", "Rendered"], ["plain", "Plain text"]] },
  html: { label: "HTML", views: [["preview", "Preview"], ["plain", "Source"]] },
  text: { label: "Text", views: [["plain", "Plain text"]] },
};
const FILE_VIEWER_EXTENSIONS = { json: "json", csv: "csv", tsv: "tsv", md: "markdown", markdown: "markdown", html: "html", htm: "html" };

let fileViewer = null;

// The kind by the name's extension; a name that says nothing, by the text.
function fileViewerKind(name, text) {
  const ext = (/\.([a-z0-9]+)$/i.exec(name || "")?.[1] || "").toLowerCase();
  if (FILE_VIEWER_EXTENSIONS[ext]) return FILE_VIEWER_EXTENSIONS[ext];
  return text !== undefined && looksLikeJson(text) ? "json" : "text";
}

// A small button of the one style the viewer and the file chips use.
function fileViewerButton(icon, label, aria) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "fvbtn";
  button.innerHTML = `${FILE_ICON[icon]}<span></span>`;
  button.querySelector("span").textContent = label;
  if (aria) button.setAttribute("aria-label", aria);
  return button;
}

// Full screen is each reader's own choice ("note", "file"), kept in this
// browser so the next one opens the same way.
function readerFullKey(kind) {
  return `loca-reader-full-${kind}`;
}
function readerFullChosen(kind) {
  try { return localStorage.getItem(readerFullKey(kind)) === "on"; } catch (e) { return false; }
}
// `dialog` drawn full screen or not, its button saying which; `keep` writes
// the choice for the next one.
function showReaderFull(dialog, kind, full, keep = false) {
  dialog.classList.toggle("full", full);
  const button = dialog.querySelector(".readerfull");
  button.setAttribute("aria-pressed", String(full));
  button.title = full ? "Leave full screen (F)" : "Full screen (F)";
  button.innerHTML = FILE_ICON[full ? "shrink" : "expand"];
  if (!keep) return;
  try {
    if (full) localStorage.setItem(readerFullKey(kind), "on");
    else localStorage.removeItem(readerFullKey(kind));
  } catch (e) { return; }
}
// The Full screen button for a reader's head, and F while the reader has the
// focus (not in a field, where it is a letter). On a phone the reader is a
// full sheet already and the button is not shown: F does nothing there either.
// Put it in the head, then showReaderFull with the kept choice.
function readerFullButton(dialog, kind) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "readerfull";
  button.setAttribute("aria-label", "Full screen");
  const toggle = () => showReaderFull(dialog, kind, !dialog.classList.contains("full"), true);
  button.addEventListener("click", toggle);
  dialog.addEventListener("keydown", event => {
    if (event.key.toLowerCase() !== "f" || event.ctrlKey || event.metaKey || event.altKey || event.repeat || event.isComposing) return;
    if (event.target.closest("input, textarea, select, [contenteditable]") || !button.getClientRects().length) return;
    event.preventDefault();
    toggle();
  });
  return button;
}

// HTML read into a document that runs and loads nothing, a piece at a time
// so that it can be given up at `until`.
function readHtmlUntil(html, until) {
  const page = document.implementation.createHTMLDocument("not read");
  page.open();
  // A browser that writes into no such document reads it in one piece.
  if (page.title) return new DOMParser().parseFromString(html, "text/html");
  for (let at = 0; at < html.length; at += FILE_VIEWER_HTML_CHUNK) {
    if (performance.now() > until) throw new Error("it takes too long to read");
    page.write(html.slice(at, at + FILE_VIEWER_HTML_CHUNK));
  }
  page.close();
  return page;
}

// Take out what could reach outside and put the policy first; how many things
// were taken out. What is left is measured on the way: written out it may be a
// thousand times the file, and nothing can stop the writing once it began.
function clearHtmlDocument(page, until) {
  const dropped = page.querySelectorAll(FILE_VIEWER_HTML_DROPPED);
  let taken = dropped.length, size = 0, seen = 0;
  // One inside another that went is gone with it.
  for (const element of dropped) if (element.isConnected) element.remove();
  for (const element of page.querySelectorAll("*")) {
    const many = element.attributes.length;
    if (many > FILE_VIEWER_HTML_ATTRIBUTES) throw new Error("an element has too many attributes");
    seen += 1 + many;
    if (seen >= FILE_VIEWER_HTML_NODES) {
      if (performance.now() > until) throw new Error("it takes too long to read");
      seen = 0;
    }
    size += 2 * element.localName.length + 5;
    for (let node = element.firstChild; node; node = node.nextSibling) size += node.data?.length || 0;
    // A link goes nowhere, by any click: only a drawing's reference to its
    // own parts or to a data: picture keeps its address.
    const drawing = element.namespaceURI === "http://www.w3.org/2000/svg" && element.localName !== "a";
    for (const { name, value } of [...element.attributes]) {
      size += name.length + value.length + 4;
      if (!/^(xlink:)?href$/i.test(name) || (drawing && /^\s*(#|data:)/i.test(value))) continue;
      element.removeAttribute(name);
      taken += 1;
    }
    if (size > FILE_VIEWER_HTML_MAX) throw new Error("it is too large when written out");
    // ... nor by an animation that writes one.
    if (/href/i.test(element.getAttribute("attributeName") || "")) { element.remove(); taken += 1; }
    // The parser takes one line break after these: it is written twice.
    if (/^(pre|textarea|listing)$/.test(element.localName) && element.firstChild?.data?.startsWith("\n")) element.prepend("\n");
  }
  page.head.insertAdjacentHTML("afterbegin", FILE_VIEWER_HTML_HEAD);
  return taken;
}

// An HTML file as the frame draws it, cleared of what could reach outside, and
// whether anything of it is left to see.
// Some markup means another thing when it is read a second time, as the frame
// reads it: it is read and cleared again until it stays the same, and nothing
// but the page's own two lines of policy was there to take out.
function safeHtmlDocument(text) {
  const until = performance.now() + FILE_VIEWER_HTML_MS;
  let html = text;
  for (let round = 0; round < FILE_VIEWER_HTML_ROUNDS; round += 1) {
    const page = readHtmlUntil(html, until);
    const taken = clearHtmlDocument(page, until);
    const cleared = `<!doctype html>${page.documentElement.outerHTML}`;
    if (cleared === html && taken === FILE_VIEWER_HTML_OWN) {
      return { html, blank: !page.body.textContent.trim() && !page.body.querySelector("img, svg, input, button") };
    }
    html = cleared;
  }
  throw new Error("it reads differently each time");
}

function closeFileViewer() {
  const view = fileViewer;
  if (!view) return;
  fileViewer = null;
  view.dialog.close();
  view.dialog.remove();
  if (view.focus?.isConnected) view.focus.focus({ preventScroll: true });
}
// What a person reads over the page, a file, a picture or a note, does not
// outlast the loca it is of: called wherever they leave it, are put out or are
// signed out.
function closeReaders() {
  closeFileViewer();
  closeAttachmentPreview();
  $("noteReader")?.close();
}
document.addEventListener("loca-locked", closeReaders);

function fileViewerNote(view, text, error = false) {
  const note = view.dialog.querySelector(".fvnote");
  note.textContent = text;
  note.classList.toggle("error", error);
}

function fileViewerSub(view, kind, size) {
  view.dialog.querySelector(".fvsub").textContent = [FILE_VIEWER_KINDS[kind].label, fmtBytes(size)].filter(Boolean).join(" · ");
}

// Open `a` (an attachment: id, name, mime, size) of `room`. `readBytes`
// fetches its bytes as a Blob; `report` hears why it did not open. True once drawn.
async function openFileViewer(room, a, report = addSys, readBytes = readAttachmentBytes) {
  closeFileViewer();
  const gen = state.buildingGen, name = a.name || "attachment";
  const dialog = document.createElement("dialog");
  dialog.className = "fileviewer";
  dialog.setAttribute("aria-labelledby", "fileViewerTitle");
  dialog.innerHTML = `<div class="fvhead"><span class="fvtile" aria-hidden="true"></span>
    <div class="fvtitle"><h2><bdi id="fileViewerTitle"></bdi></h2><p class="fvsub"></p></div>
    <div class="fvacts"></div></div>
    <div class="fvtabs" hidden><div role="tablist" aria-label="Views"></div><div class="fvtools"></div></div>
    <div class="fvbody" tabindex="0" role="region" aria-label="The file"><p class="fvnote" role="status"></p></div>`;
  dialog.querySelector("bdi").textContent = name;
  dialog.querySelector(".fvtile").textContent = fileTile(name).toUpperCase();
  const view = { dialog, focus: document.activeElement, room, a, blob: null, readBytes, panels: {} };
  fileViewer = view;
  const download = fileViewerButton("download", "Download");
  const full = readerFullButton(dialog, "file");
  const close = document.createElement("button");
  close.type = "button";
  close.className = "fvclose";
  close.setAttribute("aria-label", "Close");
  close.innerHTML = FILE_ICON.close;
  dialog.querySelector(".fvacts").append(download, full, close);
  showReaderFull(dialog, "file", readerFullChosen("file"));
  download.addEventListener("click", () => fileViewerSave(view));
  close.addEventListener("click", closeFileViewer);
  dialog.addEventListener("close", () => { if (fileViewer === view) closeFileViewer(); });
  // Escape closes the viewer only, not the panel or the sidebar under it.
  dialog.addEventListener("keydown", event => { if (event.key === "Escape") event.stopPropagation(); });
  // A press that starts and ends outside the card (on the backdrop) closes it.
  let pressed = null;
  dialog.addEventListener("mousedown", event => { pressed = event.target; });
  dialog.addEventListener("click", event => { if (event.target === dialog && pressed === dialog) closeFileViewer(); });
  document.body.appendChild(dialog);
  fileViewerSub(view, fileViewerKind(name), Number(a.size) || null);
  dialog.showModal();
  // The file itself holds the focus at first, so the arrow and page keys scroll it.
  dialog.querySelector(".fvbody").focus();

  const tooLarge = size => fileViewerNote(view, `This file is too large to view here (${fmtBytes(size)}); the viewer shows up to ${fmtBytes(FILE_VIEWER_MAX_BYTES).replace(".0", "")}. Download it to read it.`);
  if (Number(a.size) > FILE_VIEWER_MAX_BYTES) { tooLarge(Number(a.size)); return true; }
  fileViewerNote(view, `Loading ${name}…`);
  try {
    const blob = await readBytes(room, a.id, a.mime);
    if (fileViewer !== view || buildingStale(gen) || state.room !== room) {
      if (fileViewer === view) closeFileViewer();
      return false;
    }
    view.blob = blob;
    if (blob.size > FILE_VIEWER_MAX_BYTES) { tooLarge(blob.size); return true; }
    const text = await blob.text();
    if (fileViewer !== view) return false;
    fillFileViewer(view, text);
    return true;
  } catch (_) {
    if (fileViewer === view) {
      closeFileViewer();
      if (!buildingStale(gen) && state.room === room) report(`could not open ${name}`);
    }
    return false;
  }
}

// The bytes already read are saved; a file too large to read is fetched now.
async function fileViewerSave(view) {
  const read = view.blob ? async () => view.blob : view.readBytes;
  try {
    await saveAttachment(view.room, view.a, read);
  } catch (_) {
    if (fileViewer === view) fileViewerNote(view, `Could not download ${view.a.name || "the file"}.`, true);
  }
}

// What the kind's reader made of the text: `{ kind }`, with `root` for JSON,
// `rows` and `delimiter` for a table, or `error` and the `line` it broke on.
function readFileText(name, text) {
  const kind = fileViewerKind(name, text);
  if (kind === "json") return { kind, ...parseJsonText(text) };
  if (kind !== "csv" && kind !== "tsv") return { kind };
  // A spreadsheet may name the mark in a line of its own before the head.
  const named = kind === "csv" && /^\ufeff?sep=([,;\t|])\r?\n/i.exec(text)?.[1];
  const delimiter = kind === "tsv" ? "\t" : named || csvDelimiter(text);
  let read = parseDelimited(text, delimiter);
  // Many programs write tabs and quote nothing: a quote is a character there.
  if ("error" in read && delimiter === "\t") read = parseDelimited(text, delimiter, false);
  if (named) read.rows?.shift();
  return { kind, delimiter, ...read };
}

function fillFileViewer(view, text) {
  const read = readFileText(view.a.name, text), { kind } = read, label = FILE_VIEWER_KINDS[kind].label;
  if ("error" in read) {
    const where = read.line ? ` (line ${read.line}${read.column ? `, column ${read.column}` : ""})` : "";
    const bad = document.createElement("p");
    bad.className = "fverror";
    bad.textContent = `This ${label} does not parse: ${read.error}${where}.`;
    view.dialog.querySelector(".fvnote").after(bad);
  }
  fileViewerSub(view, kind, view.blob.size);
  fileViewerNote(view, "");
  const views = "error" in read ? [["plain", "Plain text"]] : FILE_VIEWER_KINDS[kind].views;
  const draw = {
    plain: () => fileViewerLines(text, lines => fileViewerPlain(lines, read.line)),
    tree: tools => {
      const copy = fileViewerButton("copy", "Copy");
      copy.addEventListener("click", async () => {
        const done = await copyText(jsonPretty(read.root) ?? text);
        copy.querySelector("span").textContent = done ? "Copied" : "Copy";
        if (!done) fileViewerNote(view, "The browser did not let the page copy; select the plain text instead.", true);
        setTimeout(() => { copy.querySelector("span").textContent = "Copy"; }, 1500);
      });
      tools.append(copy);
      return jsonTreeView(read.root);
    },
    table: tools => csvTableView(read.rows, read.delimiter, tools),
    rendered: () => fileViewerLines(text, fileViewerMarkdown),
    preview: () => {
      const frame = document.createElement("iframe");
      frame.setAttribute("sandbox", "");
      frame.setAttribute("referrerpolicy", "no-referrer");
      frame.title = `${view.a.name || "The file"}, drawn without its scripts`;
      const { html, blank } = safeHtmlDocument(text);
      frame.srcdoc = html;
      if (blank && /<script/i.test(text)) fileViewerNote(view, "This page shows nothing without its scripts, and none of them runs here.");
      return frame;
    },
  };
  view.draw = draw;
  view.labels = Object.fromEntries(views);
  const tabs = view.dialog.querySelector(".fvtabs");
  const list = tabs.querySelector("[role=tablist]");
  if (views.length > 1) {
    tabs.hidden = false;
    for (const [key, label] of views) {
      const tab = document.createElement("button");
      tab.type = "button";
      tab.className = "fvtab";
      tab.setAttribute("role", "tab");
      tab.dataset.view = key;
      tab.textContent = label;
      tab.addEventListener("click", () => showFileView(view, key));
      list.append(tab);
    }
    list.addEventListener("keydown", event => {
      if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
      const all = [...list.children], at = all.indexOf(event.target) + (event.key === "ArrowRight" ? 1 : -1);
      const next = all[(at + all.length) % all.length];
      next.click();
      next.focus();
    });
  }
  try {
    showFileView(view, views[0][0]);
  } catch (_) {
    // A file its drawing cannot take is still read as text.
    tabs.hidden = true;
    fileViewerNote(view, `This file could not be drawn as ${label}; this is its text.`, true);
    showFileView(view, "plain");
  }
}

// One view shown, drawn the first time it is asked for, with its own tools.
function showFileView(view, key) {
  const body = view.dialog.querySelector(".fvbody"), tools = view.dialog.querySelector(".fvtools");
  if (!view.panels[key]) {
    const own = document.createElement("div");
    own.className = "fvtoolset";
    const panel = view.draw[key](own);
    panel.classList.add("fvpanel");
    panel.setAttribute("role", "tabpanel");
    panel.setAttribute("aria-label", view.labels[key] || "Plain text");
    view.panels[key] = { panel, own };
    body.append(panel);
    tools.append(own);
  }
  for (const [name, { panel, own }] of Object.entries(view.panels)) {
    panel.hidden = name !== key;
    own.hidden = name !== key;
  }
  for (const tab of view.dialog.querySelectorAll(".fvtab")) {
    const on = tab.dataset.view === key;
    tab.setAttribute("aria-selected", String(on));
    tab.tabIndex = on ? 0 : -1;
  }
  body.scrollTop = 0;
  // A table scrolls in its own box, under its count.
  if (document.activeElement === body) body.querySelector(".fvpanel:not([hidden]) .csvscroll")?.focus();
}

// `view` of the text's first lines, and a sentence under it when there are more.
function fileViewerLines(text, view) {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  if (lines.length > 1 && lines.at(-1) === "") lines.pop();
  const drawn = view(lines.slice(0, FILE_VIEWER_MAX_LINES));
  if (lines.length <= FILE_VIEWER_MAX_LINES) return drawn;
  const wrap = document.createElement("div");
  const more = document.createElement("p");
  more.className = "fvmore";
  more.textContent = `The first ${FILE_VIEWER_MAX_LINES.toLocaleString("en-US")} of ${lines.length.toLocaleString("en-US")} lines are shown; Download has the rest.`;
  wrap.append(drawn, more);
  return wrap;
}

function fileViewerMarkdown(lines) {
  const body = document.createElement("div");
  body.className = "fvmarkdown markdown";
  body.innerHTML = renderMarkdown(lines.join("\n"));
  return body;
}

// The text as it is, one numbered line each; `bad` marks the line a parse broke on.
function fileViewerPlain(lines, bad) {
  const list = document.createElement("ol");
  list.className = "fvplain";
  list.style.setProperty("--fv-gutter", `${String(lines.length).length + 1}ch`);
  list.append(...lines.map((line, index) => {
    const li = document.createElement("li");
    li.textContent = line;
    if (bad && index + 1 === bad) li.className = "fvbad";
    return li;
  }));
  return list;
}
