"use strict";
// The audio call in the browser: placing, ringing, answering and ending a
// Birebir call over WebRTC. Signaling is personal and transient;
// neither SDP, ICE nor audio enters the loca's message/history path.
(function wireAudioCalls() {
  const panel = $("audioCallPanel"), launch = $("audioCallBtn"), remote = $("audioCallRemote");
  if (!panel || !launch || !remote) return;
  const supported = !!window.isSecureContext && !!navigator.mediaDevices?.getUserMedia
    && typeof window.RTCPeerConnection === "function" && typeof window.MediaStream === "function";
  let socket = null, socketScope = "", blockedScope = "", owner = null, ready = false;
  let retry = null, current = null, view = null, minimized = false, config = { iceServers: [] };
  let connectivity = "direct-only", negotiationTimeout = 45000;
  // retryDelay: the signalling socket is retried ever more slowly; refusal: what its server named in refusing it (then it stops).
  // waitingRing: a call that arrived while this tab was starting its own.
  let retryDelay = 3000, refused = "", refusal = "", waitingRing = null;
  // How long the server holds a connected call for a page that went away (ready); dismissed: a dropped call put down meanwhile.
  let rejoinMs = 0, dismissed = null;

  function context() { return JSON.stringify([state.buildingGen, state.server, state.session]); }
  function signedIn() { return !!state.session && !document.body.classList.contains("locked"); }
  function live(call) { return current === call && socket === call.socket && socketScope === context() && signedIn(); }
  function send(frame) {
    if (!ready || !socket || socket.readyState !== WebSocket.OPEN || socketScope !== context()) return false;
    try { socket.send(JSON.stringify(frame)); return true; } catch { return false; }
  }
  function stopStream(stream) { for (const track of stream?.getTracks?.() || []) { try { track.onended = null; track.stop(); } catch {} } }
  function release(call) {
    clearTimeout(call?.timer); clearTimeout(call?.disconnectTimer); clearTimeout(call?.levelTimer); clearInterval(call?.clockTimer);
    if (call) {
      call.asking = null; call.levelTimer = null; call.playRefused = false; call.blocked = false;
      call.probes.mine.release(); call.probes.theirs.release();
      call.probes = { mine: callWave.probe(null), theirs: callWave.probe(null) };
      stopStream(call.stream); call.stream = null;
      dropPeer(call);
    }
    stopStream(remote.srcObject); remote.srcObject = null;
    try { remote.pause(); } catch {}
    // Their sound turned off is this call's choice; the next call is heard. A shared screen ends with the call.
    remote.muted = false; callScreen.over();
  }
  // The call's connection closed without ending the call: the other side's
  // page went away, or a side came back and a new connection is made. Steps
  // still queued for the old one do nothing (`epoch`, schedule).
  function dropPeer(call) {
    clearTimeout(call.timer); clearTimeout(call.disconnectTimer);
    call.epoch += 1; call.signals = Promise.resolve();
    if (call.pc) {
      call.pc.onicecandidate = null; call.pc.ontrack = null; call.pc.onconnectionstatechange = null;
      try { call.pc.close(); } catch {}
      call.pc = null;
    }
    call.localIce = []; call.remoteIce = []; call.localSent = false; callScreen.lost();
    stopStream(remote.srcObject); remote.srcObject = null;
  }
  // What ends or refuses a call, in a sentence: callSignals (endedText, refusedText, NOT_AGAIN).
  const terminal = { disconnected: callSignals.endedText("disconnected") }, NOT_AGAIN = callSignals.NOT_AGAIN;
  // `brief`: an attempt that ended without connecting (not reachable, busy,
  // not answered, declined): its panel closes by itself after a few seconds
  // (callSignals.linger). Anything else that ends a call stays until
  // Dismiss: a call that was connected, and every failure that says what to
  // do about it.
  // `again`: whether the ended panel offers to call the same person again.
  // Not where the call could not be (the conversation no longer allows it,
  // this browser may not call) or was taken on another device: the error
  // codes and end reasons in NOT_AGAIN.
  function finish(message = "Call ended.", { notify = true, brief = false, again = true } = {}) {
    const previous = current;
    current = null; // late microphone/SDP promises cannot revive an ended call
    // Only the Decline button says no (it sends "decline" itself); every
    // other end of a ringing call is not a refusal, and the line says so.
    if (notify && previous?.id) send(endFrame(previous));
    release(previous);
    if (previous?.connectedAt) callTones.play("ended");
    // The call's time is kept with how it ended: "Call ended. · 3:12".
    if (previous) view = { peer: previous.peer, room: previous.room, text: message, ended: true,
      incoming: previous.incoming, again,
      lasted: previous.connectedAt ? Date.now() - previous.connectedAt : null,
      linger: brief && !previous.connectedAt ? {} : null };
    // Two people who call each other at the same moment: the one whose
    // attempt lost now sees the other's call, instead of both seeing a refusal.
    const ring = waitingRing;
    waitingRing = null;
    if (ring && ready) { current = createCall(ring, "incoming"); view = null; minimized = false; }
    render();
    lingerTick();
  }
  // The few seconds an ended attempt stays: they run only while nobody holds
  // the panel (callpanel.js tells when a pointer or the focus is in it), and
  // anything that replaces the view (a new call, Dismiss) ends them.
  let lingerTimer = null, held = false;
  function lingerTick() {
    clearTimeout(lingerTimer); lingerTimer = null;
    if (current || !view?.linger) return;
    view.linger = callSignals.linger(view.linger, Date.now(), held);
    const { left } = view.linger;
    if (left <= 0) { view = null; render(); return; }
    if (!held) lingerTimer = setTimeout(lingerTick, left);
  }
  function teardown(ending = false) {
    clearTimeout(retry); retry = null;
    const old = socket;
    // Leaving the page, signing out or a new identity is not a refusal.
    if (current?.id) send(endFrame(current));
    const previous = current; current = null; release(previous);
    socket = null; ready = false; owner = null; view = null; waitingRing = null;
    retryDelay = 3000; refused = "";
    // The meeting ends its seat with this channel: its Leave goes out on it, before it closes.
    const leaving = locaMeeting.teardown(ending);
    if (leaving && old?.readyState === WebSocket.OPEN) old.send(JSON.stringify(leaving));
    if (old) { old.onclose = null; old.onmessage = null; try { old.close(); } catch {} }
    if (state.authStatus === "unknown") reconnectLater(context(), 1000); // a renewal out: back with its new session
    render();
  }
  function reset() { blockedScope = context(); dismissed = null; teardown(true); }
  // A connected call outlives a reload of its tab (hub/audio/resume.rs): it is kept in this tab's sessionStorage
  // only, with this side's key, and the next page takes it back once, in time. Where storage is off or full,
  // keepCall is false and the call ends as before.
  const RESUME_KEY = "loca-call-resume";
  function keepCall(record) {
    try { sessionStorage.setItem(RESUME_KEY, JSON.stringify(record)); return true; } catch { return false; }
  }
  // Taken once: a second load of this tab finds nothing.
  function takeCall(owner, now = Date.now()) {
    let record = null;
    try { record = JSON.parse(sessionStorage.getItem(RESUME_KEY) || "null"); sessionStorage.removeItem(RESUME_KEY); } catch { record = null; }
    const usable = !!record && typeof record === "object" && record.owner === owner && !!owner
      && typeof record.until === "number" && record.until > now
      && typeof record.id === "string" && typeof record.room === "string" && typeof record.resume === "string"
      && typeof record.peer?.principal_id === "string";
    return usable ? record : null;
  }
  // Only a permission the browser keeps opens the microphone without a press
  // after a reload; "Allow this time" and "Ask" need the Rejoin button.
  async function microphoneKept() {
    try { return (await navigator.permissions.query({ name: "microphone" })).state === "granted"; } catch { return false; }
  }
  // Leaving the page (a reload, a closed tab) does not hang up a held call.
  function leave() {
    const call = current;
    if (call && live(call) && keepForRejoin(call)) { current = null; release(call); }
    reset();
  }
  // Whether the server holds this call for this tab, and it is kept: a
  // connected call (not while the other side is away: both gone ends it),
  // or one this tab has not taken back yet, until its wait runs out.
  function keepForRejoin(call) {
    const back = ["rejoin", "rejoining"].includes(call.phase);
    const until = back ? call.until : Date.now() + rejoinMs;
    const held = back ? until > Date.now() : !!call.connectedAt && call.phase !== "away";
    return !!call.resume && !!rejoinMs && held && keepCall({ owner, id: call.id, room: call.room, peer: call.peer,
      incoming: call.incoming, resume: call.resume, muted: call.muted, until });
  }
  // A page that has not taken its side back ends the call with its key, as does a channel back after Dismiss.
  function endFrame(call) {
    const back = ["rejoin", "rejoining"].includes(call.phase) && call.resume;
    return back ? { t: "end", call_id: call.id, resume: call.resume } : { t: "end", call_id: call.id };
  }
  function endDismissed() { if (dismissed?.until > Date.now()) send({ t: "end", call_id: dismissed.id, resume: dismissed.resume }); dismissed = null; }
  // The call this tab held before it loaded again: taken back at once where
  // the browser kept the microphone permission, else after a press (Rejoin).
  async function resumeCall() {
    const record = current ? null : takeCall(owner);
    if (!record) {
      // The channel came back too late for the call it dropped.
      if (view?.rejoining) { view = { ...view, text: terminal.disconnected, rejoining: false, again: true }; render(); }
      return;
    }
    const call = current = createCall({ call_id: record.id, room: record.room, incoming: record.incoming,
      caller: record.peer, callee: record.peer }, "rejoin");
    call.resume = record.resume; call.muted = record.muted === true; call.until = record.until;
    // Rejoin is offered only while the server still waits.
    call.timer = setTimeout(() => {
      if (live(call) && call.phase === "rejoin") finish("The call ended while this page was away.", { notify: false });
    }, Math.max(0, record.until - Date.now()));
    view = null; showPanel();
    if (await microphoneKept() && current === call) rejoin(call);
  }
  async function rejoin(call) {
    clearTimeout(call.timer);
    call.phase = "rejoining"; render();
    if (!await acquire(call) || !live(call)) return;
    for (const track of call.stream.getAudioTracks()) track.enabled = !call.muted;
    if (!send({ t: "rejoin", call_id: call.id, resume: call.resume })) { finish("The call service is disconnected.", { notify: false }); return; }
    call.timer = setTimeout(() => { if (live(call) && call.phase === "rejoining") finish("Could not rejoin the call.", { notify: false }); }, 15000);
  }
  // For the rest of the page: whether the microphone is the call's, and the
  // phone for a person (personactions.js), which opens their Birebir and
  // starts the call through startCall, as the header's phone does.
  window.locaAudioCall = {
    busy: () => !!current && current.phase !== "incoming", reset, retryNow: () => tryAgain(), unfold: () => { if (!current) view = null; showPanel(); },
    // A call ringing here, not yet answered (a meeting is not joined over it: meeting.js).
    ringing: () => current?.phase === "incoming",
    engaged: () => !!current || !!view || locaMeetingCall.holds(), // a call, or an ended one, holds the panel (talk.js gives way)
    // Whether the call is using the microphone now: muted, it is not, and voice typing may take it (voice.js).
    microphone: () => !!current && !["incoming", "rejoin"].includes(current.phase) && !current.muted,
    // Shown only once this page has a call channel at all; read-only as the
    // header's would be in their Birebir (a closed one is known only once
    // open: the server then refuses the call and the panel says so).
    phone: (peer, kind) => {
      const dm = (state.dms || []).find(b => b.peer_principal === peer);
      const phone = phoneFor({ peer, kind, readOnly: dmReadOnly(dm) });
      return { ...phone, shown: phone.shown && !!owner };
    },
    // Open their Birebir (`open`), then call: only if what opened is the
    // Birebir with `peer`. A refusal leaves the line openDm wrote, no call.
    call: async (open, peer) => {
      if (current && current.peer?.principal_id === peer) { returnToCall(); return; }
      if (current || !ready || !peer) return;
      await open();
      if (current || dmOf(state.room)?.peer_principal !== peer) return;
      startCall(peer);
    },
  };

  // A call nobody is on must not hold two microphones open for hours. Each
  // browser watches its own side of its call. Ten minutes in which neither
  // side made a sound, and every two hours whatever was heard (a television
  // is not a person), bring up "Still there?"; a minute without an answer
  // ends the call. A sound answers the first question, only the button the
  // second.
  const SILENT_FOR = 10 * 60 * 1000, CHECK_EVERY = 2 * 60 * 60 * 1000, ANSWER_WITHIN = 60 * 1000;
  const HEARD_ABOVE = 0.01;
  // It reads the levels the meters read (levelTick below), at least every five seconds while the call is connected.
  function startWatch(call) {
    if (call.watched) return;
    call.watched = true;
    call.lastSound = call.lastCheck = Date.now();
  }
  // A read that timed out (reading null) tells nothing: it keeps only the
  // deadlines, and touches neither the silence clock nor a silence question.
  function watch(call, reading, now) {
    const { mine = null, theirs = null } = reading || {};
    const measured = mine !== null || theirs !== null;
    const heard = (mine ?? 0) > HEARD_ABOVE || (theirs ?? 0) > HEARD_ABOVE;
    // A browser that reports no levels cannot tell silence from speech: only the two-hour question is asked there.
    if (reading && (heard || !measured)) call.lastSound = now;
    if (call.asking) {
      if (heard && call.asking.kind === "silence") { call.asking = null; render(); return; }
      if (now - call.asking.since >= ANSWER_WITHIN) finish("The call ended: nobody answered \"Still there?\".");
      return;
    }
    const kind = now - call.lastCheck >= CHECK_EVERY ? "long" : reading && now - call.lastSound >= SILENT_FOR ? "silence" : "";
    if (!kind) return;
    call.asking = { since: now, kind };
    callTones.play("ring");
    render();
  }
  // What the call sounds like, for the bars, the warnings and "Still
  // there?": read ten times a second while the tab is in view, so the bars
  // move like speech (the warnings and the watch go by timestamps, not by
  // readings), once a second in a hidden tab, and not at all once the call
  // is not connected. Each reading waits for the last.
  // Levels that have not changed at all for half a minute (digital silence
  // both ways, as no real microphone gives) are read every five seconds
  // until they change. A read that has not settled in two seconds counts as
  // nothing reported, and the next one is made: the watch must not stop.
  // The time has its own second (startClock), whatever the readings do.
  const STEADY_FOR = 30000;
  // The levels themselves are measured on the streams (callwave.js): an
  // analyser on your microphone and one on what arrives. Where one cannot
  // be made (no audio context, a browser that refuses the stream), that
  // side's level is the one getStats reports, if any; the packets always
  // come from getStats, for the warnings. A probe follows its stream.
  function measured(call) {
    const { probes } = call;
    if (probes.mine.stream !== call.stream) { probes.mine.release(); probes.mine = callWave.probe(call.stream); }
    const heard = remote.srcObject || null;
    if (probes.theirs.stream !== heard) { probes.theirs.release(); probes.theirs = callWave.probe(heard); }
    return { mine: probes.mine.read(), theirs: probes.theirs.read() };
  }
  function startClock(call) {
    clearInterval(call.clockTimer);
    call.clockTimer = setInterval(() => { if (live(call) && !document.hidden) render(); }, 1000);
  }
  function startLevels(call) {
    if (call.levelTimer || call.levelReading) return;
    levelTick(call);
  }
  async function levelTick(call) {
    call.levelTimer = null;
    if (!live(call) || !call.pc || call.phase !== "connected") return;
    call.levelReading = true;
    // A read the browser has not answered in two seconds (or refused) is not
    // a reading: no bar, no verdict, no silence; only the deadlines are kept.
    let reading = null, limit = null;
    const late = {};
    try {
      const stats = await Promise.race([call.pc.getStats(), new Promise(resolve => { limit = setTimeout(resolve, 2000, late); })]);
      reading = stats === late ? null : callSignals.read(stats.values());
    } catch {}
    clearTimeout(limit);
    call.levelReading = false;
    if (!live(call) || call.phase !== "connected") return;
    const heard = measured(call);
    if (heard.mine !== null || heard.theirs !== null) {
      reading = { ...(reading || { mine: null, theirs: null, packets: null }) };
      if (heard.mine !== null) reading.mine = heard.mine;
      if (heard.theirs !== null) reading.theirs = heard.theirs;
    }
    const now = Date.now();
    watch(call, reading, now);
    if (!live(call)) return;
    if (reading) {
      const before = call.levels;
      if (!before || before.mine !== reading.mine || before.theirs !== reading.theirs) call.levelsChangedAt = now;
      call.levels = reading;
      call.history = { mine: callSignals.remember(call.history.mine, reading.mine), theirs: callSignals.remember(call.history.theirs, reading.theirs) };
      const verdict = callSignals.judge(call.signalMemory, reading, Date.now(),
        { muted: call.muted, theirsMuted: call.theirsMuted, paused: !!remote.srcObject && remote.paused, name: call.peer?.name || "someone" });
      call.warnings = verdict.warnings; call.blocked = verdict.blocked;
    }
    render();
    const steady = now - (call.levelsChangedAt || now) >= STEADY_FOR;
    call.levelTimer = setTimeout(() => levelTick(call), steady ? 5000 : document.hidden ? 1000 : 100);
  }
  function stillHere() {
    const call = current;
    if (!call?.asking) return;
    call.asking = null;
    call.lastSound = call.lastCheck = Date.now();
    render();
  }
  // The trace under each face, drawn every frame while it can be seen: the
  // call connected, its panel or pill shown, the tab in view, and motion not
  // reduced (then the five bars show the level in steps instead). Fifteen
  // bars a second, each the level measured at that moment, or the last one
  // getStats reported where nothing can be measured.
  const wave = callWave.frames(now => {
    const call = current;
    if (!call || call.phase !== "connected" || now - call.traceAt < 66) return;
    call.traceAt = now;
    const heard = measured(call);
    const mine = heard.mine ?? call.levels?.mine ?? null, theirs = heard.theirs ?? call.levels?.theirs ?? null;
    call.trace = { mine: callWave.remember(call.trace.mine, mine), theirs: callWave.remember(call.trace.theirs, theirs) };
    callPanel.trace({ mine: call.trace.mine, theirs: call.trace.theirs, muted: call.muted });
  });
  const motionQuery = window.matchMedia?.("(prefers-reduced-motion: reduce)");
  // Reduced motion: the profile's own setting (theme.js), or the device's.
  function still() {
    return document.documentElement.dataset.motion === "reduced" || !!motionQuery?.matches;
  }
  let askingTitle = false;
  function createCall(frame, phase) {
    return { id: frame.call_id || null, room: frame.room, peer: frame.incoming ? frame.caller : frame.callee, incoming: !!frame.incoming,
      phase, socket, stream: null, pc: null, muted: false, theirsOff: false, theirsMuted: false, timer: null, disconnectTimer: null,
      localIce: [], remoteIce: [], localSent: false, signals: Promise.resolve(), epoch: 0, resume: "", cancelled: false, acceptSent: false,
      watched: false, lastSound: 0, lastCheck: 0, asking: null,
      connectedAt: 0, levelTimer: null, levelReading: false, clockTimer: null, levels: null, history: {}, levelsChangedAt: 0, signalMemory: {}, warnings: [], blocked: false,
      probes: { mine: callWave.probe(null), theirs: callWave.probe(null) }, trace: { mine: [], theirs: [] }, traceAt: 0,
      playRefused: false, playError: false };
  }
  // A person's card (people.js): their full name and avatar, for a face.
  const cardFor = (id, name) => typeof personCardById === "function" ? personCardById(id) || personCardFor(name) : null;
  // The one place that maps the call's state to what the panel shows:
  // describe() says it in plain values, callPanel.paint() (callpanel.js) puts
  // it on the page. A restyled panel changes that file and the markup, never
  // the call.
  // A Birebir no call can start in: closed for good, or archived (known
  // only for the one open on this page).
  function dmReadOnly(dm) {
    return !!dm && (!!dm.read_only || (dm.room === state.room && !!state.settings?.archived));
  }
  // A phone for one person: the header's, in their Birebir, and the Call of
  // a person card or a seat's menu (personactions.js). It starts a call, or
  // returns to the one with them; it is an icon in the header, so its name
  // says what a press does now. `peer` is their principal, `kind` theirs.
  function phoneFor({ peer, kind, room = null, readOnly = false }) {
    const returning = !!current && (room ? current.room === room : !!peer && current.peer?.principal_id === peer);
    return {
      shown: kind === "user" && !!peer && peer !== owner && signedIn(),
      disabled: !returning && (!ready || !!current || readOnly || locaMeeting.seated() || locaMeetingCall.waiting()),
      on: returning,
      name: returning ? "Return to call" : current ? "On another call" : "Audio call",
      title: returning ? "Return to this call" : readOnly ? "This conversation is read-only."
        : !ready ? "Connecting to the audio call service…" : current ? "An audio call is already open." : locaMeeting.seated() ? "Leave the meeting to start an audio call." : locaMeetingCall.waiting() ? "Answer the call into the Meeting first." : "Start an audio call",
    };
  }
  function againFor(ended) {
    const dm = (state.dms || []).find(b => b.room === ended.room);
    const phone = phoneFor({ peer: ended.peer.principal_id, kind: "user", readOnly: dmReadOnly(dm) });
    return { disabled: !dm || phone.disabled, name: ended.incoming ? "Call back" : "Call again",
      title: !dm ? "This conversation is not open to you." : phone.disabled ? phone.title : `Call @${ended.peer.name || "them"} again` };
  }
  // Call again: to their Birebir if the panel is shown elsewhere (the pill),
  // then the same start as the header's phone there.
  function callAgain() {
    const ended = view;
    if (current || !ended?.again || !ended.peer?.principal_id || againFor(ended).disabled) return;
    showMessages(ended.room);
    startCall(ended.peer.principal_id);
  }
  function describe() {
    const dm = isDm(state.room) ? dmOf(state.room) : null;
    const call = current;
    const peer = call?.peer || view?.peer;
    const phase = call?.phase;
    const connected = phase === "connected";
    // Pressing Call is answered at once: "Calling…", the other face pulsing,
    // before the microphone or the server has said anything.
    const phases = callSignals.phaseTexts(call, peer);
    const back = phase === "rejoin";
    const asking = !!call?.asking;
    const levels = connected && call.levels && (call.levels.mine !== null || call.levels.theirs !== null) ? call.levels : null;
    // A side the browser reports no level for is null: unknown, not silent.
    const side = key => levels[key] === null ? null : call.history[key] || [];
    const screen = callScreen.model(call), warnings = [...(connected ? call.warnings : []), ...(screen?.notes || [])];
    // Where the call is, for the look: the faces, their rings and the light.
    const calling = phase === "ringing" || (!call?.incoming && (phase === "microphone" || phase === "requesting"));
    const stage = phase === "incoming" ? "incoming" : calling ? "calling" : connected ? "live"
      : call ? "connecting" : view ? "ended" : "idle";
    if (call?.playError) warnings.push("Browser audio is blocked. Check this tab's sound permissions.");
    const launch = dm ? phoneFor({ peer: dm.peer_principal, kind: dm.peer_kind, room: state.room,
      readOnly: dmReadOnly(dm) }) : { shown: false, disabled: true, on: false, name: "Audio call", title: "Start an audio call" };
    // An ended call calls the same person again from its panel: the phone
    // of their Birebir, wherever the panel is shown.
    const again = !call && view?.again && supported && view.peer?.principal_id ? againFor(view) : null;
    return {
      // The header's phone in a Birebir.
      launch,
      // The Call back of this Birebir's call lines (chat.js): where the header's phone would start a call now.
      callBack: launch.shown && !launch.disabled && !launch.on,
      // The trace under the faces, or with reduced motion the five bars.
      meter: still() ? "bars" : "wave",
      stage,
      // Which way the call travels between the faces: from you, or to you.
      way: call?.incoming ? "in" : "out",
      me: { name: state.name || "", card: cardFor(owner, state.name) },
      them: { name: peer?.name || "", id: peer?.principal_id || "", card: cardFor(peer?.principal_id, peer?.name) },
      status: asking ? "Still there? This call ends in a minute unless you answer." : phases[phase] || view?.text || "",
      live: connected,
      // From timestamps, so a tab the browser slowed shows the right time.
      elapsed: call?.connectedAt && !back ? callSignals.elapsed(Date.now() - call.connectedAt)
        : !call && typeof view?.lasted === "number" ? callSignals.elapsed(view.lasted) : "",
      // The last five readings of each side.
      levels: levels && { mine: call.muted ? "muted" : side("mine"), theirs: call.theirsMuted ? "muted" : side("theirs") },
      warnings, asking, screen,
      // In a meeting the microphone is the meeting's: a ring can be declined, not accepted.
      accept: phase === "incoming" || back, acceptable: supported && !locaMeeting.seated(), reject: phase === "incoming" || back,
      end: !!call && phase !== "incoming" && !back, endable: phase !== "cancelling",
      mute: !!call?.stream && phase !== "incoming", muted: !!call?.muted,
      // Their microphone, as they said over the call channel.
      theirsMuted: !!call?.theirsMuted,
      // Their sound, off on this side only: once the call has connected.
      hear: !!call?.connectedAt, theirsOff: !!call?.theirsOff,
      again,
      play: !!call && (call.playRefused || call.blocked),
      dismiss: !call,
      words: { title: "Audio call", end: "End call", muted: "muted", hear: call?.theirsOff ? "Turn their sound on" : "Turn their sound off",
        accept: back ? "Rejoin" : "Accept", acceptName: back ? "Rejoin the call" : "Accept audio call", reject: back ? "Leave" : "Decline",
        acceptTitle: locaMeeting.seated() ? "Leave the meeting to answer" : "" },
      shown: !!call || !!view,
      minimized,
      // An attempt that will close by itself (the panel's hover and focus hold it).
      lingering: !call && !!view?.linger,
      support: supported ? "" : "Audio calls need HTTPS or localhost, microphone access, and a browser with WebRTC audio support.",
      relay: connectivity !== "direct-only",
      connectivity: connectivity === "direct-only"
        ? "Direct connection only: this Building has no relay configured. Calls between different networks may fail."
        : "This Building has a relay: calls also connect between networks that have no direct path.",
    };
  }
  // Whether a call can start, and with whom one is open: what a person's
  // card and a seat's menu offer (personactions.js). Those draw elsewhere,
  // so they are told when it changes, rather than finding out from some
  // other change of the page.
  let offered = "";
  function tellOffer() {
    const now = JSON.stringify([ready, owner, signedIn(), current?.peer?.principal_id || null, !!current, locaMeeting.seated(), locaMeetingCall.waiting()]);
    if (now === offered) return;
    offered = now;
    document.dispatchEvent(new CustomEvent("loca-call-offer"));
  }
  function render() {
    const model = locaMeetingCall.over(locaTalk.over(describe()), !!current);
    tellOffer();
    callPanel.paint(model);
    wave.run(model.meter === "wave" && model.live && model.shown && !document.hidden);
    if (model.asking !== askingTitle) { askingTitle = model.asking; document.title = model.asking ? "📞 Still there?" : "loca"; }
    callTones.follow(current || locaMeetingCall.ring());
    callScreen.stage(onCallScreen());
  }
  function showPanel(folded = false) {
    minimized = folded;
    if (typeof closePersonCard === "function") closePersonCard(false);
    if (typeof closeThread === "function") closeThread();
    render();
  }
  function minimize() { minimized = true; render(); }
  // Accept, Rejoin, the pill (the minimized panel) and Show call panel bring the
  // call where it belongs: its Birebir, with the panel open, in one step. An
  // answer opens its Messages whatever tab is open, except over a key shown once,
  // which would be lost with its page.
  function returnToCall(answered = false) {
    const room = current?.room || view?.room;
    // A shared screen this press brings into view stays in view: the panel folded where it would lie over it.
    const unseen = callScreen.unseen(), go = answered ? !shownKeyOnScreen() : unseen || room !== state.room || isBuildingView();
    if (room && go) showMessages(room);
    showPanel(unseen && callScreen.covers());
  }
  // Where the person is: a loca (any of its tabs), Home or People. Leaving the call's Birebir for anywhere
  // else folds the panel into the pill, which then follows them on every screen; coming back leaves it as it is.
  let lastScreen = null;
  function screen() { return JSON.stringify([state.room, isBuildingView() ? state.tab : "loca"]); }
  function onCallScreen() {
    const room = current?.room || view?.room;
    return !!room && room === state.room && !isBuildingView();
  }
  async function acquire(call) {
    window.cancelVoiceInput?.(); window.cancelSpeechOutput?.();
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true, video: false });
      if (!live(call) || call.cancelled) { stopStream(stream); return false; }
      call.stream = stream;
      for (const track of stream.getAudioTracks()) track.onended = () => {
        if (live(call)) finish("The microphone stopped. Start a new call when ready.");
      };
      render();
      return true;
    } catch (error) {
      if (live(call)) {
        // Accept was pressed: a microphone that would not open is no refusal.
        if (call.id && (call.incoming || call.phase === "rejoining")) send(endFrame(call));
        finish(callSignals.mediaFailure(error), { notify: false });
      }
      return false;
    }
  }
  function cancelOrEnd() {
    const call = current;
    if (!call) return;
    if (!call.id && call.phase === "requesting") {
      call.cancelled = true; call.phase = "cancelling"; release(call); render();
      call.timer = setTimeout(() => { if (live(call)) { finish("Call cancelled.", { notify: false, brief: true }); socket?.close(); } }, 10000);
      return;
    }
    finish("Call ended.", { brief: !call.connectedAt });
  }
  // `peer`: the principal this press means to call. The call starts only
  // in the Birebir with exactly that person, so a Birebir that did not open
  // (or another one still on screen) never rings someone else.
  async function startCall(peer) {
    const dm = isDm(state.room) ? dmOf(state.room) : null;
    if (!peer || dm?.peer_principal !== peer || locaMeeting.seated() || locaMeetingCall.waiting()) return;
    if (current?.room === state.room) { showPanel(); return; }
    if (current || !ready) return;
    clearTimeout(lingerTimer); lingerTimer = null;
    if (dm.peer_kind !== "user" || dmReadOnly(dm)) return;
    if (!supported) { view = { peer: { name: dm.peer }, text: "Audio calling is unavailable in this browser.", ended: true }; showPanel(); return; }
    current = createCall({ room: dm.room, incoming: false, callee: { principal_id: dm.peer_principal, name: dm.peer } }, "microphone");
    const call = current;
    view = null; showMessages(dm.room); showPanel(); // beside their Messages, as on Accept
    const microphone = acquire(call); // asks for the microphone at once
    callTones.ask();
    if (!await microphone || !live(call)) return;
    call.phase = "requesting"; render();
    if (!send({ t: "invite", room: call.room })) { finish("The call service is disconnected. Try again.", { notify: false }); return; }
    // The answer to an invite is a ring or a refusal; if neither comes, the
    // microphone is not left open for a call that does not exist.
    call.timer = setTimeout(() => {
      if (live(call) && call.phase === "requesting") finish("The call service did not answer. Try again.", { notify: false });
    }, 15000);
  }
  async function acceptCall() {
    const call = current;
    if (call?.phase === "rejoin") { returnToCall(true); rejoin(call); return; }
    if (!call || call.phase !== "incoming" || !supported || locaMeeting.seated()) return;
    call.phase = "microphone"; returnToCall(true); callPanel.focus("accepted"); // beside their Messages
    const microphone = acquire(call); // asks for the microphone at once
    callTones.ask();
    if (!await microphone || !live(call)) return;
    call.phase = "connecting"; render(); callPanel.focus("accepted");
    call.acceptSent = send({ t: "accept", call_id: call.id });
    if (!call.acceptSent) finish("The call service is disconnected. Try again.", { notify: false });
  }
  function flushIce(call) {
    if (!live(call) || !call.localSent) return;
    for (const candidate of call.localIce.splice(0)) {
      if (!send({ t: "ice", call_id: call.id, candidate })) { finish("The call connection was lost.", { notify: false }); return; }
    }
  }
  function makePeer(call) {
    if (call.pc) return call.pc;
    if (!live(call) || !call.stream) throw new Error("inactive call");
    const pc = new RTCPeerConnection({ ...config, bundlePolicy: "max-bundle" }); // sound and screen on one path: one set of candidates
    call.pc = pc;
    for (const track of call.stream.getAudioTracks()) pc.addTrack(track, call.stream);
    pc.onicecandidate = event => {
      if (!live(call)) return;
      const candidate = event.candidate ? event.candidate.toJSON() : null;
      if (call.localIce.length >= 128) { finish("Too many connection candidates. Try again."); return; }
      call.localIce.push(candidate); flushIce(call);
    };
    pc.ontrack = event => {
      if (!live(call) || event.track.kind !== "audio") return;
      // The stream's own audio tracks, or the track itself when the stream
      // has none to give: never an empty stream, which would play nothing.
      const tracks = event.streams?.[0]?.getAudioTracks?.() || [];
      remote.srcObject = new MediaStream(tracks.length ? tracks : [event.track]);
      Promise.resolve(remote.play()).then(() => {
        if (live(call)) { call.playRefused = false; render(); }
      }).catch(() => { if (live(call)) { call.playRefused = true; render(); } });
    };
    pc.onconnectionstatechange = () => {
      if (!live(call)) return;
      clearTimeout(call.disconnectTimer);
      if (pc.connectionState === "connected") {
        clearTimeout(call.timer); call.phase = "connected";
        // Once: the moment the panel's time starts is the moment the server
        // is told, and the call's line measures from there (missed.rs).
        if (!call.connectedAt) {
          call.connectedAt = Date.now(); send({ t: "connected", call_id: call.id });
          callTones.play("connected"); startClock(call);
        } else if (!call.clockTimer) startClock(call); // a page that rejoined
        startWatch(call); callScreen.connected(); render(); startLevels(call);
      } else if (pc.connectionState === "failed" || pc.connectionState === "closed") {
        const lost = () => finish("Could not connect the audio. This network may need a relay configured by the Building operator.");
        // A connected call whose other page just went away hears `away` in a moment: it is not ended for that.
        if (!call.connectedAt) lost();
        else call.disconnectTimer = setTimeout(() => { if (live(call)) lost(); }, 3000);
      } else if (pc.connectionState === "disconnected") {
        call.phase = "connecting"; render();
        call.disconnectTimer = setTimeout(() => { if (live(call)) finish("The audio connection was lost. Start a new call."); }, 15000);
      }
    };
    return pc;
  }
  async function applySignal(call, frame, ok) {
    if (!ok()) return;
    const pc = makePeer(call);
    if (frame.t === "offer") {
      await pc.setRemoteDescription({ type: "offer", sdp: frame.sdp });
      if (!ok()) return;
      callScreen.line(call, pc, false);
      for (const candidate of call.remoteIce.splice(0)) { try { await pc.addIceCandidate(candidate); } catch {} if (!ok()) return; }
      const answer = await pc.createAnswer();
      if (!ok()) return;
      await pc.setLocalDescription(answer);
      if (!ok()) return;
      if (!send({ t: "answer", call_id: call.id, sdp: pc.localDescription.sdp })) throw new Error("disconnected");
      call.localSent = true; flushIce(call);
    } else if (frame.t === "answer") {
      await pc.setRemoteDescription({ type: "answer", sdp: frame.sdp });
      if (!ok()) return;
      for (const candidate of call.remoteIce.splice(0)) { try { await pc.addIceCandidate(candidate); } catch {} if (!ok()) return; }
    } else if (frame.t === "ice") {
      // One candidate the browser cannot use is not the end of the call:
      // the others, or the relay, may still connect it.
      if (pc.remoteDescription) { try { await pc.addIceCandidate(frame.candidate); } catch {} }
      else if (call.remoteIce.length < 128) call.remoteIce.push(frame.candidate);
    }
  }
  // `ok`: still this call and still its connection (dropPeer starts another).
  function schedule(call, action) {
    const epoch = call.epoch, ok = () => live(call) && call.epoch === epoch;
    call.signals = call.signals.then(() => { if (ok()) return action(ok); }).catch(() => {
      if (ok()) finish("Could not negotiate this audio call. Check your connection and try again.");
    });
  }
  function frameReceived(frame) {
    if (frame.t === "ready") {
      try { config = callSignals.iceConfig(frame.ice_servers); } catch { ready = false; return; }
      if (!frame.principal_id || state.principalId !== frame.principal_id) { refusal = "not_you"; socket?.close(); return; } // another's: stops, never owner
      owner = frame.principal_id;
      connectivity = frame.connectivity || "direct-only";
      negotiationTimeout = Math.max(5000, Math.min(Number(frame.negotiation_timeout_ms) || 45000, 120000));
      rejoinMs = Math.max(0, Math.min(Number(frame.rejoin_ms) || 0, 60000));
      ready = true; retryDelay = 3000; refused = ""; render(); endDismissed(); resumeCall(); return;
    }
    if (frame.t === "ringing") {
      if (!ready || !frame.call_id || !frame.room || !frame.caller?.principal_id || !frame.callee?.principal_id) return;
      if (frame.incoming) {
        if (frame.callee.principal_id !== owner) return;
        // This tab is busy starting or holding a call of its own. Declining
        // here would end the caller's ring on every device of this person;
        // keep the ring for when this tab's own attempt has ended.
        if (current) { if (!current.id) waitingRing = frame; return; }
        current = createCall(frame, "incoming"); view = null; showPanel();
      } else {
        const call = current;
        if (!call || call.incoming || call.room !== frame.room || frame.caller.principal_id !== owner) {
          send({ t: "end", call_id: frame.call_id }); return;
        }
        clearTimeout(call.timer);
        call.id = frame.call_id; call.peer = frame.callee;
        if (call.cancelled) { finish("Call cancelled."); return; }
        call.phase = "ringing"; render();
      }
      return;
    }
    if (frame.t === "error") {
      callScreen.refused(frame);
      // A refusal ends the attempt it answers: an invite's (which has no call yet), or this call's own when
      // the server no longer knows it. One refused signal (a candidate, a screen) does not end a call.
      if (current?.phase === "rejoining" && frame.call_id === current.id) {
        finish("The call ended while this page was away.", { notify: false }); return;
      }
      const answersInvite = current && !current.id && !frame.call_id;
      const endsCall = current?.id && frame.call_id === current.id && frame.code === "forbidden_call";
      if (answersInvite || endsCall) {
        // The tone is the caller's answer to a call that could not ring.
        const unreachable = answersInvite && callSignals.UNREACHABLE.has(frame.code);
        if (unreachable) callTones.play("unreachable");
        finish(callSignals.refusedText(frame.code, frame.message, { inMeeting: locaMeeting.seated(), called: locaMeetingCall.waiting() }),
          { notify: false, brief: unreachable, again: !NOT_AGAIN.has(frame.code) });
      }
      return;
    }
    if (frame.t === "ended" && waitingRing && frame.call_id === waitingRing.call_id) { waitingRing = null; return; } // the call that waited behind this tab's own attempt
    const call = current;
    if (!call || frame.call_id !== call.id) return;
    // Declined, rang out, cancelled, answered elsewhere: an attempt, brief.
    // A connection lost, or a right to the conversation, stays to be read.
    if (frame.t === "ended") {
      finish(callSignals.endedText(frame.reason), { notify: false,
        brief: !call.connectedAt && !["disconnected", "eligibility_changed"].includes(frame.reason), again: !NOT_AGAIN.has(frame.reason) });
      return;
    }
    // The other side muted or unmuted: shown on their face.
    if (frame.t === "peer_muted") { call.theirsMuted = frame.muted === true; render(); return; }
    if (frame.t === "peer_screen") { callScreen.theirsIs(frame.on === true); return; }
    // The other side's page went away: its connection is closed, and the call
    // waits for that page to come back (or ends by the server's word).
    if (frame.t === "away") { dropPeer(call); call.phase = "away"; render(); return; }
    if (frame.t === "accepted") {
      call.resume = typeof frame.resume === "string" ? frame.resume.slice(0, 64) : "";
      // A side came back to a connected call: a new connection, the time
      // and both microphones as they were.
      const back = frame.rejoined;
      if (back) {
        dropPeer(call);
        call.connectedAt = Date.now() - Math.max(0, Number(back.elapsed_ms) || 0);
        call.muted = back.muted === true; call.theirsMuted = back.peer_muted === true;
        for (const track of call.stream?.getAudioTracks() || []) track.enabled = !call.muted;
        startClock(call);
      }
      // Muted while it rang: the other side is told now that it is in the call.
      if (call.muted) send({ t: "mute", call_id: call.id, muted: true });
      // The connection services of this call, with a relay credential made
      // for this person now. Without the field a call is direct only.
      try { config = callSignals.iceConfig(frame.ice_servers || []); }
      catch { finish("This Building's call settings are invalid. Tell its operator."); return; }
      call.phase = "connecting"; render();
      call.timer = setTimeout(() => { if (live(call)) finish("The audio connection timed out. A relay may be needed for this network."); }, negotiationTimeout);
      if (frame.initiator) schedule(call, async ok => {
        const pc = makePeer(call);
        callScreen.line(call, pc, true);
        const offer = await pc.createOffer();
        if (!ok()) return;
        await pc.setLocalDescription(offer);
        if (!ok()) return;
        if (!send({ t: "offer", call_id: call.id, sdp: pc.localDescription.sdp })) throw new Error("disconnected");
        call.localSent = true; flushIce(call);
      });
    } else if (["offer", "answer", "ice"].includes(frame.t)) schedule(call, ok => applySignal(call, frame, ok));
  }
  function connect() {
    const scope = context();
    if (!signedIn() || !state.principalId || scope === blockedScope || scope === refused || socket) return; // a person's session only
    socketScope = scope; ready = false; refusal = "";
    const ws = new WebSocket(`${wsBase()}/audio/ws`, ["loca.v1", `loca.session.${state.session}`]);
    socket = ws;
    setTimeout(() => { if (socket === ws && ws.readyState === WebSocket.CONNECTING) ws.close(); }, 15000); // a handshake never answered
    ws.onmessage = event => {
      if (socket !== ws || socketScope !== context()) return;
      let frame; try { frame = JSON.parse(event.data); } catch { ws.close(); return; }
      if (refusal || (!ready && frame.t === "error")) { refusal ||= String(frame.code || "refused"); return; } // refused: nothing more counts
      if (frame.t === "ready") { frameReceived(frame); if (ready) locaMeeting.heard(frame, send); } // judged here; the meeting follows
      else if (!locaMeeting.heard(frame, send)) frameReceived(frame); // a Meeting's frames are meeting.js's
    };
    ws.onclose = () => {
      if (socket !== ws) return;
      const opened = ready;
      waitingRing = null;
      // A connected call is held by the server for this tab (as for a reload):
      // the channel's return takes it back; past the wait (this drop's view still up) it is lost.
      const call = current;
      if (call && keepForRejoin(call)) {
        current = null; release(call);
        view = { peer: call.peer, room: call.room, text: "The connection dropped. Rejoining the call…", ended: true,
          incoming: call.incoming, again: false, rejoining: true, lasted: null, linger: null };
        const dropped = view; setTimeout(() => { if (view === dropped) { view = { ...view, text: terminal.disconnected, rejoining: false, again: true }; render(); } }, rejoinMs);
      } else if (call) finish("The call service disconnected. Start a new call when it reconnects.", { notify: false });
      socket = null; ready = false; render();
      locaMeeting.heard({ t: "closed", opened });
      // Closed before ready: a refusal the server named (an `error` first) backs off to two minutes and stops; anything
      // else (a failed handshake, a 503, `retry`) is tried again at most every 30 s, for good. A session gone with a
      // restart is renewed by the page's one path (confirmSession), and the channel then opens with the new one at once.
      if (!opened) confirmSession().then(() => { if (context() !== scope && signedIn()) tryAgain(); });
      const definite = !opened && !!refusal && refusal !== "retry";
      retryDelay = opened ? 3000 : Math.min(retryDelay * 2, definite ? 120000 : 30000);
      if (definite && retryDelay >= 120000) { refused = scope; locaMeeting.heard({ t: "refused", code: refusal }); return; }
      reconnectLater(scope, retryDelay);
    };
    ws.onerror = () => {}; // onclose owns the user-visible state; no session/SDP logging
    render();
  }
  function sync() {
    if ((socket && socketScope !== context()) || !signedIn() || (owner && state.principalId && owner !== state.principalId)) {
      teardown();
    }
    if (signedIn() && !socket && !retry) connect();
    // A new profile/thread takes the side column; keep the live call plainly
    // visible as a strip, rather than stacking two panels over each other.
    if (!minimized && (current || view || locaMeetingCall.holds()) && (!$('personCard').classList.contains('hidden')
      || (typeof threadOpen === "function" && threadOpen()))) minimized = true;
    const now = screen();
    if (lastScreen !== null && now !== lastScreen && (current || view) && !onCallScreen()) minimized = true;
    lastScreen = now;
    render();
  }
  // The header's phone and Call back mean the Birebir on screen: a call to its person, or a talk to its agent (talk.js).
  // The panel's keys act for whoever holds the panel: this call, a call into a meeting, or a talk where neither does.
  const holder = () => (current ? null : locaMeetingCall.holds() ? locaMeetingCall : !view && locaTalk.holds() ? locaTalk : null);
  const thisPeer = () => (isDm(state.room) ? dmOf(state.room)?.peer_principal : null);
  launch.addEventListener("click", () => (locaTalk.here() ? locaTalk.start() : startCall(thisPeer())));
  const key = (id, name, own) => $(id).addEventListener("click", () => { const other = holder(); if (other) other.press(name); else own(); });
  key("audioCallAccept", "accept", acceptCall);
  key("audioCallReject", "reject", () => {
    // Leave a call this page did not take back: it ends for the other side too.
    if (current?.phase === "rejoin") { finish("Call ended.", { brief: true }); callPanel.focus("left"); return; }
    if (current?.id) send({ t: "decline", call_id: current.id });
    finish("Call declined.", { notify: false, brief: true });
    callPanel.focus("left");
  });
  key("audioCallEnd", "end", () => { cancelOrEnd(); callPanel.focus("left"); });
  key("audioCallMute", "mute", () => {
    if (!current?.stream) return;
    current.muted = !current.muted;
    for (const track of current.stream.getAudioTracks()) track.enabled = !current.muted;
    // Back on the call, your words go to it, not into the message box.
    if (!current.muted) window.cancelVoiceInput?.();
    // The other side sees it on your face (before they accept, on accepted).
    if (current.id) send({ t: "mute", call_id: current.id, muted: current.muted });
    render();
  });
  // Their sound off or on, here only: they are not told; the call goes on.
  key("audioCallHear", "hear", () => {
    if (!current?.connectedAt) return;
    current.theirsOff = !current.theirsOff;
    remote.muted = current.theirsOff;
    render();
  });
  // A held Enter must not end the new call: the focus goes to the fold.
  $("audioCallAgain").addEventListener("click", () => { callAgain(); callPanel.focus("folded"); });
  $("audioCallMinimize").addEventListener("click", () => { minimize(); callPanel.focus("folded"); });
  $("audioCallRestore").addEventListener("click", () => { returnToCall(); callPanel.focus("folded"); });
  // The pill itself is the way back too, for a pointer; its buttons keep
  // their own presses, and Show call panel is the same for the keyboard.
  $("audioCallLine").addEventListener("click", () => { if (minimized) returnToCall(); });
  // Dismissing a dropped call puts it down: it is not taken back (takeCall), and the server's hold ends (endDismissed).
  key("audioCallDismiss", "dismiss", () => { if (current) return; if (view?.rejoining) dismissed = takeCall(owner); view = null; lingerTick(); render(); callPanel.focus("left"); });
  callPanel.onHold(on => { held = on; lingerTick(); });
  callScreen.wire({ send, changed: render, fold: minimize });
  // Call back, on a call line of this Birebir (chat.js): as the header's phone.
  $("feed").addEventListener("click", event => { if (event.target.closest("[data-call-back]")) startCall(thisPeer()); });
  $("audioCallPlay").addEventListener("click", () => {
    if (!current) return;
    const call = current;
    Promise.resolve(remote.play()).then(() => {
      if (current === call) { call.playRefused = false; call.blocked = false; call.playError = false; render(); }
    }).catch(() => { if (current === call) { call.playError = true; render(); } });
  });
  panel.addEventListener("keydown", event => {
    if (event.key === "Escape") { event.preventDefault(); minimize(); callPanel.focus("folded"); }
  });
  $("audioCallStill").addEventListener("click", stillHere);
  // A channel that could not open may have met a network that was down, not a refusal: coming back online,
  // to this tab, or to this page tries again from the start.
  // The one pending reconnect: for its session, or the renewed one; while a renewal is out it waits for it.
  function reconnectLater(scope, delay) {
    retry = setTimeout(() => { retry = null; if (signedIn()) { if (context() === scope) connect(); else tryAgain(); } else if (state.authStatus === "unknown") reconnectLater(scope, 1000); }, delay);
  }
  function tryAgain() {
    if (socket) return;
    refused = ""; retryDelay = 3000;
    clearTimeout(retry); retry = null;
    sync();
  }
  window.addEventListener("online", tryAgain);
  // A ring that began in view is announced when the tab is left (calltones.js).
  const seenOrLeft = () => callTones.seenOrLeft(current || locaMeetingCall.ring());
  document.addEventListener("visibilitychange", seenOrLeft);
  window.addEventListener("blur", seenOrLeft);
  window.addEventListener("focus", seenOrLeft);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) tryAgain(); else render(); });
  motionQuery?.addEventListener?.("change", render);
  for (const kind of ["loca-talk", "loca-meeting"]) document.addEventListener(kind, render);
  new MutationObserver(render).observe(document.documentElement, { attributes: true, attributeFilter: ["data-motion"] });
  window.addEventListener("pagehide", leave);
  window.addEventListener("pageshow", () => { blockedScope = ""; tryAgain(); });
  // Observe the two stable context surfaces, not our own rendered text: this
  // avoids a render -> observer -> render loop.
  new MutationObserver(sync).observe(document.body, { attributes: true, attributeFilter: ["class"] });
  new MutationObserver(sync).observe($("whoami"), { childList: true, subtree: true });
  new MutationObserver(sync).observe($("personCard"), { attributes: true, attributeFilter: ["class"] });
  new MutationObserver(sync).observe($("dmBar"), { childList: true });
  new MutationObserver(sync).observe($("curRoom"), { childList: true });
  sync();
})();
