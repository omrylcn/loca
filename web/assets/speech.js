"use strict";
// Optional browser read-aloud. Nothing is sent to or kept by Loca. What a
// person chooses is remembered in this browser only: the language and voice
// for every loca, and whether and whom to read automatically for each loca,
// for that person alone (wireSpeechMemory, first below). Listen reads at
// once; the first time, the note under the message says that native voices
// may use an online speech service. A browser that reads only after the
// person has used the page keeps the reply waiting for their next click or
// key press.
//
// What is spoken is not the message as written: speech-text.js leaves out
// code, tables and quotations, names a link instead of spelling it, and cuts
// the text into pieces of a few sentences (a browser's online voice can go
// silent partway through one long utterance). A message is read in its own language, and
// is not read at all when this browser has no voice for that language.

// What read-aloud and voice typing remember on this device, for each person
// (docs/using-loca.md "Talking in a room"): which people were already shown a
// speech-service notice, and each loca's choices: whether and whom to read
// automatically, and whom voice typing adds as @mentions. Voice typing
// (voice.js, voicerecipients.js, loaded earlier) reaches it only once the
// page runs.
//
// The choices live in one item, a map from a short hash of (server, person,
// loca) to { auto, agents, everyone, mentions, at }: agents and mentions are
// principal ids only, so the next person on this device cannot read whom
// someone addressed. No loca name is stored readably, and the oldest entries
// go beyond fifty. A page of an older release drops everyone and mentions
// when it writes; that reads as nobody chosen. A loca is known to the client
// only by its name, so a loca deleted and made again under the same name meets the old
// choice. Unreadable, foreign or unavailable storage remembers nothing and
// stops nothing.
(function wireSpeechMemory() {
  const CHOICES_KEY = "loca-speech-choices", CHOICES_MAX = 50, NOTICES_MAX = 10;
  function parse(raw) {
    try { return JSON.parse(raw); } catch { return undefined; }
  }
  function read(key) {
    try { return localStorage.getItem(key) || ""; } catch { return ""; }
  }
  function write(key, value) {
    try { localStorage.setItem(key, value); return true; } catch { return false; }
  }
  // cyrb53: 53 bits, so the map's keys stay short; not a secret, only not
  // the loca's name.
  function hash(text) {
    let h1 = 0xdeadbeef, h2 = 0x41c6ce57;
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i);
      h1 = Math.imul(h1 ^ c, 2654435761);
      h2 = Math.imul(h2 ^ c, 1597334677);
    }
    h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
    h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
    return (4294967296 * (2097151 & h2) + (h1 >>> 0)).toString(36);
  }
  const plain = value => !!value && typeof value === "object" && !Array.isArray(value);
  const ids = list => Array.isArray(list) ? list.filter(id => typeof id === "string") : [];
  // An entry written before voice typing kept its choice has no mentions.
  const NONE = { auto: false, agents: [], everyone: false, mentions: [] };
  function entry(value) {
    if (!plain(value) || typeof value.auto !== "boolean" || !Array.isArray(value.agents)) return null;
    return { auto: value.auto, agents: ids(value.agents), everyone: value.everyone === true, mentions: ids(value.mentions), at: Number(value.at) || 0 };
  }
  function choices() {
    const map = parse(read(CHOICES_KEY));
    if (!plain(map)) return {};
    const out = {};
    for (const [key, value] of Object.entries(map)) { const kept = entry(value); if (kept) out[key] = kept; }
    return out;
  }
  const choiceKey = (server, principal, room) => principal && room ? hash(JSON.stringify([server || "", principal, room])) : "";
  // Restoring a choice counts as using it: the cap drops the loca least
  // recently entered, not the one least recently changed.
  function choice(server, principal, room) {
    const key = choiceKey(server, principal, room), map = choices(), kept = map[key];
    if (!kept) return { ...NONE };
    kept.at = Date.now();
    write(CHOICES_KEY, JSON.stringify(map));
    const { at, ...rest } = kept;
    return rest;
  }
  // The record as stored, without counting as a use; null when there is none.
  function peek(server, principal, room) {
    const kept = choices()[choiceKey(server, principal, room)];
    if (!kept) return null;
    const { at, ...rest } = kept;
    return rest;
  }
  // `change` holds the fields one feature owns (read-aloud: auto, agents;
  // voice typing: everyone, mentions); the other's stay as they were.
  function keepChoice(server, principal, room, change) {
    const key = choiceKey(server, principal, room);
    if (!key) return;
    const map = choices(), next = { ...NONE, ...map[key], ...change };
    map[key] = { auto: !!next.auto, agents: Array.from(next.agents), everyone: !!next.everyone, mentions: Array.from(next.mentions), at: Date.now() };
    const oldest = Object.keys(map).sort((a, b) => map[b].at - map[a].at).slice(CHOICES_MAX);
    for (const key of oldest) delete map[key];
    write(CHOICES_KEY, JSON.stringify(map));
  }
  // A notice key holds the last ten people shown it; an older value held one.
  function noticed(key) {
    const raw = read(key), list = parse(raw);
    if (Array.isArray(list)) return list.filter(id => typeof id === "string");
    return raw && list === undefined ? [raw] : [];
  }
  const noticeSeen = (key, principal) => !!principal && noticed(key).includes(principal);
  function markNotice(key, principal) {
    if (!principal) return;
    write(key, JSON.stringify([principal, ...noticed(key).filter(id => id !== principal)].slice(0, NOTICES_MAX)));
  }
  window.locaSpeechMemory = { choice, peek, keepChoice, noticeSeen, markNotice };
})();

