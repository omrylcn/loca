"use strict";
// Calling a person into a Meeting in the browser: the caller's list and each call's state, and the ring on the devices of the person called.
//
// The server decides everything (docs/protocol.md "Calling a person in"):
// this file keeps what it last said and asks again. The caller's part is
// painted by meetingpanel.js from view(); the ring is shown in the audio
// call's own panel, as a Birebir call's (over(), which audiocall.js applies to its
// model, as talk.js's), with its tone, title and desktop notice (ring()).
// Accepting opens the loca and joins there (meetingstart.js join()): the
// server gave the seat with its answer. meeting.js routes the frames and the
// presses here; nothing is kept beyond this page.
const locaMeetingCall = (() => {
  const LATE = 2000, SHOWN = 8000, ANSWER = 15000, ASK_AGAIN = 1100;
  const STATES = { asking: "Calling…", ringing: "Calling…", accepted: "Joining…", declined: "Declined", no_answer: "No answer",
    busy: "Busy", away: "Not here", full: "The meeting is full" };
  const going = state => ["asking", "ringing", "accepted"].includes(state);
  const REFUSED = {
    full: "This meeting is full (12).", no_seat: "This loca has no free seat.", rate: "Wait a moment, then call again.",
    too_many: "Wait for an answer before you call someone else.", off: "Calling is turned off in this loca.",
    unavailable: "Loca could not place the call just now. Try again.", not_seated: "Join the meeting to call someone.",
  };
  const ENDED = {
    cancelled: "The call was cancelled.", timeout: "You did not answer in time.", ended: "The meeting ended.",
    answered_elsewhere: "You answered on another device.", declined: "You declined on another device.",
    full: "The meeting is full.", unavailable: "You can no longer join this meeting.", gone: "The call has ended.",
  };
  // What meeting.js lends (wire): send(frame), changed(), and cannot: why this browser joins no meeting, or "".
  let send = () => false, changed = () => {}, cannot = "";
  // The caller: whether the list is open, what was typed, the people last
  // listed, and each call's state by principal ({ state, name, timer }).
  let open = false, query = "", people = null, seatsFull = false, room = "", warning = "", warned = null, askedAt = 0, askTimer = null;
  const calls = new Map();
  // Calls sent and not answered yet, in order: a refusal names no person.
  let sent = [];
  // The person called: { id, caller, loca, phase: ringing|answering|over, text, warning, timer }.
  let rung = null;

  // ---- The caller ------------------------------------------------------
  function clearCalls() {
    for (const call of calls.values()) clearTimeout(call.timer);
    calls.clear(); sent = [];
  }
  // Another meeting, or none: nothing of the last one stays.
  function follow(now) {
    if (now === room) return;
    room = now; open = false; query = ""; people = null; seatsFull = false; warning = "";
    clearTimeout(askTimer); askTimer = null;
    clearCalls();
  }
  // The server answers one list a second: an earlier ask waits its turn.
  function ask() {
    clearTimeout(askTimer); askTimer = null;
    const wait = askedAt + ASK_AGAIN - Date.now();
    if (wait > 0) { askTimer = setTimeout(() => { if (open) { ask(); changed(); } }, wait); return; }
    askedAt = Date.now();
    if (!send({ t: "meeting_callable", room })) warn(REFUSED.unavailable);
  }
  function warn(text) {
    clearTimeout(warned);
    warning = text;
    warned = setTimeout(() => { warning = ""; changed(); }, SHOWN);
  }
  function set(id, state, name) {
    const before = calls.get(id);
    clearTimeout(before?.timer);
    const call = { state, name: name || before?.name || "", timer: null };
    // A state that ends stays to be read; a call whose end never came (a
    // channel that dropped) does not ring on here for good.
    call.timer = setTimeout(() => { if (calls.get(id) === call) { if (going(call.state)) set(id, "no_answer"); else calls.delete(id); changed(); } },
      state === "asking" ? ANSWER : going(state) ? 45000 + LATE : SHOWN);
    calls.set(id, call);
  }
  function call(id) {
    const person = people?.find(p => p.id === id);
    if (!person || going(calls.get(id)?.state)) return;
    warning = "";
    if (!send({ t: "meeting_call", room, principal: id })) { warn(REFUSED.unavailable); return; }
    sent.push(id);
    set(id, "asking", person.name);
  }
  function cancel(id) {
    if (!going(calls.get(id)?.state)) return;
    send({ t: "meeting_call_cancel", room, principal: id });
  }
  function onState(frame) {
    if (frame.room !== room || typeof frame.principal !== "string") return;
    sent = sent.filter(id => id !== frame.principal);
    // Theirs to see in the grid, or the caller's own doing: nothing to read.
    if (["joined", "cancelled"].includes(frame.state)) {
      clearTimeout(calls.get(frame.principal)?.timer); calls.delete(frame.principal);
      if (frame.state === "joined" && people) people = people.filter(p => p.id !== frame.principal);
    } else if (Object.hasOwn(STATES, frame.state)) set(frame.principal, frame.state, String(frame.name || ""));
  }
  function onList(frame) {
    if (frame.room !== room || !Array.isArray(frame.people)) return;
    people = frame.people.filter(p => p && typeof p.principal_id === "string" && typeof p.name === "string")
      .map(p => ({ id: p.principal_id, name: p.name, seated: p.seated === true }));
    seatsFull = frame.seats_full === true;
    // What rings is as the server says it here: a channel that dropped may have taken a ring's start or its end.
    for (const p of frame.people) {
      const state = calls.get(p?.principal_id)?.state;
      if (p?.calling === true && !going(state)) set(p.principal_id, "ringing", String(p.name || ""));
      else if (p?.calling === false && state === "ringing") { clearTimeout(calls.get(p.principal_id).timer); calls.delete(p.principal_id); }
    }
  }
  function refused(frame) {
    if (frame.room !== room) return;
    if (frame.for === "meeting_call") { const id = sent.shift(); clearTimeout(calls.get(id)?.timer); calls.delete(id); }
    // The list came too soon after the last: the one shown stands.
    if (frame.for === "meeting_callable" && frame.code === "rate") return;
    warn(REFUSED[frame.code] || "That person cannot be called into this meeting.");
  }
  const matches = (p, words) => { const text = `${p.name} ${personCardById(p.id)?.full_name || ""}`.toLowerCase(); return words.every(w => text.includes(w)); };
  // What meetingpanel.js paints: the key, the open list, and the calls that go on while it is closed.
  function view(inRoom, seated, allowed, sitting) {
    const shown = seated && allowed;
    if (!shown) { none(); return { shown: false }; }
    follow(inRoom);
    const here = new Set(sitting.map(p => p.principal_id)), words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const row = p => { const state = calls.get(p.id)?.state || "";
      return { id: p.id, name: p.name, card: personCardById(p.id), seated: !!p.seated, state: STATES[state] || "", going: going(state), stop: going(state) && state !== "accepted" }; };
    const listed = (people || []).filter(p => !here.has(p.id));
    const others = [...calls].filter(([id]) => !here.has(id)).map(([id, c]) => row({ id, name: c.name }));
    const found = listed.filter(p => matches(p, words));
    return { shown, open, query, warning, rows: open ? found.map(row) : others,
      note: !open ? "" : !people ? "Loading…" : !listed.length ? "Nobody to call." : !found.length ? "Nobody by that name." : seatsFull ? "This loca has no free seat: only people seated here can be called." : "" };
  }

  // ---- The person called -----------------------------------------------
  function drop() { clearTimeout(rung?.timer); rung = null; }
  function finish(text) {
    clearTimeout(rung.timer);
    const shown = rung = { ...rung, phase: "over", text, warning: "", timer: null };
    shown.timer = setTimeout(() => { if (rung === shown) close(); }, SHOWN);
  }
  function close() { drop(); changed(); callPanel.focus("left"); }
  function onRing(frame) {
    if (typeof frame.ring !== "string" || typeof frame.caller?.principal_id !== "string") return;
    const left = Math.max(0, Math.min(45000, Number(frame.left_ms) || 0));
    clearTimeout(rung?.timer);
    const fresh = rung?.id !== frame.ring;
    const ring = rung = { id: frame.ring, caller: { principal_id: frame.caller.principal_id, name: String(frame.caller.name || "") }, loca: String(frame.loca || ""),
      phase: "ringing", text: "", warning: frame.refused ? "Loca could not take your answer just now. Try again." : "", timer: null };
    // The server ends it; this page does too, should that word not come.
    ring.timer = setTimeout(() => { if (rung === ring) { finish(ENDED.timeout); changed(); } }, left + LATE);
    if (fresh) window.locaAudioCall?.unfold();
  }
  function onEnded(frame) {
    if (rung?.id !== frame.ring || rung.phase === "over") return;
    // Joined from the loca's strip on this very page: nothing to read.
    if (frame.reason === "answered_elsewhere" && locaMeeting.seated()) { drop(); return; }
    finish(ENDED[frame.reason] || ENDED.gone);
  }
  function onAccepted(frame) {
    if (rung?.id !== frame.ring || typeof frame.room !== "string") return;
    drop();
    refreshRooms();   // the loca may be new to this person's list
    locaMeetingStart.join(frame.room, true);
  }
  function accept() {
    if (rung?.phase !== "ringing" || cannot) return;
    // Joining opens the loca, and a key shown once goes with its page (focus.js): the ring goes on meanwhile.
    if (shownKeyOnScreen()) { rung.warning = "A key on this page is shown once. Save it and close it, then join."; changed(); return; }
    if (!send({ t: "meeting_call_accept", ring: rung.id })) { rung.warning = "Loca is reconnecting. Try again in a moment."; changed(); return; }
    rung.phase = "answering"; rung.warning = "";
    changed(); callPanel.focus("folded");
  }
  function decline() {
    if (rung?.phase !== "ringing") return;
    send({ t: "meeting_call_decline", ring: rung.id });
    close();
  }
  // Whether the panel is this ring's: a call of one's own comes first.
  const holds = () => !!rung;
  // It asks for an answer, or was just answered: no other call starts.
  const waiting = () => !!rung && rung.phase !== "over";
  // The ring as the tones, the title and the desktop notice take a call's.
  const ring = () => (rung?.phase === "ringing" ? { phase: "incoming", id: rung.id, peer: rung.caller, about: `Meeting in #${rung.loca}` } : null);
  // The call panel's model (audiocall.js describe) with the ring in it.
  function over(model, held) {
    if (!rung || held) return model;
    const { phase, caller, loca } = rung, ringing = phase === "ringing", ended = phase === "over";
    return { ...model, shown: true, stage: ended ? "ended" : ringing ? "incoming" : "connecting", way: "in",
      them: { name: caller.name, id: caller.principal_id, card: personCardById(caller.principal_id) },
      status: ended ? rung.text : ringing ? `@${caller.name} calls you into the Meeting in #${loca}` : "Joining…",
      live: false, elapsed: "", levels: null, warnings: rung.warning ? [rung.warning] : [], asking: false, screen: null,
      accept: ringing, acceptable: !cannot, reject: ringing, end: false, mute: false, muted: false, theirsMuted: false, hear: false, theirsOff: false,
      play: false, dismiss: ended, again: null, talk: null, about: false, support: ringing ? cannot : "", relay: true, connectivity: "",
      words: { title: "Meeting", end: "", muted: "muted", hear: "", accept: "Join", acceptName: `Join the Meeting in #${loca}`, reject: "Decline" } };
  }

  // ---- Frames and presses ----------------------------------------------
  const FRAMES = { meeting_callable: onList, meeting_call_state: onState, meeting_ring: onRing, meeting_ring_ended: onEnded, meeting_call_accepted: onAccepted };
  // True for a frame of a call into a meeting.
  function heard(frame) {
    if (frame.t === "meeting_error" && /^meeting_call/.test(frame.for || "")) refused(frame);
    else if (Object.hasOwn(FRAMES, frame.t)) FRAMES[frame.t](frame);
    else return false;
    return true;
  }
  // The channel closed: a ring lives on it, so it is over here.
  function gone() { if (rung) { drop(); changed(); } }
  // In no meeting: nothing of the last one's calls stays.
  function none() { follow(""); return null; }
  const presses = {
    callMenu: () => { open = !open; query = ""; if (open) ask(); },
    callClose: () => { open = false; query = ""; },
    callFind: text => { query = String(text || "").slice(0, 80); },
    callPerson: call, callStop: cancel,
  };
  function press(name, arg) {
    if (name === "accept") { accept(); return true; }
    if (name === "reject") { decline(); return true; }
    if (name === "dismiss") { close(); return true; }
    if (!Object.hasOwn(presses, name)) return false;
    presses[name](arg); changed();
    return true;
  }
  return { wire: lent => { ({ send, changed, cannot } = lent); }, heard, press, view, none, over, ring, holds, waiting, gone };
})();
