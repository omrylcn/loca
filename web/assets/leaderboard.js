"use strict";
// The leaderboards of the loca on screen: read, defined, changed, closed, deleted, attempted and withdrawn; it draws nothing.
//
// A leaderboard is a defined piece of work whose attempts carry their
// submitters' own results (docs/protocol.md "Leaderboards").
// leaderboardview.js draws the tab and the forms; this file says what changed
// with a `loca-leaderboard` event. The list is read (GET
// /rooms/{id}/leaderboards) each time the tab is shown, and on a reconnect
// while it is; `leaderboard` and `leaderboard_removed` frames keep it live
// after that. Whoever does not open the tab reads nothing. A board's every
// attempt (its history) is read only when someone opens a participant's row,
// and read again when a frame moves it.
//
// Every board carries `rev`: a frame with an older one than is held is
// dropped, and so is an answer when a frame came while it was on its way;
// otherwise an answer is what the server holds now, also where that is less
// (a database put back from a backup). A frame goes to everyone,
// so it never says whether this reader may take part: that is kept from the
// last answer for this reader, and read again when a frame brings a new
// board or new takers; the server decides either way.

const leaderboards = (() => {
  const fresh = room => ({
    gen: state.buildingGen, room, status: "idle", error: "", canManage: false, you: null, byId: new Map(),
    people: new Map(), takes: new Map(), attempts: new Map(), histories: new Set(), unread: new Map(), gone: new Map(), sending: new Set(),
    reading: false, again: false, turn: 0,
  });
  let model = fresh(null);

  function current() {
    if (model.gen !== state.buildingGen || model.room !== (state.room || null)) model = fresh(state.room || null);
    return model;
  }
  function changed(what) {
    document.dispatchEvent(new CustomEvent("loca-leaderboard", { detail: { what } }));
  }
  function path(room, rest = "") {
    return `/rooms/${encodeURIComponent(room)}/leaderboards${rest}`;
  }
  function on() {
    return !!state.room && extensionOn("leaderboard");
  }
  function showing() {
    return on() && state.tab === "leaderboard";
  }

  // ---- what is held ------------------------------------------------------
  // Keep `board` unless what is held is newer: a higher `rev` that came after
  // `since`, the turn its request left at (a frame has none). `can_take` is
  // this reader's and stays with the board when a frame, which has none,
  // replaces it.
  function keep(m, board, since = -1) {
    const id = Number(board?.id);
    if (!id || board.room !== m.room || (m.gone.get(id) ?? -1) > since) return false;
    const held = m.byId.get(id);
    if (held && held.turn > since && Number(board.rev || 0) < Number(held.board.rev || 0)) return false;
    m.gone.delete(id);
    if (typeof board.can_take === "boolean") m.takes.set(id, board.can_take);
    if (Array.isArray(board.attempts)) m.attempts.set(id, { rev: Number(board.rev || 0), list: board.attempts });
    m.byId.set(id, { board, turn: ++m.turn });
    m.unread.delete(id);
    return true;
  }
  function forget(m, id) {
    m.gone.set(Number(id), ++m.turn);
    m.byId.delete(Number(id));
    m.attempts.delete(Number(id));
  }

  // Someone a board names, by what the page knows, else the list's answer.
  function person(id) {
    const known = personIdentityById(id);
    const listed = current().people.get(id);
    if (!known && !listed) return null;
    const type = known?.kind || listed?.kind;
    return { id, name: known?.display_name || listed.name, kind: type === "agent" ? "agent" : "person", left: listed?.seated === false };
  }
  // Those a board may name as its takers: people first, by name.
  function candidates() {
    return [...current().people.values()].filter(p => p.seated !== false).map(p => person(p.principal_id))
      .sort((a, b) => b.kind.localeCompare(a.kind) || a.name.localeCompare(b.name));
  }

  // ---- reading -----------------------------------------------------------
  async function refusal(response) {
    const said = (await response.text().catch(() => "")).trim();
    return said || `The server refused it (HTTP ${response.status}).`;
  }
  // Resolves to whether the list was read. One read at a time; asked again
  // meanwhile, it reads once more after.
  // [the answer, or null; why there is none].
  async function read(url) {
    try {
      const response = await requestJson("GET", url);
      return response.ok ? [await response.json(), ""] : [null, await refusal(response)];
    } catch (e) {
      return [null, "The server did not answer."];
    }
  }
  async function load() {
    const m = current();
    if (!on()) return false;
    if (m.reading) { m.again = true; return false; }
    m.reading = true;
    m.again = false;
    const since = m.turn;
    if (m.status !== "ready") { m.status = "loading"; changed("status"); }
    const [answer, why] = await read(path(m.room));
    m.reading = false;
    if (current() !== m) return false;
    if (!Array.isArray(answer?.leaderboards)) {
      m.status = m.status === "ready" ? "ready" : "failed";
      m.error = why;
      changed("status");
      return false;
    }
    m.status = "ready";
    m.error = "";
    m.canManage = answer.can_manage === true;
    m.you = answer.you || null;
    if (Array.isArray(answer.people)) m.people = new Map(answer.people.map(p => [p.principal_id, p]));
    // What a frame brought while this was on its way is newer than the list.
    const listed = new Set(answer.leaderboards.map(b => Number(b.id)));
    for (const [id, held] of m.byId) if (!listed.has(id) && held.turn <= since) m.byId.delete(id);
    for (const board of answer.leaderboards) keep(m, board, since);
    changed("list");
    if (m.again) load();
    return true;
  }
  // Read every attempt at board `id` unless they are held as the board
  // stands. An answer older than a frame that came meanwhile is dropped, and
  // the next draw asks again; one that failed is said, and asked again only
  // when someone wants it (`again`) or the board moves.
  async function history(id, again = false) {
    const m = current();
    const key = Number(id);
    const board = get(key);
    if (again) m.unread.delete(key);
    if (!board || m.histories.has(key) || m.unread.has(key)) return;
    if (m.attempts.get(key)?.rev === Number(board.rev || 0)) return;
    m.histories.add(key);
    const since = m.turn;
    const [detail, why] = await read(path(m.room, `/${key}`));
    m.histories.delete(key);
    if (current() !== m) return;
    if (why) m.unread.set(key, why);
    else keep(m, detail, since);
    changed("history");
  }
  function onFrame(f) {
    const m = current();
    if (m.status === "idle") return; // the list has not been asked for yet
    if (f.t === "leaderboard_removed") forget(m, f.id);
    else {
      // Whether this reader may take part is not in a frame: a new board, or
      // new takers, is read again for it.
      const was = get(f.leaderboard?.id);
      const rules = b => JSON.stringify([b?.takers, b?.named]);
      const moved = keep(m, f.leaderboard) && (!m.takes.has(Number(f.leaderboard.id)) || rules(was) !== rules(f.leaderboard));
      if (moved && showing()) load();
    }
    changed("frame");
  }

  // ---- changing ----------------------------------------------------------
  // One request for `key` at a time, sent once and never again on its own.
  // Resolves to "" when the server took it, else the reason.
  async function send(key, method, rest, body, unsure) {
    const m = current();
    if (m.sending.has(key)) return "Another change of it is still being saved. Try again in a moment.";
    m.sending.add(key);
    const since = m.turn;
    changed("sending");
    let why = "";
    try {
      const response = await requestJson(method, path(m.room, rest), body);
      if (!response.ok) why = await refusal(response);
      else if (response.status !== 204) keep(m, await response.json(), since);
    } catch (e) {
      why = unsure;
    }
    m.sending.delete(key);
    if (current() !== m) return "";
    changed("sent");
    return why;
  }
  const create = asked => send("new", "POST", "", asked, "The server did not answer. Look at the list before trying again: the leaderboard may be there.");
  const edit = (id, asked) => send(Number(id), "PATCH", `/${Number(id)}`, asked, "The server did not answer. Your change may not be saved; try again.");
  const submit = (id, asked) => send(Number(id), "POST", `/${Number(id)}/attempts`, asked, "The server did not answer. Look at the table before trying again: your attempt may be in it.");
  const withdraw = (id, attempt) => send(Number(id), "DELETE", `/${Number(id)}/attempts/${Number(attempt)}`, undefined, "The server did not answer. The attempt may still be there; try again.");
  async function remove(id) {
    const m = current();
    const why = await send(Number(id), "DELETE", `/${Number(id)}`, undefined, "The server did not answer. The leaderboard may still be there; try again.");
    if (!why && current() === m) { forget(m, id); changed("removed"); }
    return why;
  }

  // ---- what the page asks ------------------------------------------------
  function get(id) { return current().byId.get(Number(id))?.board || null; }
  function attemptsOf(id) { return current().attempts.get(Number(id))?.list || null; }
  function unread(id) { return current().unread.get(Number(id)) || ""; }
  function sending(id) { return current().sending.has(id); }
  function status() { const m = current(); return { status: m.status, error: m.error }; }
  function closed() { return !!state.settings?.archived; }
  function mayManage() { return current().canManage && !closed(); }
  function mayTake(board) { return !!board.open && !closed() && current().takes.get(Number(board.id)) === true; }
  function me() { return current().you || state.principalId || null; }
  function mayWithdraw(attempt) { return !closed() && (current().canManage || (!!me() && attempt.by === me())); }
  function list() { return [...current().byId.values()].map(held => held.board).sort((a, b) => a.id - b.id); }

  document.addEventListener("loca-view", () => { if (showing()) load(); });
  document.addEventListener("loca-settings", () => {
    const m = current();
    if (showing() && m.status === "idle") load();
    else if (m.status !== "idle" && isLocaContextReady("settings") && !on()) model = fresh(m.room);
    changed("settings");
  });
  document.addEventListener("loca-history", () => { if (showing() && current().status !== "loading") load(); });
  document.addEventListener("loca-building-cleared", () => { model = fresh(null); changed("list"); });

  return { load, history, onFrame, create, edit, submit, withdraw, remove, get, attemptsOf, unread, list, sending, status, person,
    candidates, mayManage, mayTake, mayWithdraw, me, closed };
})();