(function wireSpeechOutput() {
  const panel = $("speechPanel"), toggle = $("speechBtn");
  if (!panel || !toggle) return;
  const synth = window.speechSynthesis;
  const supported = !!synth && typeof synth.speak === "function" && typeof synth.cancel === "function"
    && typeof synth.getVoices === "function" && typeof window.SpeechSynthesisUtterance === "function";
  const MAX_CHARS = 2000, MAX_MESSAGES = 3;
  const PREFS_KEY = "loca-speech-prefs", NOTICE_KEY = "loca-speech-notice";
  const LANGUAGES = { tr: "tr-TR", en: "en-US" };
  const AUTO_ON = "Automatic reading is on for the selected agents' new replies in this loca.";
  const AUTO_NONE = "Automatic reading is on for selected agents' new replies in this loca. Select at least one agent below.";
  const WAITING = "Your browser reads aloud only after you click or press a key on this page; this reply is read then.";
  const AUTO_OFF = "Automatic reading is off. Use Listen on an agent message.";
  const NOTICE = "Read with your browser's voice. Some voices use an online service and may send the message text to it. Read aloud settings choose the voice.";
  const stored = key => { try { return localStorage.getItem(key) || ""; } catch { return ""; } };
  const store = (key, value) => { try { localStorage.setItem(key, value); } catch {} };
  function prefs() {
    try { const saved = JSON.parse(stored(PREFS_KEY) || "{}"); return saved && typeof saved === "object" ? saved : {}; }
    catch { return {}; }
  }
  function keepPrefs() {
    store(PREFS_KEY, JSON.stringify({ language: $("speechLanguage").value, voice: $("speechVoice").value }));
  }
  // Some systems name a voice's language "tr_TR".
  const primary = lang => String(lang || "").toLowerCase().split(/[-_]/)[0];
  function languageName(lang) {
    try { return new Intl.DisplayNames(["en"], { type: "language" }).of(primary(lang)) || lang; }
    catch { return lang; }
  }
  let scope = "", auto = false, selected = new Set(), pending = [], active = null;
  let seen = new Set(), rosterSnapshot = "", voices = [], returnFocus = null, presentChosen = new Set();
  // blocked: the browser refused to speak until the person uses the page.
  // activated: they have clicked or pressed a key since this page loaded.
  let blocked = false, activated = false;

  function context() {
    return JSON.stringify([state.buildingGen, state.server, state.principalId, state.name, state.room]);
  }
  // A hidden tab is no reason to stop: a reply is read aloud so that its
  // reader can be looking at something else.
  function available() {
    return !!state.room && state.tab === "chat"
      && !document.body.classList.contains("locked") && !$("voiceBtn")?.classList.contains("listening")
      && !window.locaAudioCall?.busy() && !locaMeeting.seated();
  }
  function agents() {
    return Array.from(new Map((state.members || [])
      .filter(p => p.principal_id && (p.type || p.kind) === "agent" && p.principal_id !== state.principalId)
      .map(p => [p.principal_id, p])).values());
  }
  function verifiedAgent(id) { return agents().find(p => p.principal_id === id); }
  // The speaker shows only where there is something to read: an agent
  // seated at this loca's table, connected or away (the seats this viewer
  // can see), or the agent of this Birebir; never between people.
  function somethingToRead() {
    if (isDm(state.room)) return dmOf(state.room)?.peer_kind === "agent";
    return agents().length > 0 || (state.seatedAway || []).some(seat => seat.kind === "agent");
  }
  // The notice counts for the people who were shown it, on this device.
  const memory = window.locaSpeechMemory;
  const noticeSeen = () => !!memory?.noticeSeen(NOTICE_KEY, state.principalId);
  const UNSUPPORTED = "This browser does not support reading aloud. You can still read every message as text.";
  // Whether and whom to read automatically, kept per person and loca. Only
  // an agent's principal id is kept, so a later namesake is not read; an
  // agent leaves the choice only when the person unticks it, not by being
  // away when the choice is written.
  const savedChoice = () => memory ? memory.choice(state.server, state.principalId, state.room) : { auto: false, agents: [] };
  const keepChoice = () => memory?.keepChoice(state.server, state.principalId, state.room, { auto, agents: selected });
  const autoStatus = () => !supported ? UNSUPPORTED : !auto ? AUTO_OFF : selected.size ? AUTO_ON : AUTO_NONE;
  const mustWait = () => blocked || (!activated && navigator.userActivation?.hasBeenActive === false);
  function status(text) { $("speechStatus").textContent = text; }
  function note(id, text) {
    const target = document.querySelector(`#feed [data-speech-note="${Number(id)}"]`);
    if (target) { target.textContent = text; target.classList.toggle("hidden", !text); }
  }
  // A meeting's reading has its own Stop there (meetingvoice.js), not one under the message.
  const readsHere = id => !!active && !active.meeting && active.id === Number(id) && active.scope === scope;
  function updateButtons() {
    for (const button of document.querySelectorAll("#feed [data-speech-id]")) {
      const reading = readsHere(button.dataset.speechId);
      button.textContent = reading ? "■ Stop" : "▶ Listen";
      // The item in a message's ⋯ menu (msgactions.js) is a menu item, not a toggle.
      if (button.getAttribute("role") !== "menuitem") button.setAttribute("aria-pressed", String(reading));
      button.setAttribute("aria-label", reading ? "Stop reading this message" : "Listen to this agent message");
    }
    $("speechStop").disabled = !active && !pending.length;
  }
  function cancel(message) {
    const previous = active;
    active = null;
    pending = [];
    if (previous) clearTimeout(previous.timeout);
    // Invalidate before cancel: native onend/onerror may fire synchronously.
    if (supported && previous) { try { synth.cancel(); } catch {} }
    updateButtons();
    if (message) status(message);
    previous?.cancelled?.(message || "");
  }
  window.cancelSpeechOutput = () => cancel("Reading stopped. Use Listen to read a message again.");

  function closePanel(restore = true) {
    panel.classList.add("hidden");
    toggle.setAttribute("aria-expanded", "false");
    if (restore && returnFocus && document.contains(returnFocus)) returnFocus.focus({ preventScroll: true });
    returnFocus = null;
  }
  function renderAgents() {
    const list = agents();
    const snapshot = JSON.stringify(list.map(p => [p.principal_id, p.name]));
    if (snapshot === rosterSnapshot) return;
    rosterSnapshot = snapshot;
    // The choice outlives a reconnection: an absent agent is only not read.
    const present = new Set(list.map(p => p.principal_id));
    const removed = Array.from(selected).some(id => presentChosen.has(id) && !present.has(id));
    presentChosen = new Set(Array.from(selected).filter(id => present.has(id)));
    if (removed && !active?.meeting) cancel("An agent left the table. Reading stopped; check your selected agents.");
    const focused = document.activeElement?.dataset.speechAgent;
    $("speechAgents").innerHTML = list.length ? list.map(p =>
      `<label class="speechagent"><input type="checkbox" data-speech-agent="${esc(p.principal_id)}"${selected.has(p.principal_id) ? " checked" : ""}${supported ? "" : " disabled"}> <bdi>@${esc(p.name)}</bdi></label>`).join("")
      : `<p class="speechhint">No verified agents are connected to this loca.</p>`;
    if (focused) Array.from($("speechAgents").querySelectorAll("input")).find(el => el.dataset.speechAgent === focused)?.focus();
  }
  // `restore`: also bring back the voice remembered in this browser. A
  // browser may list its voices only some time after the page has loaded.
  function renderVoices(restore = false) {
    if (!supported) return;
    try { voices = synth.getVoices() || []; } catch { voices = []; }
    const language = $("speechLanguage").value;
    const old = $("speechVoice").value || (restore ? prefs().voice : "") || "";
    const matching = voices.filter(v => !language || primary(v.lang) === primary(language));
    $("speechVoice").innerHTML = `<option value="">Browser-selected voice</option>` + matching.map(v =>
      `<option value="${esc(v.voiceURI)}">${esc(v.name)} · ${esc(v.lang)}${v.localService === false ? " · online" : ""}</option>`).join("");
    if (matching.some(v => v.voiceURI === old)) $("speechVoice").value = old;
    $("speechVoiceHint").textContent = matching.length ? "Voices available in your browser."
      : voices.length ? `This browser has no ${languageName(language)} voice, so messages in it are not read. Install one in your system, or use a browser that brings its own.`
      : "This browser lists no voices yet. Listen lets you try its default.";
  }
  // The voice and language one message is read with: the chosen language,
  // or the message's own. A chosen voice reads the messages of its own
  // language and no others. `missing` names a language this browser lists
  // voices for others of, but not for it: read with another language's
  // voice the words would only be noise.
  function voiceFor(messageLang) {
    const chosen = voices.find(v => v.voiceURI === $("speechVoice").value);
    const lang = $("speechLanguage").value || LANGUAGES[messageLang] || chosen?.lang || navigator.language || "en-US";
    const voice = voiceIn(lang);
    if (voice && voice === chosen) return { voice, lang: $("speechLanguage").value || chosen.lang };
    return { voice, lang, missing: voices.length && !voice ? languageName(lang) : "" };
  }
  // A voice for `lang` (a tag such as "tr-TR"): the chosen voice where it
  // speaks that language, else the closest this browser lists; none when it
  // lists none for it.
  function voiceIn(lang) {
    const chosen = voices.find(v => v.voiceURI === $("speechVoice").value);
    if (chosen && primary(chosen.lang) === primary(lang)) return chosen;
    const matching = voices.filter(v => primary(v.lang) === primary(lang));
    return matching.find(v => v.lang === lang && v.localService) || matching.find(v => v.localService)
      || matching.find(v => v.lang === lang) || matching[0] || null;
  }
  function syncScope() {
    const next = context();
    if (next === scope) return;
    scope = next;
    // A meeting goes on while its people look at another loca.
    if (!active?.meeting) cancel();
    const choice = savedChoice();
    auto = choice.auto && supported;
    selected = new Set(choice.agents);
    presentChosen = new Set();
    seen = new Set();
    rosterSnapshot = "";
    $("speechAuto").checked = auto;
    const saved = prefs();
    $("speechLanguage").value = Array.from($("speechLanguage").options).some(o => o.value === saved.language) ? saved.language : "";
    closePanel(false);
    renderVoices(true);
    renderAgents();
    status(autoStatus());
  }
  window.resetSpeechOutput = () => {
    scope = "";
    syncScope();
  };

  // What of a message is spoken, the language it is in, and the sentences
  // it is spoken in (speech-text.js).
  function messageText(message) {
    const spoken = speechPlainText(message.text, { max: MAX_CHARS });
    return { text: spoken.text, lang: spoken.detected, shortened: spoken.truncated, pieces: speechSentences(spoken.text) };
  }
  function nextMessage() {
    if (active || !pending.length) return;
    if (!available() || context() !== scope) { cancel(); return; }
    const item = pending.shift();
    const message = msgById.get(item.id);
    if (!message || message.room !== state.room || message.sender_type !== "agent"
      || (item.automatic && (!auto || !selected.has(message.sender_principal) || !verifiedAgent(message.sender_principal)))) {
      nextMessage(); return;
    }
    const words = messageText(message);
    if (!words.pieces.length) { note(item.id, "This message has no text to read."); nextMessage(); updateButtons(); return; }
    const { voice, lang, missing } = voiceFor(words.lang);
    if (missing) {
      const text = `This browser has no ${missing} voice, so this message was not read.`;
      note(item.id, text); status(text);
      nextMessage(); updateButtons(); return;
    }
    // The first message this person hands to a voice on this device carries
    // the speech-service notice under it, before anything else said there;
    // it counts as shown once the voice has started.
    const notice = noticeSeen() ? "" : NOTICE;
    const say = text => note(item.id, [notice, text].filter(Boolean).join(" "));
    if (mustWait()) {
      pending.unshift(item);
      say(WAITING); status(WAITING); updateButtons();
      return;
    }
    const run = { id: item.id, scope, utterance: null, timeout: null, at: 0 };
    say(words.shortened ? "Read-aloud is shortened to the first 2,000 characters. The full reply remains above." : "");
    status(words.shortened ? "Reading the first 2,000 characters; this reply is shortened." : "Reading…");
    play(run, words, voice, lang, notice, say, {
      ended() {
        status(words.shortened ? "Finished the first 2,000 characters. Read the message for the complete reply." : "Reading finished.");
        nextMessage();
      },
      // Refused until the person uses the page: not a reason to switch
      // automatic reading off. The reply waits, from its start, for the
      // next click or key press; the queue keeps its size.
      refused() {
        pending.unshift({ id: item.id, automatic: item.automatic });
        say(WAITING); status(WAITING);
      },
    });
  }
  // Speak `words` as `run`, one piece at a time: the next is handed over
  // when this one ends. It ends in ended(), in refused() when the browser
  // speaks only after the page is used, or in cancel() (a failure says why
  // first). `say` writes under the message; run.piece(at) hears each piece
  // start, and run.cancelled(text) a cancel.
  function play(run, words, voice, lang, notice, say, { ended: finished, refused }) {
    active = run;
    const current = () => active === run && (run.meeting || (scope === run.scope && context() === run.scope && available()));
    const fail = text => { run.failed = true; say(text); cancel(text); };
    const speakPiece = () => {
      let utterance;
      try { utterance = new SpeechSynthesisUtterance(words.pieces[run.at]); }
      catch { run.failed = true; cancel("Could not start reading aloud. Try another browser voice."); return; }
      if (voice) utterance.voice = voice;
      utterance.lang = lang;
      utterance.onend = ended;
      utterance.onerror = failed;
      utterance.onstart = () => {
        if (active !== run) return;
        if (notice) memory?.markNotice(NOTICE_KEY, state.principalId);
        run.piece?.(run.at);
      };
      run.utterance = utterance;
      // A stalled voice is noticed per piece, not per message.
      clearTimeout(run.timeout);
      run.timeout = setTimeout(() => { if (active === run) fail("Reading timed out. Use Listen to try again."); }, 60000);
      try { synth.speak(utterance); }
      catch { fail("Could not start reading aloud. Try another voice."); }
    };
    const ended = () => {
      if (!current()) { if (active === run) cancel(); return; }
      run.at += 1;
      if (run.at < words.pieces.length) { speakPiece(); return; }
      clearTimeout(run.timeout);
      active = null;
      updateButtons();
      finished();
    };
    const failed = event => {
      if (active !== run) return;
      if (event.error === "not-allowed") {
        clearTimeout(run.timeout);
        active = null;
        blocked = true;
        refused();
        updateButtons();
        return;
      }
      const errors = {
        "language-unavailable": "This speech language is unavailable. Choose another language or voice.",
        "voice-unavailable": "This voice is unavailable. Choose another voice.",
        "network": "The browser's speech service could not connect. Try a local voice or read the message.",
      };
      fail(errors[event.error] || "The browser could not read this message. Try another voice or read it as text.");
    };
    updateButtons();
    speakPiece();
  }
  // Read one message now, outside the queue and this loca's automatic
  // choice: what talking to an agent (talk.js) hears. At most `limit`
  // characters, in `lang` (the language the person speaks), with the chosen
  // voice where it speaks it. onPiece(at, pieces) as each piece starts;
  // onEnd() once it was read; onFail({ blocked, empty, text }) when it was
  // not read to its end: blocked until the person uses the page, nothing
  // in it to say, no voice for its language (`missing`), or `stopped` or
  // failed, with the reason.
  // `meeting`: an agent's answer in the meeting this page sits in
  // (meetingvoice.js), with the notice its panel shows. It is read in its
  // own language, a sentence at a time so that it begins with the first,
  // without a word added, whatever loca is on screen, and writes nothing
  // under the message.
  function speak(message, { limit = MAX_CHARS, lang = "", meeting = "", onEnd, onFail, onPiece = () => {} }) {
    cancel();
    if (!supported) { onFail({ text: UNSUPPORTED, unsupported: true }); return; }
    renderVoices();
    const spoken = speechPlainText(message.text, { max: limit, lang: primary(lang), bare: !!meeting });
    const words = { text: spoken.text, shortened: spoken.truncated, pieces: speechSentences(spoken.text, undefined, !!meeting) };
    if (!words.pieces.length) { onFail({ empty: true }); return; }
    const reader = lang ? { voice: voiceIn(lang), lang, missing: voiceIn(lang) ? "" : languageName(lang) } : voiceFor(spoken.detected);
    if (reader.missing) { onFail({ text: `This browser has no ${reader.missing} voice, so this message was not read.`, missing: reader.missing }); return; }
    if (mustWait()) { onFail({ blocked: true }); return; }
    const notice = noticeSeen() ? "" : meeting || NOTICE;
    const say = text => { if (!meeting) note(message.id, [notice, text].filter(Boolean).join(" ")); };
    say("");
    const run = { id: Number(message.id), scope, meeting: !!meeting, utterance: null, timeout: null, at: 0,
      piece: at => onPiece(at, words.pieces, words.shortened), cancelled: text => onFail({ text, stopped: !run.failed }) };
    play(run, words, reader.voice, reader.lang, notice, say, { ended: onEnd, refused: () => onFail({ blocked: true }) });
  }
  // A message's own note under it (read-aloud's: "not read", why).
  window.locaSpeech = { speak, note, stop: () => cancel(), canSpeak: lang => supported && !!voiceIn(lang), languageName };
  function enqueue(message, automatic) {
    if (!supported || !available() || message.room !== state.room || message.sender_type !== "agent") return;
    if (pending.length + Number(!!active) >= MAX_MESSAGES) {
      note(message.id, "The read-aloud queue is full; this message was skipped. Use Listen when ready.");
      status("The read-aloud queue is full; a message was skipped.");
      return;
    }
    pending.push({ id: Number(message.id), automatic });
    nextMessage();
  }
  // Called only for new live frames. History and feed repaints never call it.
  window.speechMessageArrived = message => {
    syncScope();
    const id = Number(message.id);
    if (!id || seen.has(id)) return;
    // Keep identity-only dedup memory bounded. A very long uninterrupted
    // session asks for a fresh opt-in rather than forgetting old message ids.
    if (seen.size >= 10000) {
      auto = false; $("speechAuto").checked = false;   // this visit only; the choice stays
      cancel("Automatic reading paused after a long session. Reopen this loca to enable it again.");
      return;
    }
    seen.add(id);
    if (!auto || !selected.has(message.sender_principal) || !verifiedAgent(message.sender_principal)) return;
    // While a talk to this agent goes on (talk.js), in this tab or another,
    // the talk reads its answers: they are not read twice.
    // A browser that cannot say who holds the lock reads it here.
    locaTalk.reads(message.room).catch(() => false).then(talking => { if (!talking) enqueue(message, true); });
  };
  // On the message's bar it shows only while that message is read, as Stop
  // (feed.css); Listen itself is an item of the message's ⋯ menu.
  window.speechActionHtml = message => message.sender_type === "agent" && message.id
    ? `<button type="button" data-speech-id="${Number(message.id)}" aria-label="Listen to this agent message" aria-pressed="false">▶ Listen</button>` : "";
  window.speechMenuItemHtml = message => {
    if (message.sender_type !== "agent" || !message.id) return "";
    const reading = readsHere(message.id);
    return `<button type="button" role="menuitem" tabindex="-1" class="seatmenuitem" data-speech-id="${Number(message.id)}" aria-label="${reading ? "Stop reading this message" : "Listen to this agent message"}">${reading ? "■ Stop" : "▶ Listen"}</button>`;
  };
  window.speechNoteHtml = message => message.sender_type === "agent" && message.id
    ? `<div class="speechnote hidden" data-speech-note="${Number(message.id)}" role="status" aria-live="polite"></div>` : "";

  function openPanel() {
    syncScope();
    returnFocus = document.activeElement;
    renderAgents(); renderVoices();
    panel.classList.remove("hidden");
    toggle.setAttribute("aria-expanded", "true");
    $("speechClose").focus({ preventScroll: true });
  }
  toggle.addEventListener("click", () => panel.classList.contains("hidden") ? openPanel() : closePanel());
  $("speechClose").addEventListener("click", () => closePanel());
  $("speechBackdrop").addEventListener("click", () => closePanel());
  $("speechStop").addEventListener("click", () => cancel("Reading stopped."));
  $("speechAuto").addEventListener("change", event => {
    syncScope();
    cancel();
    auto = event.target.checked && supported && available();
    event.target.checked = auto;
    if (auto) {
      // This opt-in occurs beside the service disclosure.
      memory?.markNotice(NOTICE_KEY, state.principalId);
      try { synth.resume?.(); } catch {}
    }
    keepChoice();
    status(autoStatus());
  });
  $("speechAgents").addEventListener("change", event => {
    const id = event.target.dataset.speechAgent;
    if (!id || !verifiedAgent(id)) return;
    cancel();
    if (event.target.checked) selected.add(id); else selected.delete(id);
    presentChosen = new Set(Array.from(selected).filter(chosen => verifiedAgent(chosen)));
    keepChoice();
    status(autoStatus());
  });
  $("speechLanguage").addEventListener("change", () => { cancel(); $("speechVoice").value = ""; renderVoices(); keepPrefs(); });
  $("speechVoice").addEventListener("change", () => { cancel(); keepPrefs(); });
  $("feed").addEventListener("click", event => {
    const button = event.target.closest("[data-speech-id]");
    if (!button) return;
    syncScope();
    const id = Number(button.dataset.speechId);
    if (!supported) { note(id, UNSUPPORTED); return; }
    // A call or a meeting holds the microphone: speech from the speakers would reach the others. (What a meeting
    // itself reads aloud is the same for everyone in it, and has the microphone wait: meetingvoice.js.)
    const holder = window.locaAudioCall?.busy() ? "End the audio call before reading aloud."
      : locaMeeting.seated() ? "Leave the meeting before reading aloud." : "";
    if (holder) { note(id, holder); status(holder); return; }
    if (active?.id === id) { cancel("Reading stopped."); return; }
    const message = msgById.get(id);
    if (!message) return;
    // Replies waiting for the page to be used: this press is that use. The
    // pressed message is read first (once, if it was the one waiting), the
    // others after it, as many as the queue holds.
    if (!active && pending.length && message.room === state.room && message.sender_type === "agent") {
      pending = [{ id, automatic: false }, ...pending.filter(item => item.id !== id)];
      for (const skipped of pending.splice(MAX_MESSAGES)) {
        note(skipped.id, "The read-aloud queue is full; this message was skipped. Use Listen when ready.");
      }
      activated = true;
      blocked = false;
      window.cancelVoiceInput?.();
      renderVoices();
      nextMessage();
      return;
    }
    cancel();
    window.cancelVoiceInput?.();
    renderVoices();
    enqueue(message, false);
  });
  panel.addEventListener("keydown", event => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closePanel(); return; }
    if (event.key !== "Tab") return;
    const controls = Array.from(panel.querySelectorAll("button:not([disabled]), select:not([disabled]), input:not([disabled])"))
      .filter(el => el.tabIndex >= 0 && el.getClientRects().length);
    const first = controls[0], last = controls[controls.length - 1];
    if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
    else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
  });
  window.addEventListener("pagehide", () => cancel());
  // The person's next click or key press on the page lets a waiting reply
  // be read. Only events that count as using the page start it (a touch's
  // pointerdown does not); a press on a Listen button is left to its own
  // click, which reads that message first. So is opening a message's ⋯ menu
  // and moving in it: the Listen there may be what the person is reaching for.
  for (const type of ["click", "keydown"]) {
    document.addEventListener(type, event => {
      activated = true;
      if (event.target?.closest?.("#feed [data-speech-id], #feed [data-msg-more]")) return;
      if (type === "keydown" && event.target?.closest?.("#msgMenu")) return;
      blocked = false;
      if (!active && pending.length) nextMessage();
    }, true);
  }
  // A browser lists its voices some time after load: talking to an agent
  // is offered once one speaks the person's language (talk.js).
  if (supported) synth.addEventListener?.("voiceschanged", () => { renderVoices(true); document.dispatchEvent(new CustomEvent("loca-voices")); });
  for (const id of ["speechLanguage", "speechVoice", "speechAuto"]) $(id).disabled = !supported;
  new MutationObserver(() => {
    syncScope();
    const show = !!state.room && state.tab === "chat" && !document.body.classList.contains("locked")
      && (somethingToRead() || !panel.classList.contains("hidden"));
    if (toggle.classList.contains("hidden") === show) toggle.classList.toggle("hidden", !show);
    if (!show && !panel.classList.contains("hidden")) closePanel(false);
    renderAgents();
    if ((active || pending.length) && !active?.meeting && !available()) cancel("Reading stopped because the view changed.");
  }).observe(document.body, { attributes: true, attributeFilter: ["class", "disabled"], childList: true, subtree: true });
  syncScope();
})();
