// Optional, browser-provided dictation. Audio is never captured by Loca;
// browsers may use their own online speech service (said in the panel, and
// once in the line above the message box the first time a person listens).
// Recognition only edits the current draft. It never sends or runs commands.
//
// A tap starts/stops inline, or hold to talk, from the first use; only the
// settings chevron opens the panel with language and recipients. The message
// box itself listens: "Listening…" where its placeholder is, the words being
// heard inside the draft (voiceInDraft), the microphone button showing the
// sound and a stop square; the line above it keeps only the first notice,
// short states and errors.

// The words heard but not settled, in the draft where they will land: after
// the settled ones, dimmer and underlined, never written. A textarea cannot
// style a run of its own text, so a copy of the box (#voiceHearing) lies over
// it while they show, the box's own text hidden under it; the caret and the
// editing stay the box's. With an empty draft and nothing heard yet, the copy
// says "Listening…" in the placeholder's colour (the box's own placeholder,
// which other parts of the app set, is left alone).
const voiceInDraft = (() => {
  const input = $("msg"), layer = $("voiceHearing");
  const COPIED = ["font", "letterSpacing", "wordSpacing", "textTransform", "textIndent", "tabSize", "lineHeight",
    "direction", "color", "paddingTop", "paddingRight", "paddingBottom", "paddingLeft"];
  // { at, to, heard, waiting }: the part of the draft the words replace (a
  // selection, or the caret when at === to), the words, and whether the box
  // is listening; null when nothing is drawn.
  let shown = null, grown = false;
  // Whether the copy shows the end of the heard words: it does while the
  // box is scrolled to its end, and follows the box once the person scrolls
  // it up.
  let following = true;
  const atEnd = () => input.scrollTop + input.clientHeight >= input.scrollHeight - 2;
  // The copy takes the box's size and look again when the box changes size
  // (the sidebar opens, the window narrows) or the look changes (theme, font
  // size: applyAppearance sets them on <html>), not only on new words.
  let pending = 0;
  const redraw = () => { if (!pending) pending = requestAnimationFrame(() => { pending = 0; if (shown) render(); }); };
  const resized = window.ResizeObserver ? new ResizeObserver(redraw) : null;
  const restyled = new MutationObserver(redraw);
  let watching = false;
  function watch(on) {
    if (on === watching) return;
    watching = on;
    if (!on) { resized?.disconnect(); restyled.disconnect(); return; }
    resized?.observe(input);
    restyled.observe(document.documentElement, { attributes: true });
  }
  function hide() {
    const was = !layer.classList.contains("hidden");
    watch(false);
    layer.classList.add("hidden");
    layer.replaceChildren();
    input.classList.remove("hearing");
    // The copy may have made the box taller: it fits its own words again.
    if (was && grown) { grown = false; autoGrow(); }
  }
  function render() {
    if (!layer || !input) return;
    const draft = input.value;
    const waiting = !!shown?.waiting && !draft && !shown.heard;
    if (!shown || (!shown.heard && !waiting)) { hide(); return; }
    // The box's own colours, read while its text is not hidden.
    input.classList.remove("hearing");
    const style = getComputedStyle(input);
    for (const key of COPIED) layer.style[key] = style[key];
    if (waiting) {
      const words = document.createElement("span");
      words.textContent = "Listening…";
      words.style.color = getComputedStyle(input, "::placeholder").color;
      layer.replaceChildren(words);
    } else {
      // What the settled words will make of the draft: the part before the
      // selection, the words, and the part after it.
      const at = Math.min(shown.at, draft.length), to = Math.min(Math.max(shown.to ?? at, at), draft.length);
      const before = draft.slice(0, at), after = draft.slice(to);
      const heard = document.createElement("span");
      heard.className = "voiceheard";
      heard.textContent = shown.heard;
      // Spaced as the settled words will be (heard() in wireVoiceInput); a
      // last empty line of the draft is a line here too.
      layer.replaceChildren(before + (before && !/\s$/.test(before) ? " " : ""), heard,
        (after && !/^\s|^[,.!?;:]/.test(after) ? " " : "") + after + "\u200b");
    }
    // Shown again: it follows the end if the box is scrolled to its end.
    if (layer.classList.contains("hidden")) following = atEnd();
    layer.classList.remove("hidden");
    input.classList.add("hearing");
    watch(true);
    // Words that wrap past the box make it taller, as typing would, up to the
    // box's own limit (autoGrow in app.js); past it the end stays in view.
    layer.style.height = "auto";
    layer.style.width = input.clientWidth + "px";
    const needed = layer.scrollHeight;
    if (needed > input.clientHeight) {
      input.style.height = Math.min(needed, window.innerHeight * 0.4) + "px";
      grown = true;
    }
    layer.style.left = input.offsetLeft + input.clientLeft + "px";
    layer.style.top = input.offsetTop + input.clientTop + "px";
    layer.style.width = input.clientWidth + "px";
    layer.style.height = input.clientHeight + "px";
    const heard = layer.querySelector(".voiceheard");
    const end = heard ? heard.offsetTop + heard.offsetHeight + parseFloat(style.paddingBottom) : 0;
    layer.scrollTop = following ? Math.max(input.scrollTop, end - layer.clientHeight) : input.scrollTop;
  }
  input?.addEventListener("scroll", () => { if (shown) { following = atEnd(); render(); } });
  window.addEventListener("resize", () => { if (shown) render(); });
  return {
    draw(next) { shown = next; render(); },
  };
})();

