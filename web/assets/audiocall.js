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
  // retryDelay: the signalling socket is retried ever more slowly, and not
  // at all once the server has said this session may not have one.
  // waitingRing: a call that arrived while this tab was starting its own.
  let retryDelay = 3000, refused = "", waitingRing = null;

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
      if (call.pc) {
        call.pc.onicecandidate = null; call.pc.ontrack = null; call.pc.onconnectionstatechange = null;
        try { call.pc.close(); } catch {}
        call.pc = null;
      }
      call.localIce = []; call.remoteIce = [];
    }
    stopStream(remote.srcObject); remote.srcObject = null;
    try { remote.pause(); } catch {}
    // Their sound turned off is this call's choice; the next call is heard.
    remote.muted = false;
  }
  const terminal = {
    declined: "The other person declined the call.", cancelled: "The call was cancelled.", ended: "Call ended.",
    disconnected: "The call connection was lost. Start a new call when ready.", timeout: "The call timed out.",
    eligibility_changed: "This conversation or membership no longer allows the call.",
    answered_elsewhere: "This call was answered on another device.",
  };
  // `brief`: an attempt that ended without connecting (not reachable, busy,
  // not answered, declined): its panel closes by itself after a few seconds
  // (callSignals.linger). Anything else that ends a call stays until
  // Dismiss: a call that was connected, and every failure that says what to
  // do about it.
  // `again`: whether the ended panel offers to call the same person again.
  // Not where the call could not be (the conversation no longer allows it,
  // this browser may not call) or was taken on another device: the error
  // codes and end reasons in NOT_AGAIN.
  const NOT_AGAIN = new Set(["forbidden_call", "unavailable", "eligibility_changed", "answered_elsewhere"]);
  function finish(message = "Call ended.", { notify = true, brief = false, again = true } = {}) {
    const previous = current;
    current = null; // late microphone/SDP promises cannot revive an ended call
    // Only the Decline button says no (it sends "decline" itself); every
    // other end of a ringing call is not a refusal, and the line says so.
    if (notify && previous?.id) send({ t: "end", call_id: previous.id });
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
  function teardown() {
    clearTimeout(retry); retry = null;
    const old = socket;
    // Leaving the page, signing out or a new identity is not a refusal.
    if (current?.id) send({ t: "end", call_id: current.id });
    const previous = current; current = null; release(previous);
    socket = null; ready = false; owner = null; view = null; waitingRing = null;
    retryDelay = 3000; refused = "";
    if (old) { old.onclose = null; old.onmessage = null; try { old.close(); } catch {} }
    render();
  }
  function reset() { blockedScope = context(); teardown(); }
  // For the rest of the page: whether the microphone is the call's, and the
  // phone for a person (personactions.js), which opens their Birebir and
  // starts the call through startCall, as the header's phone does.
  window.locaAudioCall = {
    busy: () => !!current && current.phase !== "incoming", reset,
    engaged: () => !!current || !!view, // a call, or an ended one, holds the panel (talk.js gives way)
    // Whether the call is using the microphone now: muted, it is not, and voice typing may take it (voice.js).
    microphone: () => !!current && current.phase !== "incoming" && !current.muted,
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
      if (isBuildingView()) switchTab("chat");
      startCall(peer);
    },
  };

  // A call nobody hears is a missed call. While it rings both sides hear it
  // (calltones.js): the callee a ring, the caller a quieter ringback. A
  // tab's title says who is calling until the ringing ends.
  let ringTimer = null, ringKind = "";
  // A tab in the background, or not focused, rings unseen and often unheard
  // (no sound before the tab was used, none with Loca's sounds off): with
  // the browser's permission, the system announces the call too. One
  // notification per call, tagged with it so the person's other tabs replace
  // rather than stack it; it names the caller and nothing else, and goes when
  // the ringing ends, however it ends.
  let notice = null;
  function announce() {
    const id = current?.phase === "incoming" ? current.id : null;
    if (notice && notice.id !== id) { try { notice.shown.close(); } catch {} notice = null; }
    if (!id || notice || typeof Notification !== "function" || Notification.permission !== "granted") return;
    if (!document.hidden && document.hasFocus()) return;
    try {
      const shown = new Notification(`@${current.peer?.name || "someone"} is calling`,
        { body: "Loca audio call", tag: `loca-call-${id}`, requireInteraction: true });
      shown.onclick = () => { try { window.focus(); } catch {} shown.close(); };
      notice = { id, shown };
    } catch {}
  }
  // The permission is asked for only at a call gesture (start or accept),
  // never on load, and after the microphone: a browser shows one prompt at a
  // time, and the microphone's must not wait behind it while the call rings.
  // The call never waits for the answer.
  function askToAnnounce() {
    try {
      if (typeof Notification === "function" && Notification.permission === "default") {
        Promise.resolve(Notification.requestPermission()).catch(() => {});
      }
    } catch {}
  }
  function ring() {
    announce();
    const kind = current?.phase === "incoming" ? "ring" : current?.phase === "ringing" ? "ringback" : "";
    if (kind === ringKind) return;
    clearInterval(ringTimer); ringTimer = null;
    if (ringKind === "ring") document.title = "loca";
    ringKind = kind;
    if (!kind) return;
    callTones.play(kind);
    ringTimer = setInterval(() => callTones.play(kind), 3000);
    if (kind === "ring") document.title = `📞 @${current.peer?.name || "someone"} is calling`;
  }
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
  function peerOf(frame) { return frame.incoming ? frame.caller : frame.callee; }
  function createCall(frame, phase) {
    return { id: frame.call_id || null, room: frame.room, peer: peerOf(frame), incoming: !!frame.incoming,
      phase, socket, stream: null, pc: null, muted: false, theirsOff: false, theirsMuted: false, timer: null, disconnectTimer: null,
      localIce: [], remoteIce: [], localSent: false, signals: Promise.resolve(), cancelled: false, acceptSent: false,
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
      disabled: !returning && (!ready || !!current || readOnly),
      on: returning,
      name: returning ? "Return to call" : current ? "On another call" : "Audio call",
      title: returning ? "Return to this call" : readOnly ? "This conversation is read-only."
        : !ready ? "Connecting to the audio call service…" : current ? "An audio call is already open." : "Start an audio call",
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
    if (isBuildingView()) switchTab("chat");
    if (ended.room !== state.room) joinRoom(ended.room);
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
    const phases = { incoming: "Incoming audio call",
      microphone: call?.incoming ? "Waiting for microphone permission…" : "Calling…",
      requesting: "Calling…", ringing: "Ringing…", connecting: "Connecting audio…",
      connected: ["Connected", call?.muted && "your microphone is muted", call?.theirsOff && "their sound is off"].filter(Boolean).join(" · "),
      cancelling: "Cancelling…" };
    const asking = !!call?.asking;
    const levels = connected && call.levels && (call.levels.mine !== null || call.levels.theirs !== null) ? call.levels : null;
    // A side the browser reports no level for is null: unknown, not silent.
    const side = key => levels[key] === null ? null : call.history[key] || [];
    const warnings = connected ? [...call.warnings] : [];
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
      them: { name: peer?.name || "", card: cardFor(peer?.principal_id, peer?.name) },
      status: asking ? "Still there? This call ends in a minute unless you answer." : phases[phase] || view?.text || "",
      live: connected,
      // From timestamps, so a tab the browser slowed shows the right time.
      elapsed: connected && call.connectedAt ? callSignals.elapsed(Date.now() - call.connectedAt)
        : !call && typeof view?.lasted === "number" ? callSignals.elapsed(view.lasted) : "",
      // The last five readings of each side.
      levels: levels && { mine: call.muted ? "muted" : side("mine"), theirs: call.theirsMuted ? "muted" : side("theirs") },
      warnings,
      asking,
      accept: phase === "incoming", acceptable: supported, reject: phase === "incoming",
      end: !!call && phase !== "incoming", endable: phase !== "cancelling",
      mute: !!call?.stream && phase !== "incoming", muted: !!call?.muted,
      // Their microphone, as they said over the call channel.
      theirsMuted: !!call?.theirsMuted,
      // Their sound, off on this side only: once the call has connected.
      hear: !!call?.connectedAt, theirsOff: !!call?.theirsOff,
      again,
      play: !!call && (call.playRefused || call.blocked),
      dismiss: !call,
      words: { title: "Audio call", end: "End call", muted: "muted", hear: call?.theirsOff ? "Turn their sound on" : "Turn their sound off" },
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
    const now = JSON.stringify([ready, owner, signedIn(), current?.peer?.principal_id || null, !!current]);
    if (now === offered) return;
    offered = now;
    document.dispatchEvent(new CustomEvent("loca-call-offer"));
  }
  function render() {
    const model = locaTalk.over(describe());
    tellOffer();
    callPanel.paint(model);
    wave.run(model.meter === "wave" && model.live && model.shown && !document.hidden);
    if (model.asking !== askingTitle) { askingTitle = model.asking; document.title = model.asking ? "📞 Still there?" : "loca"; }
    ring();
  }
  function showPanel() {
    minimized = false;
    if (typeof closePersonCard === "function") closePersonCard(false);
    if (typeof closeThread === "function") closeThread();
    render();
  }
  function minimize() { minimized = true; render(); }
  // The pill (the minimized panel) and Show call panel bring back the call
  // where it belongs: its Birebir, with the panel open, in one step.
  function returnToCall() {
    const room = current?.room || view?.room;
    if (room && (room !== state.room || isBuildingView()) && typeof joinRoom === "function") {
      if (isBuildingView()) switchTab("chat");
      if (room !== state.room) joinRoom(room);
    }
    showPanel();
  }
  // Where the person is: a loca (any of its tabs), Home or People. Leaving
  // the call's Birebir for anywhere else folds the panel into the pill, which
  // then follows them on every screen; coming back leaves it as it is.
  let lastScreen = null;
  function screen() { return JSON.stringify([state.room, isBuildingView() ? state.tab : "loca"]); }
  function onCallScreen() {
    const room = current?.room || view?.room;
    return !!room && room === state.room && !isBuildingView();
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
        if (call.incoming && call.id) send({ t: "end", call_id: call.id });
        finish(mediaFailure(error), { notify: false });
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
    if (!peer || dm?.peer_principal !== peer) return;
    if (current?.room === state.room) { showPanel(); return; }
    if (current || !ready) return;
    clearTimeout(lingerTimer); lingerTimer = null;
    if (dm.peer_kind !== "user" || dmReadOnly(dm)) return;
    if (!supported) { view = { peer: { name: dm.peer }, text: "Audio calling is unavailable in this browser.", ended: true }; showPanel(); return; }
    current = createCall({ room: dm.room, incoming: false, callee: { principal_id: dm.peer_principal, name: dm.peer } }, "microphone");
    const call = current;
    view = null; showPanel();
    const microphone = acquire(call); // asks for the microphone at once
    askToAnnounce();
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
    if (!call || call.phase !== "incoming" || !supported) return;
    call.phase = "microphone"; render(); callPanel.focus("accepted");
    const microphone = acquire(call); // asks for the microphone at once
    askToAnnounce();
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
    const pc = new RTCPeerConnection(config);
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
        }
        startWatch(call); render(); startLevels(call);
      } else if (pc.connectionState === "failed" || pc.connectionState === "closed") {
        finish("Could not connect the audio. This network may need a relay configured by the Building operator.");
      } else if (pc.connectionState === "disconnected") {
        call.phase = "connecting"; render();
        call.disconnectTimer = setTimeout(() => { if (live(call)) finish("The audio connection was lost. Start a new call."); }, 15000);
      }
    };
    return pc;
  }
  async function applySignal(call, frame) {
    if (!live(call)) return;
    const pc = makePeer(call);
    if (frame.t === "offer") {
      await pc.setRemoteDescription({ type: "offer", sdp: frame.sdp });
      if (!live(call)) return;
      for (const candidate of call.remoteIce.splice(0)) { try { await pc.addIceCandidate(candidate); } catch {} if (!live(call)) return; }
      const answer = await pc.createAnswer();
      if (!live(call)) return;
      await pc.setLocalDescription(answer);
      if (!live(call)) return;
      if (!send({ t: "answer", call_id: call.id, sdp: pc.localDescription.sdp })) throw new Error("disconnected");
      call.localSent = true; flushIce(call);
    } else if (frame.t === "answer") {
      await pc.setRemoteDescription({ type: "answer", sdp: frame.sdp });
      if (!live(call)) return;
      for (const candidate of call.remoteIce.splice(0)) { try { await pc.addIceCandidate(candidate); } catch {} if (!live(call)) return; }
    } else if (frame.t === "ice") {
      // One candidate the browser cannot use is not the end of the call:
      // the others, or the relay, may still connect it.
      if (pc.remoteDescription) { try { await pc.addIceCandidate(frame.candidate); } catch {} }
      else if (call.remoteIce.length < 128) call.remoteIce.push(frame.candidate);
    }
  }
  function schedule(call, action) {
    call.signals = call.signals.then(() => { if (live(call)) return action(); }).catch(() => {
      if (live(call)) finish("Could not negotiate this audio call. Check your connection and try again.");
    });
  }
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
  function frameReceived(frame) {
    if (frame.t === "ready") {
      try { config = iceConfig(frame.ice_servers); } catch { ready = false; return; }
      owner = frame.principal_id;
      if (!owner || (state.principalId && state.principalId !== owner)) { socket?.close(); return; }
      connectivity = frame.connectivity || "direct-only";
      negotiationTimeout = Math.max(5000, Math.min(Number(frame.negotiation_timeout_ms) || 45000, 120000));
      ready = true; retryDelay = 3000; refused = ""; render(); return;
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
      // A refusal ends the attempt it answers: an invite's (which has no
      // call yet), or this call's own when the server no longer knows it.
      // One refused signal (a candidate the server would not pass on) does
      // not end a call that is otherwise connecting.
      const answersInvite = current && !current.id && !frame.call_id;
      const endsCall = current?.id && frame.call_id === current.id && frame.code === "forbidden_call";
      if (answersInvite || endsCall) {
        // The server left a line in the Birebir for these two (missed.rs),
        // so the sentence can promise it; the tone is the caller's answer.
        const away = "Not reachable right now. They will see that you called.";
        const codes = { busy: "The other person is already on a call.", peer_offline: away,
          offline: away, forbidden_call: "This call is not available to this browser.",
          unavailable: "This conversation does not allow an audio call." };
        const unreachable = answersInvite && ["busy", "offline", "peer_offline"].includes(frame.code);
        if (unreachable) callTones.play("unreachable");
        finish(codes[frame.code] || (typeof frame.message === "string" ? frame.message.slice(0, 240) : "Could not start the call. Try again."),
          { notify: false, brief: unreachable, again: !NOT_AGAIN.has(frame.code) });
      }
      return;
    }
    // The call that was waiting behind this tab's own attempt is over.
    if (frame.t === "ended" && waitingRing && frame.call_id === waitingRing.call_id) { waitingRing = null; return; }
    const call = current;
    if (!call || frame.call_id !== call.id) return;
    // Declined, rang out, cancelled, answered elsewhere: an attempt, brief.
    // A connection lost, or a right to the conversation, stays to be read.
    if (frame.t === "ended") {
      finish(terminal[frame.reason] || "Call ended.", { notify: false,
        brief: !call.connectedAt && !["disconnected", "eligibility_changed"].includes(frame.reason), again: !NOT_AGAIN.has(frame.reason) });
      return;
    }
    // The other side muted or unmuted: shown on their face.
    if (frame.t === "peer_muted") { call.theirsMuted = frame.muted === true; render(); return; }
    if (frame.t === "accepted") {
      // Muted while it rang: the other side is told now that it is in the call.
      if (call.muted) send({ t: "mute", call_id: call.id, muted: true });
      // The connection services of this call, with a relay credential made
      // for this person now. Without the field a call is direct only.
      try { config = iceConfig(frame.ice_servers || []); }
      catch { finish("This Building's call settings are invalid. Tell its operator."); return; }
      call.phase = "connecting"; render();
      call.timer = setTimeout(() => { if (live(call)) finish("The audio connection timed out. A relay may be needed for this network."); }, negotiationTimeout);
      if (frame.initiator) schedule(call, async () => {
        const pc = makePeer(call);
        const offer = await pc.createOffer();
        if (!live(call)) return;
        await pc.setLocalDescription(offer);
        if (!live(call)) return;
        if (!send({ t: "offer", call_id: call.id, sdp: pc.localDescription.sdp })) throw new Error("disconnected");
        call.localSent = true; flushIce(call);
      });
    } else if (["offer", "answer", "ice"].includes(frame.t)) schedule(call, () => applySignal(call, frame));
  }
  function connect() {
    const scope = context();
    if (!signedIn() || scope === blockedScope || scope === refused || socket) return;
    socketScope = scope; ready = false;
    const ws = new WebSocket(`${wsBase()}/audio/ws`, ["loca.v1", `loca.session.${state.session}`]);
    socket = ws;
    ws.onmessage = event => {
      if (socket !== ws || socketScope !== context()) return;
      let frame; try { frame = JSON.parse(event.data); } catch { ws.close(); return; }
      frameReceived(frame);
    };
    ws.onclose = () => {
      if (socket !== ws) return;
      const opened = ready;
      waitingRing = null;
      if (current) finish("The call service disconnected. Start a new call when it reconnects.", { notify: false });
      socket = null; ready = false; render();
      // A socket that never became ready was refused: this session has no
      // call channel (it is not a person's own Building identity, or too
      // many tabs are open). Try a few more times, ever more slowly, then
      // leave it until the page's identity changes.
      retryDelay = opened ? 3000 : Math.min(retryDelay * 2, 120000);
      if (!opened && retryDelay >= 120000) { refused = scope; return; }
      retry = setTimeout(() => { retry = null; if (context() === scope && signedIn()) connect(); }, retryDelay);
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
    if (!minimized && (current || view) && (!$('personCard').classList.contains('hidden')
      || (typeof threadOpen === "function" && threadOpen()))) minimized = true;
    const now = screen();
    if (lastScreen !== null && now !== lastScreen && (current || view) && !onCallScreen()) minimized = true;
    lastScreen = now;
    render();
  }
  // The header's phone and Call back mean the Birebir on screen: a call to its
  // person, or a talk to its agent (talk.js). The panel's keys act for
  // whoever holds the panel: this call, or a talk where no call does.
  const thisPeer = () => (isDm(state.room) ? dmOf(state.room)?.peer_principal : null);
  launch.addEventListener("click", () => (locaTalk.here() ? locaTalk.start() : startCall(thisPeer())));
  const key = (id, name, own) => $(id).addEventListener("click", () => (!current && !view && locaTalk.holds() ? locaTalk.press(name) : own()));
  $("audioCallAccept").addEventListener("click", acceptCall);
  $("audioCallReject").addEventListener("click", () => {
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
  key("audioCallDismiss", "dismiss", () => { if (!current) { view = null; lingerTick(); render(); callPanel.focus("left"); } });
  callPanel.onHold(on => { held = on; lingerTick(); });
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
  // A channel that could not open may have met a network that was down, not
  // a refusal: coming back online, to this tab, or to this page tries again
  // from the start.
  function tryAgain() {
    if (socket) return;
    refused = ""; retryDelay = 3000;
    clearTimeout(retry); retry = null;
    sync();
  }
  window.addEventListener("online", tryAgain);
  // A ring that began in view is announced when the tab is left; coming back
  // to the tab, where the incoming panel is, takes the notification away
  // (it comes again only if the tab is left again while it rings).
  function seenOrLeft() {
    if (document.hidden || !document.hasFocus()) { announce(); return; }
    if (notice) { try { notice.shown.close(); } catch {} notice = null; }
  }
  document.addEventListener("visibilitychange", seenOrLeft);
  window.addEventListener("blur", seenOrLeft);
  window.addEventListener("focus", seenOrLeft);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) tryAgain(); else render(); });
  motionQuery?.addEventListener?.("change", render);
  document.addEventListener("loca-talk", render);
  new MutationObserver(render).observe(document.documentElement, { attributes: true, attributeFilter: ["data-motion"] });
  window.addEventListener("pagehide", reset);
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
