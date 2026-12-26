"use strict";
// The routines of the loca on screen: read, declared, changed, paused, deleted and marked done; it draws nothing.
//
// A routine is a job that repeats every week or month, with one owner
// (docs/protocol.md "Routines"). routinesview.js draws the Routines tab and
// routineform.js the form; this file says what changed with a
// `loca-routines` event. While the extension is on, the list is read
// (GET /rooms/{id}/routines) when the loca is entered, when the tab opens and
// on a reconnect; `routine` and `routine_removed` frames keep it live after
// that. Whether a period is due or overdue moves with the clock alone, so the
// list is read again when the next one can move: a due time, 24 h after it,
// 48 h after it (the Operator hears then), or midnight in a routine's own UTC
// offset.
//
// Every routine carries `rev`: an older one than the one held is dropped,
// whichever of a frame and an answer comes first. A frame goes to everyone,
// so it never says who may press Done: that is worked out here from the owner
// and `can_manage`. The server decides either way.

const routines = (() => {
  const DAY_MS = 86400000;
  const fresh = room => ({
    gen: state.buildingGen, room, status: "idle", error: "", canManage: false, byId: new Map(), people: new Map(),
    gone: new Set(), asked: new Set(), sending: new Set(), reading: false, again: false, turn: 0, wasClosed: false,
  });
  let model = fresh(null);
  let timer = null;

  function current() {
    if (model.gen !== state.buildingGen || model.room !== (state.room || null)) {
      clearTimeout(timer);
      model = fresh(state.room || null);
    }
    return model;
  }
  function changed(what) {
    document.dispatchEvent(new CustomEvent("loca-routines", { detail: { what } }));
  }
  function path(room, rest = "") {
    return `/rooms/${encodeURIComponent(room)}/routines${rest}`;
  }
  function on() {
    return !!state.room && extensionOn("routines");
  }

  // ---- what is held ------------------------------------------------------
  function keep(m, routine) {
    const id = Number(routine?.id);
    if (!id || routine.room !== m.room || m.gone.has(id)) return;
    const held = m.byId.get(id);
    if (held && Number(routine.rev || 0) < Number(held.routine.rev || 0)) return;
    m.byId.set(id, { routine, turn: ++m.turn });
  }
  function forget(m, id) {
    m.gone.add(Number(id));
    m.byId.delete(Number(id));
  }

  // Who a routine names: what the page knows of that principal, else the
  // name the list's answer gave. Null: nobody here can say.
  function person(id) {
    const known = personIdentityById(id);
    const listed = current().people.get(id);
    if (!known && !listed) return null;
    const type = known?.kind || listed?.kind;
    return { id, name: known?.display_name || listed.name, kind: type === "agent" ? "agent" : "person",
      left: listed?.seated === false };
  }
  // Those who may own a routine or be reminded, people first, by name (the
  // answer lists them all to whoever may manage routines).
  function candidates() {
    return [...current().people.values()].filter(p => p.seated !== false).map(p => person(p.principal_id))
      .sort((a, b) => b.kind.localeCompare(a.kind) || a.name.localeCompare(b.name));
  }
  function namedIn(routine) {
    return [routine.owner, ...(routine.watchers || []), routine.period?.done_by, ...(routine.history || []).map(p => p.done_by)].filter(Boolean);
  }

  // ---- reading -----------------------------------------------------------
  // Resolves to whether the list was read. One read at a time; asked again
  // meanwhile, it reads once more after.
  async function load() {
    const m = current();
    if (!on()) return false;
    if (m.reading) { m.again = true; return false; }
    m.reading = true;
    m.again = false;
    m.wasClosed = closed();
    const since = m.turn;
    if (m.status !== "ready") { m.status = "loading"; changed("status"); }
    let answer = null;
    let why = "The server did not answer.";
    try {
      const response = await requestJson("GET", path(m.room));
      if (response.ok) answer = await response.json();
      else why = await refusal(response);
    } catch (e) {
      answer = null; // `why` says it
    }
    m.reading = false;
    if (current() !== m) return false;
    if (!Array.isArray(answer?.routines)) {
      m.status = m.status === "ready" ? "ready" : "failed";
      m.error = why;
      changed("status");
      return false;
    }
    m.status = "ready";
    m.error = "";
    m.canManage = answer.can_manage === true;
    if (Array.isArray(answer.people)) m.people = new Map(answer.people.map(p => [p.principal_id, p]));
    // What a frame brought while this was on its way is newer than the list.
    const listed = new Set(answer.routines.map(r => Number(r.id)));
    for (const [id, held] of m.byId) if (!listed.has(id) && held.turn <= since) m.byId.delete(id);
    for (const routine of answer.routines) keep(m, routine);
    changed("list");
    wake(m);
    if (m.again) load();
    return true;
  }

  // The next moment the clock alone can change a state.
  function nextTurn(m, now = Date.now()) {
    const moments = [];
    for (const { routine } of m.byId.values()) {
      if (routine.paused) continue;
      const offset = Number(routine.utc_offset_min || 0) * 60000;
      moments.push((Math.floor((now + offset) / DAY_MS) + 1) * DAY_MS - offset);
      for (const due of [routine.period?.due_at, routine.next_due_at].map(Number).filter(Boolean)) moments.push(due, due + DAY_MS, due + 2 * DAY_MS);
    }
    return Math.min(...moments.filter(ms => ms > now));
  }
  function wake(m) {
    clearTimeout(timer);
    const at = nextTurn(m);
    if (!on() || !Number.isFinite(at)) return;
    timer = setTimeout(() => { if (current() === m && on()) load(); }, at - Date.now() + 1000);
  }

  // A name nobody here can say is asked for once, with the list.
  function askNames(m, routine) {
    const unknown = namedIn(routine).filter(id => !m.asked.has(id) && !person(id));
    if (!unknown.length) return;
    unknown.forEach(id => m.asked.add(id));
    load();
  }
  function onFrame(f) {
    const m = current();
    if (m.status === "idle") return; // the list has not been asked for yet
    if (f.t === "routine_removed") {
      forget(m, f.id);
    } else {
      keep(m, f.routine);
      if (f.routine?.room === m.room) askNames(m, f.routine);
    }
    changed("frame");
    wake(m);
  }

  // ---- changing ----------------------------------------------------------
  // The server's sentence for a refused request, or a plain one.
  async function refusal(response) {
    const said = (await response.text().catch(() => "")).trim();
    return said || `The server refused it (HTTP ${response.status}).`;
  }
  // One request for `key` at a time, sent once and never again on its own.
  // Resolves to "" when the server took it, else the reason; `took` is given
  // the routine it answered with.
  async function send(key, method, rest, body, unsure, took) {
    const m = current();
    if (m.sending.has(key)) return "";
    m.sending.add(key);
    changed("sending");
    let response = null;
    let why = "";
    try {
      response = await requestJson(method, path(m.room, rest), body);
      if (!response.ok) why = await refusal(response);
      else if (response.status !== 204) {
        const routine = await response.json();
        keep(m, routine);
        took?.(routine);
      }
    } catch (e) {
      why = unsure;
    }
    m.sending.delete(key);
    if (current() !== m) return "";
    changed("sent");
    wake(m);
    return why;
  }
  function create(asked, took) {
    return send("new", "POST", "", asked, "The server did not answer. Look at the list before trying again: the routine may be there.", took);
  }
  function edit(id, asked, took) {
    return send(Number(id), "PATCH", `/${Number(id)}`, asked, "The server did not answer. Your change may not be saved; try again.", took);
  }
  function done(id, note) {
    const period = get(id)?.period;
    const asked = { ...(period ? { period: period.key } : {}), ...(note ? { note } : {}) };
    return send(Number(id), "POST", `/${Number(id)}/done`, asked, "The server did not answer. It may not be marked done; try again.");
  }
  function undone(id) {
    const period = get(id)?.period;
    return send(Number(id), "POST", `/${Number(id)}/undone`, period ? { period: period.key } : {},
      "The server did not answer. It may still be marked done; try again.");
  }
  async function remove(id) {
    const m = current();
    const why = await send(Number(id), "DELETE", `/${Number(id)}`, undefined, "The server did not answer. The routine may still be there; try again.");
    if (!why && current() === m) { forget(m, id); changed("removed"); }
    return why;
  }

  // ---- what the page asks ------------------------------------------------
  function get(id) { return current().byId.get(Number(id))?.routine || null; }
  function sending(id) { return current().sending.has(id); }
  function status() { const m = current(); return { status: m.status, error: m.error }; }
  function closed() { return !!state.settings?.archived; }
  function mayManage() { return current().canManage && !closed(); }
  // Whether this reader may mark the period shown done, or take that back.
  function mayMark(routine) {
    if (routine.paused || closed() || !routine.period) return false;
    return current().canManage || (!!state.principalId && routine.owner === state.principalId);
  }
  function mayFinish(routine) { return mayMark(routine) && routine.period.state !== "done"; }
  function mayUndo(routine) { return mayMark(routine) && routine.period.state === "done"; }
  // Whether this reader is one whom `routine` as it stands now reminds, on the
  // server's own steps (docs/protocol.md "Routines"): its owner once it is due,
  // a watcher once it is overdue, and a day later the loca's Operator, or the
  // Master where there is none.
  function calls(routine) {
    const me = state.principalId;
    const how = stateOf(routine);
    if (!me || (how !== "due" && how !== "overdue")) return false;
    if (routine.owner === me) return true;
    if (how !== "overdue") return false;
    const { appointed, building_master: master } = state.locaOperator || {};
    const late = Date.now() - Number(routine.period.due_at) >= 2 * DAY_MS;
    return (routine.watchers || []).includes(me) || (late && (appointed || master)?.principal_id === me);
  }
  // What needs someone first: overdue, due, upcoming, done, and the paused last.
  // A closed loca's routines have no period: they rest until it is open again.
  const ORDER = ["overdue", "due", "upcoming", "done", "resting", "paused"];
  function stateOf(routine) { return routine.paused ? "paused" : routine.period?.state || "resting"; }
  function list() {
    const due = r => Number(r.period?.due_at || r.next_due_at || 0);
    return [...current().byId.values()].map(held => held.routine)
      .sort((a, b) => ORDER.indexOf(stateOf(a)) - ORDER.indexOf(stateOf(b)) || due(a) - due(b) || a.id - b.id);
  }

  // The tab opened, or its loca's settings came: read the list. Every
  // (re)connect says what happened while away.
  document.addEventListener("loca-view", () => { if (state.tab === "routines" && on()) load(); });
  document.addEventListener("loca-settings", () => {
    const m = current();
    // Closing or opening the loca takes the periods away or brings them back.
    if (on() && (m.status === "idle" || m.wasClosed !== closed())) load();
    else if (m.status !== "idle" && isLocaContextReady("settings") && !on()) model = fresh(m.room);
    changed("settings");
  });
  document.addEventListener("loca-history", () => { if (on() && current().status !== "loading") load(); });
  document.addEventListener("loca-building-cleared", () => { clearTimeout(timer); model = fresh(null); changed("list"); });

  return { load, onFrame, create, edit, done, undone, remove, get, list, sending, status, person, candidates, stateOf, mayManage, mayFinish, mayUndo, calls, closed };
})();
