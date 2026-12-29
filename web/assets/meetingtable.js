"use strict";
// The agents of a Meeting in the browser: who sits there, Add agent, Ask by voice or typing, the answer card; meetingpanel.js paints it.
//
// An agent in a meeting has no sound and no seat number: it is a row under
// the faces, brought in by a person seated in the meeting (`meeting_agent`)
// and listed by the roster's `agents`. Ask turns the person's words into
// text with the browser's recogniser (recognizer.js), shows them, and posts
// them only on a second press, as the person's own message to the agent
// marked as said in the meeting (`meeting: true`, deliverPost). The answer
// is the agent's message that replies to the Ask, else, after two minutes,
// its newest one since. An answer the agent's Outbox holds shows as waiting
// for its approver, from the loca's wordless line (outbox.js) that names the
// Ask as its `reply_to`, until it is sent or dropped. Nothing here is kept beyond this page.
// meeting.js routes the frames and presses here and asks view() for the
// panel; the contract is docs/protocol.md "Meetings".

const locaMeetingTable = (() => {
  const MAX = 3, WAIT_MS = 120_000, FINISH_MS = 4000, WARN_MS = 8000;
  const NOTICE_KEY = "loca-voice-notice";
  const REFUSED = {
    forbidden: "That agent cannot be added to this meeting.",
    full: `A meeting takes at most ${MAX} agents.`,
    not_seated: "Join the meeting to add or remove an agent.",
    rate: "Wait a moment, then try again.",
  };
  // The Ask on its way (one at a time), each agent's last Ask by loca, and a refusal shown for a while.
  let run = null, warning = null, typers = [];
  const asks = new Map();
  const askKey = (room, id) => `${room}\n${id}`;
  // meeting.js paints the panel and hands its paint over as it loads
  // (paintWith). Until then there is no meeting to paint: a sign-in that
  // runs while the later scripts still load may clear this part early.
  let refresh = () => {};
  const phone = () => !!(navigator.userAgentData?.mobile || /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent)
    || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1));
  const spoken = () => locaRecognizer.secure && locaRecognizer.present && !phone();

  // ---- The roster's agents --------------------------------------------
  // A roster's agents: an Ask or an answer of an agent no longer there goes, and a renamed one is followed.
  function agentsFrom(room, list) {
    const agents = (Array.isArray(list) ? list : []).filter(a => a && typeof a.principal_id === "string" && a.principal_id)
      .slice(0, MAX).map(a => ({ principal_id: a.principal_id, name: String(a.name || ""), added_by: typeof a.added_by === "string" ? a.added_by : "" }));
    if (run?.room === room && !agents.some(a => a.principal_id === run.agent)) cancel({ quiet: true });
    for (const [k, ask] of asks) {
      if (ask.room !== room) continue;
      const agent = agents.find(a => a.principal_id === ask.agent);
      if (agent) ask.name = agent.name; else asks.delete(k);
    }
    return agents;
  }
  function refused(frame, words = REFUSED) {
    const text = words[frame.code] || "The meeting refused that.";
    const shown = warning = { text, at: Date.now() };
    setTimeout(() => { if (warning === shown) { warning = null; refresh(); } }, WARN_MS);
  }

  // ---- Who can be added: the loca's agents, as this page knows them ----
  const muted = name => (state.mod?.muted || []).includes(name);
  const caretaker = name => (state.locaAgents || []).includes(name);
  function menuOf(room, agents) {
    if (room !== state.room) return [];
    const inside = new Set(agents.map(a => a.principal_id));
    const connected = (state.members || []).filter(m => m.type === "agent" && m.principal_id);
    const away = (state.seatedAway || []).filter(p => p.kind === "agent" && p.principal_id && !connected.some(m => m.principal_id === p.principal_id));
    const items = [
      ...connected.map(m => ({ id: m.principal_id, name: m.name, card: personCardById(m.principal_id),
        eligible: !inside.has(m.principal_id) && agents.length < MAX && !muted(m.name) && !caretaker(m.name)
          && personIdentityById(m.principal_id)?.role !== "master_agent" })),
      ...away.map(p => ({ id: p.principal_id, name: p.name, card: personCardById(p.principal_id), eligible: false })),
    ];
    return items.sort((a, b) => a.name.localeCompare(b.name));
  }

  // ---- The answer -------------------------------------------------------
  function arrived({ message }) {
    if (message?.sender_type !== "agent" || !message.id) return;
    for (const ask of asks.values()) {
      if (ask.room !== (message.room || state.room) || Number(message.id) <= ask.since) continue;
      if (message.sender_principal ? message.sender_principal !== ask.agent : message.sender !== ask.name) continue;
      if (Number(message.reply_to) === ask.id && ask.id) ask.reply = message;
      else if (!ask.newest || Number(message.id) > Number(ask.newest.id)) ask.newest = message;
    }
    refresh();
  }
  // ---- An answer the Outbox holds: the agent's wordless line in the loca ----
  // A held line names the message it answers (`reply_to`); one that names none is taken as the answer only if it came within two minutes of the Ask.
  const heldIds = (room, name) => (room === state.room ? outbox.linesOf(room) : []).filter(l => l.agent === name).map(l => l.id);
  function heldNow(ask) {
    const lines = ask.room === state.room ? outbox.linesOf(ask.room) : [];
    const recent = Date.now() - ask.at < WAIT_MS;
    const fresh = recent ? lines.filter(l => l.agent === ask.name && !ask.before.includes(l.id) && !l.reply_to).map(l => l.id) : [];
    const line = (ask.id && lines.find(l => Number(l.reply_to) === ask.id)) || lines.find(l => l.id === Math.max(...fresh));
    if (line) { ask.held = line; ask.dropped = false; }
    else if (ask.held && !heldIds(ask.room, ask.name).includes(ask.held.id)) ask.held = null;
  }
  function outboxChanged(line) {
    for (const ask of asks.values()) {
      if (ask.room !== state.room) continue;
      if (line && line.state !== "waiting" && ask.held?.id === line.id) { ask.held = null; ask.dropped = line.state === "dropped"; continue; }
      heldNow(ask);
    }
    refresh();
  }
  // A part of an answer (`more`): the answer itself is still to come, and may be held.
  const goesOn = message => message.more === true;
  function cardOf(ask) {
    if (!ask) return null;
    if (ask.reply && !goesOn(ask.reply)) return answerCard(ask.reply);
    if (ask.held) return { held: true, name: ask.name, text: `Answered · waiting for @${ask.held.approver}`, ts: Number(ask.held.since || 0) };
    if (ask.dropped) return { held: true, name: ask.name, text: "Answer not sent.", ts: 0 };
    if (ask.reply) return answerCard(ask.reply);
    return Date.now() - ask.at >= WAIT_MS && ask.newest ? answerCard(ask.newest) : null;
  }
  // `checked`: the marks of how it came out of the Outbox (outboxmarks.js).
  const answerCard = m => ({ id: Number(m.id), name: m.sender, text: String(m.text || ""), ts: Number(m.ts || 0),
    checked: { checked_by: m.checked_by, checked_edited: m.checked_edited, checked_model: m.checked_model, checked_advised: m.checked_advised } });
  function stateOf(agent, ask, room) {
    if (ask?.held && (!ask.reply || goesOn(ask.reply))) return `answered · waiting for @${ask.held.approver}`;
    if (room === state.room && typers.includes(agent.name)) return "replying…";
    if (ask && !ask.reply && !ask.newest && !ask.dropped && Date.now() - ask.at < WAIT_MS) return "asked · waiting";
    const member = room === state.room ? (state.members || []).find(m => m.principal_id === agent.principal_id) : null;
    if (room === state.room && (!member || member.runtime_stale)) return "away";
    return "ready";
  }

  // ---- Ask ------------------------------------------------------------
  function ask(room, agent) {
    if (run) { if (run.agent === agent.principal_id) { send(); return; } cancel(); }
    run = { room, agent: agent.principal_id, name: agent.name, typed: !spoken(), phase: "starting", settled: [], heard: "",
      text: "", notice: "", error: "", recognition: null, finishTimer: null };
    if (run.typed) { run.phase = "typing"; refresh(); return; }
    listen(run);
  }
  function listen(r) {
    window.cancelVoiceInput?.();
    if (!window.locaSpeechMemory?.noticeSeen(NOTICE_KEY, state.principalId)) {
      r.notice = `${$("speechServiceNotice")?.textContent || ""} Nothing is sent until you press Send.`.trim();
    }
    const mine = () => run === r;
    try {
      r.recognition = locaRecognizer.open({
        start: () => { if (!mine()) return; window.locaSpeechMemory?.markNotice(NOTICE_KEY, state.principalId); r.phase = "listening"; refresh(); },
        result: ({ finals, interim }) => { if (!mine()) return; r.settled.push(...finals); r.heard = interim; refresh(); },
        error: code => { if (!mine() || code === "aborted") return; r.error = locaRecognizer.errorText(code) || "The browser stopped listening."; },
        end: () => { if (!mine()) return; if (r.phase === "finishing") post(r); else if (r.phase === "listening" || r.phase === "starting") toTyped(r); },
      });
      r.recognition.start();
    } catch { r.error = "This browser could not start listening. Type your question instead."; toTyped(r); return; }
    refresh();
  }
  // Listening stopped by itself (a pause, an error): the words stay, as text to read, change or send; nothing goes.
  function toTyped(r) {
    r.text = [...r.settled, r.heard].join(" ").trim();
    r.settled = []; r.heard = ""; r.typed = true; r.phase = "typing";
    refresh();
  }
  function send() {
    const r = run;
    if (!r || ["sending", "finishing", "stopping"].includes(r.phase)) return;
    if (r.phase === "listening" || r.phase === "starting") {
      if (r.heard && r.recognition?.graceful) {
        r.phase = "finishing";
        r.finishTimer = setTimeout(() => { if (run === r && r.phase === "finishing") post(r); }, FINISH_MS);
        try { r.recognition.stop(); } catch { post(r); }
        refresh();
        return;
      }
      r.phase = "stopping";
      r.recognition?.abort();
    }
    post(r);
  }
  function cancel({ quiet = false } = {}) {
    const r = run;
    if (!r) return;
    run = null;
    clearTimeout(r.finishTimer);
    r.recognition?.abort();
    if (!quiet) refresh();
  }
  async function post(r) {
    clearTimeout(r.finishTimer);
    const was = r.phase;
    r.phase = "sending";
    if (was === "finishing") r.recognition?.abort();
    const words = (r.typed ? r.text : [...r.settled, r.heard].join(" ")).trim();
    if (!words) { r.error = "Nothing to send yet."; r.typed = true; r.phase = "typing"; r.text = ""; refresh(); return; }
    const mention = `@${r.name}`;
    const text = words.toLowerCase().startsWith(mention.toLowerCase()) ? words : `${mention} ${words}`;
    const since = Number(state.lastId || 0), before = heldIds(r.room, r.name);
    r.error = "";
    refresh();
    const opId = globalThis.crypto?.randomUUID?.() || `web-${Date.now()}-${Math.random().toString(16).slice(2)}`;
    let why = "";
    const sent = await deliverPost(r.room, { sender: state.name, sender_type: "user", target: r.name, text, reply_to: null, op_id: opId, meeting: true },
      state.buildingGen, error => { why = error; });
    if (run !== r) return;
    if (!sent.posted) { r.error = why || "The question was not sent."; r.typed = true; r.phase = "typing"; r.text = words; refresh(); return; }
    run = null;
    const id = Number(sent.message?.id || 0);
    const made = { room: r.room, agent: r.agent, name: r.name, id, since: id || since, at: Date.now(), reply: null, newest: null, before, held: null, dropped: false };
    asks.set(askKey(r.room, r.agent), made);
    heldNow(made);
    refresh();
  }
  function askView() {
    const r = run;
    if (!r) return null;
    const status = r.phase === "starting" ? `Starting… speak to @${r.name}` : r.phase === "listening" ? `Listening… speak to @${r.name}`
      : r.phase === "finishing" ? "Finishing… your last words are being written." : r.phase === "sending" ? "Sending…" : `Type to @${r.name}`;
    return { agent: r.agent, name: r.name, typed: r.typed, status, words: [...r.settled, r.heard].join(" ").trim(), text: r.text,
      notice: r.notice, error: r.error, busy: r.phase === "sending" || r.phase === "finishing" };
  }

  // ---- What the panel shows ---------------------------------------------
  // `agents`: the roster's; `seated`: this person holds a seat in the meeting.
  function view(room, agents, seated) {
    const menu = seated ? menuOf(room, agents) : [];
    return {
      shown: agents.length > 0 || menu.length > 0, add: seated && menu.length > 0,
      menu, warning: warning?.text || "",
      rows: agents.map(agent => {
        const last = asks.get(askKey(room, agent.principal_id));
        return { id: agent.principal_id, name: agent.name, card: personCardById(agent.principal_id), state: stateOf(agent, last, room),
          stage: locaMeetingStage.row(agent.principal_id, agent.name, seated), voice: seated ? locaMeetingVoice.row(agent.principal_id, agent.name) : null,
          seated, asking: seated && run?.agent === agent.principal_id, answer: cardOf(last) };
      }),
      ask: askView(), voice: locaMeetingVoice.view(agents, seated),
    };
  }
  // A press from the panel. `meeting`: { room, agents } of the person's seat.
  function press(name, arg, meeting) {
    if (name === "ask") { const agent = meeting.agents.find(a => a.principal_id === arg); if (agent) ask(meeting.room, agent); return; }
    if (name === "askSend") send();
    else if (name === "askCancel") cancel();
    else if (name === "askText" && run?.typed) { run.text = String(arg || "").slice(0, 4000); if (run.error === "Nothing to send yet.") run.error = ""; }
    else if (name === "openAnswer") openAnswer(Number(arg));
  }
  // Where the panel covers the chat (a phone), it folds to its pill first.
  function openAnswer(id) {
    if (matchMedia("(max-width: 600px)").matches) locaMeeting.press("minimize");
    if (state.tab !== "chat") switchTab("chat");
    gotoMsg(id);
  }
  document.addEventListener("loca-message", event => arrived(event.detail));
  document.addEventListener("loca-outbox", event => { if (event.detail?.what === "lines") outboxChanged(event.detail.line); });
  document.addEventListener("loca-typers", event => { typers = Array.isArray(event.detail) ? event.detail : []; refresh(); });
  document.addEventListener("loca-meeting", () => { if (!locaMeeting.seated()) { cancel(); asks.clear(); } });

  // Whether a roster brought an agent in that the one before did not have (everyone in the meeting hears the soft tone).
  const added = (before, after) => after.some(a => !(before || []).some(b => b.principal_id === a.principal_id));
  return { agentsFrom, refused, view, press, added, listening: () => !!run && !run.typed, paintWith: paint => { refresh = paint; } };
})();

// The marks beside a message's time: spoken to an agent (Talk), said in a meeting. Here, not in chat.js, which is at its size ceiling.
const MEETING_MARK = `<span class="spoken meetingsaid" title="Said to the agent in a live meeting"><svg viewBox="0 0 24 24" width="11" height="11" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75"/></svg>said in the meeting</span>`;
// A Summarize (the server's `summarize`, meetingtext.js) asks about a meeting's text; any other message marked `meeting` was said in it.
const SUMMARY_MARK = MEETING_MARK.replace("Said to the agent in a live meeting", "Asks the agent about a meeting's transcript").replace("said in the meeting", "about the meeting");
function messageMarks(m) {
  return (m.voice ? SPOKEN_MARK : "") + (m.summarize === true ? SUMMARY_MARK : m.meeting ? MEETING_MARK : "");
}
