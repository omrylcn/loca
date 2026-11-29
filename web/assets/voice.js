// Optional, browser-provided dictation. Audio is never captured by Loca;
// browsers may use their own online speech service (disclosed before Start).
// Recognition only edits the current draft. It never sends or runs commands.
//
// First use shows the panel's service notice. After that a tap starts/stops
// inline, or hold to talk; a separate settings control keeps language and
// recipients available without opening settings for every sentence.
(function wireVoiceInput() {
  const input = $("msg"), button = $("voiceBtn"), panel = $("voicePanel");
  const settings = $("voiceSettingsBtn");
  const start = $("voiceStart"), language = $("voiceLanguage"), status = $("voiceStatus");
  const live = $("voiceLive"), liveStatus = $("voiceLiveStatus"), liveHeard = $("voiceLiveHeard"), heardLine = $("voiceHeard");
  if (!input || !button || !panel || !settings || !start || !language || !status || !live || !liveStatus || !liveHeard || !heardLine) return;
  const LANGUAGE_KEY = "loca-voice-language", NOTICE_KEY = "loca-voice-notice";
  const HOLD_MS = 300, HOLD_CLICK_MS = 700, FINISH_MS = 4000, LINGER_MS = 4000;
  const stored = key => { try { return localStorage.getItem(key) || ""; } catch { return ""; } };
  const store = (key, value) => { try { localStorage.setItem(key, value); } catch {} };
  const Recognition = window.SpeechRecognition || window.webkitSpeechRecognition;
  const unavailable = !window.isSecureContext
    ? "Voice typing needs HTTPS or localhost. You can still type your message."
    : !Recognition ? "This browser does not support voice typing. You can still type your message." : "";
  let active = null, inserting = false;
  // holdDown: the button (or Space on it) is down. holdStarted: this press
  // became a hold. holding: its recording is still open. holdAgain: pressed
  // again while the previous hold's last words were being written.
  let holdTimer = null, holdDown = false, holdByKey = false, holdStarted = false, holding = false;
  let holdAgain = false, holdEndedAt = 0, lingerTimer = null, liveOn = false;
  if (Array.from(language.options).some(option => option.value === stored(LANGUAGE_KEY))) {
    language.value = stored(LANGUAGE_KEY);
  }
  // The panel's notice counts for the person who read it, on this device.
  const noticeSeen = () => !!state.principalId && stored(NOTICE_KEY) === state.principalId;

  function context() {
    return JSON.stringify([state.buildingGen, state.server, state.room, state.name, state.principalId, state.tab]);
  }
  function editable() {
    return !!state.room && state.tab === "chat" && !input.disabled
      && !document.body.classList.contains("locked") && !panel.closest(".composer.hidden");
  }
  function draw(message) {
    const listening = !!active;
    button.classList.toggle("listening", listening);
    button.setAttribute("aria-pressed", String(listening));
    button.setAttribute("aria-label", listening ? "Stop voice typing" : "Voice typing");
    button.title = listening ? "Stop voice typing" : noticeSeen() ? "Voice typing: tap to start, or hold to talk" : "Voice typing";
    start.textContent = listening ? "Stop listening" : "Start listening";
    start.disabled = !!unavailable;
    language.disabled = listening || !!unavailable;
    if (message) status.textContent = message;
    if (!listening) drawHeard("");
    drawLive(message);
  }
  // A hold has no panel, so its state is shown in a strip above the message
  // box: what is being heard, then how it ended, then nothing.
  function hideLive() {
    clearTimeout(lingerTimer);
    liveOn = false;
    live.classList.add("hidden");
    liveStatus.textContent = "";
    liveHeard.textContent = "";
  }
  function drawLive(message) {
    if (!liveOn) return;
    clearTimeout(lingerTimer);
    if (message) liveStatus.textContent = message;
    live.classList.remove("hidden");
    if (!active) lingerTimer = setTimeout(hideLive, LINGER_MS);
  }
  // Words the browser has heard but not settled: shown, never written, and
  // not announced (a screen reader would repeat each half-heard word).
  function drawHeard(heard) {
    heardLine.textContent = heard;
    liveHeard.textContent = heard;
  }
  // Invalidate first: even an abort callback delivered synchronously or a late
  // final result from a previous recording cannot edit the next draft.
  function stop(message = "Stopped. Review your text, then send.") {
    const previous = active;
    active = null;
    holding = false;
    if (!previous) hideLive();
    if (previous) { clearTimeout(previous.finishTimer); try { previous.recognition.abort(); } catch {} }
    draw(message);
  }
  // The person's own Stop keeps the words still being recognised: the
  // recogniser's stop() returns a last result, where its abort() throws
  // what it heard away. A second Stop, or a browser that never answers,
  // ends it at once.
  function finish() {
    const run = active;
    if (!run) return;
    if (run.finishing || typeof run.recognition.stop !== "function") { stop(); return; }
    run.finishing = true;
    draw("Finishing… your last words are being written.");
    try { run.recognition.stop(); } catch { stop(); return; }
    run.finishTimer = setTimeout(() => { if (active === run) stop(); }, FINISH_MS);
  }
  function close() {
    stop();
    panel.classList.add("hidden");
    button.setAttribute("aria-expanded", "false");
    settings.setAttribute("aria-expanded", "false");
  }
  window.cancelVoiceInput = close;
  function current(run) {
    if (active !== run) return false;
    if (context() !== run.context || input.value !== run.draft || !editable()
      || (window.locaVoiceRecipients && !window.locaVoiceRecipients.valid(run.recipients))) {
      stop("Voice typing stopped because the message or view changed.");
      return false;
    }
    return true;
  }
  function begin({ hold = false } = {}) {
    if (active) { finish(); return; }
    if (unavailable) { draw(unavailable); return; }
    if (window.locaAudioCall?.busy()) { draw("End the audio call before starting voice typing."); return; }
    if (!editable()) { draw("Open a loca's chat before starting voice typing."); return; }
    window.cancelSpeechOutput?.();
    window.locaVoiceRecipients?.refresh();
    window.locaVoiceRecipients?.apply();
    const caret = window.locaVoiceRecipients?.rememberSelection();
    let recognition;
    try { recognition = new Recognition(); }
    catch { draw("Voice typing is unavailable in this browser. You can still type."); return; }
    const run = {
      recognition, context: context(), draft: input.value,
      from: caret?.start ?? input.selectionStart, to: caret?.end ?? input.selectionEnd, processed: new Set(),
      recipients: window.locaVoiceRecipients?.snapshot(),
    };
    recognition.lang = language.value || navigator.language || "en-US";
    recognition.continuous = true;
    // Interim results are only shown, never written: the draft changes when
    // the browser settles a phrase.
    recognition.interimResults = true;
    active = run;
    recognition.onstart = () => {
      if (!current(run)) return;
      // The microphone opened from the panel, beside its notice: holding
      // the button works for this person on this device from now on.
      if (!hold && state.principalId) store(NOTICE_KEY, state.principalId);
      draw(hold ? "Listening…" : "Listening… Speak, then stop and review your text.");
    };
    recognition.onresult = (event) => {
      if (!current(run)) return;
      let heard = "";
      for (let i = event.resultIndex; i < event.results.length; i++) {
        const result = event.results[i];
        if (!result.isFinal) { heard += String(result[0]?.transcript || ""); continue; }
        if (run.processed.has(i)) continue;
        run.processed.add(i);
        const words = String(result[0]?.transcript || "").trim();
        if (!words) continue;
        const before = input.value.slice(0, run.from), after = input.value.slice(run.to);
        const text = (before && !/\s$/.test(before) ? " " : "") + words
          + (after && !/^\s|^[,.!?;:]/.test(after) ? " " : "");
        inserting = true;
        try {
          composerReplace(run.from, run.to, text);
          run.from += text.length;
          run.to = run.from;
          run.draft = input.value;
        } finally { inserting = false; }
      }
      if (active === run) drawHeard(heard.trim().slice(-160));
    };
    recognition.onerror = (event) => {
      if (!current(run)) return;
      const messages = {
        "not-allowed": "Microphone or speech permission was denied. Allow it in browser settings to retry, or type your message.",
        "service-not-allowed": "The browser's speech service is not allowed. You can still type your message.",
        "audio-capture": "No microphone is available. Connect one or type your message.",
        "no-speech": "No speech was detected. Start again when ready.",
        "network": "The browser's speech service could not connect. Try again or type your message.",
        "language-not-supported": "The selected speech language is unavailable. Choose another language or type your message.",
      };
      stop(messages[event.error] || "Voice typing stopped. Try again or type your message.");
    };
    recognition.onend = () => {
      if (active !== run) return;
      if (!current(run)) return;
      clearTimeout(run.finishTimer);
      active = null;
      holding = false;
      draw("Listening ended. Review your text, then send.");
      if (holdAgain && holdDown) { holdAgain = false; holdBegin(); }
    };
    draw("Starting microphone…");
    try { recognition.start(); }
    catch { stop("Could not start voice typing. Check browser microphone permissions or type your message."); }
  }

  // Hold to talk. Until the notice has been read, a hold is an ordinary
  // click and opens the panel that shows it.
  function holdBegin() {
    holdTimer = null;
    if (!holdDown || unavailable || !noticeSeen() || !editable()) return;
    // Pressed again while the last hold's words are still being written:
    // begin when they are, not instead of them. A long press on the button
    // while the panel is dictating is not a hold: its click is Stop.
    if (active) { holdAgain = !!active.finishing; holdStarted = holdAgain; return; }
    holdStarted = true;
    panel.classList.add("hidden");
    button.setAttribute("aria-expanded", "false");
    settings.setAttribute("aria-expanded", "false");
    composerClosePops();
    holding = true;
    liveOn = true;
    begin({ hold: true });
  }
  function holdPress() {
    holdDown = true;
    holdAgain = false;
    clearTimeout(holdTimer);
    holdTimer = setTimeout(holdBegin, HOLD_MS);
  }
  function holdRelease() {
    if (!holdDown) return;
    holdDown = false; holdByKey = false; holdAgain = false;
    clearTimeout(holdTimer);
    holdTimer = null;
    if (!holdStarted) return;
    holdStarted = false;
    // The click that ends this press is part of the hold, whenever the
    // browser delivers it (a touch's click comes as an event of its own).
    holdEndedAt = Date.now();
    if (holding) { holding = false; finish(); }
  }
  button.addEventListener("pointerdown", event => {
    if (event.button !== 0) return;
    try { button.setPointerCapture(event.pointerId); } catch {}
    holdPress();
  });
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) button.addEventListener(type, holdRelease);
  window.addEventListener("blur", holdRelease);
  button.addEventListener("keydown", event => {
    if (event.key === " " && !event.repeat) { holdByKey = true; holdPress(); }
  });
  // Writing a settled phrase moves the focus to the message box while Space
  // is still down: its repeats must not type spaces there, and its release
  // must still end the hold, wherever the focus is by then.
  document.addEventListener("keydown", event => {
    if (holdByKey && event.key === " " && (event.repeat || event.target !== button)) event.preventDefault();
  }, true);
  document.addEventListener("keyup", event => {
    if (!holdByKey || event.key !== " ") return;
    if (event.target !== button) event.preventDefault();
    holdRelease();
  }, true);
  button.addEventListener("contextmenu", event => { if (holdDown) event.preventDefault(); });
  language.addEventListener("change", () => store(LANGUAGE_KEY, language.value));

  button.addEventListener("mousedown", event => event.preventDefault());
  function openSettings() {
    const opening = panel.classList.contains("hidden");
    if (!opening) { close(); return; }
    window.locaVoiceRecipients?.rememberSelection();
    composerClosePops();
    hideLive();
    panel.classList.remove("hidden");
    window.locaVoiceRecipients?.refresh();
    button.setAttribute("aria-expanded", "true");
    settings.setAttribute("aria-expanded", "true");
    draw(active ? "Listening… Speak, then stop and review your text." : unavailable || "Ready. Start when you want to dictate.");
    (unavailable ? $("voiceClose") : start).focus();
  }
  button.addEventListener("click", () => {
    if (Date.now() - holdEndedAt < HOLD_CLICK_MS) return;
    if (active) { finish(); return; }
    if (!noticeSeen() || unavailable) { openSettings(); return; }
    composerClosePops();
    panel.classList.add("hidden");
    button.setAttribute("aria-expanded", "false");
    settings.setAttribute("aria-expanded", "false");
    liveOn = true;
    begin();
  });
  settings.addEventListener("mousedown", event => event.preventDefault());
  settings.addEventListener("click", openSettings);
  start.addEventListener("click", () => begin());
  document.addEventListener("voice-recipients-change", () => {
    if (active) stop("Recipients changed. Review the mentions, then start again.");
  });
  $("voiceClose").addEventListener("click", () => { close(); button.focus(); });
  input.addEventListener("input", () => {
    if (active && !inserting) stop("Voice typing stopped while you edit the message.");
  });
  // Capture before Send/clear handlers; Enter also sends from the textarea.
  for (const id of ["sendBtn", "clearBtn", "stopBtn"]) $(id)?.addEventListener("click", close, true);
  input.addEventListener("keydown", event => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) close();
  }, true);
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && (active || !panel.classList.contains("hidden"))) { close(); button.focus(); }
  });
  document.addEventListener("click", event => {
    // A click elsewhere while the last words are being written is the
    // person going to read them, not a reason to throw them away.
    if (active?.finishing) return;
    if (!event.target.closest("#voicePanel, #voiceBtn, #voiceSettingsBtn")) close();
  });
  document.addEventListener("visibilitychange", () => { if (document.hidden) close(); });
  window.addEventListener("pagehide", close);
  // Tab switches and locked/disabled composers must stop the microphone,
  // even when no further speech results arrive.
  new MutationObserver(() => { if (active && !editable()) close(); })
    .observe(document.body, { subtree: true, attributes: true, attributeFilter: ["class", "disabled"] });
  draw(unavailable);
})();
