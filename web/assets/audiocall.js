"use strict";
// One browser-owned audio controller. Signaling is personal and transient;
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
    clearTimeout(call?.timer); clearTimeout(call?.disconnectTimer); clearInterval(call?.watch);
    if (call) {
      call.watch = null; call.asking = null;
      stopStream(call.stream); call.stream = null;
      if (call.pc) {
        call.pc.onicecandidate = null; call.pc.ontrack = null; call.pc.onconnectionstatechange = null;
        try { call.pc.close(); } catch {}
        call.pc = null;
      }
      call.localIce = []; call.remoteIce = [];
    }
    stopStream(remote.srcObject); remote.srcObject = null;
    $("audioCallPlay").classList.add("hidden");
    try { remote.pause(); } catch {}
  }
  const terminal = {
    declined: "The other person declined the call.", cancelled: "The call was cancelled.", ended: "Call ended.",
    disconnected: "The call connection was lost. Start a new call when ready.", timeout: "The call timed out.",
    eligibility_changed: "This conversation or membership no longer allows the call.",
    answered_elsewhere: "This call was answered on another device.",
  };
  function finish(message = "Call ended.", notify = true) {
    const previous = current;
    current = null; // late microphone/SDP promises cannot revive an ended call
    if (notify && previous?.id) send({ t: previous.incoming && !previous.acceptSent ? "decline" : "end", call_id: previous.id });
    release(previous);
    if (previous) view = { peer: previous.peer, text: message, ended: true };
    // Two people who call each other at the same moment: the one whose
    // attempt lost now sees the other's call, instead of both seeing a refusal.
    const ring = waitingRing;
    waitingRing = null;
    if (ring && ready) { current = createCall(ring, "incoming"); view = null; minimized = false; }
    render();
  }
  function teardown() {
    clearTimeout(retry); retry = null;
    const old = socket;
    if (current?.id) send({ t: current.incoming && !current.acceptSent ? "decline" : "end", call_id: current.id });
    const previous = current; current = null; release(previous);
    socket = null; ready = false; owner = null; view = null; waitingRing = null;
    retryDelay = 3000; refused = "";
    if (old) { old.onclose = null; old.onmessage = null; try { old.close(); } catch {} }
    render();
  }
  function reset() { blockedScope = context(); teardown(); }
  window.locaAudioCall = { busy: () => !!current && current.phase !== "incoming", reset };

  // A call nobody hears is a missed call. While it rings both sides hear it:
  // the callee a ring, the caller a quieter ringback. It uses sounds.js's
  // audio context and volume and is silent when the person turned Loca's
  // sounds off. A tab's title says who is calling until the ringing ends.
  let ringTimer = null, ringKind = "";
  function ringTone(kind) {
    if (Array.isArray(window.__soundLog)) window.__soundLog.push({ kind, at: Date.now() });
    if (typeof soundAudio !== "function" || soundPrefs.sound !== "on") return;
    const context = soundAudio();
    if (!context) return;
    try {
      const out = context.createGain();
      out.gain.value = (SOUND_VOLUME_GAIN[soundPrefs.sound_volume] || SOUND_VOLUME_GAIN.medium) * (kind === "ring" ? 1 : 0.5);
      out.connect(context.destination);
      const start = context.currentTime + 0.01;
      // A ring: two rising pairs. A ringback: one long low double tone.
      const notes = kind === "ring"
        ? [[0, 880, 0.16], [0.18, 1108.73, 0.2], [0.5, 880, 0.16], [0.68, 1108.73, 0.2]]
        : [[0, 440, 0.9], [0, 480, 0.9]];
      for (const [at, freq, length] of notes) {
        const osc = context.createOscillator(), env = context.createGain();
        osc.type = "sine"; osc.frequency.value = freq;
        env.gain.setValueAtTime(0.0001, start + at);
        env.gain.exponentialRampToValueAtTime(0.7, start + at + 0.02);
        env.gain.exponentialRampToValueAtTime(0.0001, start + at + length);
        osc.connect(env).connect(out);
        osc.start(start + at); osc.stop(start + at + length + 0.02);
      }
      setTimeout(() => { try { out.disconnect(); } catch {} }, 1500);
    } catch {}
  }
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
    ringTone(kind);
    ringTimer = setInterval(() => ringTone(kind), 3000);
    if (kind === "ring") document.title = `📞 @${current.peer?.name || "someone"} is calling`;
  }
  // A call nobody is on must not hold two microphones open for hours. Each
  // browser watches its own side of its call. Ten minutes in which neither
  // side made a sound, and every two hours whatever was heard (a television
  // is not a person), bring up "Still there?"; a minute without an answer
  // ends the call. A sound answers the first question, only the button the
  // second.
  const SILENT_FOR = 10 * 60 * 1000, CHECK_EVERY = 2 * 60 * 60 * 1000, ANSWER_WITHIN = 60 * 1000;
  const WATCH_EVERY = 5000, HEARD_ABOVE = 0.01;
  function startWatch(call) {
    if (call.watch) return;
    call.lastSound = call.lastCheck = Date.now();
    call.watch = setInterval(() => { watch(call); }, WATCH_EVERY);
  }
  async function watch(call) {
    if (!live(call) || !call.pc || call.phase !== "connected") return;
    let measured = false, heard = false;
    try {
      for (const report of (await call.pc.getStats()).values()) {
        if (report.kind !== "audio" || (report.type !== "inbound-rtp" && report.type !== "media-source")) continue;
        if (typeof report.audioLevel !== "number") continue;
        measured = true;
        if (report.audioLevel > HEARD_ABOVE) heard = true;
      }
    } catch { return; }
    if (!live(call)) return;
    const now = Date.now();
    // A browser that reports no levels cannot tell silence from speech:
    // only the two-hour question is asked there.
    if (heard || !measured) call.lastSound = now;
    if (call.asking) {
      if (heard && call.asking.kind === "silence") { call.asking = null; render(); return; }
      if (now - call.asking.since >= ANSWER_WITHIN) finish("The call ended: nobody answered \"Still there?\".");
      return;
    }
    const kind = now - call.lastCheck >= CHECK_EVERY ? "long" : now - call.lastSound >= SILENT_FOR ? "silence" : "";
    if (!kind) return;
    call.asking = { since: now, kind };
    ringTone("ring");
    render();
  }
  function stillHere() {
    const call = current;
    if (!call?.asking) return;
    call.asking = null;
    call.lastSound = call.lastCheck = Date.now();
    render();
  }
  let askingTitle = false;
  function peerOf(frame) { return frame.incoming ? frame.caller : frame.callee; }
  function createCall(frame, phase) {
    return { id: frame.call_id || null, room: frame.room, peer: peerOf(frame), incoming: !!frame.incoming,
      phase, socket, stream: null, pc: null, muted: false, timer: null, disconnectTimer: null,
      localIce: [], remoteIce: [], localSent: false, signals: Promise.resolve(), cancelled: false, acceptSent: false,
      watch: null, lastSound: 0, lastCheck: 0, asking: null };
  }
  function placePanel() {
    const shown = !!view || !!current;
    panel.classList.toggle("hidden", !shown);
    $("audioCallBarHost").classList.toggle("hidden", !shown || !minimized);
    const host = minimized ? $("audioCallBarHost") : document.body;
    if (panel.parentElement !== host) host.appendChild(panel);
    document.body.classList.toggle("audio-call-open", shown && !minimized);
    panel.classList.toggle("minimized", minimized);
  }
  function render() {
    const dm = isDm(state.room) ? dmOf(state.room) : null;
    const party = !!dm && dm.peer_kind === "user" && !!dm.peer_principal && dm.peer_principal !== owner;
    const returning = !!current && current.room === state.room;
    launch.classList.toggle("hidden", !party || !signedIn());
    launch.disabled = !returning && (!ready || !!current || !!dm?.read_only || !!state.settings?.archived);
    // The button is an icon; its name says what a press does now.
    launch.setAttribute("aria-label", returning ? "Return to call" : current ? "On another call" : "Audio call");
    launch.classList.toggle("on", returning);
    launch.title = returning ? "Return to this call" : dm?.read_only || state.settings?.archived ? "This conversation is read-only."
      : !ready ? "Connecting to the audio call service…" : current ? "An audio call is already open." : "Start an audio call";
    const call = current;
    const peer = call?.peer || view?.peer;
    const phase = call?.phase;
    $("audioCallPeer").textContent = peer?.name ? `@${peer.name}` : "Audio call";
    const phases = { incoming: "Incoming audio call", microphone: "Waiting for microphone permission…",
      requesting: "Starting call…", ringing: "Ringing…", connecting: "Connecting audio…",
      connected: call?.muted ? "Connected · your microphone is muted" : "Connected", cancelling: "Cancelling…" };
    const asking = !!call?.asking;
    $("audioCallStatus").textContent = asking
      ? "Still there? This call ends in a minute unless you answer."
      : phases[phase] || view?.text || "";
    $("audioCallStill").classList.toggle("hidden", !asking);
    if (asking !== askingTitle) { askingTitle = asking; document.title = asking ? "📞 Still there?" : "loca"; }
    $("audioCallAccept").classList.toggle("hidden", phase !== "incoming");
    $("audioCallAccept").disabled = !supported;
    $("audioCallReject").classList.toggle("hidden", phase !== "incoming");
    $("audioCallEnd").classList.toggle("hidden", !call || phase === "incoming");
    $("audioCallEnd").disabled = phase === "cancelling";
    $("audioCallMute").classList.toggle("hidden", !call?.stream || phase === "incoming");
    $("audioCallMute").textContent = call?.muted ? "Unmute microphone" : "Mute microphone";
    $("audioCallMute").setAttribute("aria-pressed", String(!!call?.muted));
    $("audioCallDismiss").classList.toggle("hidden", !!call);
    $("audioCallMinimize").textContent = minimized ? "Show call panel" : "Minimize call panel";
    $("audioCallSupport").textContent = supported ? "" : "Audio calls need HTTPS or localhost, microphone access, and a browser with WebRTC audio support.";
    $("audioCallConnectivity").textContent = connectivity === "direct-only"
      ? "Direct connection only: this Building has no relay configured. Calls between different networks may fail."
      : "This Building has a relay: calls also connect between networks that have no direct path.";
    ring();
    placePanel();
  }
  function showPanel() {
    minimized = false;
    if (typeof closePersonCard === "function") closePersonCard(false);
    if (typeof closeThread === "function") closeThread();
    render();
  }
  function minimize() { minimized = true; render(); }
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
        if (call.incoming && call.id) send({ t: "decline", call_id: call.id });
        finish(mediaFailure(error), false);
      }
      return false;
    }
  }
  function cancelOrEnd() {
    const call = current;
    if (!call) return;
    if (!call.id && call.phase === "requesting") {
      call.cancelled = true; call.phase = "cancelling"; release(call); render();
      call.timer = setTimeout(() => { if (live(call)) { finish("Call cancelled.", false); socket?.close(); } }, 10000);
      return;
    }
    finish("Call ended.");
  }
  async function startCall() {
    if (current?.room === state.room) { showPanel(); return; }
    if (current || !ready) return;
    const dm = isDm(state.room) ? dmOf(state.room) : null;
    if (!dm || dm.peer_kind !== "user" || !dm.peer_principal || dm.read_only || state.settings?.archived) return;
    if (!supported) { view = { peer: { name: dm.peer }, text: "Audio calling is unavailable in this browser.", ended: true }; showPanel(); return; }
    current = createCall({ room: dm.room, incoming: false, callee: { principal_id: dm.peer_principal, name: dm.peer } }, "microphone");
    const call = current;
    view = null; showPanel();
    const microphone = acquire(call); // asks for the microphone at once
    askToAnnounce();
    if (!await microphone || !live(call)) return;
    call.phase = "requesting"; render();
    if (!send({ t: "invite", room: call.room })) { finish("The call service is disconnected. Try again.", false); return; }
    // The answer to an invite is a ring or a refusal; if neither comes, the
    // microphone is not left open for a call that does not exist.
    call.timer = setTimeout(() => {
      if (live(call) && call.phase === "requesting") finish("The call service did not answer. Try again.", false);
    }, 15000);
  }
  async function acceptCall() {
    const call = current;
    if (!call || call.phase !== "incoming" || !supported) return;
    call.phase = "microphone"; render();
    const microphone = acquire(call); // asks for the microphone at once
    askToAnnounce();
    if (!await microphone || !live(call)) return;
    call.phase = "connecting"; render();
    call.acceptSent = send({ t: "accept", call_id: call.id });
    if (!call.acceptSent) finish("The call service is disconnected. Try again.", false);
  }
  function flushIce(call) {
    if (!live(call) || !call.localSent) return;
    for (const candidate of call.localIce.splice(0)) {
      if (!send({ t: "ice", call_id: call.id, candidate })) { finish("The call connection was lost.", false); return; }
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
      remote.srcObject = new MediaStream(event.streams?.[0]?.getAudioTracks?.() || [event.track]);
      Promise.resolve(remote.play()).then(() => {
        if (live(call)) $("audioCallPlay").classList.add("hidden");
      }).catch(() => { if (live(call)) $("audioCallPlay").classList.remove("hidden"); });
    };
    pc.onconnectionstatechange = () => {
      if (!live(call)) return;
      clearTimeout(call.disconnectTimer);
      if (pc.connectionState === "connected") {
        clearTimeout(call.timer); call.phase = "connected"; startWatch(call); render();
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
        const codes = { busy: "The other person is already on a call.", peer_offline: "The other person is not connected for audio calls.",
          offline: "The other person is not connected for audio calls.", forbidden_call: "This call is not available to this browser.",
          not_allowed: "This conversation does not allow an audio call." };
        finish(codes[frame.code] || (typeof frame.message === "string" ? frame.message.slice(0, 240) : "Could not start the call. Try again."), false);
      }
      return;
    }
    // The call that was waiting behind this tab's own attempt is over.
    if (frame.t === "ended" && waitingRing && frame.call_id === waitingRing.call_id) { waitingRing = null; return; }
    const call = current;
    if (!call || frame.call_id !== call.id) return;
    if (frame.t === "ended") { finish(terminal[frame.reason] || "Call ended.", false); return; }
    if (frame.t === "accepted") {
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
      if (current) finish("The call service disconnected. Start a new call when it reconnects.", false);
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
    render();
  }
  launch.addEventListener("click", startCall);
  $("audioCallAccept").addEventListener("click", acceptCall);
  $("audioCallReject").addEventListener("click", () => {
    if (current?.id) send({ t: "decline", call_id: current.id });
    finish("Call declined.", false);
  });
  $("audioCallEnd").addEventListener("click", cancelOrEnd);
  $("audioCallMute").addEventListener("click", () => {
    if (!current?.stream) return;
    current.muted = !current.muted;
    for (const track of current.stream.getAudioTracks()) track.enabled = !current.muted;
    render();
  });
  $("audioCallMinimize").addEventListener("click", () => minimized ? showPanel() : minimize());
  $("audioCallDismiss").addEventListener("click", () => { if (!current) { view = null; render(); } });
  $("audioCallPlay").addEventListener("click", () => {
    if (!current) return;
    Promise.resolve(remote.play()).then(() => $("audioCallPlay").classList.add("hidden")).catch(() => {
      if (current) $("audioCallStatus").textContent = "Browser audio is blocked. Check this tab's sound permissions.";
    });
  });
  panel.addEventListener("keydown", event => {
    if (event.key === "Escape") { event.preventDefault(); minimize(); $("audioCallMinimize").focus(); }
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
  document.addEventListener("visibilitychange", () => { if (!document.hidden) tryAgain(); });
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
