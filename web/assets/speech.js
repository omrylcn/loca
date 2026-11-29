"use strict";
// Optional browser read-aloud. Nothing is sent to or kept by Loca; the
// language and voice a person chooses are remembered in this browser only,
// and whom to read automatically is forgotten on leaving the loca. Native
// voices may themselves use an online speech service.
//
// What is spoken is not the message as written: speech-text.js leaves out
// code, tables and quotations, names a link instead of spelling it, and cuts
// the text into pieces of a few sentences (a browser's online voice can go
// silent partway through one long utterance). A message is read in its own language, and
// is not read at all when this browser has no voice for that language.
(function wireSpeechOutput() {
  const panel = $("speechPanel"), toggle = $("speechBtn");
  if (!panel || !toggle) return;
  const synth = window.speechSynthesis;
  const supported = !!synth && typeof synth.speak === "function" && typeof synth.cancel === "function"
    && typeof synth.getVoices === "function" && typeof window.SpeechSynthesisUtterance === "function";
  const MAX_CHARS = 2000, MAX_MESSAGES = 3;
  const PREFS_KEY = "loca-speech-prefs", NOTICE_KEY = "loca-speech-notice";
  const LANGUAGES = { tr: "tr-TR", en: "en-US" };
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
  let seen = new Set(), rosterSnapshot = "", voices = [], returnFocus = null;
  let readAllowed = false, pendingRead = null;

  function context() {
    return JSON.stringify([state.buildingGen, state.server, state.principalId, state.name, state.room]);
  }
  // A hidden tab is no reason to stop: a reply is read aloud so that its
  // reader can be looking at something else.
  function available() {
    return !!state.room && state.tab === "chat"
      && !document.body.classList.contains("locked") && !$("voiceBtn")?.classList.contains("listening")
      && !window.locaAudioCall?.busy();
  }
  function agents() {
    return Array.from(new Map((state.members || [])
      .filter(p => p.principal_id && (p.type || p.kind) === "agent" && p.principal_id !== state.principalId)
      .map(p => [p.principal_id, p])).values());
  }
  function verifiedAgent(id) { return agents().find(p => p.principal_id === id); }
  function status(text) { $("speechStatus").textContent = text; }
  function note(id, text) {
    const target = document.querySelector(`#feed [data-speech-note="${Number(id)}"]`);
    if (target) { target.textContent = text; target.classList.toggle("hidden", !text); }
  }
  function updateButtons() {
    for (const button of document.querySelectorAll("#feed [data-speech-id]")) {
      const reading = !!active && active.id === Number(button.dataset.speechId) && active.scope === scope;
      button.textContent = reading ? "■ Stop" : "▶ Listen";
      button.setAttribute("aria-pressed", String(reading));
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
  }
  window.cancelSpeechOutput = () => cancel("Reading stopped. Use Listen to read a message again.");

  function closePanel(restore = true) {
    pendingRead = null;
    $("speechReadPending").classList.add("hidden");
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
    const present = new Set(list.map(p => p.principal_id));
    const removed = Array.from(selected).some(id => !present.has(id));
    selected = new Set(Array.from(selected).filter(id => present.has(id)));
    if (removed) cancel("An agent left the table. Reading stopped; check your selected agents.");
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
    if (chosen && primary(chosen.lang) === primary(lang)) return { voice: chosen, lang: $("speechLanguage").value || chosen.lang };
    const matching = voices.filter(v => primary(v.lang) === primary(lang));
    const voice = matching.find(v => v.lang === lang && v.localService) || matching.find(v => v.localService)
      || matching.find(v => v.lang === lang) || matching[0] || null;
    return { voice, lang, missing: voices.length && !voice ? languageName(lang) : "" };
  }
  function syncScope() {
    const next = context();
    if (next === scope) return;
    scope = next;
    cancel();
    auto = false;
    // The notice counts for the person who read it, on this device.
    readAllowed = !!state.principalId && stored(NOTICE_KEY) === state.principalId;
    selected = new Set();
    seen = new Set();
    rosterSnapshot = "";
    $("speechAuto").checked = false;
    const saved = prefs();
    $("speechLanguage").value = Array.from($("speechLanguage").options).some(o => o.value === saved.language) ? saved.language : "";
    closePanel(false);
    renderVoices(true);
    renderAgents();
    status(supported ? "Automatic reading is off. Use Listen on an agent message."
      : "This browser does not support reading aloud. You can still read every message as text.");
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
    const run = { id: item.id, scope, utterance: null, automatic: item.automatic, timeout: null, at: 0 };
    active = run;
    const current = () => active === run && scope === run.scope && context() === run.scope && available();
    // One piece at a time: the next is handed over when this one ends.
    const speakPiece = () => {
      let utterance;
      try { utterance = new SpeechSynthesisUtterance(words.pieces[run.at]); }
      catch { cancel("Could not start reading aloud. Try another browser voice."); return false; }
      if (voice) utterance.voice = voice;
      utterance.lang = lang;
      utterance.onend = ended;
      utterance.onerror = failed;
      run.utterance = utterance;
      // A stalled voice is noticed per piece, not per message.
      clearTimeout(run.timeout);
      run.timeout = setTimeout(() => {
        if (active === run) { note(item.id, "Reading timed out. Use Listen to try again."); cancel("Reading timed out. Use Listen to try again."); }
      }, 60000);
      try { synth.speak(utterance); }
      catch { note(item.id, "Could not start reading aloud. Try another voice."); cancel("Could not start reading aloud. Try another voice."); return false; }
      return true;
    };
    const ended = () => {
      if (!current()) { if (active === run) cancel(); return; }
      run.at += 1;
      if (run.at < words.pieces.length) { speakPiece(); return; }
      clearTimeout(run.timeout);
      active = null;
      updateButtons();
      status(words.shortened ? "Finished the first 2,000 characters. Read the message for the complete reply." : "Reading finished.");
      nextMessage();
    };
    const failed = event => {
      if (active !== run) return;
      const errors = {
        "not-allowed": "Your browser blocked reading aloud. Press Listen to start it yourself.",
        "language-unavailable": "This speech language is unavailable. Choose another language or voice.",
        "voice-unavailable": "This voice is unavailable. Choose another voice.",
        "network": "The browser's speech service could not connect. Try a local voice or read the message.",
      };
      const text = errors[event.error] || "The browser could not read this message. Try another voice or read it as text.";
      note(item.id, text);
      cancel(text);
      if (event.error === "not-allowed") { auto = false; $("speechAuto").checked = false; }
    };
    note(item.id, words.shortened ? "Read-aloud is shortened to the first 2,000 characters. The full reply remains above." : "");
    status(words.shortened ? "Reading the first 2,000 characters; this reply is shortened." : "Reading…");
    updateButtons();
    speakPiece();
  }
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
      auto = false; $("speechAuto").checked = false;
      cancel("Automatic reading paused after a long session. Reopen this loca to enable it again.");
      return;
    }
    seen.add(id);
    if (!auto || !selected.has(message.sender_principal) || !verifiedAgent(message.sender_principal)) return;
    enqueue(message, true);
  };
  window.speechActionHtml = message => message.sender_type === "agent" && message.id
    ? `<button type="button" data-speech-id="${Number(message.id)}" aria-label="Listen to this agent message" aria-pressed="false">▶ Listen</button>` : "";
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
      // This opt-in occurs beside the service disclosure, before any text
      // is handed to a browser voice.
      readAllowed = true;
      if (state.principalId) store(NOTICE_KEY, state.principalId);
      pendingRead = null;
      $("speechReadPending").classList.add("hidden");
      try { synth.resume?.(); } catch {}
    }
    status(auto ? "Automatic reading is on for selected agents' new replies in this loca. Select at least one agent below."
      : "Automatic reading is off. Use Listen on an agent message.");
  });
  $("speechAgents").addEventListener("change", event => {
    const id = event.target.dataset.speechAgent;
    if (!id || !verifiedAgent(id)) return;
    cancel();
    if (event.target.checked) selected.add(id); else selected.delete(id);
  });
  $("speechLanguage").addEventListener("change", () => { cancel(); $("speechVoice").value = ""; renderVoices(); keepPrefs(); });
  $("speechVoice").addEventListener("change", () => { cancel(); keepPrefs(); });
  $("feed").addEventListener("click", event => {
    const button = event.target.closest("[data-speech-id]");
    if (!button) return;
    syncScope();
    if (!supported) { openPanel(); return; }
    const id = Number(button.dataset.speechId);
    if (window.locaAudioCall?.busy()) {
      note(id, "End the audio call before reading aloud.");
      status("End the audio call before reading aloud.");
      return;
    }
    if (active?.id === id) { cancel("Reading stopped."); return; }
    const message = msgById.get(id);
    if (!message) return;
    cancel();
    window.cancelVoiceInput?.();
    renderVoices();
    if (!readAllowed) {
      openPanel();
      pendingRead = { id, scope };
      $("speechReadPending").classList.remove("hidden");
      status("Review the speech-service notice and voice, then choose Read this message.");
      $("speechReadPending").focus({ preventScroll: true });
      return;
    }
    enqueue(message, false);
  });
  $("speechReadPending").addEventListener("click", () => {
    const choice = pendingRead;
    if (!choice || choice.scope !== scope || context() !== scope || !available()) { closePanel(); return; }
    const message = msgById.get(choice.id);
    if (!message || message.room !== state.room || message.sender_type !== "agent") { closePanel(); return; }
    readAllowed = true;
    if (state.principalId) store(NOTICE_KEY, state.principalId);
    closePanel();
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
  if (supported) synth.addEventListener?.("voiceschanged", () => renderVoices(true));
  for (const id of ["speechLanguage", "speechVoice", "speechAuto"]) $(id).disabled = !supported;
  new MutationObserver(() => {
    syncScope();
    const show = !!state.room && state.tab === "chat" && !document.body.classList.contains("locked");
    if (toggle.classList.contains("hidden") === show) toggle.classList.toggle("hidden", !show);
    if (!show && !panel.classList.contains("hidden")) closePanel(false);
    renderAgents();
    if ((active || pending.length) && !available()) cancel("Reading stopped because the view changed.");
  }).observe(document.body, { attributes: true, attributeFilter: ["class", "disabled"], childList: true, subtree: true });
  syncScope();
})();
