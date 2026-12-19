"use strict";
// The list of zips the server keeps for the Master: one row each, with its buttons, Delete asked once, and the focus kept.
//
// Deleted locas (deletedlocas.js) and backups (backups.js) are such lists.
// A list is drawn whole after each action, so the focus goes back to where
// the person was; what the last action did is said in the list's note.

// 48 MB, 5 KB, 74 GB: a size as a person reads it.
function sizeWords(bytes) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let n = Number(bytes) || 0;
  let unit = 0;
  while (n >= 1024 && unit < units.length - 1) { n /= 1024; unit += 1; }
  return `${unit > 1 && n < 10 ? n.toFixed(1) : Math.round(n)} ${units[unit]}`;
}

// `card` holds the list; `note` and `heading` are ids in it. `read` asks the
// server again and draws, `draw` only draws. `url` is one entry's address;
// `gone` is said after a delete.
function keptList({ card, note, heading, read, draw, url, gone, acts }) {
  let asking = null; // the entry whose delete is being asked
  let askedGen = null;

  const asked = () => askedGen === state.buildingGen ? asking : null;
  const ask = id => { asking = id; askedGen = state.buildingGen; };
  const inRow = (id, what) => `[data-kept-row="${CSS.escape(id)}"] [data-kept-do="${what}"]`;

  function refocus(selectors) {
    for (const selector of selectors) {
      const target = $(card)?.querySelector(selector);
      if (target) { target.focus(); return; }
    }
  }

  // One request and what it changed; then the focus on the first of `focus`
  // still there.
  async function act(make, done, ...focus) {
    const gen = state.buildingGen;
    try {
      const r = await make();
      if (buildingStale(gen)) return;
      if (!r.ok) {
        const text = await r.text();
        if (buildingStale(gen)) return;
        await read();
        settingNote(note, text || `The server answered ${r.status}.`, true);
      } else {
        await done(r);
      }
      if (!buildingStale(gen)) refocus(focus);
    } catch (e) {
      if (!buildingStale(gen)) settingNote(note, "Could not reach the server.", true);
    }
  }

  $("buildingSettings").addEventListener("click", (event) => {
    const button = event.target.closest("[data-kept-do]");
    if (!button || !$(card)?.contains(button)) return;
    const id = button.closest("[data-kept-row]").dataset.keptRow;
    const what = button.dataset.keptDo;
    if (what === "drop") {
      ask(id);
      draw();
      refocus([inRow(id, "no")]);
    } else if (what === "no") {
      ask(null);
      draw();
      refocus([inRow(id, "drop"), `#${heading}`]);
    } else if (what === "yes") {
      ask(null);
      act(() => requestJson("DELETE", url(id)), async () => {
        await read();
        settingNote(note, gone);
        fetchSpace();
      }, `#${heading}`);
    } else {
      const { make, done } = acts[what];
      act(() => make(id), done, inRow(id, what), `#${heading}`);
    }
  });

  // `name` and `meta` are html; `actions` are [what, label, title] beside
  // Delete, whose own label is `drop`; `question` and `yes` are the ask.
  return function keptRow({ id, name, meta, path, actions, drop, question, yes }) {
    const button = (what, label, look = "", title = "") =>
      `<button type="button" class="btn${look}" data-kept-do="${what}"${title ? ` title="${esc(title)}"` : ""}>${esc(label)}</button>`;
    if (asked() === id) {
      return `<li class="marow maask" data-kept-row="${esc(id)}"><span role="alert">${question}</span>` +
        `<span class="maactions">${button("no", "No")}${button("yes", yes, " danger")}</span></li>`;
    }
    return `<li class="marow" data-kept-row="${esc(id)}"><span class="mawho">${name}</span>` +
      `<span class="mameta">${meta}</span>` +
      `<span class="maactions">${actions.map(([what, label, title]) => button(what, label, "", title)).join("")}${button("drop", drop)}</span>` +
      `<code class="mapath">${esc(path)}</code></li>`;
  };
}
