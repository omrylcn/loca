"use strict";
// What a call can tell a person about its sound: pure functions over the
// browser's getStats reports and the time. Each is checked with plain values
// (docs/using-loca.md "Audio calls in a Birebir"). audiocall.js reads the
// reports and shows what these say.
//   read     the two levels (own microphone, the other side) and the packets in
//   judge    the warnings a person should see, each once its condition held 5 s
//   elapsed  m:ss of a duration
//   meter    a level as a meter's length, and a word for it
//   remember the last five readings of one side, newest last
//   bars     those readings as five bar heights
//   ring     a level as the width of the speaking ring around a face
//   linger   how long an attempt that ended without connecting stays in view
//   talkedLine whether a message is a connected call's line (no unread, no chime)
//   meetingLine whether a message is a line a Meeting leaves (no Call back)
//   endedText, refusedText why a call ended or was refused, in a sentence; phaseTexts what each phase says
//   mediaFailure what to tell a person whose microphone would not open
//   iceConfig  the connection services a server sent, checked, for RTCPeerConnection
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
  function judge(memory, reading, now, { muted = false, theirsMuted = false, paused = false, name = "someone" } = {}) {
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
    // Their mute comes over the call channel and shows on their face, so
    // silence while it is on says nothing more. A paused element is not
    // decoded, so its level reads 0: while playback is blocked, that is the
    // whole message.
    if (held("quiet", growing === true && silent(reading.theirs) && !paused && !theirsMuted)) warnings.push(`@${name}'s microphone is silent.`);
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

  /// An attempt that ended without connecting (not reachable, busy, not
  /// answered, declined) stays in view for LINGER ms, then the panel closes
  /// by itself. The time counts only while nobody holds the panel (a pointer
  /// over it, focus inside it). Given the last state ({ left, at, held }, or
  /// none for a new attempt), at every change of `held` and when its time is
  /// due, it returns the next one; `left` is 0 when it is time to close.
  const LINGER = 8000;
  function linger(memory, now, held) {
    const before = memory || {};
    let left = typeof before.left === "number" ? before.left : LINGER;
    if (typeof before.at === "number" && !before.held) left = Math.max(0, left - Math.max(0, now - before.at));
    return { left, at: now, held: !!held };
  }

  /// Whether a message is the line of a call that connected ("Audio call ·
  /// 3:12", protocol::audio::talked_call_text): a conversation both were
  /// in, which raises no unread count and no sound. The kind must be the
  /// server's `call`: anyone may type those words in a message. The texts
  /// both sides are held to are listed once, in docs/protocol-frames.json
  /// (call_line_texts), and checked against this and the server's own test.
  function talkedLine(message) {
    return message?.kind === "call" && /^Audio call · \d+:\d{2}(:\d{2})?$/.test(message.text || "");
  }

  /// Whether a message is the line of a call nobody answered (protocol's
  /// UNANSWERED_CALL_TEXT, listed as call_line_texts.missed): written in the caller's name, so for the other
  /// person it is a call they missed. A declined call is not: they said no.
  function missedLine(message) {
    return message?.kind === "call" && message.text === "Audio call · not answered";
  }

  /// Whether a message is a line a Meeting leaves in its loca (protocol's meeting_line_text and called_in_line_text,
  /// listed as meeting_line_texts): written by the server as `loca`, with no person behind it, so nobody is called back.
  function meetingLine(message) {
    return message?.kind === "call" && !message.sender_principal && /^Meeting · (?:(?:1 person|(?:[2-9]|[1-9]\d+) people) · [1-9]\d* min|@\S.* has a seat, called in by @\S.*)$/.test(message.text || "");
  }

  // Why a call ended (the `ended` frame's reason), and why one was refused
  // (the `error` frame's code), in a sentence. The server left a line in
  // the Birebir for an unanswered call (missed.rs), so that sentence can
  // promise it. NOT_AGAIN: the codes and reasons after which the ended panel
  // offers no Call again (the conversation no longer allows it, this browser
  // may not call, it was taken on another device). UNREACHABLE: the
  // refusals of a call that could not ring (a short panel and a tone).
  const ENDED = {
    declined: "The other person declined the call.", cancelled: "The call was cancelled.", ended: "Call ended.",
    disconnected: "The call connection was lost. Start a new call when ready.", timeout: "The call timed out.",
    eligibility_changed: "This conversation or membership no longer allows the call.",
    answered_elsewhere: "This call was answered on another device.",
  };
  const AWAY = "Not reachable right now. They will see that you called.";
  const REFUSED = {
    busy: "The other person is already on a call.", peer_offline: AWAY, offline: AWAY,
    forbidden_call: "This call is not available to this browser.", unavailable: "This conversation does not allow an audio call.",
    retry: "The call could not be placed just now. Try again.", // the server could not read what it needed: not a refusal
  };
  const NOT_AGAIN = new Set(["forbidden_call", "unavailable", "eligibility_changed", "answered_elsewhere"]);
  const UNREACHABLE = new Set(["busy", "offline", "peer_offline", "in_meeting"]);
  function endedText(reason) { return ENDED[reason] || "Call ended."; }
  // What the panel says in each phase of a call (`call` the current one, `peer` the other side).
  function phaseTexts(call, peer) {
    return { incoming: "Incoming audio call",
      microphone: call?.incoming ? "Waiting for microphone permission…" : "Calling…",
      requesting: "Calling…", ringing: "Ringing…", connecting: "Connecting audio…",
      connected: ["Connected", call?.muted && "your microphone is muted", call?.theirsOff && "their sound is off"].filter(Boolean).join(" · "),
      cancelling: "Cancelling…", away: `@${peer?.name || "They"} is reconnecting…`,
      rejoin: "This page was reloaded during the call.", rejoining: "Rejoining the call…" };
  }
  // `in_meeting`: one side sits in a Meeting; `busy` is also the one being called into a Meeting (`called`). Which side it is this page knows.
  function refusedText(code, message, { inMeeting = false, called = false } = {}) {
    if (code === "busy" && called) return "Answer the call into the Meeting first.";
    if (code === "in_meeting") return inMeeting ? "You are in a meeting. Leave it to call." : "They are in a meeting right now. Try again when it ends.";
    return REFUSED[code] || (typeof message === "string" ? message.slice(0, 240) : "Could not start the call. Try again.");
  }

  function mediaFailure(error) {
    const messages = {
      NotAllowedError: "Microphone permission was denied. Allow access in browser settings to try again.",
      NotFoundError: "No microphone is available. Connect one and try again.",
      NotReadableError: "The microphone is being used or could not be opened. Close the other recording app and retry.",
      SecurityError: "This browser does not allow microphone access here.",
    };
    return messages[error?.name] || "Could not open the microphone. Check the device and browser permissions.";
  }
  // Throws on anything but a short list of stun/turn addresses.
  function iceConfig(list) {
    if (!Array.isArray(list) || list.length > 8) throw new Error("invalid ICE configuration");
    return { iceServers: list.map(entry => {
      const urls = Array.isArray(entry.urls) ? entry.urls : [entry.urls];
      if (!urls.length || urls.length > 8 || urls.some(url => typeof url !== "string" || url.length > 1024 || !/^(stun|stuns|turn|turns):/i.test(url))) throw new Error("invalid ICE server");
      const result = { urls };
      if (typeof entry.username === "string") result.username = entry.username;
      if (typeof entry.credential === "string") result.credential = entry.credential;
      return result;
    }) };
  }

  return { read, judge, elapsed, meter, remember, bars, ring, linger, LINGER, talkedLine, missedLine, meetingLine, mediaFailure, iceConfig,
    endedText, refusedText, phaseTexts, NOT_AGAIN, UNREACHABLE };
})();
