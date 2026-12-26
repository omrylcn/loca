"use strict";
// A Meeting's transcript in the browser: its state, the Text tab's lines, Strike, the end line's Text and Summarize, the read-only view.
//
// The server turns a meeting's speech into lines when a person turns the
// transcript on; this file keeps what the page was told: the roster's
// `transcript` (on, paused, who is left out, what still waits for the
// transcriber to confirm, whether a transcriber is there), the lines of `meeting_text`, and what GET /rooms/:id/transcript
// reads for a Text tab opened late or a meeting that has ended. It says what
// is true (view(), page()); meetingpanel.js paints it, and meeting.js routes
// the frames and sends the two frames a press asks for. Striking one's own
// line and asking an agent to summarize go over REST, as the person's own.
// Nothing is kept beyond this page. The contract: docs/protocol.md
// "Meetings" ("Transcript", "Reading the text", "The line").

const locaMeetingText = (() => {
  const STRIKE_MS = 24 * 3600e3, WARN_MS = 8000, PAGE = 500, PAGES = 400;
  const KINDS = ["said", "gap", "on", "paused", "resumed", "agent_in", "agent_out"];
  const KEPT = "Text is kept in this loca for 30 days for everyone in it (people seated later too), and the Master and Smasters read it as they read messages; "
    + "backups hold it until they roll over. Agents in the meeting read it and keep what they read; a summary is an ordinary message. Sound is never kept.";
  const REFUSED = {
    off: "There is no transcript to change: it is switched off in this loca, or nobody has turned it on yet.",
    unavailable: "The transcriber is not available now. Try again later.",
    not_seated: "Join the meeting to change its transcript.",
    rate: "Wait a moment, then try again.",
  };
  const GAP_WHY = { busy: "transcriber busy", down: "transcriber unavailable", refused: "the transcriber refused it",
    media: "the sound was interrupted", restart: "the server restarted",
    echo: "it sounded like an agent's answer read aloud" };
  const FENCED = "The Transcript extension is off in this loca. Its text is kept, and shows again when it is turned back on.";
  // rooms: by loca, the meeting the page last heard of there (its start, state and lines).
  const rooms = new Map();
  // tab: People or Text in the panel. shown: the read-only view. asked: a Summarize on its way, by meeting.
  let tab = "people", warning = null, shown = null, refreshing = false;
  const asked = new Map();
  // meeting.js paints the panel and hands its paint over as it loads
  // (paintWith). Until then there is no meeting to paint: a sign-in that
  // runs while the later scripts still load may clear this part early.
  let refresh = () => {};
  // Many messages at once (a history) ask for one paint.
  function refreshSoon() {
    if (refreshing) return;
    refreshing = true;
    setTimeout(() => { refreshing = false; refresh(); }, 0);
  }

  // ---- What the page was told -------------------------------------------
  function fresh(started) {
    return { started, known: false, state: "off", by: "", leftOut: [], leavingOut: [], pausing: false, transcriber: "down", lines: new Map(), cursor: 0,
      read: false, reading: false, error: "" };
  }
  // The meeting of a loca: a new start is a new meeting, and the old one's lines go.
  function store(room, started) {
    let s = rooms.get(room);
    if (!s || (started && s.started && s.started !== started)) { s = fresh(started); rooms.set(room, s); }
    if (!s.started) s.started = started;
    return s;
  }
  // A line as the contract gives it; anything else is left out.
  function clean(l) {
    if (!l || !Number.isInteger(l.id) || l.id <= 0 || !KINDS.includes(l.kind)) return null;
    return { id: l.id, kind: l.kind, principal_id: typeof l.principal_id === "string" ? l.principal_id : "",
      name: typeof l.name === "string" ? l.name.slice(0, 64) : "", from: Number(l.from) || 0, to: Number(l.to) || Number(l.from) || 0,
      text: l.struck === true ? "" : String(l.text || "").slice(0, 4000), struck: l.struck === true,
      named: Array.isArray(l.named) ? l.named.filter(n => typeof n === "string" && n).slice(0, 3) : [] };
  }
  function merge(s, lines) {
    for (const raw of Array.isArray(lines) ? lines : []) { const l = clean(raw); if (l) s.lines.set(l.id, l); }
  }
  // The roster's `transcript`. `seated`: this page sits in that meeting, and
  // hears the transcript's tone when it turns on (not when it was already on).
  function roster(room, t, started, seated) {
    if (typeof room !== "string") return;
    const s = store(room, started);
    const before = s.state, knew = s.known;
    s.state = ["on", "paused"].includes(t?.state) ? t.state : "off";
    s.by = typeof t?.by === "string" ? t.by.slice(0, 64) : "";
    s.leftOut = Array.isArray(t?.left_out) ? t.left_out.filter(id => typeof id === "string") : [];
    // Asked, not confirmed by the transcriber yet: never shown as done.
    s.leavingOut = Array.isArray(t?.leaving_out) ? t.leaving_out.filter(id => typeof id === "string") : [];
    s.pausing = t?.pausing === true;
    s.transcriber = ["up", "busy", "down"].includes(t?.transcriber) ? t.transcriber : "down";
    s.known = true;
    if (seated && knew && before !== "on" && s.state === "on") callTones.play("transcript");
  }
  // `meeting_text`: new lines of a meeting, or a struck one again.
  function heard(frame) {
    if (typeof frame?.room !== "string") return;
    merge(store(frame.room, Number(frame.started_at) || 0), frame.lines);
  }
  // The audio channel came back: what was said while it was gone is read again when Text is open.
  function reconnected() { for (const s of rooms.values()) { s.read = false; s.error = ""; } }
  function note(text) {
    const said = warning = { text };
    setTimeout(() => { if (warning === said) { warning = null; refresh(); } }, WARN_MS);
  }
  const refused = code => note(REFUSED[code] || "The meeting refused that.");

  // ---- Reading the stored text -----------------------------------------
  const path = (room, query) => `/rooms/${encodeURIComponent(room)}/transcript?${query}`;
  // Pages of one meeting's lines after `into.cursor`, into `into`; its `read` is true once all came.
  async function readInto(into, room) {
    if (into.reading || !into.started) return;
    into.reading = true; into.error = "";
    try {
      for (let n = 0; n < PAGES; n += 1) {
        const r = await requestJson("GET", path(room, `meeting=${into.started}&after=${into.cursor}&limit=${PAGE}`));
        if (!r.ok) { into.error = r.status === 403 ? FENCED : "The transcript could not be read now."; break; }
        const body = await r.json();
        merge(into, body.lines);
        into.cursor = Math.max(into.cursor, Number(body.cursor) || 0);
        if (Number(body.keep_until)) into.keepUntil = Number(body.keep_until);
        if (!body.more) { into.read = true; break; }
      }
    } catch { into.error = "The transcript could not be read now."; }
    into.reading = false;
    refresh();
  }

  // ---- The lines as they are shown -------------------------------------
  const fmt = ts => (ts ? fmtTime(ts) : "");
  function eventText(l, agents) {
    const who = l.name ? `@${l.name}` : "someone";
    if (l.kind === "on") return `Transcript turned on by ${who}`;
    if (l.kind === "resumed") return `Resumed by ${who}`;
    if (l.kind === "paused") {
      if (l.principal_id) return `Paused by ${who}`;
      return l.text === "extension_off" ? "Transcript switched off for this loca" : l.text === "restart" ? "Paused: the server restarted; anyone may resume" : "Paused";
    }
    if (l.kind === "agent_in") { const by = agents.find(a => a.name === l.name)?.added_by; return by ? `@${by} added ${who}` : `${who} was added`; }
    if (l.kind === "agent_out") return `${who} left`;
    return `${fmt(l.from)}–${fmt(l.to)} ${l.name ? `@${l.name} ` : ""}not transcribed (${GAP_WHY[l.text] || "no reason given"})`;
  }
  // Sorted by when it was said (two seats' lines may come out of order), then by id.
  function linesOf(s, { agents = [], strike = false } = {}) {
    const me = state.principalId, now = Date.now();
    return [...s.lines.values()].sort((a, b) => a.from - b.from || a.id - b.id).map(l => ({
      id: l.id, at: fmt(l.from), iso: l.from ? new Date(l.from).toISOString() : "",
      kind: l.kind === "said" ? "said" : l.kind === "gap" ? "gap" : "event",
      name: l.name, text: l.kind === "said" ? l.text : eventText(l, agents), struck: l.struck, named: l.kind === "said" ? l.named : [],
      strike: strike && l.kind === "said" && !l.struck && !!me && l.principal_id === me && now - l.to < STRIKE_MS,
    }));
  }

  // ---- What the panel shows ---------------------------------------------
  // `agents`: the roster's; `seated`: this person holds a seat in the meeting.
  function view(room, seated, agents) {
    const s = rooms.get(room);
    if (!s) return { banner: null, tabs: false, tab: "people", lines: [], empty: "", leftOut: [], reads: false, warning: warning?.text || "" };
    const mine = ids => !!state.principalId && ids.includes(state.principalId);
    const out = mine(s.leftOut);
    const me = !seated ? [] : mine(s.leavingOut) ? [{ press: "leaveOut", arg: "out", label: "Leaving you out…", pending: true }]
      : [{ press: "leaveOut", arg: out ? "in" : "out", label: out ? "Put me back" : "Leave me out" }];
    const pause = s.pausing ? { press: "transcript", arg: "off", label: "Pausing…", pending: true } : { press: "transcript", arg: "off", label: "Pause" };
    let banner = null;
    if (s.state === "off") {
      if (seated && extensionOn("transcript") && s.transcriber !== "down") banner = { kind: "off", title: "Transcript", by: "off", acts: [{ press: "transcript", arg: "on", label: "Turn on transcript" }] };
    } else if (s.state === "on") {
      banner = { kind: "on", title: "Transcript on", by: s.by ? `turned on by @${s.by}` : "",
        note: s.transcriber === "down" ? "Paused: the transcriber is unavailable. It goes on by itself when it is back." : "", body: KEPT,
        acts: seated ? [pause, ...me] : [] };
    } else {
      const last = [...s.lines.values()].filter(l => l.kind === "paused").sort((a, b) => b.id - a.id)[0];
      const why = s.by ? `by @${s.by}` : last?.text === "extension_off" ? "switched off for this loca" : last?.text === "restart" ? "the server restarted; anyone may resume" : "";
      banner = { kind: "paused", title: "Transcript paused", by: why, body: KEPT,
        acts: seated ? [...(extensionOn("transcript") ? [{ press: "transcript", arg: "on", label: "Resume" }] : []), ...me] : [] };
    }
    const tabs = s.state !== "off" || s.lines.size > 0;
    const showing = tabs ? tab : "people";
    if (showing === "text" && !s.read && !s.reading && !s.error) queueMicrotask(() => readInto(s, room));
    const lines = showing === "text" ? linesOf(s, { agents, strike: seated }) : [];
    return {
      banner, tabs, tab: showing, lines, warning: warning?.text || "",
      empty: lines.length ? "" : s.reading ? "Reading the transcript…" : s.error || "Nothing is written yet. Lines come about a second after someone stops speaking.",
      leftOut: s.leftOut, reads: s.state !== "off",
    };
  }

  // ---- The end line: Text, Summarize, and the summary under it -----------
  const caretaker = name => (state.locaAgents || []).includes(name);
  // The loca's agents, as this page knows them, for Summarize's picker.
  function pickable() {
    if (!state.session) return [];
    const connected = (state.members || []).filter(m => m.type === "agent" && m.name && !caretaker(m.name))
      .map(m => ({ name: m.name, id: m.principal_id || "", away: !!m.runtime_stale }));
    const away = (state.seatedAway || []).filter(p => p.kind === "agent" && p.name && !caretaker(p.name) && !connected.some(m => m.name === p.name))
      .map(p => ({ name: p.name, id: p.principal_id || "", away: true }));
    return [...connected, ...away].sort((a, b) => a.name.localeCompare(b.name));
  }
  const endLineOf = started => state.msgs.find(m => m.kind === "call" && Number(m.meeting) === started);
  // Under each end line with a transcript: the newest Summarize of its meeting (the server marks it `summarize`), and where its answer is.
  function summaries() {
    const out = {}, lines = state.msgs.filter(m => m.kind === "call" && Number(m.meeting) > 0);
    if (!lines.length) return out;
    const held = state.room ? outbox.linesOf(state.room) : [];
    for (const line of lines) {
      const started = Number(line.meeting);
      const asks = state.msgs.filter(m => m.summarize === true && Number(m.meeting) === started);
      const answered = asks.map(a => ({ ask: a, reply: state.msgs.find(r => r.sender_type === "agent" && Number(r.reply_to) === Number(a.id)) })).filter(x => x.reply).at(-1);
      const pending = asked.get(started);
      if (answered) { out[started] = { state: "done", agent: answered.reply.sender, id: Number(answered.reply.id) }; continue; }
      const ask = asks.at(-1);
      const waiting = ask && held.find(l => Number(l.reply_to) === Number(ask.id));
      if (waiting) out[started] = { state: "held", agent: waiting.agent, approver: waiting.approver || "" };
      else if (ask) out[started] = { state: "asked", agent: ask.target };
      else if (pending) out[started] = { state: pending.error ? "error" : "asked", agent: pending.agent, error: pending.error };
    }
    return out;
  }
  async function summarize(arg) {
    const [startedText, name] = String(arg || "").split(" ");
    const started = Number(startedText), line = endLineOf(started), room = state.room;
    if (!line || !name || !room) return;
    asked.set(started, { agent: name, error: "" });
    refresh();
    const range = `${fmt(started)}–${fmt(Number(line.ts) || Date.now())}`;
    const opId = globalThis.crypto?.randomUUID?.() || `sum-${Date.now()}-${Math.random().toString(16).slice(2)}`;
    let why = "";
    const sent = await deliverPost(room, { sender: state.name, sender_type: "user", target: name, text: `@${name} please summarize the meeting of ${range}`,
      reply_to: null, op_id: opId, meeting: started }, state.buildingGen, error => { why = error; });
    if (!sent.posted) asked.set(started, { agent: name, error: why || "The request was not sent." });
    refresh();
  }

  // ---- The read-only view of an ended meeting's text ---------------------
  function open(arg) {
    const started = Number(arg), line = endLineOf(started);
    if (!started || !state.room) return;
    shown = { ...fresh(started), room: state.room, line: line ? { text: String(line.text || ""), ts: Number(line.ts) || 0 } : null, keepUntil: 0 };
    readInto(shown, shown.room);
    refresh();
  }
  function viewOf() {
    const v = shown;
    if (!v) return null;
    const lines = linesOf(v);
    const keep = v.keepUntil ? new Date(v.keepUntil).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" }) : "";
    return { started: v.started, room: locaName(v.room), lines,
      meta: v.line ? `${v.line.text}${v.line.ts ? ` · ended ${fmt(v.line.ts)}` : ""}` : "",
      keep: keep ? `Read-only · deleted on ${keep}` : "Read-only",
      empty: lines.length ? "" : v.reading ? "Reading the transcript…" : v.error || (v.read ? "Nothing was written in this meeting." : "") };
  }
  function page() {
    return { view: viewOf(), summaries: summaries(), agents: pickable() };
  }

  // ---- Strike: one's own line, within a day --------------------------
  async function strike(arg) {
    const id = Number(arg);
    const entry = [...rooms.entries()].find(([, s]) => s.lines.has(id));
    if (!entry) return;
    const [room, s] = entry;
    try {
      const r = await requestJson("DELETE", path(room, `line=${id}`));
      if (r.ok) merge(s, [(await r.json()).line]);
      else note(r.status === 403 ? "Only your own words, within a day, can be removed." : "The line could not be removed now.");
    } catch { note("The line could not be removed now."); }
    refresh();
  }

  // A press from the panel or the feed: true when it was this file's.
  function press(name, arg) {
    if (name === "textTab") { tab = arg === "text" ? "text" : "people"; refresh(); return true; }
    if (name === "strike") { strike(arg); return true; }
    if (name === "textView") { open(arg); return true; }
    if (name === "textViewClose") { shown = null; refresh(); return true; }
    if (name === "summarize") { summarize(arg); return true; }
    if (name === "openSummary") { if (state.tab !== "chat") switchTab("chat"); gotoMsg(Number(arg)); return true; }
    return false;
  }
  function clear() { rooms.clear(); asked.clear(); shown = null; warning = null; tab = "people"; refresh(); }
  for (const kind of ["loca-message", "loca-history", "loca-outbox"]) document.addEventListener(kind, refreshSoon);
  for (const kind of ["loca-building-cleared", "loca-locked"]) document.addEventListener(kind, clear);
  // Another loca on screen: the view of this one's text closes.
  document.addEventListener("loca-view", () => { if (shown && shown.room !== state.room) { shown = null; refresh(); } });
  document.addEventListener("loca-meeting", () => { if (!locaMeeting.seated()) tab = "people"; });
  return { roster, heard, reconnected, refused, view, page, press, paintWith: paint => { refresh = paint; } };
})();
