"use strict";
// The Outbox's model in the page: the held messages this person approves, each loca's waiting lines, and agents' Outbox policies.
//
// The server holds an agent's message when its approver (its coworker, or
// the Master for an agent with none) asked for it (docs/protocol.md
// "Outbox"); this file reads and changes what it holds and says so with a
// `loca-outbox` event. It draws nothing: outboxpanel.js draws the list in
// People › Coworker and its count, outboxmarks.js the loca's waiting
// lines, the "checked by" mark and the policy on an agent's card.
//
// The list is read at sign-in, when an Outbox notice arrives, when People ›
// Coworker opens, on an `outbox` frame naming this person as approver,
// after each decision, and by one loop while the list is on screen or its
// last read failed: every 2 s while the model's verdict on a message is
// coming, else every 15 s (OUTBOX_READ). The server tells the
// approver only of an agent's first waiting message, and the frames reach
// only the loca they are about. A read asked for while one runs is made
// once more after it. A hold this
// page decided leaves the model at once and never comes back from a read
// that started before. What happened to a hold is said in one sentence.

// How often GET /outbox is read again while the list is on screen (or its
// last read failed): every 2 s while the model's verdict on a held message
// is coming, else every 15 s. Pure; here, where the loop is, so the loop
// never waits for a later script (outboxCore offers them to its spec).
const OUTBOX_READ = (() => {
  const POLL_MS = 2000;
  const LIST_MS = 15000;
  const pollWanted = (holds, shown, hidden) =>
    !!shown && !hidden && (Array.isArray(holds) ? holds : []).some(h => h?.judge?.state === "queued");
  const pollEvery = (holds, shown, hidden) => (pollWanted(holds, shown, hidden) ? POLL_MS : LIST_MS);
  return { POLL_MS, LIST_MS, pollWanted, pollEvery };
})();

const OUTBOX_UNAVAILABLE = "The Outbox needs a Building where every writer is proven: invite-only entry, an admin key and sessions required.";

