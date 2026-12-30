"use strict";
// The file viewer's data views: JSON as a tree of the file's own words that folds, CSV and TSV as a table that sorts and filters.
// Both draw a file's words as text nodes only (textContent), never as markup:
// the file comes from whoever shared it. fileviewer.js puts them in its dialog.

/* ---- JSON ---- */

// Children drawn per object or array; the rest are counted, and Plain text has them.
const JSON_TREE_CHILDREN = 1000;
// Folds open on their own down to this depth, while the lines drawn that way
// stay under the second number; the others open when asked.
const JSON_TREE_OPEN_DEPTH = 2;
const JSON_TREE_OPEN_LINES = 2000;
// Copy indents the text up to this length; a longer one is copied as the file has it.
const JSON_COPY_MAX = 16 * 1024 * 1024;

// A parse of the file: `{ root }` (jsonNodes), or `{ error, line, column }` where it broke.
// Chromium says "at position N (line L column C)", Firefox "at line L column C".
function parseJsonText(text) {
  try {
    JSON.parse(text);
  } catch (error) {
    const said = String(error.message || error);
    const at = /line (\d+) column (\d+)/.exec(said);
    const position = /position (\d+)/.exec(said);
    let line = at ? Number(at[1]) : 0, column = at ? Number(at[2]) : 0;
    if (!at && position) {
      const before = text.slice(0, Number(position[1])).split("\n");
      line = before.length;
      column = before.at(-1).length + 1;
    }
    const reason = said.replace(/^JSON\.parse:\s*/, "").replace(/\s*(in JSON )?at (position|line) .*$/, "")
      .replace(/\s*\(line \d+ column \d+\)$/, "").trim();
    return { error: reason || "it is not valid JSON", line, column };
  }
  return { root: jsonNodes(text) };
}

// The values of valid JSON as the file writes them. JSON.parse alone would
// round a long number, keep only the last of two equal keys and reorder keys
// that look like numbers, so what is drawn and copied is read here: a string,
// number or word is its own source text, an object or array is
// `{ array, keys, values }` with its keys' source text in the file's order.
function jsonNodes(text) {
  const top = { array: true, keys: [], values: [] }, open = [top];
  let at = 0;
  while (at < text.length) {
    const c = text[at], within = open[open.length - 1];
    if (c === "{" || c === "[") {
      const node = { array: c === "[", keys: [], values: [] };
      within.values.push(node);
      open.push(node);
      at += 1;
    } else if (c === "}" || c === "]") {
      open.pop();
      at += 1;
    } else if (c === '"') {
      let end = at + 1;
      while (text[end] !== '"') end += text[end] === "\\" ? 2 : 1;
      const source = text.slice(at, end + 1);
      // In an object a key comes before each value.
      if (!within.array && within.keys.length === within.values.length) within.keys.push(source);
      else within.values.push(source);
      at = end + 1;
    } else if (/[-\w]/.test(c)) {
      let end = at + 1;
      while (end < text.length && /[-+.\w]/.test(text[end])) end += 1;
      within.values.push(text.slice(at, end));
      at = end;
    } else at += 1;
  }
  return top.values[0];
}

// A string, number or word as it is drawn and copied: a string with its
// escapes read (\u00e7 is ç), a number with the file's own digits.
const jsonWord = source => source[0] === '"' ? JSON.stringify(JSON.parse(source)) : source;

// The indented text Copy hands over, or null when it would grow past JSON_COPY_MAX.
function jsonPretty(root) {
  const parts = [];
  let length = 0;
  const add = part => { parts.push(part); length += part.length; };
  if (typeof root === "string") return jsonWord(root);
  const open = [{ node: root, next: 0 }];
  add(root.array ? "[" : "{");
  while (open.length) {
    if (length > JSON_COPY_MAX) return null;
    const top = open[open.length - 1], { node } = top;
    if (top.next === node.values.length) {
      open.pop();
      add(`${node.values.length ? `\n${"  ".repeat(open.length)}` : ""}${node.array ? "]" : "}"}`);
      continue;
    }
    const at = top.next, value = node.values[at];
    top.next += 1;
    add(`${at ? "," : ""}\n${"  ".repeat(open.length)}${node.array ? "" : `${jsonWord(node.keys[at])}: `}`);
    if (typeof value === "string") add(jsonWord(value));
    else {
      add(value.array ? "[" : "{");
      open.push({ node: value, next: 0 });
    }
  }
  return parts.join("");
}

