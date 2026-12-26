"use strict";
// An agent's Outbox per loca in its window: the locas it is in by floor, the level chosen for each, Reset, and the locas still to choose.
//
// Its approver (the coworker, else the Master) reads GET
// /coworker/agents/{id}/outbox/locas: when the window opens on the agent,
// when the tab's list says something its rows follow changed (awFollows: its
// default, the Building's least policy, its seats; or its count of locas to
// choose), and for the cards' summaries while Building › Coworker is on
// screen (read again after a minute at most). Whoever changed it, and with
// which button, the tab's list read after it is what tells. A select saves
// as it is changed (PUT .../outbox/locas/{loca, or a hidden loca's seat
// handle} {"level"}); the default chosen there, and Reset, keep the default
// (DELETE); Keep the
// default does it for each loca to choose, or for one floor's (POST
// .../outbox/locas/keep-default[?floor=]). Every answer is the whole list,
// kept here; which locas are to choose, what may be chosen, what holds, a
// loca's name and its floor are the server's words, never worked out here. A
// refusal is the server's sentence under its row, or over the tab when the
// row is gone. Each row also carries the agent's seat there (cwSeatParts):
// Open, Join, Take out. coworkerCore decides the words and the groups.

let awLocasGen = null;
// agent id -> { data, error, at, reading, again, writes, view, follows, under }:
// `follows` what the last read was asked under (awFollows), `under` what `data` is of.
const awLocas = new Map();
const awLocaSaid = new Map();   // "agent|row" -> { text, bad }
const awLocaBusy = new Set();   // "agent|row" of a Keep on its way: a second press sends nothing
let awLocaQueue = Promise.resolve();   // writes go one after another
const AW_LOCAS_FRESH_MS = 60_000;

function awLocasDrop() {
  awLocas.clear();
  awLocaSaid.clear();
  awLocaBusy.clear();
  awLocaQueue = Promise.resolve();
}
function awLocasFresh() {
  if (awLocasGen === state.buildingGen) return;
  awLocasGen = state.buildingGen;
  awLocasDrop();
}

// The viewer approves this agent (the server sent its whole Outbox) and the
// Outbox works here: its levels are theirs to read and choose.
function awApproves(agent, view) {
  return Array.isArray(agent?.outbox?.policies) && outboxWorks(view);
}

// A window opened anew says nothing of what was tried in it before.
function awSaidForget(id) {
  for (const key of [...awLocaSaid.keys()]) if (key.startsWith(`${id}|`)) awLocaSaid.delete(key);
}

function awEntry(id) {
  awLocasFresh();
  if (!awLocas.has(id)) awLocas.set(id, { data: null, error: "", at: 0, reading: null, again: false, writes: 0, view: null, follows: "", under: "" });
  return awLocas.get(id);
}

// GET the agent's locas, unless read in the last minute (`force` reads now,
// and once more when a read is on its way already). A write answered
// meanwhile carried the newer list: the read's is dropped.
function awReadLocas(id, force = false) {
  const entry = awEntry(id);
  if (entry.reading) { entry.again = entry.again || force; return entry.reading; }
  if (!force && entry.at && Date.now() - entry.at < AW_LOCAS_FRESH_MS) return Promise.resolve();
  const gen = state.buildingGen;
  entry.reading = (async () => {
    do {
      entry.again = false;
      const { writes, follows } = entry;
      let data = null, error = "";
      try {
        const r = await requestJson("GET", `/coworker/agents/${encodeURIComponent(id)}/outbox/locas`);
        if (r.ok) data = await r.json();
        else error = (await r.text()) || `Its locas could not be read (the Building answered ${r.status}).`;
      } catch (e) {
        console.warn("coworker: an agent's locas could not be read", e);
        error = "Its locas could not be read: the Building did not answer.";
      }
      if (buildingStale(gen)) return;
      if (writes === entry.writes) Object.assign(entry, { data: data || entry.data, error, under: data ? follows : entry.under });
    } while (entry.again);
    entry.at = Date.now();
    entry.reading = null;
    renderCoworkerDesk();
  })();
  return entry.reading;
}

