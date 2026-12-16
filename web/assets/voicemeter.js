"use strict";
// The voice typing meters: the live trace in the microphone button and the level bar of the voice typing panel.
// While dictation listens they move with the microphone (the trace is a row
// of dots where nothing is heard, or nothing can be measured); otherwise the
// button is the microphone again and the bar lies flat and grey
// (docs/using-loca.md "Voice typing"). With reduced motion the button shows
// five stepped bars instead of the trace.
//
// The browser's speech recognition gives a page no sound to measure, so this
// opens its own microphone stream for the analyser alone (callwave.js
// probe: connected to nothing, never heard), only while listening, and
// stops its tracks the moment listening stops or fails. It never asks for
// the microphone itself: it opens the stream only when the Permissions API
// says the microphone is granted (recognition's own prompt grants it); with
// no such answer it opens nothing, and after a refusal it does not ask again
// on this page. Then the button keeps its row of dots and the panel's bar
// lies flat. Nothing here can stop recognition: a stream that fails to open
// or ends only leaves the bar flat.
//
// It does not change voice.js: it follows the microphone button's
// aria-pressed, which voice.js sets while it listens.
(function wireVoiceMeter() {
  const button = $("voiceBtn"), canvas = $("voiceLiveWave"), bars = $("voiceLiveBars");
  const level = $("voiceLevel"), fill = $("voiceLevelFill");
  if (!button || !canvas || !bars || !level || !fill || typeof callWave !== "object") return;
  const motionQuery = window.matchMedia?.("(prefers-reduced-motion: reduce)");
  const still = () => document.documentElement.dataset.motion === "reduced" || !!motionQuery?.matches;
  let session = 0, stream = null, probe = null, trace = [], history = [], at = 0, steppedAt = 0, refused = false, watching = null;
  let on = false;

  function paint(value) {
    const stepped = still();
    canvas.classList.toggle("hidden", stepped || !on);
    bars.classList.toggle("hidden", !stepped || !on);
    if (on && !stepped) callWave.draw(canvas, trace);
    if (on && stepped) {
      const heights = callSignals.bars(history);
      bars.querySelectorAll("i").forEach((bar, i) => bar.style.setProperty("--h", (heights[i] ?? 0).toFixed(2)));
    }
    // The panel's bar: by loudness, in five steps with reduced motion.
    const share = value === null ? 0 : callWave.height(value);
    const width = stepped ? Math.round(share * 5) / 5 : share;
    fill.style.setProperty("--level", width.toFixed(3));
    level.classList.toggle("on", value !== null);
  }
  const frames = callWave.frames(now => {
    if (now - at < 66) return; // fifteen bars a second, as the call's
    at = now;
    const value = probe ? probe.read() : null;
    trace = callWave.remember(trace, value);
    // The stepped bars change ten times a second, as the call's do.
    if (now - steppedAt >= 100) { steppedAt = now; history = callSignals.remember(history, value); }
    paint(value);
  });

  function release() {
    session++;
    frames.run(false);
    if (watching) { watching.onchange = null; watching = null; }
    probe?.release(); probe = null;
    for (const track of stream?.getTracks?.() || []) { try { track.stop(); } catch {} }
    stream = null; trace = []; history = [];
    paint(null);
  }
  async function open(mine) {
    if (refused || mine !== session) return;
    try {
      const opened = await navigator.mediaDevices.getUserMedia({ audio: true, video: false });
      if (mine !== session) { for (const track of opened.getTracks()) track.stop(); return; }
      stream = opened;
      probe = callWave.probe(stream);
      // The device taken from it (some phones give the microphone to one
      // user at a time): the bar lies flat; recognition is not touched.
      for (const track of stream.getAudioTracks()) track.addEventListener("ended", () => {
        if (mine !== session) return;
        frames.run(false); probe?.release(); probe = null; paint(null);
      });
      frames.run(!document.hidden);
    } catch { refused = true; }
  }
  // Only with the permission already given: never a prompt of its own.
  async function listen() {
    release();
    const mine = session;
    if (refused || !navigator.mediaDevices?.getUserMedia) return;
    // No Permissions API, or one that cannot say: not known to be granted,
    // so nothing is opened (a getUserMedia here could prompt on its own).
    let permission = null;
    try { permission = await navigator.permissions?.query({ name: "microphone" }); } catch {}
    if (mine !== session || !permission) return;
    if (permission.state === "granted") { open(mine); return; }
    if (permission.state === "denied") return;
    // Recognition's prompt is up: open once the person allows it.
    watching = permission;
    permission.onchange = () => { if (permission.state === "granted" && mine === session) open(mine); };
  }
  // voice.js sets aria-pressed again with every line it writes: only a
  // change between listening and not starts or stops the meter.
  function follow() {
    const listening = button.getAttribute("aria-pressed") === "true";
    if (listening === on) return;
    on = listening;
    if (on) listen(); else release();
  }
  new MutationObserver(follow).observe(button, { attributes: true, attributeFilter: ["aria-pressed"] });
  document.addEventListener("visibilitychange", () => frames.run(!!stream && !document.hidden));
  paint(null);
})();