// Text that is JSON though its name does not say so: an object or an array.
function looksLikeJson(text) {
  const start = text.trimStart()[0];
  return (start === "{" || start === "[") && !("error" in parseJsonText(text));
}

function jsonSpan(className, text) {
  const span = document.createElement("span");
  span.className = className;
  span.textContent = text;
  return span;
}

function jsonCount({ array, values }) {
  const n = values.length, noun = array ? "item" : "key";
  return `${n.toLocaleString("en-US")} ${noun}${n === 1 ? "" : "s"}`;
}

const JSON_WORD_CLASS = { '"': "jstr", t: "jbool", f: "jbool", n: "jnull" };

// One value as a line: its key (if any), then the value or a fold of its
// children. `budget.lines` is what may still be drawn without being asked for.
function jsonNode(key, node, depth, last, budget) {
  const li = document.createElement("li");
  const head = [];
  if (key !== undefined) head.push(jsonSpan("jkey", jsonWord(key)), jsonSpan("jpunct", ": "));
  const comma = last ? "" : ",";
  if (typeof node === "string") {
    li.append(...head, jsonSpan(JSON_WORD_CLASS[node[0]] || "jnum", jsonWord(node)), jsonSpan("jpunct", comma));
    return li;
  }
  const [open, close] = node.array ? ["[", "]"] : ["{", "}"], total = node.values.length;
  if (!total) {
    li.append(...head, jsonSpan("jpunct", open + close + comma));
    return li;
  }
  const fold = document.createElement("details");
  const summary = document.createElement("summary");
  summary.append(...head, jsonSpan("jpunct", open), jsonSpan("jcount", jsonCount(node)),
    jsonSpan("jshut", `${close}${comma}`));
  const children = document.createElement("ul");
  fold.append(summary, children, jsonSpan("jpunct jend", close + comma));
  // Children are drawn the first time the fold opens: a big file stays quick.
  const shown = Math.min(total, JSON_TREE_CHILDREN);
  const draw = () => {
    if (children.childElementCount) return;
    for (let i = 0; i < shown; i += 1) children.append(jsonNode(node.keys[i], node.values[i], depth + 1, i === total - 1, budget));
    if (total > shown) {
      const more = document.createElement("li");
      more.className = "jmore";
      more.textContent = `… ${(total - shown).toLocaleString("en-US")} more, in Plain text or Download`;
      children.append(more);
    }
  };
  fold.addEventListener("toggle", () => { if (fold.open) draw(); });
  if (depth < JSON_TREE_OPEN_DEPTH && shown <= budget.lines) {
    budget.lines -= shown;
    fold.open = true;
    draw();
  }
  li.append(fold);
  return li;
}

function jsonTreeView(root) {
  const tree = document.createElement("ul");
  tree.className = "jsontree";
  tree.append(jsonNode(undefined, root, 0, true, { lines: JSON_TREE_OPEN_LINES }));
  return tree;
}

/* ---- CSV ---- */

// Rows, columns and cells drawn at once; the rest are counted (and sorted and
// filtered with them).
const CSV_DRAWN_ROWS = 5000;
const CSV_DRAWN_COLUMNS = 200;
const CSV_DRAWN_CELLS = 100000;
// A cell this long or shorter, on one line, is short: a name, a date, a number.
const CSV_SHORT_CELL = 24;

// What divides a .csv file's fields: the most frequent of comma, semicolon and
// tab in its first record, one that stands as often in the second record
// before one that does not. A spreadsheet writes semicolons where the comma is
// the decimal mark, and then a comma is a word's or a number's own: of two that
// stand alike, the semicolon or the tab divides.
function csvDelimiter(text) {
  const records = [{ ",": 0, ";": 0, "\t": 0 }, { ",": 0, ";": 0, "\t": 0 }];
  let quoted = false, at = 0, begun = false;
  for (const c of text) {
    if (c === '"') quoted = !quoted;
    if (!quoted && (c === "\n" || c === "\r")) {
      if (begun) at += 1;
      if (at === records.length) break;
      begun = false;
    } else {
      begun = true;
      if (!quoted && c in records[at]) records[at][c] += 1;
    }
  }
  const [first, second] = records;
  const weight = c => first[c] + (first[c] && first[c] === second[c] ? text.length : 0);
  return Object.keys(first).reduce((most, c) => first[c] && weight(c) >= weight(most) ? c : most, ",");
}