// What the tab's list says of all that decides the rows of an agent's list
// but the levels chosen there: its default, what the Building lets hold, and
// where it sits (a loca it is paused in is not in that list). A list read under other words is not the agent's any more.
function awFollows(agent, view) {
  const { least_policy, model_on, may_send } = view.outbox?.building || {};
  const seats = (agent.seats || []).map(s => `${(s.hidden ? s.seat : s.loca) || ""}${s.held ? " held" : ""}`).sort();
  return JSON.stringify([agent.outbox?.policy, agent.outbox?.check, least_policy, model_on, may_send, seats]);
}

// The lists the tab shows something of: every card's agent the viewer
// approves while the tab is on screen, and the open window's. One the tab
// says is behind (awFollows, or its count of locas to choose) is read now,
// once for each time the tab is read. The list of an agent the viewer
// approves no more is dropped: come back, it is read anew.
function awReadShown(view) {
  const approved = outboxWorks(view) ? [...(view.agents || []), ...(view.unclaimed || [])].filter(a => awApproves(a, view)) : [];
  for (const id of [...awLocas.keys()]) if (!approved.some(a => a.id === id)) awLocas.delete(id);
  const shown = state.tab === "people" && state.buildingTab === "coworker";
  for (const agent of approved) {
    if (!shown && awAt?.id !== agent.id) continue;
    const entry = awEntry(agent.id);
    const follows = awFollows(agent, view);
    const counted = entry.data?.locas.filter(l => l.to_choose).length;
    const behind = entry.follows !== follows || (entry.data && counted !== agent.to_choose && entry.view !== view);
    Object.assign(entry, { view, follows });
    awReadLocas(agent.id, behind);
  }
}

// How the agent's locas stand, for its card: null while not read (or not the
// viewer's to read), and while what was read is behind the tab's list.
function awSummary(agent, view) {
  const entry = awApproves(agent, view) ? awEntry(agent.id) : null;
  return entry?.data && entry.under === awFollows(agent, view) ? coworkerCore.locaSummary(entry.data.locas) : null;
}

// The level chosen for a loca, for its waiting messages (outboxpolicy.js);
// null where the default holds or the list is not read.
function awLevelOf(agentId, room) {
  return awLocas.get(agentId)?.data?.locas.find(l => l.loca === room)?.level || null;
}

// ---- The rows -----------------------------------------------------------------

function awRowPlace(row) {
  if (row.hidden) return { kind: "hidden" };
  if (isPrivateParty(row.loca)) return { kind: "private" };
  return row.floor ? { kind: "floor", floor: { id: row.floor, name: row.floor_name || "" } } : { kind: "ground" };
}

function awRowName(row, beside) {
  if (row.hidden) return `a loca ${beside ? `@${beside}` : "you"} cannot see`;
  if (isLobbyRoom(row.loca)) return "Lobby";
  return row.loca_name || row.loca;
}

// The agent's locas as rows: its Outbox list (when the viewer approves it)
// joined with its seats; a seat the list does not name (it is paused there,
// or the viewer does not approve it) is a row too, with no level. `beside`
// as for cwSeatParts.
function awRows(agent, view, beside) {
  const data = awApproves(agent, view) ? awEntry(agent.id).data : null;
  const keyOf = l => (l.hidden ? l.seat : l.loca) || "";
  const seats = new Map((agent.seats || []).map(s => [keyOf(s), s]));
  const rows = (data?.locas || []).map(l => {
    const seatView = seats.get(keyOf(l));
    seats.delete(keyOf(l));
    return { ...l, key: keyOf(l), seatView };
  });
  for (const [key, s] of seats) {
    rows.push({ loca: s.loca, loca_name: s.loca_name, hidden: !!s.hidden, floor: s.floor, floor_name: s.floor_name, present: true, key, seatView: s });
  }
  return rows.map(row => ({ ...row, ...awRowPlace(row), name: awRowName(row, beside) }));
}

// The level a loca has: one chosen, the default kept, or, still to choose,
// a first option that says so and that no choice goes back to.
function awLevelSelectHtml(agent, row) {
  const value = row.chosen ? row.level : row.to_choose ? "" : "default";
  const holds = coworkerCore.levelLabel(row.in_force);
  const options = [
    ...(row.to_choose ? [{ value: "", label: `To choose (default: ${holds})` }] : []),
    { value: "default", label: row.chosen ? "The default" : row.to_choose ? "Keep the default" : `Default: ${holds}` },
    ...coworkerCore.levelOptions(row.levels, value),
  ];
  return `<select data-aw-level="${esc(row.key)}" data-aw-agent="${esc(agent.id)}" aria-label="Outbox of @${esc(agent.name)} in ${esc(row.name)}">` +
    options.map(o => `<option value="${o.value}"${o.value === value ? " selected" : ""}>${esc(o.label)}</option>`).join("") + `</select>`;
}