const outbox = (() => {
  // `holds`: pending, oldest first. `gone`: holds decided here. `editing`:
  // the hold whose words are open in place, with the draft; `asking`: the
  // hold whose Discard is being asked. `notes`: a row's sentence after a
  // refused decision; `note`: the section's last sentence. `lines`: by loca,
  // its waiting lines; `lineReads`: frames heard while a loca's lines are
  // read.
  const fresh = () => ({
    gen: state.buildingGen, status: "idle", holds: [], gone: new Set(), busy: null, editing: null,
    asking: null, note: "", fileRefused: 0, notes: new Map(), lines: new Map(),
    lineReads: new Map(), shown: false, room: null,
  });
  let view = fresh();
  let reading = null;

  function current() {
    if (view.gen !== state.buildingGen) { view = fresh(); reading = null; }
    return view;
  }
  // `line`: the frame's line, when a frame changed the lines.
  function changed(what, line = null) {
    document.dispatchEvent(new CustomEvent("loca-outbox", { detail: { what, line } }));
    if (what === "holds") plan();
  }
  const where = h => h.room_title || h.room;

  // ---- the list ----
  // GET /outbox once more after any read already running.
  function load() {
    const v = current();
    if (reading?.gen === v.gen) { reading.again = true; return reading.promise; }
    const run = { gen: v.gen, again: false };
    run.promise = (async () => {
      do {
        run.again = false;
        await readOnce(v);
      } while (run.again && !buildingStale(run.gen));
      if (reading === run) reading = null;
    })();
    reading = run;
    return run.promise;
  }

  async function readOnce(v) {
    const gen = v.gen;
    let r;
    try {
      r = await requestJson("GET", "/outbox");
    } catch (error) {
      if (buildingStale(gen)) return;
      console.warn("outbox: the list could not be read", error);
      v.status = "error";
      changed("holds");
      return;
    }
    if (buildingStale(gen)) return;
    // No person behind this page, or a server without the Outbox: no list.
    if ([401, 403, 404].includes(r.status)) {
      v.status = "none";
      v.holds = [];
      changed("holds");
      return;
    }
    let body = null;
    if (r.ok) body = await r.json().catch(error => { console.warn("outbox: the list could not be read", error); return null; });
    if (buildingStale(gen)) return;
    if (!body) {
      // The last list stays on screen, said to be old.
      v.status = "error";
      changed("holds");
      return;
    }
    const before = v.holds;
    v.holds = (body.holds || []).filter(h => !v.gone.has(h.id))
      .sort((a, b) => a.created_at - b.created_at || a.id - b.id);
    v.status = "ready";
    const ids = new Set(v.holds.map(h => h.id));
    const vanished = before.filter(h => !ids.has(h.id) && !v.gone.has(h.id));
    // Said only to a person looking at the list.
    const edited = v.editing && vanished.find(h => h.id === v.editing.id);
    if (!v.shown) {
      // Not on screen: nothing to tell.
    } else if (edited) {
      v.note = `@${edited.agent}'s message in ${where(edited)} expired or was decided elsewhere; your edit was not sent.`;
    } else if (vanished.length === 1) {
      v.note = `@${vanished[0].agent}'s message in ${where(vanished[0])} was decided elsewhere or expired.`;
    } else if (vanished.length > 1) {
      v.note = `${vanished.length} messages were decided elsewhere or expired.`;
    }
    if (v.editing && !ids.has(v.editing.id)) v.editing = null;
    if (v.asking && !ids.has(v.asking)) v.asking = null;
    for (const id of v.notes.keys()) if (!ids.has(id)) v.notes.delete(id);
    changed("holds");
  }

  function hold(id) { return current().holds.find(h => h.id === id) || null; }

  // What a decision's answer means, in one sentence; `gone` when the hold
  // is no longer one to decide here.
  async function outcome(r, h, act) {
    const who = `@${h.agent}'s message in ${where(h)}`;
    if (r.ok) {
      const said = act === "discard" ? `Discarded: ${who} was not sent.`
        : act === "edit" ? `Sent as edited: ${who}.` : `Sent: ${who}.`;
      return { gone: true, said };
    }
    if (r.status === 404) return { gone: true, said: `${who} was decided elsewhere.` };
    if (r.status === 410) return { gone: true, said: `${who} expired and was not sent.` };
    if (r.status === 401) return { said: "You are signed out. Sign in again to decide." };
    if (r.status === 403) return { said: `Only @${h.agent}'s approver decides this, from their own signed-in page.` };
    if (r.status === 503) return { said: "The Building could not save it. Try again." };
    if (r.status === 409) {
      const text = (await r.text().catch(error => { console.warn("outbox: a refusal could not be read", error); return ""; })).trim();
      if (/already decided/i.test(text)) return { gone: true, said: `${who} was decided elsewhere.` };
      if (/the agent left/i.test(text)) return { said: `@${h.agent} is no longer in the Building or in ${where(h)}, so it cannot be sent. You can still discard it.` };
      if (/not first in line/i.test(text)) return { said: `An earlier message of @${h.agent} in ${where(h)} waits first: decide that one first.` };
      // The loca refused it (archived, a ban, a mute, its mode): the
      // server's own sentence, and the message still waits.
      if (text) return { said: `${text} It still waits.` };
    }
    return { said: `Could not decide it (the Building answered ${r.status}). Try again.` };
  }

  // One decision on one hold: approve, edit (with the new text) or discard.
  // One at a time: a second press while one runs does nothing.
  async function decide(id, act, text) {
    const v = current();
    const h = hold(id);
    if (!h || v.busy !== null) return;
    const gen = v.gen;
    v.busy = id;
    v.notes.delete(id);
    v.note = "";
    changed("holds");
    let result;
    try {
      const r = await requestJson("POST", `/outbox/${encodeURIComponent(id)}/${act}`, act === "edit" ? { text } : undefined);
      if (buildingStale(gen)) return;
      result = await outcome(r, h, act);
    } catch (error) {
      if (buildingStale(gen)) return;
      result = { said: "Could not reach the Building. Nothing was decided." };
    }
    if (buildingStale(gen)) return;
    v.busy = null;
    v.note = result.said;
    if (result.gone) {
      v.gone.add(id);
      v.holds = v.holds.filter(x => x.id !== id);
      // The agent's next message in that loca is first in line now (the
      // server's rule), until the next read says so too.
      const next = v.holds.find(x => x.agent_principal === h.agent_principal && x.room === h.room);
      if (h.head && next && !next.head) v.holds = v.holds.map(x => x === next ? { ...x, head: true } : x);
      if (v.editing?.id === id) v.editing = null;
      if (v.asking === id) v.asking = null;
    } else {
      v.notes.set(id, result.said);
    }
    changed("holds");
    load();
  }

  function startEdit(id) {
    const h = hold(id);
    if (!h || !h.head || current().busy !== null) return;
    const v = current();
    v.editing = { id, draft: h.text || "" };
    v.asking = null;
    changed("holds");
  }
  function draft(id, text) {
    const v = current();
    if (v.editing?.id === id) v.editing.draft = text;
  }
  function cancelEdit() { current().editing = null; changed("holds"); }
  function askDiscard(id) {
    const v = current();
    if (v.busy !== null) return;
    v.asking = id;
    v.editing = null;
    changed("holds");
  }
  function keep() { current().asking = null; changed("holds"); }

  // ---- a loca's waiting lines ----
  function roomLines(room) {
    const v = current();
    if (!v.lines.has(room)) v.lines.set(room, new Map());
    return v.lines.get(room);
  }
  function applyLine(room, line) {
    const lines = roomLines(room);
    if (line.state === "waiting") lines.set(line.id, line);
    else lines.delete(line.id);
  }
  // An `outbox` frame in the loca on screen: `waiting` draws its line,
  // `sent` and `dropped` take it away. The list is read again only by the
  // person the line names as approver.
  function onFrame(f) {
    const room = state.room;
    const line = f?.line;
    if (!line || !room) return;
    const v = current();
    applyLine(room, line);
    v.lineReads.get(room)?.push(line);
    changed("lines", line);
    if (approves(line) && v.status !== "none") load();
  }
  function approves(line) { return !!line.approver && line.approver === state.name; }

  // The lines of a loca on every (re)connect (GET /rooms/{id}/outbox): frames
  // missed while away are not sent again. The answer replaces what is drawn
  // only when it comes (a failed read keeps the lines, and a reconnect does
  // not flicker); a frame heard while the read runs is applied after it.
  // Entering another loca clears its old lines at once (loca-view below).
  async function loadLines(room) {
    const v = current();
    const gen = v.gen;
    const heard = [];
    v.lineReads.set(room, heard);
    try {
      const r = await requestJson("GET", `/rooms/${encodeURIComponent(room)}/outbox`);
      if (buildingStale(gen)) return;
      if (!r.ok) {
        if (r.status !== 404) console.warn(`outbox: a loca's waiting lines could not be read (${r.status})`);
        return;
      }
      const body = await r.json();
      if (buildingStale(gen) || v.lineReads.get(room) !== heard) return;
      const lines = roomLines(room);
      lines.clear();
      for (const line of body.lines || []) lines.set(line.id, { ...line, state: "waiting" });
      for (const line of heard) applyLine(room, line);
    } catch (error) {
      if (!buildingStale(gen)) console.warn("outbox: a loca's waiting lines could not be read", error);
    } finally {
      if (!buildingStale(gen) && v.lineReads.get(room) === heard) v.lineReads.delete(room);
      if (!buildingStale(gen)) changed("lines");
    }
  }
  function linesOf(room) {
    const lines = current().lines.get(room);
    return lines ? [...lines.values()].sort((a, b) => a.since - b.since || a.id - b.id) : [];
  }

  // ---- an agent's policy ----
  // `{view}` for an agent whose policy this viewer may read, `{none}` when
  // it may not (403) or it is no agent (404), `{error}` otherwise.
  async function readPolicy(agent) {
    const gen = state.buildingGen;
    const r = await requestJson("GET", `/people/${encodeURIComponent(agent)}/outbox-policy`);
    if (buildingStale(gen)) return { none: true };
    if (r.status === 403 || r.status === 404 || r.status === 401) return { none: true };
    if (!r.ok) {
      console.warn(`outbox: an agent's policy could not be read (${r.status})`);
      return { error: true };
    }
    return { view: remember(agent, await r.json()) };
  }
  function remember(agent, policy) {
    return { ...policy, agent, mine: policy?.you_approve === true, available: policy?.available !== false };
  }
  // A held file's bytes, for the approver before deciding (GET
  // /outbox/{hold}/attachments/{file}): an object URL of the type the page
  // states, which the caller revokes (chat.js openAttachment).
  async function fileBlob(holdId, fileId, mime) {
    const r = await requestBytes(`/outbox/${encodeURIComponent(holdId)}/attachments/${encodeURIComponent(fileId)}`);
    current().fileRefused = r.ok ? 0 : r.status;
    if (!r.ok) throw new Error(`held file ${r.status}`);
    const bytes = await r.blob();
    return URL.createObjectURL(new Blob([bytes], { type: attachmentBlobType(mime ?? bytes.type) }));
  }

  // What a file that did not open says (chat.js openAttachment's `report`):
  // a hold decided meanwhile no longer keeps its files.
  function fileNotOpened(a) {
    return (said) => {
      const v = current();
      v.note = [404, 409, 410].includes(v.fileRefused) ? "That message was decided; its files are no longer held."
        : /blocked/.test(said) ? `${said.charAt(0).toUpperCase()}${said.slice(1)}.`
          : `Could not open ${a.name || "the file"}. Try again.`;
      changed("holds");
    };
  }
  // One sentence for the section, as when the notice opened it and nothing waits.
  function say(text) { current().note = text; changed("holds"); }

  // What the painters draw.
  function describe() {
    const v = current();
    return {
      status: v.status, holds: v.holds, busy: v.busy, editing: v.editing, asking: v.asking,
      note: v.note, notes: v.notes, count: v.holds.length, shown: v.shown,
    };
  }
  // The list on screen, or not: a sentence about the last decision is kept
  // only while it is.
  function setShown(on) {
    const v = current();
    if (v.shown && !on) v.note = "";
    if (v.shown !== on) { v.shown = on; plan(); }
  }

  // The approver's notice "Outbox: @agent waits" (`action: "outbox"`).
  function isNotice(notice) { return notice?.action === "outbox"; }

  // The one loop that reads the list again; `every` is when it reads next.
  let tick = null;
  let every = 0;
  function plan() {
    const v = current();
    const next = OUTBOX_READ.pollEvery(v.holds, v.shown, document.hidden);
    if (tick && next === every) return;
    clearTimeout(tick);
    every = next;
    tick = setTimeout(() => {
      tick = null;
      const now = current();
      if (!document.hidden && now.status !== "none" && now.status !== "idle" && (now.shown || now.status === "error")) load();
      plan();
    }, every);
  }
  // How often the list is read now, for the specs.
  function readsEvery() { return every; }
  document.addEventListener("visibilitychange", plan);
  document.addEventListener("loca-notices", (e) => { if ((e.detail || []).some(isNotice)) load(); });
  // Signed in (the locas are listed): the count is known from the start.
  document.addEventListener("loca-rooms", () => { if (current().status === "idle") load(); });
  // Entering a loca: its old lines go now, and its lines come with its history.
  document.addEventListener("loca-view", (e) => {
    const v = current();
    const room = e.detail?.room || null;
    if (room === v.room) return;
    v.room = room;
    if (room) { roomLines(room).clear(); changed("lines"); }
  });
  document.addEventListener("loca-history", (e) => { if (e.detail?.room) loadLines(e.detail.room); });
  document.addEventListener("loca-building-cleared", () => { view = fresh(); reading = null; changed("holds"); changed("lines"); });

  return {
    load, describe, decide, startEdit, draft, cancelEdit, askDiscard, keep, isNotice,
    onFrame, linesOf, readPolicy, setShown, fileBlob, fileNotOpened, say, readsEvery,
  };
})();