(function wireVoiceInput() {
  const input = $("msg"), button = $("voiceBtn"), panel = $("voicePanel");
  const settings = $("voiceSettingsBtn");
  const start = $("voiceStart"), language = $("voiceLanguage"), status = $("voiceStatus");
  const live = $("voiceLive"), liveStatus = $("voiceLiveStatus"), heardLine = $("voiceHeard");
  if (!input || !button || !panel || !settings || !start || !language || !status || !live || !liveStatus || !heardLine) return;
  const LANGUAGE_KEY = "loca-voice-language", NOTICE_KEY = "loca-voice-notice";
  const HOLD_MS = 300, HOLD_CLICK_MS = 700, FINISH_MS = 4000, LINGER_MS = 4000;
  const stored = key => { try { return localStorage.getItem(key) || ""; } catch { return ""; } };
  const store = (key, value) => { try { localStorage.setItem(key, value); } catch {} };
  const unavailable = !locaRecognizer.secure
    ? "Voice typing needs HTTPS or localhost. You can still type your message."
    : !locaRecognizer.present ? "This browser does not support voice typing. You can still type your message." : "";
  let active = null, inserting = false;
  // holdDown: the button (or Space on it) is down. holdStarted: this press
  // became a hold. holding: its recording is still open. holdAgain: pressed
  // again while the previous hold's last words were being written.
  let holdTimer = null, holdDown = false, holdByKey = false, holdStarted = false, holding = false;
  let holdAgain = false, holdEndedAt = 0, lingerTimer = null, liveOn = false;
  if (Array.from(language.options).some(option => option.value === stored(LANGUAGE_KEY))) {
    language.value = stored(LANGUAGE_KEY);
  }
  // The service notice counts for the people who were shown it, on this
  // device (wireSpeechMemory in speech.js).
  const noticeSeen = () => !!window.locaSpeechMemory?.noticeSeen(NOTICE_KEY, state.principalId);
  const firstNotice = () => liveOn && !noticeSeen() ? $("voiceDisclosure")?.textContent || "" : "";

  function context() {
    return JSON.stringify([state.buildingGen, state.server, state.room, state.name, state.principalId, state.tab]);
  }
  function editable() {
    return !!state.room && state.tab === "chat" && !input.disabled
      && !document.body.classList.contains("locked") && !panel.closest(".composer.hidden");
  }
  // `kind`: "note", "error" (after a red mark) or "listening", which the
  // line above the box only says to a screen reader, showing `notice` (the
  // first use's) if there is one.
  function draw(message, kind = "note", notice = "") {
    const listening = !!active;
    button.classList.toggle("listening", listening);
    button.classList.toggle("holding", listening && holding);
    button.classList.toggle("finishing", !!active?.finishing);
    button.setAttribute("aria-pressed", String(listening));
    button.setAttribute("aria-label", listening ? "Stop voice typing" : "Voice typing");
    button.title = listening ? "Stop voice typing" : "Voice typing: tap to start, or hold to talk";
    start.textContent = listening ? "Stop listening" : "Start listening";
    start.disabled = !!unavailable;
    language.disabled = listening || !!unavailable;
    if (message) status.textContent = message;
    if (!listening) heardLine.textContent = "";
    drawInDraft();
    drawLive(message, kind, notice);
  }
  // Inline (a tap or a hold) there is no panel: the line above the box says
  // how it starts and how it ended, then nothing.
  function hideLive() {
    clearTimeout(lingerTimer);
    liveOn = false;
    live.classList.add("hidden");
    liveStatus.textContent = "";
  }
  function drawLive(message, kind, notice) {
    if (!liveOn) return;
    clearTimeout(lingerTimer);
    if (message) {
      live.dataset.kind = kind === "listening" && notice ? "note" : kind;
      if (kind === "listening") {
        const said = document.createElement("span");
        said.className = "voicesaid";
        said.textContent = "Listening… ";
        liveStatus.replaceChildren(said, notice);
      } else liveStatus.textContent = notice ? `${message} ${notice}` : message;
    }
    live.classList.remove("hidden");
    if (!active) lingerTimer = setTimeout(hideLive, LINGER_MS);
  }
  // Words the browser has heard but not settled: shown in the draft (and the
  // panel), never written, and not announced (a screen reader would repeat
  // each half-heard word).
  function drawInDraft() {
    const run = active;
    voiceInDraft.draw(run ? { at: run.from, to: run.to, heard: run.heard || "", waiting: !!run.started && !run.finishing } : null);
  }
  // Invalidate first: even an abort callback delivered synchronously or a late
  // final result from a previous recording cannot edit the next draft.
  function stop(message = "Stopped. Review your text, then send.", kind = "note") {
    const previous = active;
    active = null;
    holding = false;
    if (!previous) hideLive();
    if (previous) { clearTimeout(previous.finishTimer); previous.recognition.abort(); }
    draw(message, kind);
  }
  // The person's own Stop keeps the words still being recognised: the
  // recogniser's stop() returns a last result, where its abort() throws
  // what it heard away. A second Stop, or a browser that never answers,
  // ends it at once.
  function finish() {
    const run = active;
    if (!run) return;
    if (run.finishing || !run.recognition.graceful) { stop(); return; }
    run.finishing = true;
    draw("Finishing… your last words are being written.");
    try { run.recognition.stop(); } catch { stop(); return; }
    run.finishTimer = setTimeout(() => { if (active === run) stop(); }, FINISH_MS);
  }
  function close() {
    stop();
    panel.classList.add("hidden");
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
    if (unavailable) { draw(unavailable, "error"); return; }
    if (window.locaAudioCall?.microphone() || locaMeeting.microphone()) { draw(`Mute your microphone in the ${locaMeeting.microphone() ? "meeting" : "call"} to use voice typing.`, "error"); return; }
    if (locaTalk.listening()) { draw("Press Mute in the call to use voice typing.", "error"); return; }
    if (locaMeetingTable.listening()) { draw("Send or cancel your question to the agent to use voice typing.", "error"); return; }
    if (!editable()) { draw("Open a loca's chat before starting voice typing.", "error"); return; }
    window.cancelSpeechOutput?.();
    window.locaVoiceRecipients?.refresh();
    window.locaVoiceRecipients?.apply();
    const caret = window.locaVoiceRecipients?.rememberSelection();
    const run = {
      context: context(), draft: input.value,
      from: caret?.start ?? input.selectionStart, to: caret?.end ?? input.selectionEnd,
      recipients: window.locaVoiceRecipients?.snapshot(),
    };
    try { run.recognition = locaRecognizer.open({ start: started, result: heard, error: failed, end: ended }); }
    catch { draw("Voice typing is unavailable in this browser. You can still type.", "error"); return; }
    // Whether the browser already allows the microphone: a hold let go
    // before listening started is then only short, not waiting for an answer.
    navigator.permissions?.query({ name: "microphone" }).then(answer => { run.permission = answer.state; }, () => { run.permission = ""; });
    active = run;
    function started() {
      // A hold let go while the browser was still asking for the microphone
      // is over: the answer is not a reason to start listening now.
      if (run.early) { run.recognition.abort(); return; }
      if (!current(run)) return;
      run.started = true;
      // The first time this person listens on this device, the line above
      // the box (or the panel, which always shows it) carries the service
      // notice, from before the browser asks for the microphone.
      const notice = firstNotice();
      window.locaSpeechMemory?.markNotice(NOTICE_KEY, state.principalId);
      draw(hold ? "Listening…" : "Listening… Speak, then stop and review your text.", "listening", notice);
    }
    // Interim words are only shown, never written: the draft changes when
    // the browser settles a phrase.
    function heard({ finals, interim }) {
      if (!current(run)) return;
      for (const words of finals) {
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
      if (active !== run) return;
      run.heard = interim.slice(-160);
      heardLine.textContent = run.heard;
      drawInDraft();
    }
    function failed(code) {
      if (!current(run)) return;
      stop(locaRecognizer.errorText(code) || "Voice typing stopped. Try again or type your message.", "error");
    }
    function ended() {
      if (active !== run) return;
      if (!current(run)) return;
      clearTimeout(run.finishTimer);
      active = null;
      holding = false;
      // The person's own Stop, or the browser ending on its own.
      draw(run.finishing ? "Stopped. Review your text, then send." : "Listening ended. Review your text, then send.");
      if (holdAgain && holdDown) { holdAgain = false; holdBegin(); }
    }
    draw("Starting microphone…", "note", firstNotice());
    try { run.recognition.start(); }
    catch { stop("Could not start voice typing. Check browser microphone permissions or type your message.", "error"); }
  }

  // Hold to talk. Where dictation is unavailable a hold is an ordinary
  // click, which says why in the strip.
  function holdBegin() {
    holdTimer = null;
    if (!holdDown || unavailable || !editable()) return;
    // Pressed again while the last hold's words are still being written:
    // begin when they are, not instead of them. A long press on the button
    // while the panel is dictating is not a hold: its click is Stop.
    if (active) { holdAgain = !!active.finishing; holdStarted = holdAgain; return; }
    holdStarted = true;
    panel.classList.add("hidden");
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
    if (!holding) return;
    holding = false;
    // Let go before the microphone opened while the browser says it still
    // has to ask (or was refused): its answer needs a click. The request is
    // left to the person; the hold is over. A browser that does not say is
    // treated as an ordinary short hold.
    if (active && !active.started && ["prompt", "denied"].includes(active.permission)) {
      active.early = true;
      clearTimeout(active.finishTimer);
      active = null;
      draw("Allow the microphone, then hold again.", "note", firstNotice());
      return;
    }
    finish();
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
    settings.setAttribute("aria-expanded", "true");
    draw(active ? "Listening… Speak, then stop and review your text." : unavailable || "Ready. Start when you want to dictate.");
    (unavailable ? $("voiceClose") : start).focus();
  }
  button.addEventListener("click", () => {
    if (Date.now() - holdEndedAt < HOLD_CLICK_MS) return;
    if (active) { finish(); return; }
    composerClosePops();
    panel.classList.add("hidden");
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
  // Capture before the Send and Stop agents handlers; Enter also sends from the textarea.
  for (const id of ["sendBtn", "stopBtn"]) $(id)?.addEventListener("click", close, true);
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