function awSaidHtml(agentId, key) {
  const said = awLocaSaid.get(`${agentId}|${key}`);
  return said ? `<p class="cwsaid${said.bad ? " bad" : ""}" data-aw-said="${esc(key)}" role="${said.bad ? "alert" : "status"}">${esc(said.text)}</p>` : "";
}

function awRowHtml(agent, row, beside) {
  const levels = Array.isArray(row.levels) && !!row.key;
  const seat = row.seatView ? cwSeatParts(agent, row.seatView, beside) : { marks: "", acts: "" };
  const choose = row.to_choose ? `<span class="awchoose">to choose</span>` : "";
  const away = levels && !row.present && !row.seatView ? `<span class="pkind">not in it now</span>` : "";
  const meta = levels ? esc(coworkerCore.levelSays(row, row.set_at ? cwWhen(row.set_at) : "")) : "";
  const mark = row.hidden || row.kind === "private" ? "" : `<span class="awlocamark" aria-hidden="true">#</span>`;
  const key = esc(row.key);
  const reset = levels && row.chosen
    ? `<button type="button" class="btn" data-aw-reset="${key}" data-aw-agent="${esc(agent.id)}" aria-label="Back to the default in ${esc(row.name)}">Reset</button>` : "";
  const classes = `${row.seatView ? " cwseat" : ""}${row.hidden ? " cwhidden" : ""}${row.seatView?.needs_attention ? " attention" : ""}`;
  return `<div class="awloca${classes}" data-aw-row="${key}">` +
    `<div class="awlocamain"><span class="awlocaname">${mark}${esc(row.name)}</span>${choose}${away}${seat.marks}${meta ? `<span class="awmeta">${meta}</span>` : ""}</div>` +
    `<div class="awlocaacts">${levels ? awLevelSelectHtml(agent, row) : ""}${reset}${seat.acts}</div>${awSaidHtml(agent.id, row.key)}</div>`;
}

// The Locas tab: the default on top (outboxpolicy.js), the locas to choose
// and their Keep, then each group of rows.
function awLocasHtml(agent, view, where) {
  const approves = awApproves(agent, view);
  const entry = approves ? awEntry(agent.id) : null;
  const beside = where.list === "everyone" ? where.coworker.name || "" : "";
  const rows = awRows(agent, view, beside);
  let top = approves ? outboxDefaultHtml(agent, view) : "";
  if (approves && agent.to_choose) {
    top += `<div class="awtochoose" role="note"><span><b>${cwmPlural(agent.to_choose, "loca")} to choose.</b> Until you choose, its default holds there.</span>` +
      `<button type="button" class="btn" data-aw-keep="${esc(agent.id)}">Keep the default for all</button></div>`;
  }
  if (approves) top += awSaidHtml(agent.id, "keep");
  if (beside && outboxWorks(view)) {
    top += `<p class="awnote">@${esc(beside)} chooses its Outbox in each loca: its coworker approves its messages. ` +
      `Listed here are the locas it was called into; on a floor it may enter that floor's other locas too.</p>`;
  }
  if (entry?.error) top += `<p class="awnote bad" role="alert">${esc(entry.error)}</p>`;
  else if (entry && !entry.data) top += `<p class="awnote">Reading its locas…</p>`;
  if (!rows.length) return entry && !entry.data ? top : `${top}<p class="awnote">Not in any loca now.</p>`;
  return top + coworkerCore.locaGroups(rows, beside).map(group => {
    const colour = floorColourAttrs(group.floor?.id);
    const keep = group.floor && group.rows.some(r => r.to_choose)
      ? `<button type="button" class="cwlink" data-aw-keep="${esc(agent.id)}" data-aw-floor="${esc(group.floor.id)}">Keep the default on this floor</button>` : "";
    return `<section class="awgroup${colour.cls}"${colour.style}><h3><span class="awgroupname">${esc(group.name)}</span>` +
      `<span class="awgroupcount">${group.rows.length}</span>${keep}</h3>` +
      (group.floor ? awSaidHtml(agent.id, `floor:${group.floor.id}`) : "") +
      `<div class="awrows">${group.rows.map(row => awRowHtml(agent, row, beside)).join("")}</div></section>`;
  }).join("");
}

