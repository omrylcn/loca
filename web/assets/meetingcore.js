"use strict";
// The Meeting's pure parts: slot mapping, the offer's lines, who speaks, roster changes, ranks, sentences, Still there?
//
// No page, no clock, no state: meeting.js (the model) calls them, and
// tests/browser/meeting-core.spec.js checks them on their own.
const meetingCore = (() => {
  const CAP = 12;
  // The receive slot (0-based) on which seat `receiver` hears seat `sender`
  // (crates/protocol/src/media.rs slot_of), and back.
  function slotOf(sender, receiver) {
    const ok = seat => Number.isInteger(seat) && seat >= 1 && seat <= CAP;
    if (!ok(sender) || !ok(receiver) || sender === receiver) return null;
    return sender - (sender < receiver ? 1 : 2);
  }
  function seatOfSlot(slot, receiver) {
    if (!Number.isInteger(slot) || slot < 0 || slot > CAP - 2 || !Number.isInteger(receiver) || receiver < 1 || receiver > CAP) return null;
    return slot + 1 < receiver ? slot + 1 : slot + 2;
  }
  // The offer's lines in order: the audio one media receives on (this
  // person's microphone) and the receive slots (media sends on them), and,
  // of a shared screen, the video line for this person's own and the one
  // that brings the shared one.
  function sdpLines(sdp) {
    const sections = String(sdp || "").split(/\r?\n(?=m=)/).slice(1);
    const lines = sections.map(text => ({
      kind: (/^m=(\w+)/.exec(text) || [])[1] || "",
      mid: (/\na=mid:(\S+)/.exec(text) || [])[1] ?? null,
      direction: (/\na=(sendrecv|sendonly|recvonly|inactive)\b/.exec(text) || [])[1] || "sendrecv",
    })).filter(line => line.mid !== null);
    const of = (kind, direction) => lines.filter(line => line.kind === kind && line.direction === direction);
    return { send: of("audio", "recvonly")[0] || null, receive: of("audio", "sendonly"),
      screen: { to: of("video", "recvonly")[0] || null, from: of("video", "sendonly")[0] || null } };
  }
  // The loudest level heard on a slot in the last second, or null: a
  // source's timestamp is on the page's clock or, in some browsers, on the
  // wall clock; either is read as its own.
  function freshLevel(sources, perfNow, wallNow, maxAge = 1000) {
    let best = null;
    for (const source of sources || []) {
      const at = Number(source?.timestamp), level = source?.audioLevel;
      const age = at > 1e12 ? wallNow - at : perfNow - at;
      if (typeof level !== "number" || !Number.isFinite(age) || age > maxAge) continue;
      best = Math.max(best ?? 0, level);
    }
    return best;
  }
  // Who speaks, with some patience: on at `on`, kept above `off`, and only
  // off after `hold` ms below it, so a breath between words does not blink.
  const SPEAKING = { on: 0.03, off: 0.012, hold: 700 };
  function speaking(memory, level, now, limits = SPEAKING) {
    if (typeof level !== "number") return { on: false, quietSince: null };
    if (level >= limits.on || (memory?.on && level >= limits.off)) return { on: true, quietSince: null };
    if (!memory?.on) return { on: false, quietSince: null };
    const since = memory.quietSince ?? now;
    return now - since >= limits.hold ? { on: false, quietSince: null } : { on: true, quietSince: since };
  }
  // A roster's people by principal, and what changed for the live region.
  function rosterChanges(before, after, self) {
    const was = new Map((before || []).map(person => [person.principal_id, person]));
    const now = new Map((after || []).map(person => [person.principal_id, person]));
    const others = map => [...map.values()].filter(person => person.principal_id !== self);
    return {
      joined: others(now).filter(person => !was.has(person.principal_id)).map(person => person.name),
      left: others(was).filter(person => !now.has(person.principal_id)).map(person => person.name),
      hands: others(now).filter(person => person.hand_at && !was.get(person.principal_id)?.hand_at).map(person => person.name),
    };
  }
  // Raised hands in the order they were raised.
  function handQueue(people) {
    return (people || []).filter(person => Number(person.hand_at) > 0)
      .sort((a, b) => Number(a.hand_at) - Number(b.hand_at) || a.seat - b.seat);
  }
  // Ranks as the server counts them (`started_by_rank`): 3 Master, 2 Smaster,
  // 1 Operator; 0 for anyone else as an actor (as a starter, anyone else is 1).
  // Mute, remove and lower a hand: may_moderate(Mute): nobody acts on the
  // Master, only the Master on a Smaster, no one below Operator on anyone.
  function mayModerate(actor, target) {
    if (!(actor >= 1)) return false;
    if (target >= 3) return false;
    return target === 2 ? actor === 3 : true;
  }
  // End for everyone: a rank at least the starter's at start.
  function mayEnd(actor, startedBy) { return actor >= 1 && actor >= Math.max(1, Number(startedBy) || 1); }
  // Every refusal and every way out, in a sentence; never the server's word.
  const REFUSED = {
    full: "This meeting is full (12 people).",
    not_seated: "You are not in this meeting any more.",
    off: "Meetings are off in this loca. Its Operator can turn them on under This Loca › Extensions.",
    unavailable: "Meetings are unavailable right now: this Building's media service is not running.",
    elsewhere: "You are in this meeting in another tab or on another device.",
    busy: "You are on an audio call. End it to join the meeting.",
    rate: "Too many tries in a short time. Wait a moment, then try again.",
    bad_answer: "This browser's audio setup was refused. Try again, or join from another browser.",
  };
  const FORBIDDEN = {
    join: "You cannot join this meeting: you were removed from it, or you may not post in this loca.",
    evicted: "You were removed from this meeting. You can join the next one in this loca.",
    end: "Only an Operator, a Smaster or the Master ends a meeting for everyone, and not one a higher rank started.",
    person: "Your rank does not allow that for this person.",
  };
  function refusal(code, doing = "") {
    if (code === "forbidden") return FORBIDDEN[doing] || "That is not allowed in this meeting.";
    if (code === "not_seated" && doing === "end") return "This meeting has already ended.";
    return REFUSED[code] || "The meeting could not do that. Try again.";
  }
  function leftText(reason, by) {
    const who = typeof by === "string" && by ? `@${by.slice(0, 64)}` : "";
    return {
      left: "You left the meeting.",
      replaced: "The meeting moved to your other tab or device.",
      eligibility_changed: "You can no longer be in this meeting: your seat here, or your right to post, changed.",
      ended: who ? `${who} ended the meeting for everyone.` : "The meeting ended.",
      lost: "Your seat in the meeting was let go while you were away.",
      evicted: who ? `${who} removed you from the meeting.` : "You were removed from the meeting.",
    }[reason] || "You are no longer in the meeting.";
  }
  // "Ada joined the meeting.", "Ada and Kerem left the meeting.", "Ada, Kerem and 2 more joined…".
  function namesSentence(names, verb) {
    const n = names.map(name => `@${name}`);
    const list = n.length <= 2 ? n.join(" and ") : n.length === 3 ? `${n[0]}, ${n[1]} and ${n[2]}` : `${n[0]}, ${n[1]} and ${n.length - 2} more`;
    return n.length ? `${list} ${verb} the meeting.` : "";
  }
  // "Still there?": alone for five minutes, ten minutes without a sound, and
  // every two hours; a minute without an answer leaves. A sound answers the
  // silence, someone joining the being alone, only the button the long one.
  const WATCH = { alone: 5 * 60e3, silent: 10 * 60e3, every: 2 * 60 * 60e3, answer: 60e3 };
  function watchStep(watch, { alone, heard, measured }, now) {
    const w = { ...watch };
    if (heard || !measured) w.lastSound = now;
    w.aloneSince = alone ? w.aloneSince ?? now : null;
    if (w.asking) {
      if ((w.asking === "silence" && heard) || (w.asking === "alone" && !alone)) return { ...w, asking: null, since: null, leave: false };
      return { ...w, leave: now - w.since >= WATCH.answer };
    }
    const asking = now - w.lastCheck >= WATCH.every ? "long"
      : w.aloneSince !== null && now - w.aloneSince >= WATCH.alone ? "alone"
      : now - w.lastSound >= WATCH.silent ? "silence" : null;
    return { ...w, asking, since: asking ? now : null, leave: false };
  }
  function clock(ms) {
    const s = Math.max(0, Math.floor(ms / 1000)), h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, pad = v => String(v).padStart(2, "0");
    return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  }
  return { CAP, slotOf, seatOfSlot, sdpLines, freshLevel, speaking, rosterChanges, handQueue, mayModerate, mayEnd,
    refusal, leftText, namesSentence, watchStep, clock, WATCH };
})();
