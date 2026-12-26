"use strict";
// An agent's view on a Meeting's stage: who has the screen, giving it and taking it back, and drawing what the agent shows.
//
// The server says the whole state in one frame (`meeting_stage`, MEET-12): the agent that has the stage, who gave it
// and what it shows. meeting.js hands that frame over; screenview.js holds the stage, the one a person's shared screen
// stands on, and never both. A view is text by someone else: it is drawn with the page's own Markdown (renderMarkdown)
// or as escaped lines, so it carries no HTML, runs nothing and loads nothing from anywhere.
const locaMeetingStage = (() => {
  const KINDS = ["text", "markdown", "diff", "table"];
  const MAX_TITLE = 120, MAX_BODY = 64 * 1024, MAX_ROWS = 1000, MAX_CELLS = 40;
  const REFUSED = {
    away: "That agent is not connected now.",
    held: "This agent's messages wait for approval, so it cannot show its screen.",
    sharing: "Someone else has the screen now.",
    off: "Meeting is off in this loca now.",
    forbidden: "That agent is not in this meeting.",
    not_seated: "Join the meeting to give the screen.",
    rate: "Wait a moment, then try again.",
  };
  const REFUSED_TAKE = { not_seated: "You are not in this meeting." };
  // Below this width the panel lies over the conversation, and over the stage with it (audiocall.css).
  const covered = window.matchMedia("(max-width: 1099px)");
  let out = { send: () => false, warn() {}, say() {}, changed() {}, fold() {}, on: () => false };
  // held: { id, name, by, view } while an agent has the stage; sure: it was said since this seat was last taken.
  let held = null, sure = true;
  // staged: the stage on the page is an agent's; here: the person was in the meeting's own loca when last painted.
  let staged = false, here = false;
  // The drawn view: its element, what it was drawn from, and the kind and title its scroll belongs to.
  let box = null, drawn = null, place = "";

  const named = (value, most) => (typeof value === "string" ? [...value].slice(0, most).join("") : "");
  function heard(frame) {
    const before = held, id = named(frame.agent, 200), view = frame.view;
    sure = true;
    held = !id ? null : { id, name: named(frame.name, 64), by: named(frame.by, 64),
      view: view && KINDS.includes(view.kind) && typeof view.body === "string" && view.body.length <= MAX_BODY
        ? { kind: view.kind, title: named(view.title, MAX_TITLE), body: view.body } : null };
    if (held && before?.id !== held.id) {
      out.say(`@${held.name} has the screen.`);
      if (covered.matches) out.fold();
    } else if (!held && before) out.say(`@${before.name} no longer has the screen.`);
  }
  // Seated, or seated again: the server says who has the stage before the next roster, and nothing when nobody does.
  function seated() { sure = false; }
  function roster(agents) {
    if (!sure) { held = null; sure = true; }
    const agent = held && agents.find(a => a.principal_id === held.id);
    if (agent) held.name = agent.name;
  }
  function over() { held = null; sure = true; }

  function press(name, arg) {
    if (name === "stageGive") tell({ t: "meeting_stage_give", agent: arg });
    else if (name === "stageTake") tell({ t: "meeting_stage_take" });
    else return false;
    return true;
  }
  function tell(frame) { if (!out.send(frame)) out.warn("The meeting service is disconnected. Try again in a moment."); }

  // An agent's row in the panel: nothing where the server gives no agent the stage, or the loca turned Meeting off.
  function row(id, name, seat) {
    if (!seat || !out.on("meeting_stage")) return null;
    const person = locaMeetingScreen.sharing() || !!locaMeetingScreen.sharerId(), mine = held?.id === id;
    return { mine, off: !mine && (!!held || person), title: mine ? `Take the screen back from @${name}`
      : held ? `@${held.name} has the screen` : person ? "Someone is sharing their screen" : `Let @${name} show something to everyone in the meeting` };
  }

  // ---- Drawing: every word is escaped here or by renderMarkdown ----
  // What each line of a diff is. A hunk says how many old and new lines it holds, so a removed line that starts with
  // "-- " is not taken for a file's name; outside one, "---" names a file only where "+++" follows.
  function lineClasses(lines) {
    let old = 0, fresh = 0;
    return lines.map((line, index) => {
      const hunk = /^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@/.exec(line);
      if (hunk) { old = Number(hunk[1] ?? 1); fresh = Number(hunk[2] ?? 1); return "hunk"; }
      const sort = line[0] === "+" ? "add" : line[0] === "-" ? "del" : "";
      if (old > 0 || fresh > 0) {
        if (sort !== "add" && line[0] !== "\\") old -= 1;
        if (sort !== "del" && line[0] !== "\\") fresh -= 1;
        return sort;
      }
      const names = at => /^--- /.test(lines[at] || "") && /^\+\+\+ /.test(lines[at + 1] || "");
      return names(index) || names(index - 1) || /^(diff|index) /.test(line) ? "file" : line.startsWith("@@") ? "hunk" : sort;
    });
  }
  // Neighbouring lines of one sort are one block, so a large diff stays light.
  function diffHtml(body) {
    const blocks = [], lines = body.replace(/\n$/, "").split("\n"), classes = lineClasses(lines);
    lines.forEach((line, index) => {
      const cls = classes[index], last = blocks.at(-1);
      if (last?.cls === cls) last.lines.push(line); else blocks.push({ cls, lines: [line] });
    });
    return blocks.map(b => `<span class="agentview-line ${b.cls}">${esc(b.lines.join("\n"))}\n</span>`).join("");
  }
  // Cells apart by tabs; a Markdown table is read too, without its divider line.
  function tableHtml(body) {
    const lines = body.split("\n").filter(line => line.trim());
    const bars = !lines.some(line => line.includes("\t")) && lines[0]?.includes("|");
    const rows = lines.map(line => (bars ? markdownTableCells(line) : line.split("\t").map(cell => cell.trim())))
      .filter((cells, index) => !(bars && index === 1 && cells.every(cell => /^:?-{2,}:?$/.test(cell))));
    const wide = Math.min(MAX_CELLS, Math.max(...rows.map(cells => cells.length)));
    const cells = (tag, row) => Array.from({ length: wide }, (_, i) => `<${tag}>${esc(row[i] || "")}</${tag}>`).join("");
    const [head, ...rest] = rows, left = rest.length - MAX_ROWS;
    return `<table><thead><tr>${cells("th", head)}</tr></thead><tbody>${rest.slice(0, MAX_ROWS).map(row => `<tr>${cells("td", row)}</tr>`).join("")}</tbody></table>`
      + (left > 0 ? `<p class="agentview-more">${left} more ${left === 1 ? "row is" : "rows are"} not shown.</p>` : "");
  }
  const bodyHtml = ({ kind, body }) => (kind === "markdown" ? `<div class="markdown">${renderMarkdown(body, { breaks: true })}</div>`
    : kind === "diff" ? `<pre class="agentview-text agentview-diff">${diffHtml(body)}</pre>`
      : kind === "table" ? `<div class="agentview-table">${tableHtml(body)}</div>` : `<pre class="agentview-text">${esc(body)}</pre>`);
  function draw() {
    if (!box) {
      box = Object.assign(document.createElement("div"), { className: "agentview", tabIndex: 0 });
      box.setAttribute("role", "region");
      drawn = null; place = "";
    }
    const view = held.view, wait = `Waiting for @${held.name} to show something…`;
    if (view ? drawn === view : drawn === wait) return box;
    drawn = view || wait;
    box.setAttribute("aria-label", view ? view.title : "Nothing shown yet");
    box.classList.toggle("waiting", !view);
    // The same thing shown again, longer or changed, stays where the person was reading.
    const at = view ? `${view.kind} ${view.title}` : "", top = at === place ? box.scrollTop : 0;
    place = at;
    box.innerHTML = view ? `<h3 class="agentview-title">${esc(view.title)}</h3>${bodyHtml(view)}` : `<p>${esc(wait)}</p>`;
    box.scrollTop = top;
    return box;
  }
  // In the meeting's own loca the view stands above the conversation; elsewhere it waits. A person's own stream wins:
  // while one is on, the stage is meetingscreen.js's.
  function stage(inLoca) {
    const arrives = inLoca && !here;
    here = inLoca;
    if (locaMeetingScreen.staged()) { staged = false; return; } // it stands there now, or the view waits under it
    if (held) screenView.show({ content: draw(), whose: held.id, name: `@${held.name}`, onStop: () => press("stageTake"), seen: inLoca });
    else if (staged) screenView.hide();
    if (!held) box = null;
    staged = !!held;
    if (held && arrives && covered.matches) { out.fold(); out.changed(); }
  }
  return { wire: hooks => { out = hooks; }, heard, seated, roster, over, press, row, stage, refusals: frame => (frame.for === "meeting_stage_take" ? REFUSED_TAKE : frame.for === "meeting_stage_give" ? REFUSED : undefined) };
})();
