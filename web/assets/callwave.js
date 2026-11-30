"use strict";
// The live trace of a voice: under each face of an audio call, in its
// minimized pill, and wherever else a microphone's sound should be seen
// (docs/using-loca.md "Audio calls in a Birebir"). Two parts:
//   the core, pure, checked with plain values (tests/browser/call-wave.spec.js)
//     level     the loudness (RMS, 0..1) of one buffer of samples
//     remember  the last POINTS levels, newest last; unknown is null
//     height    a level as a share (0..1) of the trace's half height
//     shape     those levels as thin bars mirrored about the middle of a
//               box (2 px wide, 2 px apart, newest on the right), and
//               whether all of them are silence (a row of 2 px dots)
//   the measuring, Web Audio in sounds.js's one audio context
//     probe     an AnalyserNode on a stream: read() its level now, or null
//               where nothing can be measured; release()
//     frames    a requestAnimationFrame loop that runs only while asked to
//   draw, the look: a trace on the canvas its owner hands over
// An analyser only listens: it is connected to nothing after it, never to
// the speakers, so a microphone measured here is never heard.
const callWave = (() => {
  // Enough history for the widest trace (120 px: 30 bars).
  const POINTS = 40;
  // A bar and the gap after it; a silent bar is a dot this size.
  const BAR = 2, GAP = 2, DOT = 2;
  // Below -50 dBFS is a room, not a voice: the trace lies flat there.
  const FLOOR_DB = -50;

  function level(samples) {
    if (!samples || !samples.length) return null;
    let sum = 0;
    for (let i = 0; i < samples.length; i++) sum += samples[i] * samples[i];
    return Math.min(1, Math.sqrt(sum / samples.length));
  }

  const known = value => typeof value === "number" && Number.isFinite(value);
  function remember(trace, value) {
    return [...(trace || []).slice(1 - POINTS), known(value) ? value : null];
  }

  /// By loudness, from the floor (0) to full scale (1).
  function height(value) {
    if (!known(value) || value <= 0) return 0;
    return Math.max(0, Math.min(1, (20 * Math.log10(value) - FLOOR_DB) / -FLOOR_DB));
  }

  /// The trace in a `width` x `tall` box: as many bars as fit, BAR wide and
  /// GAP apart, the newest at the right edge, each [x, height, voiced]
  /// centred on the middle line. A bar too low to see (silence, a level
  /// before the first, one not measured) is a DOT, not voiced. `flat` when
  /// every bar is one.
  function shape(trace, width, tall) {
    const count = Math.max(0, Math.floor((width + GAP) / (BAR + GAP)));
    const recent = (trace || []).slice(-count);
    const levels = [...Array(count - recent.length).fill(0), ...recent];
    const highest = Math.max(DOT, tall - 2);
    const bars = levels.map((value, i) => {
      const x = width - BAR - (count - 1 - i) * (BAR + GAP);
      const h = Math.round(height(value) * highest * 100) / 100;
      return h < DOT + 0.5 ? [x, DOT, false] : [x, h, true];
    });
    return { bars, flat: bars.every(([, , voiced]) => !voiced) };
  }

  // A stream nothing can be measured on (no audio context yet, a browser
  // without Web Audio, a stream it does not accept) gets a probe that reads
  // null: the level is unknown, never silence.
  function probe(stream) {
    const none = { stream, read: () => null, release() {} };
    const context = typeof soundAudio === "function" ? soundAudio() : null;
    if (!context || !stream) return none;
    try {
      const source = context.createMediaStreamSource(stream);
      const analyser = context.createAnalyser();
      analyser.fftSize = 1024;
      source.connect(analyser); // and to nothing else
      const buffer = new Float32Array(analyser.fftSize);
      return {
        stream,
        read() {
          if (context.state !== "running") return null;
          analyser.getFloatTimeDomainData(buffer);
          return level(buffer);
        },
        release() { try { source.disconnect(); } catch {} },
      };
    } catch { return none; }
  }

  function frames(step) {
    let id = 0;
    const tick = now => { id = requestAnimationFrame(tick); step(now); };
    return {
      run(on) {
        if (on && !id) id = requestAnimationFrame(tick);
        else if (!on && id) { cancelAnimationFrame(id); id = 0; }
      },
    };
  }

  // The trace's look, for whoever owns the canvas (callpanel.js for the
  // call, voicemeter.js for dictation): rounded bars in the accent
  // (--wave-on), and the silent ones as dots in a quiet grey (--wave-off);
  // `quiet` (muted) draws only dots. Both colours are the canvas's own CSS
  // properties, so a theme changes them. The canvas says in data-flat
  // whether it shows only dots, for a test to read.
  function draw(canvas, trace, quiet = false) {
    const width = canvas.clientWidth, tall = canvas.clientHeight;
    if (!width || !tall) return;
    const ratio = window.devicePixelRatio || 1;
    const w = Math.round(width * ratio), h = Math.round(tall * ratio);
    if (canvas.width !== w) canvas.width = w;
    if (canvas.height !== h) canvas.height = h;
    const { bars, flat } = shape(quiet ? [] : trace, width, tall);
    const still = String(flat);
    if (canvas.dataset.flat !== still) canvas.dataset.flat = still;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const style = getComputedStyle(canvas);
    const on = style.getPropertyValue("--wave-on").trim() || "currentColor";
    const off = style.getPropertyValue("--wave-off").trim() || "gray";
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, tall);
    const mid = tall / 2;
    for (const [x, barHeight, voiced] of bars) {
      ctx.fillStyle = voiced ? on : off;
      ctx.beginPath();
      if (typeof ctx.roundRect === "function") ctx.roundRect(x, mid - barHeight / 2, BAR, barHeight, BAR / 2);
      else ctx.rect(x, mid - barHeight / 2, BAR, barHeight);
      ctx.fill();
    }
  }

  return { POINTS, level, remember, height, shape, probe, frames, draw };
})();
