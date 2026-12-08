"use strict";
// Talking to an agent: in a Birebir with an agent, the call panel listens, posts what the person says, and reads the answers aloud.
//
// A talk is not a call (PRINCIPLES "Audio calls"): no sound leaves the
// browser and the server is no peer. The browser's recogniser
// (recognizer.js) writes what the person says; a pause of QUIET_MS after a
// settled phrase posts it as one message marked spoken (docs/protocol.md
// "Spoken"), and the agent's answers are read with the browser's voice in
// the language the person speaks (speech.js locaSpeech.speak). The
// microphone is closed while an answer is read. This file owns the talk's
// state and says what the panel shows (over); audiocall.js hands that to
// callpanel.js, which paints it, and routes the panel's keys here while a
// talk holds the panel (press). One talk per Birebir per browser: a Web
// Lock, which automatic read-aloud asks about too (reads).
const locaTalk = (() => {
  const QUIET_MS = 1500, SILENCE_MS = 20000, FINISH_MS = 4000, MORE_MS = 60000, REOPEN_MS = 300;
  const NOT_STARTED_MS = 15000, ECHO_MS = 5000, ERRORS_WITHIN_MS = 10000, AWAY_MS = 10000;
  const READ_LIMIT = 600;
  // A pause after one of these words is a thought going on: it waits twice as long.
  const CONNECTIVES = new Set(["ve", "ama", "yani", "şey", "and", "but", "so"]);
  const NOTICE_KEY = "loca-voice-notice";
  // A talk going when the page is left (a reload) comes back in this tab if
  // the page is reloaded and back in the same Birebir within RESUME_MS, as
  // it was: muted stays muted, unread stays unread. Once per page load.
  const RESUME_KEY = "loca-talk-resume", RESUME_MS = 20000;
  let resumeDone = false;
  // This tab's resume record. Unavailable storage keeps nothing: the talk
  // then ends with the page, as before.
  const resumeRecord = {
    read() { try { return JSON.parse(sessionStorage.getItem(RESUME_KEY) || "null"); } catch { return null; } },
    keep(record) { try { sessionStorage.setItem(RESUME_KEY, JSON.stringify(record)); return true; } catch { return false; } },
    drop() { try { sessionStorage.removeItem(RESUME_KEY); return true; } catch { return false; } },
  };
  const NOT_READ = "Not read: you spoke again.";
  const HIDDEN = "Paused: this tab is hidden. Press Unmute to talk.";
  const TYPING = "Paused while you type by voice. Press Unmute to talk.";
  const NEEDS_PRESS = "Paused: this browser needs a press each turn. Press Unmute to talk.";
  let talk = null;

  const changed = () => document.dispatchEvent(new CustomEvent("loca-talk"));
  const here = () => (isDm(state.room) ? dmOf(state.room) : null);
  const agentDm = dm => !!dm && dm.peer_kind === "agent";
  const live = t => !!t && talk === t && t.state !== "ended";
  const lockName = room => `loca-talk:${JSON.stringify([state.server, state.principalId, room])}`;
  const voiceTyping = () => !!$("voiceBtn")?.classList.contains("listening");
  // Why this browser cannot talk here, in words the person can act on; ""
  // when it can. The phone is shown either way: pressed, it says this.
  function unavailable() {
    if (!locaRecognizer.secure) return "Talking needs a secure (https) page.";
    if (!locaRecognizer.present) return "This browser cannot turn speech into text. Talk from Chrome or Edge.";
    return "";
  }
  // Without a voice for the language the talk still goes: what is said is
  // sent, and the answers are shown instead of read (as with Their sound off).
  function voiceless() {
    const lang = locaRecognizer.language();
    if (locaSpeech.canSpeak(lang)) return "";
    return `This browser has no ${locaSpeech.languageName(lang)} voice, so the answers are shown here, not read aloud.`;
  }
  function present(t) {
    return (state.members || []).some(p => p.principal_id === t.peer.principal || (!p.principal_id && p.name === t.peer.name));
  }
  function clear(t, ...names) {
    for (const name of names.length ? names : Object.keys(t.timers)) { clearTimeout(t.timers[name]); t.timers[name] = null; }
  }

  // ---- starting and ending ----
  // `resumed`: brought back after a reload, without a press; a browser that
  // wants one for the microphone pauses and asks for it.
  async function start({ resumed = false, held = false, readOut = true } = {}) {
    const dm = here();
    if (!agentDm(dm) || dm.read_only) return;
    if (talk?.room === dm.room && talk.state !== "ended") { changed(); return; }
    stop();
    window.cancelVoiceInput?.();
    const t = {
      room: dm.room, peer: { principal: dm.peer_principal, name: dm.peer },
      state: "starting", why: "", hold: "", settled: [], heard: "", echo: false,
      sent: "", sending: false, unsent: [], lastSent: 0, since: Number(state.lastId || 0),
      held: [], queue: [], handled: new Set(), reading: null, readOut: true, recent: [],
      replying: false, more: false, answered: false, started: false, notStarted: false,
      mic: null, errors: [], quickEnds: 0, release: () => {}, timers: {},
    };
    talk = t;
    if (window.locaAudioCall.busy()) { end(t, "End the audio call before talking to an agent."); return; }
    if (unavailable()) { end(t, unavailable()); return; }
    t.voiceless = voiceless();
    if (t.voiceless || !readOut) t.readOut = false;
    if (resumed && held) t.hold = "Paused. Press Unmute to talk.";
    if (!present(t)) { end(t, `@${t.peer.name} is not connected. Talk again when it is.`); return; }
    const lock = await takeLock(t.room);
    if (!live(t)) { lock.release?.(); return; }
    if (lock.busy) { end(t, `You are already talking to @${t.peer.name} in another tab.`); return; }
    if (lock.error) { end(t, `This browser would not keep the talk to this tab: ${lock.error}`); return; }
    t.release = lock.release;
    // Listening is said only once the microphone opens; an answer or Mute
    // that came while the lock was asked for goes first.
    if (t.state !== "starting") return;
    if (t.hold) { t.state = "paused"; t.why = t.hold; changed(); return; }
    listen(t, !resumed);
  }
  // A page kept in the back/forward cache comes back with its talk object
  // gone: nothing to record then (`persisted`).
  function leave(event) {
    const t = talk;
    if (live(t) && !event?.persisted) {
      resumeRecord.keep({
        server: state.server, principal: state.principalId, room: t.room, at: Date.now(),
        held: !!t.hold, readOut: t.readOut,
      });
    }
    stop();
  }
  const reloaded = () => performance.getEntriesByType?.("navigation")?.[0]?.type === "reload";
  // Back in the same Birebir after a reload: the talk goes on, once.
  function resumeAfterReload() {
    if (talk || resumeDone) return;
    const record = resumeRecord.read();
    if (!record) { resumeDone = true; return; }
    if (!reloaded() || Date.now() - Number(record.at || 0) > RESUME_MS) {
      resumeRecord.drop(); resumeDone = true; return;
    }
    if (state.authStatus !== "authenticated") return;
    if (record.server !== state.server || record.principal !== state.principalId) {
      resumeRecord.drop(); resumeDone = true; return;
    }
    const dm = here();
    if (record.room !== state.room || !agentDm(dm) || !state.session) return;
    if (state.tab !== "chat" || isBuildingView() || document.body.classList.contains("locked")) return;
    if (!(state.members || []).some(p => p.principal_id === dm.peer_principal)) return;
    resumeRecord.drop(); resumeDone = true;
    start({ resumed: true, held: !!record.held, readOut: record.readOut !== false });
  }
  // The lock is held until released, or until the tab closes or crashes.
  // Answers { release }, { busy } (another tab holds it) or { error }.
  function takeLock(room) {
    if (!navigator.locks) return Promise.resolve({ release: () => {} });
    return new Promise(resolve => {
      navigator.locks.request(lockName(room), { ifAvailable: true }, lock => {
        if (!lock) { resolve({ busy: true }); return null; }
        return new Promise(release => resolve({ release }));
      }).catch(error => resolve({ error: String(error?.message || error) }));
    });
  }
  function quiet(t) {
    closeMic(t);
    clear(t);
    if (t.reading) { t.reading = null; locaSpeech.stop(); }
    t.release();
    t.release = () => {};
    keep(t);
  }
  // Words a refused send kept are the person's own and were never sent: when
  // the talk stops (End, leaving, a lock) they go to this Birebir's message
  // box, unsent, with one line saying so; Esc alone discards them. Away
  // from the Birebir they wait, in the order they were said, for the view
  // to be that Birebir's chat again in this sign-in; the line is written
  // once its history has landed, as a return clears the feed.
  const KEPT_LINE = "Talk ended: the words that were not sent are in the message box. Nothing was sent.";
  const kept = new Map();   // room -> { gen, payload, fresh }
  let lineOwed = null;      // the room whose coming history owes KEPT_LINE
  function keep(t) {
    if (!t.unsent.length) return;
    const texts = t.unsent.map(payload => payload.text);
    const earlier = kept.get(t.room);
    kept.set(t.room, earlier && !buildingStale(earlier.gen)
      ? { ...earlier, payload: { ...earlier.payload, text: [earlier.payload.text, ...texts].join("\n") }, fresh: true }
      : { gen: state.buildingGen, payload: { ...t.unsent[0], text: texts.join("\n") }, fresh: texts.length > 1 });
    t.unsent = [];
    giveBack({ room: state.room, tab: state.tab });
  }
  // `view`: the room and tab now on screen ("loca-view"); `view.history`:
  // its feed is being rebuilt, so the line written now is cleared and owed
  // to that history. Otherwise the line stays and nothing is owed.
  function giveBack(view) {
    for (const [room, words] of kept) if (buildingStale(words.gen)) kept.delete(room);
    if (lineOwed !== view.room) lineOwed = null;
    const words = kept.get(view.room);
    if (!words || view.room !== state.room || view.tab !== "chat" || document.body.classList.contains("locked")) return;
    kept.delete(view.room);
    restoreSendDraft(view.room, words.payload, KEPT_LINE, { newOperation: words.fresh });
    lineOwed = view.history ? view.room : null;
  }
  function historyLanded({ room }) {
    if (lineOwed !== room) return;
    lineOwed = null;
    const written = [...$("feed").querySelectorAll(".sysline")].some(line => line.textContent === KEPT_LINE);
    if (!written) addSys(KEPT_LINE);
  }
  // Esc: what was not sent is thrown away, and the feed says so once.
  function discard() {
    const t = talk;
    const had = t.unsent.length || t.settled.length || t.heard;
    t.unsent = []; t.settled = []; t.heard = "";
    stop();
    if (had) addSys("Discarded what was not sent.");
  }
  // Off, with nothing left to say: End, Esc, leaving, an audio call.
  function stop() {
    const t = talk;
    if (!t) return;
    talk = null;
    quiet(t);
    changed();
  }
  // Off for a reason the person did not choose: the panel says it until dismissed.
  function end(t, why) {
    if (talk !== t) return;
    quiet(t);
    t.state = "ended"; t.why = why;
    changed();
  }
  // Whether automatic read-aloud must leave `room` alone: this tab or another
  // talks to its agent, and reads its answers itself.
  async function reads(room) {
    if (talk?.room === room && talk.state !== "ended") return true;
    if (!navigator.locks?.query) return false;
    const { held = [] } = await navigator.locks.query();
    return held.some(lock => lock.name === lockName(room));
  }

  // ---- the microphone ----
  function closeMic(t) {
    const run = t.mic;
    t.mic = null;
    clear(t, "quiet", "silence", "finish");
    run?.abort();
  }
  // Closed without the person's press and without a send: a person who is
  // not looking hears it.
  function pause(t, why, { sound = true } = {}) {
    const open = !!t.mic;
    closeMic(t);
    t.state = "paused"; t.why = why; t.hold = t.hold || why;
    if (open && sound) callTones.play("ended");
    changed();
  }
  function listen(t, byPress) {
    if (!live(t)) return;
    clear(t, "reopen");
    t.state = "listening"; t.why = ""; t.echo = false;
    if (document.hidden) { pause(t, HIDDEN); return; }
    if (voiceTyping()) { pause(t, TYPING); return; }
    openMic(t, byPress);
    armSilence(t);
    changed();
  }
  function openMic(t, byPress) {
    let run = null;
    const mine = () => live(t) && t.mic === run;
    try {
      run = locaRecognizer.open({
        start: () => { if (mine()) started(t); },
        result: words => { if (mine()) heard(t, words); },
        error: code => { if (mine()) failed(t, code, byPress); },
        end: () => { if (mine()) ended(t, run); },
      });
    } catch { end(t, "This browser could not start listening."); return; }
    t.mic = run;
    run.openedAt = Date.now();
    try { run.start(); }
    catch { refused(t, byPress); }
  }
  // The first time this person listens on this device, the line carries the
  // browser's speech-service notice (as voice typing's strip does).
  function started(t) {
    if (window.locaSpeechMemory?.noticeSeen(NOTICE_KEY, state.principalId)) return;
    t.notice = $("voiceDisclosure")?.textContent || "";
    window.locaSpeechMemory?.markNotice(NOTICE_KEY, state.principalId);
    changed();
  }
  function refused(t, byPress) {
    if (byPress) end(t, "Could not start the microphone. Check this browser's microphone permission.");
    else pause(t, NEEDS_PRESS);
  }
  function armSilence(t) {
    clear(t, "silence");
    t.timers.silence = setTimeout(() => {
      if (live(t) && t.state === "listening") pause(t, "Paused after 20 s of silence");
    }, SILENCE_MS);
  }
  function heard(t, { finals, interim }) {
    t.settled.push(...finals);
    t.heard = interim;
    armSilence(t);
    clear(t, "quiet");
    if (t.state === "finishing") { if (!interim) send(t); else changed(); return; }
    if (finals.length && !interim && t.settled.length) {
      const last = t.settled.at(-1).split(/\s+/).at(-1).toLocaleLowerCase().replace(/[.,;:!?…]+$/, "");
      t.timers.quiet = setTimeout(() => quietRule(t), CONNECTIVES.has(last) ? QUIET_MS * 2 : QUIET_MS);
    }
    changed();
  }
  // The person stopped talking: the turn goes, unless it sounds like the
  // answer just read on this device (another speaker in the room). Words a
  // refused send kept are never sent by this rule, only by Send again.
  function quietRule(t) {
    if (!live(t) || t.state !== "listening" || !t.settled.length) return;
    if (echoes(t)) { t.echo = true; changed(); return; }
    send(t);
  }
  function words(text) {
    return String(text).toLocaleLowerCase().match(/[\p{L}\p{N}']+/gu) || [];
  }
  function echoes(t) {
    const said = words(t.settled.join(" "));
    if (said.length < 4) return false;
    return t.recent.some(read => Date.now() - read.at <= ECHO_MS && said.filter(w => read.words.has(w)).length / said.length >= 0.8);
  }
  function failed(t, code, byPress) {
    if (code === "no-speech" || code === "aborted") return;
    if (code === "network" || code === "audio-capture") {
      const now = Date.now();
      t.errors = [...t.errors.filter(at => now - at < ERRORS_WITHIN_MS), now];
      if (t.errors.length < 2) return;
    } else if (code === "not-allowed" && !byPress) { refused(t, false); return; }
    end(t, locaRecognizer.errorText(code) || "Listening stopped.");
  }
  // The recogniser ends by itself on silence, and some after every phrase:
  // it is opened again, within the silence budget. One that ends at once,
  // again and again, needs a press.
  function ended(t, run) {
    t.mic = null;
    if (t.state === "finishing") { send(t); return; }
    if (t.state !== "listening") return;
    t.quickEnds = Date.now() - run.openedAt < 1000 ? t.quickEnds + 1 : 0;
    if (t.quickEnds >= 3) { pause(t, NEEDS_PRESS); return; }
    if (voiceTyping()) { pause(t, TYPING); return; }
    openMic(t, false);
  }

  // ---- sending ----
  // Send now sends the words being said; with none, Send again sends the
  // oldest words a refused send kept.
  function sendNow(t) {
    if (t.state !== "listening" && t.state !== "paused") return;
    if (!t.settled.length && !t.heard) { if (t.unsent.length) post(t, t.unsent[0], { again: true }); return; }
    if (t.heard && t.mic?.graceful) {
      t.state = "finishing";
      clear(t, "quiet", "silence");
      t.timers.finish = setTimeout(() => { if (live(t) && t.state === "finishing") send(t); }, FINISH_MS);
      t.mic.stop();
      changed();
      return;
    }
    send(t);
  }
  function send(t) {
    const text = t.settled.join(" ").trim();
    closeMic(t);
    t.settled = []; t.heard = ""; t.echo = false;
    if (!text) { listen(t, false); return; }
    const opId = globalThis.crypto?.randomUUID?.() || `web-${Date.now()}-${Math.random().toString(16).slice(2)}`;
    post(t, { sender: state.name, sender_type: "user", target: null, text, reply_to: null, op_id: opId, voice: true });
  }
  async function post(t, payload, { again = false } = {}) {
    closeMic(t);
    t.state = "waiting"; t.why = ""; t.sent = payload.text; t.sending = true;
    t.answered = false; t.more = false; t.started = t.replying; t.notStarted = false;
    clear(t, "notStarted", "more");
    changed();
    let refusal = null;
    const sent = await deliverPost(t.room, payload, state.buildingGen, (error, { newOperation = false } = {}) => { refusal = { error, newOperation }; });
    if (!live(t)) return;
    t.sending = false;
    if (!sent.posted) {
      // Kept apart from what is being said, with the server's reason; only
      // Send again posts them, under the same operation unless the server
      // refused that one for good.
      const kept = refusal?.newOperation ? { ...payload, op_id: `${payload.op_id}-again` } : payload;
      if (again) t.unsent[0] = kept; else t.unsent.push(kept);
      pause(t, refusal?.error || "The message was not sent.", { sound: false });
      t.hold = "";
      return;
    }
    if (again) t.unsent.shift();
    t.lastSent = Math.max(t.lastSent, Number(sent.message?.id || 0));
    t.timers.notStarted = setTimeout(() => {
      if (live(t) && t.state === "waiting" && !t.started && !t.answered) { t.notStarted = true; changed(); }
    }, NOT_STARTED_MS);
    for (const message of t.held.splice(0)) answer(t, message);
    changed();
  }

  // ---- answers ----
  function arrived({ message }) {
    const t = talk;
    if (!live(t) || message.room !== t.room || message.sender_type !== "agent") return;
    const id = Number(message.id);
    if (!id || id <= t.since || t.handled.has(id)) return;
    t.handled.add(id);
    if (t.sending) { t.held.push(message); return; }
    answer(t, message);
  }
  function answer(t, message) {
    const id = Number(message.id);
    // The last turn's tail, or an answer that came while the person spoke:
    // their turn goes first, and the answer says it was not read.
    const speaking = t.state === "finishing" || (t.state === "listening" && (t.settled.length || t.heard));
    if (id < t.lastSent || speaking) { locaSpeech.note(id, NOT_READ); return; }
    t.answered = true; t.notStarted = false;
    // The newest answer says whether the agent is still working
    // (docs/protocol.md "More"). Both kits keep "replying" on after a "more";
    // one that comes with "replying" off is late (a retried relay after the
    // answer), and the turn is over.
    t.more = message.more === true && t.replying;
    clear(t, "notStarted", "more");
    t.queue.push(message);
    if (!t.reading) readNext(t);
  }
  function readNext(t) {
    const message = t.queue.shift();
    if (!message) { afterReading(t); return; }
    if (!t.readOut) { readNext(t); return; }
    closeMic(t);
    t.state = "reading";
    read(t, message);
  }
  function read(t, message) {
    const reading = { message, pieces: [], at: -1, blocked: false };
    t.reading = reading;
    const mine = () => live(t) && t.reading === reading;
    changed();
    locaSpeech.speak(message, {
      limit: READ_LIMIT, lang: locaRecognizer.language(),
      onPiece: (at, pieces) => { if (mine()) { reading.pieces = pieces; reading.at = at; changed(); } },
      onEnd: () => { if (mine()) done(t, reading); },
      onFail: ({ blocked, empty }) => {
        if (!mine()) return;
        if (blocked) { reading.blocked = true; changed(); return; }
        if (empty && !message.instead) { read(t, { id: message.id, text: "The answer is in the chat.", instead: true }); return; }
        done(t, reading);
      },
    });
  }
  function done(t, reading) {
    t.recent = [...t.recent.filter(read => Date.now() - read.at <= ECHO_MS), { at: Date.now(), words: new Set(words(reading.pieces.join(" "))) }];
    t.reading = null;
    readNext(t);
  }
  // The agent is still working while its "replying…" is on, or when the
  // last answer said "more" (another message follows). Otherwise the answer
  // was its last word and the microphone opens at once: no grace to wait.
  function working(t) {
    return t.replying || t.more;
  }
  function afterReading(t) {
    if (!working(t)) { resume(t); return; }
    // Waiting says the microphone is closed: it is (an unread answer left
    // it open).
    closeMic(t);
    t.state = "waiting";
    // A "more" that is never followed does not keep the microphone closed.
    if (t.more) {
      clear(t, "more");
      t.timers.more = setTimeout(() => {
        if (live(t) && t.state === "waiting" && t.answered) { t.more = false; if (!t.replying) resume(t); }
      }, MORE_MS);
    }
    changed();
  }
  // Back to the microphone after an answer, 300 ms after the voice; never
  // by itself in a hidden tab, or where the person paused.
  function resume(t) {
    if (t.hold) { t.state = "paused"; t.why = t.hold; changed(); return; }
    if (document.hidden) { pause(t, HIDDEN); return; }
    t.state = "listening";
    changed();
    t.timers.reopen = setTimeout(() => { if (live(t) && t.state === "listening" && !t.mic) listen(t, false); }, REOPEN_MS);
  }
  function typers(names) {
    const t = talk;
    if (!live(t)) return;
    const on = names.includes(t.peer.name);
    if (on === t.replying) return;
    t.replying = on;
    if (on) t.started = true;
    else {
      // "replying" off ends the turn, also one whose last word never came
      // (a failed or interrupted turn after "more"): nothing to wait for.
      t.more = false;
      clear(t, "more");
      if (t.state === "waiting" && t.answered) { resume(t); return; }
    }
    changed();
  }

  // ---- the person's presses ----
  function act() {
    const t = talk;
    if (!live(t)) return;
    if (t.reading?.blocked) { read(t, t.reading.message); return; }
    if (t.reading) {
      // Stop reading: the voice stops, the next answers are not read, and the
      // microphone opens.
      t.reading = null;
      for (const message of t.queue.splice(0)) locaSpeech.note(Number(message.id), NOT_READ);
      locaSpeech.stop();
      if (t.hold) resume(t); else listen(t, true);
      return;
    }
    sendNow(t);
  }
  // Mute closes the microphone and keeps it closed; Unmute opens it, also
  // while the agent works (the microphone is closed then, so the key is
  // Unmute), so the person can add or correct.
  function mute(t) {
    if (t.hold || t.state === "paused" || t.state === "waiting") {
      t.hold = "";
      if (t.state === "paused" || t.state === "waiting") listen(t, true); else changed();
      return;
    }
    t.hold = "Paused. Press Unmute to talk.";
    if (t.state === "listening" || t.state === "finishing") pause(t, t.hold, { sound: false });
    else changed();
  }
  function hear(t) {
    t.readOut = !t.readOut;
    t.soundChosen = true;
    if (!t.readOut && t.reading) { t.reading = null; locaSpeech.stop(); afterReading(t); return; }
    changed();
  }
  // A key of the panel, routed here by audiocall.js while a talk holds it.
  function press(key) {
    const t = talk;
    if (key === "end" || key === "dismiss") { stop(); return; }
    if (!live(t)) return;
    if (key === "mute") mute(t);
    else if (key === "hear") hear(t);
  }

  // ---- where the person is ----
  // Leaving the Birebir or its chat, signing out, or an audio call ends the
  // talk; a closed Birebir or the agent gone ends it with the reason.
  function sync() {
    const t = talk;
    if (!t) return;
    if (state.room !== t.room || state.tab !== "chat" || isBuildingView() || document.body.classList.contains("locked")) { stop(); return; }
    if (t.state === "ended") return;
    if (dmOf(t.room)?.read_only || state.settings?.archived) { end(t, "This conversation is read-only now. Talk ended."); return; }
    if (window.locaAudioCall.engaged()) { stop(); return; }
    if (present(t)) { clear(t, "away"); return; }
    if (!t.timers.away) t.timers.away = setTimeout(() => { if (live(t) && !present(t)) end(t, `@${t.peer.name} left. Talk ended.`); }, AWAY_MS);
  }

  // ---- what the panel shows ----
  function phone(dm) {
    const on = !!talk && talk.room === dm.room && talk.state !== "ended";
    return {
      shown: !!state.session, disabled: !on && (!!dm.read_only || window.locaAudioCall.busy()), on,
      name: on ? "Return to the talk" : `Talk to @${dm.peer}`,
      title: on ? "Return to the talk" : dm.read_only ? "This conversation is read-only."
        : unavailable() || (voiceless() ? `Talk to @${dm.peer}: what you say is sent as messages. ${voiceless()}`
          : `Talk to @${dm.peer}: what you say is sent as messages, the answers are read aloud`),
    };
  }
  function status(t) {
    const name = `@${t.peer.name}`;
    if (t.state === "starting") return "Starting the microphone…";
    if (t.state === "listening") return ["Listening.", t.voiceless, t.notice].filter(Boolean).join(" ").replace(/^Listening\.$/, "Listening");
    if (t.state === "finishing") return "Sending…";
    if (t.state === "waiting") return working(t) ? `${name} is working…` : `Waiting for ${name}…`;
    if (t.state === "reading") return t.reading?.blocked ? "Press to hear the answer" : `Reading ${name}'s answer`;
    return t.why;
  }
  function box(t) {
    const name = `@${t.peer.name}`;
    const unsent = t.unsent.map(payload => ({ text: `Not sent: ${payload.text}`, kind: "unsent" }));
    const said = [...(t.settled.length ? [{ text: t.settled.join(" "), kind: "settled" }] : []), ...(t.heard ? [{ text: t.heard, kind: "heard" }] : [])];
    const sendAct = said.length ? { label: "Send now", disabled: false } : unsent.length ? { label: "Send again", disabled: false } : null;
    if (t.state === "listening" || t.state === "finishing") {
      return { words: [...unsent, ...said], hint: t.echo ? "This sounds like the answer just read. Press Send now to send it." : "Sends when you pause · Esc discards",
        act: t.state === "finishing" ? { label: "Sending…", disabled: true } : sendAct || { label: "Send now", disabled: true } };
    }
    if (t.state === "waiting") {
      return { words: [{ text: `You: ${t.sent}`, kind: "you" }],
        hint: t.notStarted ? `${name} has not started; it may be offline.`
          : t.readOut ? `Sent. ${name}'s answer will be read aloud.` : `Sent. ${name}'s answer will be in the chat.`, act: null };
    }
    if (t.state === "reading") {
      const reading = t.reading;
      const words = reading?.pieces.length ? reading.pieces.map((text, at) => ({ text, kind: at === reading.at ? "now" : "answer" }))
        : [{ text: reading?.message.text || "", kind: "answer" }];
      return reading?.blocked ? { words, hint: "Your browser reads aloud only after a press on this page.", act: { label: "Hear the answer", disabled: false } }
        : { words, hint: "Speak after the answer ends", act: { label: "Stop reading", disabled: false } };
    }
    if (t.state === "paused") {
      return { words: [...unsent, ...said], hint: unsent.length && !said.length ? "Press Send again to send these words." : "Press Unmute to talk. An answer that comes is still read.",
        act: sendAct };
    }
    return { words: [], hint: "", act: null };
  }
  function panel(t, model) {
    const ended = t.state === "ended";
    const name = `@${t.peer.name}`;
    return {
      shown: true, minimized: false, stage: "talk", way: "out",
      them: { name: t.peer.name, card: personCardById(t.peer.principal) || personCardFor(t.peer.name) },
      status: status(t), live: false, elapsed: "", levels: null, warnings: [], asking: false,
      accept: false, acceptable: false, reject: false, play: false, again: null, lingering: false,
      end: !ended, endable: true, dismiss: ended,
      mute: !ended, muted: !!t.hold || t.state === "paused" || t.state === "waiting", theirsMuted: false,
      hear: !ended, theirsOff: !t.readOut,
      support: "", relay: false, connectivity: "",
      words: { title: "Talk", end: "End talk", muted: t.hold || t.state === "paused" ? "paused" : "microphone closed",
        hear: t.readOut ? "Stop reading the answers aloud" : "Read the answers aloud" },
      talk: {
        state: t.state, ...box(t),
        info: `Not a call: your browser writes what you say as messages here and reads ${name}'s answers aloud. Nothing is recorded as sound.`,
        mine: t.state === "waiting" ? `waiting for ${name}` : t.state === "reading" && !t.hold ? "listening again after this" : "",
        working: t.state === "waiting" && working(t),
      },
      me: model.me,
    };
  }
  // The call panel's model (audiocall.js describe) with this Birebir's
  // phone, and this talk's panel where no audio call holds it.
  function over(model) {
    const dm = here();
    const launch = agentDm(dm) ? phone(dm) : model.launch;
    if (model.shown || !holds()) return { ...model, launch };
    return { ...model, launch, ...panel(talk, model) };
  }
  // Whether a talk, going or ended, is this screen's (it holds the panel
  // where no audio call does).
  function holds() { return !!talk && talk.room === state.room; }

  // ---- wiring ----
  $("talkAct").addEventListener("click", act);
  // Esc outside a text field and another dialog: what was not sent is
  // dropped, the voice stops, the talk ends.
  document.addEventListener("keydown", event => {
    if (event.key !== "Escape" || !live(talk)) return;
    if (event.target.closest?.('input, textarea, select, [contenteditable="true"], [aria-modal="true"]')) return;
    if ($("audioCallPanel").contains(event.target)) { event.preventDefault(); event.stopPropagation(); }
    discard();
  }, true);
  document.addEventListener("loca-message", event => arrived(event.detail));
  document.addEventListener("loca-typers", event => typers(event.detail));
  for (const type of ["loca-view", "loca-members", "loca-dms", "loca-call-offer", "loca-building-cleared", "loca-locked"]) document.addEventListener(type, sync);
  for (const type of ["loca-view", "loca-members", "loca-dms"]) document.addEventListener(type, resumeAfterReload);
  // Voices a browser lists late: a talk started without one reads aloud now,
  // unless the person chose with Their sound.
  document.addEventListener("loca-voices", () => {
    const t = talk;
    if (live(t) && t.voiceless && !voiceless()) {
      t.voiceless = "";
      if (!t.soundChosen) t.readOut = true;
    }
    changed();
  });
  document.addEventListener("loca-view", event => giveBack(event.detail));
  document.addEventListener("loca-locked", () => giveBack({ room: state.room, tab: state.tab }));
  document.addEventListener("loca-history", event => historyLanded(event.detail));
  document.addEventListener("visibilitychange", () => { if (document.hidden && talk?.mic) pause(talk, HIDDEN); });
  window.addEventListener("pagehide", leave);

  return { over, holds, press, start, here: () => agentDm(here()), reads, listening: () => !!talk?.mic };
})();