// ---- What a change does ---------------------------------------------------------

// One write after another, sent only for the person who made it; its answer
// is the agent's whole list. `said` is the row whose line says what came of
// it, `done` that line on success. A refusal reads the list again: the loca
// may be gone, or the agent someone else's.
function awLocaWrite(agentId, method, rest, said, body = undefined, done = () => "") {
  awLocasFresh();
  const gen = state.buildingGen;
  const key = `${agentId}|${said}`;
  awLocaQueue = awLocaQueue.then(async () => {
    if (buildingStale(gen)) return;
    const entry = awEntry(agentId);
    let refused = "", answered = false;
    awLocaSaid.delete(key);
    try {
      const r = await requestJson(method, `/coworker/agents/${encodeURIComponent(agentId)}/outbox/locas/${rest}`, body);
      if (buildingStale(gen)) return;
      answered = r.ok;
      if (r.ok) {
        const data = await r.json();
        if (buildingStale(gen)) return;
        Object.assign(entry, { data, error: "", at: Date.now(), writes: entry.writes + 1, under: entry.follows });
        const line = done(data);
        if (line) awLocaSaid.set(key, { text: line, bad: false });
      } else {
        refused = (await r.text()) || `Could not change it (the Building answered ${r.status}). Try again.`;
      }
    } catch (error) {
      console.warn("coworker: a loca's Outbox did not reach the Building", error);
      refused = answered ? "The Building's answer could not be read: what holds now is shown."
        : "Could not reach the Building. Nothing was changed.";
    }
    if (buildingStale(gen)) return;
    awLocaBusy.delete(key);
    if (refused) awLocaSaid.set(key, { text: refused, bad: true });
    cwDrawnAgain();
    // The counts of locas to choose are the tab list's.
    await Promise.all([fetchCoworkerDesk(), refused ? awReadLocas(agentId, true) : null]);
    if (buildingStale(gen) || !refused || awLocaSaid.get(key)?.text !== refused) return;
    if (cwControls("[data-aw-said]").some(el => el.dataset.awSaid === said)) return;
    awLocaSaid.delete(key);
    cwSay(refused, true);
  });
  return awLocaQueue;
}

cwListen("change", (event) => {
  const select = event.target.closest?.("[data-aw-level]");
  if (!select?.value) return;
  const { awAgent: agent, awLevel: key } = select.dataset;
  if (select.value === "default") awLocaWrite(agent, "DELETE", encodeURIComponent(key), key);
  else awLocaWrite(agent, "PUT", encodeURIComponent(key), key, { level: select.value });
});

cwListen("click", (event) => {
  const reset = event.target.closest("[data-aw-reset]");
  if (reset) {
    const { awAgent: agent, awReset: key } = reset.dataset;
    if (awLocaBusy.has(`${agent}|${key}`)) return;
    awLocaBusy.add(`${agent}|${key}`);
    // The row's select takes the focus the gone button had.
    awLocaWrite(agent, "DELETE", encodeURIComponent(key), key).then(() => {
      if (awAt?.id === agent) cwControls("[data-aw-level]").find(el => el.dataset.awLevel === key)?.focus({ preventScroll: true });
    });
    return;
  }
  const keep = event.target.closest("[data-aw-keep]");
  if (!keep) return;
  const agent = keep.dataset.awKeep;
  const floor = keep.dataset.awFloor || "";
  const said = floor ? `floor:${floor}` : "keep";
  if (awLocaBusy.has(`${agent}|${said}`)) return;
  awLocaBusy.add(`${agent}|${said}`);
  awLocaWrite(agent, "POST", `keep-default${floor ? `?floor=${encodeURIComponent(floor)}` : ""}`, said, undefined, (data) => {
    const n = Number(data.written) || 0;
    return n ? `It follows its default in ${cwmPlural(n, "loca")}, also when the default changes later.` : "No loca was left to choose.";
  });
});

document.addEventListener("loca-coworker-desk", () => { if (cwView) awReadShown(cwView); });
document.addEventListener("loca-building-cleared", awLocasDrop);
