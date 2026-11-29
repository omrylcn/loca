"use strict";
// What a call can tell a person about its sound (docs/using-loca.md "Audio
// calls in a Birebir"): pure functions over the browser's getStats reports
// and the time, so each is checked with plain values. audiocall.js reads the
// reports and shows what these say.
//   read     the two levels (own microphone, the other side) and the packets in
//   judge    the warnings a person should see, each once its condition held 5 s
//   elapsed  m:ss of a duration
//   meter    a level as a meter's length, and a word for it
//   remember the last five readings of one side, newest last
//   bars     those readings as five bar heights
//   ring     a level as the width of the speaking ring around a face
const callSignals = (() => {
  // Digital silence, not a quiet room: a microphone that works gives a small
  // level even in silence; a dead or muted device gives none at all.
  const SILENT = 0.00001;
  const WARN_AFTER = 5000;

  /// The own microphone's level (media-source), the other side's (inbound
  /// audio) and the packets received from it; null where the browser reports
  /// nothing.
  function read(reports) {
    const out = { mine: null, theirs: null, packets: null };
    for (const report of reports) {
      if (report.kind !== "audio") continue;
      if (report.type === "media-source" && typeof report.audioLevel === "number") out.mine = Math.max(out.mine ?? 0, report.audioLevel);
      if (report.type === "inbound-rtp") {
        if (typeof report.audioLevel === "number") out.theirs = Math.max(out.theirs ?? 0, report.audioLevel);
        if (typeof report.packetsReceived === "number") out.packets = (out.packets ?? 0) + report.packetsReceived;
      }
    }
    return out;
  }

  const silent = level => typeof level === "number" && level < SILENT;
  /// The sentences to show now, given the latest reading. `memory` is the
  /// call's own object, kept between readings (when each condition began,
  /// the last packet count). A condition is told once it has held for five
  /// seconds, and no longer once it ends. `blocked`: sound arrives and this
  /// browser does not play it, so the panel offers to play it.
  function judge(memory, reading, now, { muted = false, paused = false, name = "someone" } = {}) {
    const known = typeof reading.packets === "number";
    const growing = known && typeof memory.packets === "number" ? reading.packets > memory.packets : null;
    if (known) memory.packets = reading.packets;
    memory.since ||= {};
    const held = (key, condition) => {
      if (!condition) { delete memory.since[key]; return false; }
      if (!(key in memory.since)) memory.since[key] = now;
      return now - memory.since[key] >= WARN_AFTER;
    };
    const arriving = growing === true || (growing === null && typeof reading.theirs === "number" && !silent(reading.theirs));
    const warnings = [];
    if (held("mine", !muted && silent(reading.mine))) warnings.push("Your microphone is silent. Check which microphone the browser uses.");
    // Packets that do not come are the connection; packets that come silent
    // are the other person's microphone. Without packet counts, silence is
    // all that can be said.
    if (held("none", growing === false || (growing === null && silent(reading.theirs)))) warnings.push(`No sound is arriving from @${name}.`);
    // No mute crosses the wire: a muted microphone sends silence too. And a
    // paused element is not decoded, so its level reads 0: while playback is
    // blocked, that is the whole message.
    if (held("quiet", growing === true && silent(reading.theirs) && !paused)) warnings.push(`@${name}'s microphone is muted or silent.`);
    const blocked = held("blocked", arriving && paused);
    if (blocked) warnings.push("Sound is arriving but this browser blocked playback.");
    return { warnings, blocked };
  }

  function elapsed(ms) {
    const seconds = Math.max(0, Math.floor(ms / 1000));
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
  }

  /// A level (0..1, linear) as a meter's length (0..1, by loudness: -60 dB to
  /// 0 dB), and the one word a screen reader gets, which changes rarely.
  function meter(level) {
    if (typeof level !== "number" || level <= 0) return { length: 0, word: "silent" };
    const length = Math.max(0, Math.min(1, (20 * Math.log10(level) + 60) / 60));
    return { length, word: length >= 0.5 ? "sound" : length > 0 ? "quiet" : "silent" };
  }

  // The bars are a short history, not decoration: one bar per reading, so
  // speech scrolls through them and silence lies flat. A level the browser
  // did not report is unknown (null), never silence: it is kept apart all
  // the way to the page, which then claims nothing.
  const HISTORY = 5;
  const known = level => typeof level === "number" && Number.isFinite(level);
  function remember(history, level) {
    return [...(history || []).slice(1 - HISTORY), known(level) ? level : null];
  }
  /// Five heights (0..1, or null where unknown), oldest first; before the
  /// first readings there was nothing to hear.
  function bars(history) {
    const recent = (history || []).slice(-HISTORY);
    return [...Array(HISTORY - recent.length).fill(0), ...recent].map(level => known(level) ? meter(level).length : null);
  }
  /// The speaking ring's width in pixels: none at silence, 6 at full level,
  /// null when the level is unknown.
  function ring(level) {
    return known(level) ? Math.round(meter(level).length * 60) / 10 : null;
  }

  return { read, judge, elapsed, meter, remember, bars, ring };
})();