// RFC 4180: fields split by the delimiter, a quoted field may hold the
// delimiter, a line break and a doubled quote. CRLF and LF both end a row.
// `{ rows }`, or `{ error, line }` when a quote opens and never closes: all
// that follows it would stand in one cell. `quotes` false reads a quote as any
// other character.
function parseDelimited(text, delimiter, quotes = true) {
  const rows = [];
  let row = [], field = "", quoted = false, i = 0, line = 1, opened = 0;
  const source = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  const endRow = () => { row.push(field); rows.push(row); row = []; field = ""; };
  while (i < source.length) {
    const c = source[i];
    if (c === "\n" || (c === "\r" && source[i + 1] !== "\n")) line += 1;
    if (quoted) {
      if (c === '"' && source[i + 1] === '"') { field += '"'; i += 2; continue; }
      if (c === '"') { quoted = false; i += 1; continue; }
      field += c;
      i += 1;
      continue;
    }
    if (quotes && c === '"' && field === "") { quoted = true; opened = line; }
    else if (c === delimiter) { row.push(field); field = ""; }
    else if (c === "\r" && source[i + 1] === "\n") { endRow(); i += 1; line += 1; }
    else if (c === "\n" || c === "\r") endRow();
    else field += c;
    i += 1;
  }
  if (quoted) return { error: "a quote opens and never closes", line: opened };
  if (field !== "" || row.length) endRow();
  return { rows };
}

// Each column's decimal mark, by its own cells, else the point. A cell proves
// it when both marks stand in it, or one stands twice ("1.234,5" and
// "1.234.567" the comma, "1,234.5" and "1,234,567" the point); "2,5" and "2.5"
// suggest it, the more of them the better, and so does "1,234" where semicolons
// divide the fields. "1.234" says neither: it goes with the file's other
// columns there. No thousands start with a zero.
const CSV_COMMA_PROVED = /^[-+]?[1-9]\d{0,2}((\.\d{3})+,\d+|(\.\d{3}){2,})$/;
const CSV_POINT_PROVED = /^[-+]?[1-9]\d{0,2}((,\d{2,3})*,\d{3}\.\d+|(,\d{2,3})+,\d{3})$/;
const CSV_GROUPED = {
  ".": /^[-+]?[1-9]\d{0,2}(,\d{2,3})*,\d{3}(\.\d+)?$/,
  ",": /^[-+]?[1-9]\d{0,2}(\.\d{3})+(,\d+)?$/,
};
function csvDecimalMarks(rows, columns, delimiter) {
  const says = Array.from({ length: columns }, () => ({ commas: 0, points: 0 }));
  for (const row of rows) {
    for (let at = 0; at < columns && at < row.length; at += 1) {
      const bare = row[at].trim(), said = says[at];
      if (CSV_COMMA_PROVED.test(bare)) said.comma = true;
      else if (CSV_POINT_PROVED.test(bare)) said.point = true;
      else if (/^[-+]?\d+,\d+$/.test(bare)) said.commas += Number(delimiter === ";" || !CSV_GROUPED["."].test(bare));
      else if (/^[-+]?\d*\.\d+$/.test(bare)) {
        if (CSV_GROUPED[","].test(bare)) said.either = true;
        else said.points += 1;
      }
    }
  }
  const comma = said => said.comma || (!said.point && said.commas > said.points);
  const commas = delimiter === ";" && says.some(comma);
  return says.map(said => comma(said) || (commas && said.either && !said.point && !said.points) ? "," : ".");
}

// A cell as a number, or NaN. The other mark may divide its thousands.
function csvNumber(cell, mark) {
  let bare = cell.trim();
  if (bare === "") return NaN;
  if (CSV_GROUPED[mark].test(bare)) bare = bare.replaceAll(mark === "," ? "." : ",", "");
  return Number(mark === "," && !bare.includes(".") ? bare.replace(",", ".") : bare);
}

// Rows in the order of one column: numbers by their value, then words with the
// digits in them by value, then blanks, whichever way it is sorted. Two numbers
// the page cannot tell apart (a long id) are told apart by their digits.
const CSV_WORDS = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
function csvSorted(rows, at, up, mark) {
  const sign = up ? 1 : -1;
  const keyed = rows.map(row => {
    const word = (row[at] ?? "").trim();
    return { row, word, number: csvNumber(word, mark) };
  });
  return keyed.sort((a, b) => {
    if (!a.word || !b.word) return Number(!a.word) - Number(!b.word);
    const x = Number.isNaN(a.number), y = Number.isNaN(b.number);
    const words = CSV_WORDS.compare(a.word, b.word);
    return (x - y) || sign * (x ? words : a.number - b.number || (a.number < 0 ? -words : words));
  }).map(({ row }) => row);
}

