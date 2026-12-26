"use strict";
// An agent's answer read aloud in a Meeting: which answer, this browser's own voice for it, and the person's microphone beside that voice.
//
// The server decides what is read and when it is over (`meeting_voice`, MEET-13); every page reads the same words with
// its own browser's voice (speech.js, the one way to it) and says when that began and ended. meeting.js hands over the
// frames, the presses and, ten times a second, the level of the person's microphone.
//
// The microphone hears the loudspeaker, and a browser may not take its own reading voice out of it. So a page listens
// to its microphone through the voice's first moment. Only a level that rises from quiet as the voice begins is taken
// for the loudspeaker: the page then sends nothing from the microphone while the voice reads, still measuring it. What
// was learned hardly moves after; a person who talks over it is louder, and is sent again at once. One who is not
// silent between two sentences, as a loudspeaker is, is a person too. In doubt nothing is held, and the agent is not
// stopped: a short echo is a smaller fault than a person nobody hears. The microphone comes back whatever ends the voice, and by itself when
// the measuring stops: `held` is let go in free(), the one place, and every way out of reading goes through it. The
// person's own mute is not touched and not shown differently.
const locaMeetingVoice = (() => {
  const LIMIT = 400, LONGEST = 30_500, ENDED_SHOWN = 15_000, OFF_KEY = "loca-meeting-voices-off";
  // Learning the voice in the microphone: how long, and how soon after the voice its own sound has begun.
  // It must have been quiet for a while before: one quiet reading may be a dip in a person's talk.
  const LEARN = 800, ONSET = 300, BEFORE = 500, UNMEASURED = 2500;
  // Between two sentences the loudspeaker is silent: two quiet readings in a row, this long before the next begins or
  // after. One alone is no sign: a person has such a dip in every few words.
  const GAP_BEFORE = 300, GAP_AFTER = 200;
  // A rise: over a room's silence and twice what the microphone heard before. A person: 8 dB over the voice.
  const SILENCE = 0.012, RISE = 2, OVER = 2.5, TALK_LEVEL = 0.03;
  // How far over its first moment the voice may still be learned to go: some words are louder than the first.
  const LATER = 1.5;
  // How long a person talks before the agent stops: a word of assent does not, unless the microphone waits.
  const TALKS = 1000, TALKS_HELD = 300, RENEW = 5000;
  const NOTICE = "Read with your browser's voice. Some voices use an online service and may send the answer's text to it.";
  const NOTICE_KEY = "loca-speech-notice";
  let out = { send: () => false, warn() {}, say() {}, changed() {}, on: () => false, muffled: () => false, carry() {}, measure() {} };
  // speaking, waiting: as the server last said; ended: the last one over, shown for a moment; sure: said since the seat was taken.
  let speaking = null, waiting = [], ended = null, sure = true, endedTimer = null;
  // mine: the answer this page reads ({ message, started }); notHere: why it does not read the one that is read.
  let mine = null, notHere = "", shortened = false;
  // held: { since } while the microphone waits; freed: the person switched it during this answer, so it does not wait again.
  let held = null, freed = false, unmeasured = null;
  // learn, of this answer: { at: when the voice began, clear: it was quiet before, top, rose: how long after it the level did, most: how far it may still
  // go, limit: what a person is louder than, once known, echo: the level is the voice's own, gap: when its last sentence began }.
  // trail: the last second's levels; room: the last quiet ones; talk: what the server was told.
  let learn = null, trail = [], room = [], over = null, talkSince = 0, talk = null, tickAt = 0;

  // ---- Hear agents: per person, in this browser, on unless turned off ----
  function offList() {
    try { const list = JSON.parse(localStorage.getItem(OFF_KEY) || "[]"); return Array.isArray(list) ? list.filter(id => typeof id === "string") : []; }
    catch { return []; }
  }
  let offHere = null; // what this page chose, where the browser keeps nothing
  const hears = () => !(offHere?.id === state.principalId ? offHere.off : offList().includes(state.principalId));
  function setHears(on) {
    const id = state.principalId, others = offList().filter(one => one !== id);
    offHere = { id, off: !on };
    try { localStorage.setItem(OFF_KEY, JSON.stringify(on ? others : [id, ...others].slice(0, 20))); }
    catch { out.warn("This browser does not keep the choice: it holds until you leave this page."); }
  }

  // ---- The microphone ----------------------------------------------------
  function hold(now) {
    if (held || freed) return;
    held = { since: now };
    measured();
    out.carry(); out.changed();
  }
  function free() {
    clearTimeout(unmeasured); unmeasured = null;
    if (!held) return;
    held = null;
    out.carry(); out.changed();
  }
  // Nobody would notice a person talking where the level is no longer read.
  function measured() { clearTimeout(unmeasured); unmeasured = setTimeout(free, UNMEASURED); }
  // The person switched their own microphone: it does what they said, for the rest of this answer.
  function switched() { freed = !!speaking; clearTimeout(unmeasured); unmeasured = null; held = null; }

  // ---- This page's voice -------------------------------------------------
  function why() {
    return !hears() ? "agents' voices are off for you" : out.muffled() ? "their sound is off for you"
      : locaMeetingTable.listening() || $("voiceBtn")?.classList.contains("listening") ? "your browser is listening to you" : "";
  }
  function tellHeard(message, on) { out.send({ t: "meeting_voice_heard", message, on }); }
  function silence() {
    const was = mine;
    mine = null;
    if (was) locaSpeech.stop();
    free();
  }
  // Not read here, or not to its end: said to the server, so nobody waits for this page.
  function decline(reason) {
    const message = speaking?.message;
    silence();
    notHere = reason;
    if (message) tellHeard(message, false);
    out.changed();
  }
  function read(answer) {
    const reason = why();
    if (reason) { decline(reason); return; }
    const run = mine = { message: answer.message, started: false };
    locaSpeech.speak({ id: answer.message, text: answer.text }, { limit: LIMIT, meeting: NOTICE,
      onPiece: (at, pieces, cut) => {
        if (mine !== run) return;
        if (run.started) { learn.gap = Date.now(); return; }
        run.started = true; shortened = cut;
        const began = Date.now(), before = between(began - BEFORE, began);
        learn = { at: began, clear: before.length > 1 && before.every(l => l <= quiet()), top: 0, most: 0, rose: null, limit: 0, echo: false, gap: 0 };
        tellHeard(run.message, true);
        out.changed();
      },
      onEnd: () => { if (mine !== run) return; mine = null; free(); tellHeard(run.message, false); out.changed(); },
      onFail: ({ blocked, empty, missing, unsupported, stopped }) => {
        if (mine !== run) return;
        decline(blocked ? "press anywhere to hear the next answer" : empty ? "there is nothing in it to read" : missing ? `no ${missing} voice in this browser`
          : unsupported ? "this browser does not read aloud" : why() || (stopped ? "reading was stopped" : "this browser could not read it"));
      } });
  }

  // ---- Who talks: the person's own microphone, ten times a second --------
  function report(on, now) {
    if (on ? talk && now - talk.at < RENEW : !talk) return;
    talk = on ? { at: now } : null;
    out.send({ t: "meeting_voice_talk", on });
  }
  const middle = list => [...list].sort((a, b) => a - b)[Math.floor(list.length / 2)] ?? 0;
  // Louder than the room was; and what a person is louder than where no voice comes out of a loudspeaker.
  const quiet = () => Math.max(SILENCE, RISE * middle(room));
  const plain = () => Math.max(TALK_LEVEL, OVER * middle(room));
  const between = (from, to) => trail.filter(t => t.at >= from && t.at <= to).map(t => t.level);
  // What the voice sounds like in this microphone; true once it is known. After its first moment it rises no further
  // than `most`: a limit that followed the level would rise with a person who starts softly, and never be passed.
  function learned(level, now) {
    if (!mine) { learn.limit = plain(); learn.echo = false; return true; }
    if (learn.limit) {
      if (learn.rose !== null && level < learn.limit) {
        learn.top = Math.max(learn.top, Math.min(level, learn.most));
        learn.limit = Math.max(TALK_LEVEL, learn.top * OVER);
      }
      afterGap(now);
      return true;
    }
    const since = now - learn.at;
    learn.top = Math.max(learn.top, level);
    if (learn.rose === null && level > quiet()) learn.rose = since;
    if (since < LEARN) return false;
    // The voice's own sound begins with it, out of quiet; whatever rose at another moment may be a person.
    learn.echo = learn.rose !== null && learn.rose <= ONSET && learn.clear;
    learn.most = learn.top * LATER;
    learn.limit = learn.rose === null ? plain() : Math.max(TALK_LEVEL, learn.top * OVER);
    if (learn.echo) hold(now);
    return true;
  }
  // The next sentence began a moment ago. No silence around that: what is heard is not the voice alone. The limit
  // stays: it frees the microphone, and is too little to stop the agent for everyone.
  function afterGap(now) {
    if (!learn.gap || now - learn.gap < GAP_AFTER) return;
    const heard = between(learn.gap - GAP_BEFORE, now);
    learn.gap = 0;
    if (!held || heard.some((l, i) => i > 0 && Math.max(l, heard[i - 1]) <= quiet())) return;
    learn.echo = false; freed = true;
    free();
  }
  // `shown`: who meeting.js takes the person to be by the level alone ({ on }); `level`: null when muted or not
  // measured. Answers it corrected: a voice from the loudspeaker lights nobody's face.
  function heardMine(shown, level, now) {
    const gap = now - tickAt;
    tickAt = now;
    if (held && now - held.since > LONGEST) free();
    if (level !== null) {
      trail = [...trail.filter(t => now - t.at < 1000), { at: now, level }];
      if (held) measured();
    }
    if (mine) { const reason = why(); if (reason) decline(reason); }
    if (level === null || !speaking) {
      if (level !== null && !shown.on && !waiting.length) room = [...room.slice(-19), level];
      over = null; talkSince = 0;
      report(shown.on && waiting.length > 0 || shown.on && !!talk, now);
      return shown;
    }
    if (mine && !mine.started) return shown;
    if (!learned(level, now)) return { ...shown, on: false };
    over = meetingCore.speaking(over, level, now, { on: learn.limit, off: learn.limit * 0.6, hold: 400 });
    // A hidden tab is asked once a second: one loud reading counts for the time since the last.
    talkSince = !over.on ? 0 : talkSince || (gap > TALKS_HELD ? now - gap : now);
    // Counted to a loud reading, not through the silence after the last one.
    const talks = over.on && over.quietSince === null && now - talkSince >= (held ? TALKS_HELD : TALKS);
    const echo = learn.echo;
    if (talks) silence();
    report(talks || over.on && !!talk, now);
    return echo ? { ...shown, on: shown.on && over.on } : shown;
  }

  // ---- The frames --------------------------------------------------------
  const line = value => (typeof value === "string" ? [...value].slice(0, 200).join("") : "");
  const answerOf = a => (a && line(a.agent) && Number.isSafeInteger(a.message)
    ? { agent: line(a.agent), name: line(a.name), message: a.message, text: typeof a.text === "string" ? a.text : "" } : null);
  // True for a frame of the voice; `seatedIn`: the loca whose meeting this page holds a seat in.
  function heard(frame, seatedIn) {
    const ours = frame.t === "meeting_voice";
    // A refusal says this page is not seated any more: other frames say what the seat does next.
    if (!ours) return frame.t === "meeting_error" && String(frame.for).startsWith("meeting_voice");
    if (frame.room !== seatedIn) return true;
    const next = answerOf(frame.speaking), was = speaking?.message;
    sure = true;
    waiting = (Array.isArray(frame.waiting) ? frame.waiting : []).map(answerOf).filter(Boolean);
    if (mine && mine.message !== next?.message) silence();
    // No text: this page came in the middle of it, and shows it only.
    const starts = next && next.message !== was;
    speaking = next;
    if (starts || !next) { free(); freed = false; learn = next ? { at: 0, clear: false, top: 0, most: 0, rose: null, limit: 0, echo: false, gap: 0 } : null; over = null; talkSince = 0; }
    if (starts) { notHere = ""; shortened = false; if (next.text) read(next); }
    if (answerOf(frame.ended)) finished(frame.ended, was);
    else if (starts) { ended = null; }
    // The server waits only a moment for a page to say that its person talks, and a hidden tab measures seldom.
    if (waiting.length) out.measure();
    return true;
  }
  function finished(end, was) {
    const by = line(end.by), read = was === end.message && !notHere;
    ended = { agent: line(end.agent), text: end.why === "stopped" ? `stopped by ${by === state.name ? "you" : `@${by}`}` : end.why === "talk" ? "stopped: someone was talking"
      : end.why === "limit" || (end.why === "read" && shortened) ? "the rest is in the answer" : "" };
    clearTimeout(endedTimer);
    const shown = ended;
    endedTimer = setTimeout(() => { if (ended === shown) { ended = null; out.changed(); } }, ENDED_SHOWN);
    const name = line(end.name);
    if (end.why === "stopped") out.say(by === state.name ? `You stopped @${name}.` : `@${by} stopped @${name}.`);
    else if (!read && end.why !== "left") out.say(`@${name} answered in writing.`);
  }
  function clear() { silence(); speaking = null; waiting = []; ended = null; notHere = ""; learn = null; over = null; talkSince = 0; talk = null; freed = false; }
  // Seated, or seated again: the server says how it stands before the next roster, and nothing when no agent speaks.
  function seated() { sure = false; }
  function roster() { if (!sure) { clear(); sure = true; } }

  function press(name, arg) {
    if (name === "voiceStop") {
      if (!out.send({ t: "meeting_voice_stop", message: Number(arg) })) out.warn("The meeting service is disconnected. Try again in a moment.");
      if (mine?.message === Number(arg)) silence();
    } else if (name === "voiceHear") {
      setHears(!hears());
      if (mine && !hears()) decline(why());
    } else return false;
    out.changed();
    return true;
  }

  // ---- What the panel shows ----------------------------------------------
  function row(id, name) {
    if (speaking?.agent === id) return { text: notHere ? `speaking · not read here: ${notHere}` : "speaking", on: true, stop: speaking.message, label: "Stop", title: `Stop @${name} speaking`,
      hold: held ? `Your microphone waits while @${name} speaks.` : "" };
    const next = waiting.find(a => a.agent === id);
    if (next) return { text: "answers next", on: false, stop: next.message, label: "Don't read", title: `Don't read @${name}'s answer aloud`, hold: "" };
    return ended?.agent === id && ended.text ? { text: ended.text, on: false, stop: 0, label: "", title: "", hold: "" } : null;
  }
  // The Agents head, and the pill while an agent speaks.
  function view(agents, inSeat) {
    const shown = inSeat && agents.length > 0 && out.on("meeting_voice"), on = hears();
    return { shown, on, notice: shown && on && !window.locaSpeechMemory?.noticeSeen(NOTICE_KEY, state.principalId) ? NOTICE : "",
      pill: speaking ? { name: speaking.name, message: speaking.message, held: !!held } : null };
  }
  return { wire: hooks => { out = hooks; }, heard, seated, roster, over: clear, gone: clear, dropped: free, switched, press, row, view, mine: heardMine,
    active: () => !!speaking || waiting.length > 0, holding: () => !!held, reading: () => !!mine, settled: () => !!learn?.limit,
    muffle: () => { if (mine && why()) decline(why()); } };
})();