// The table: the first of `parsed` rows is its head; a head's button sorts by
// that column (up, then down), the filter keeps rows any of whose cells
// contain it. `tools` receives the filter box, to stand in the viewer's tab row.
function csvTableView(parsed, delimiter, tools) {
  const wrap = document.createElement("div");
  wrap.className = "csvwrap";
  const count = document.createElement("p");
  count.className = "csvcount";
  count.setAttribute("role", "status");
  if (!parsed.length) {
    count.textContent = "This file is empty.";
    wrap.append(count);
    return wrap;
  }
  const rows = parsed.slice(1);
  let width = 0;
  for (const row of parsed) width = Math.max(width, row.length);
  const columns = Math.min(width, CSV_DRAWN_COLUMNS);
  const atOnce = Math.min(CSV_DRAWN_ROWS, Math.floor(CSV_DRAWN_CELLS / columns));
  const marks = csvDecimalMarks(rows, columns, delimiter);
  // A column of numbers (blanks aside) lines up on the right. A column of
  // short one-line cells never wraps; a column of longer text keeps a width
  // to wrap in, and a table wider than the viewer scrolls sideways.
  const numbers = Array(columns).fill(false), words = Array(columns).fill(false), long = Array(columns).fill(false);
  for (const row of rows) {
    row.slice(0, columns).forEach((cell, at) => {
      if (cell.length > CSV_SHORT_CELL || cell.includes("\n")) long[at] = true;
      if (cell.trim() === "") return;
      if (Number.isNaN(csvNumber(cell, marks[at]))) words[at] = true;
      else numbers[at] = true;
    });
  }
  const view = { sortBy: -1, up: true, filter: "" };

  const table = document.createElement("table");
  table.className = "csvtable";
  const thead = table.createTHead().insertRow();
  const ths = Array.from({ length: columns }, (_, index) => {
    const th = document.createElement("th");
    th.scope = "col";
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = parsed[0][index] || `Column ${index + 1}`;
    button.addEventListener("click", () => {
      view.up = view.sortBy === index ? !view.up : true;
      view.sortBy = index;
      draw();
    });
    th.append(button);
    thead.append(th);
    return th;
  });
  const tbody = table.createTBody();

  const filter = document.createElement("input");
  filter.type = "search";
  filter.className = "csvfilter";
  filter.placeholder = "Filter rows";
  filter.setAttribute("aria-label", "Filter rows");
  filter.autocomplete = "off";
  filter.spellcheck = false;
  filter.addEventListener("input", () => { view.filter = filter.value.trim().toLowerCase(); draw(); });
  tools.append(filter);

  function draw() {
    let shown = view.filter ? rows.filter(r => r.some(cell => cell.toLowerCase().includes(view.filter))) : rows;
    if (view.sortBy >= 0) shown = csvSorted(shown, view.sortBy, view.up, marks[view.sortBy]);
    ths.forEach((th, index) => {
      if (index === view.sortBy) th.setAttribute("aria-sort", view.up ? "ascending" : "descending");
      else th.removeAttribute("aria-sort");
    });
    const drawn = shown.slice(0, atOnce);
    tbody.replaceChildren(...drawn.map(r => {
      const tr = document.createElement("tr");
      for (let at = 0; at < columns; at += 1) {
        const td = tr.insertCell();
        td.textContent = r[at] ?? "";
        td.className = [numbers[at] && !words[at] && "num", long[at] ? "long" : "short"].filter(Boolean).join(" ");
      }
      return tr;
    }));
    const all = rows.length.toLocaleString("en-US"), n = shown.length.toLocaleString("en-US");
    const many = `row${rows.length === 1 ? "" : "s"}`;
    count.textContent = view.filter ? `${n} of ${all} ${many}` : `${all} ${many}`;
    if (shown.length > drawn.length) count.textContent += `; the first ${atOnce.toLocaleString("en-US")} are drawn`;
    if (width > columns) count.textContent += `; ${columns} of ${width.toLocaleString("en-US")} columns are drawn`;
  }
  draw();
  const scroller = document.createElement("div");
  scroller.className = "csvscroll";
  scroller.tabIndex = 0;
  scroller.setAttribute("role", "region");
  scroller.setAttribute("aria-label", "Table");
  scroller.append(table);
  wrap.append(count, scroller);
  return wrap;
}
