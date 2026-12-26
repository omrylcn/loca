"use strict";
// The Meeting of a loca in the browser (up to 12 people's voices): the model; meetingpanel.js paints what describe() says.
//
// It rides the person's audio channel: audiocall.js hands it every frame of
// /audio/ws (`heard`) with the channel's send, and keeps the Birebir frames
// for itself. One RTCPeerConnection per seat, to the media process, made
// from its `meeting_offer`: one line carries this person's microphone, eleven
// fixed receive slots carry the others; which person a slot carries follows
// from the roster alone (meetingCore.seatOfSlot, the contract's mapping), and
// who speaks from getSynchronizationSources() on that slot. Nothing about a
// meeting is kept but this tab's own wish to rejoin after a reload.
// The contract: docs/protocol.md "Meetings"; the rules the server keeps are
// mirrored here only to show what a press would be allowed to do.

const locaMeeting = (() => {
  const C = meetingCore;
  const MAX_ANSWER = 16 * 1024, RESYNC_EVERY = 3000, LOST_AFTER = 5000, GIVE_UP = 120e3, TONE_AGAIN = 5 * 60e3, TAB_KEY = "loca-meeting-tab", CONN_KEY = "loca-meeting-conn";
  const desktopLinux = !!window.__TAURI__ && /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);
  const supported = !!window.isSecureContext && !!navigator.mediaDevices?.getUserMedia && "RTCPeerConnection" in window && "MediaStream" in window;
  // A random id made once per tab and kept in its sessionStorage beside the
  // seat and key: the server tells this tab from the person's others by it,
  // and a reload of the tab comes back as the same one. A duplicated tab
  // copies it: the newcomer takes the seat, the old page is told `replaced`
  // and makes a new one (newConn).
  function newConn() {
    const made = Array.from(crypto.getRandomValues(new Uint8Array(12)), b => b.toString(16).padStart(2, "0")).join("");
    try { sessionStorage.setItem(CONN_KEY, made); } catch { return made; }
    return made;
  }
  function storedConn() {
    try { const kept = sessionStorage.getItem(CONN_KEY); return /^[0-9a-f]{24}$/.test(kept || "") ? kept : ""; } catch { return ""; }
  }
  let conn = storedConn() || newConn();
  let send = () => false, owner = "", features = [], channel = false, list = [], listSeenAt = 0;
  const rosters = new Map(), toned = new Map(), silenced = new Set();
  // The meetings this person was removed from, by loca and start: a join there is refused until the next one.
  const removed = new Map();
  // current: this tab's seat, from Join to its end. notice: the one sentence a
  // refusal or an end leaves on its loca's strip. resume: a reload's way back.
  let current = null, notice = null, resume = null, minimized = false, heardOff = false, device = "", devices = [];
  // building: the Building the channel's ready came from, to tell a renewed session from another Building or person.
  // channelDownAt: when the audio channel went, for the sentence a long wait gets.
  let building = null, channelDownAt = 0, unloading = false, speech = { text: "", id: 0 }, quiet = { joined: [], left: [], timer: null }, clockTimer = null;

  const signedIn = () => !!state.session && !document.body.classList.contains("locked");
  // Whether a Birebir call holds the person. audiocall.js loads after this file
  // (it reads locaMeeting): a paint while the page is still loading finds no call.
  const inCall = () => !!window.locaAudioCall?.busy();
  const offered = () => channel && features.includes("meeting") && signedIn();
  const live = m => current === m;
  const roomName = room => locaName(room);
  // A loca a meeting can be in, and whether this person may start one in the loca on screen.
  function meetingLoca(room) {
    return !!room && !isLobbyRoom(room) && !isPrivateParty(room) && !(room === state.room && state.settings?.mentat_room);
  }
  const summaryOf = room => list.find(entry => entry.room === room) || null;
  function rosterOf(room) { return rosters.get(room) || null; }
  // In a loca's meeting: on this tab, or on another tab or device of theirs, where its roster came here.
  const imIn = room => current?.room === room || !!rosterOf(room)?.people.some(p => p.principal_id === owner);
  const startMs = at => at * (at < 1e12 ? 1000 : 1);   // a start in seconds or milliseconds, in milliseconds

  function say(text) { if (text) speech = { text, id: speech.id + 1 }; }
  // Nothing said stays for the next person on this page.
  function hush() { if (speech.text) speech = { text: "", id: speech.id + 1 }; }
  // Others joining and leaving are said once every few seconds, together.
  function sayQuietly(changes) {
    quiet.joined.push(...changes.joined); quiet.left.push(...changes.left);
    if (quiet.timer) return;
    quiet.timer = setTimeout(() => {
      const text = [C.namesSentence(quiet.joined, "joined"), C.namesSentence(quiet.left, "left")].filter(Boolean).join(" ");
      quiet = { joined: [], left: [], timer: null };
      say(text); render();
    }, 3000);
  }
  function setNotice(room, text, action = "") { notice = text ? { room, text, action } : null; if (text) say(text); }

  // ---- The rank of this person, and of the others, for what is offered ----
  // The roster's `rank` where it carries one (0 none, 1 Operator, 2 Smaster,
  // 3 Master); else what the page knows: the Building rank from the profile,
  // Operator where this person holds the loca's seat (kept for its meeting).
  const operatorOf = new Map();
  const rosterRank = (room, id) => rosterOf(room)?.people.find(p => p.principal_id === id)?.rank;
  function myRank(room) {
    const told = rosterRank(room, owner);
    if (told !== undefined) return told;
    const role = state.profile?.building_role;
    if (role === "master") return 3;
    if (role === "smaster") return 2;
    if (room === state.room && isLocaContextReady("settings")) operatorOf.set(room, isLocaOperator());
    return operatorOf.get(room) ? 1 : 0;
  }
  // Another person's rank: the roster's, or what this page knows; unknown
  // counts as none, and a refusal says so.
  function rankOf(id, room = current?.room) {
    const told = rosterRank(room, id);
    if (told !== undefined) return told;
    if (id && id === state.locaOperator?.building_master?.principal_id) return 3;
    const role = personIdentityById(id)?.role;
    return role === "master" ? 3 : role === "smaster" ? 2 : 0;
  }

  // ---- The microphone ----------------------------------------------------
  const constraints = () => ({ audio: device ? { deviceId: { exact: device } } : true, video: false });
  // What the seat's line carries: nothing while muted, or while the microphone waits for an agent's voice (meetingvoice.js).
  const carry = m => m.sendLine?.sender.replaceTrack(m.muted || locaMeetingVoice.holding() ? null : m.stream?.getAudioTracks()[0] || null);
  function stopStream(stream) { for (const track of stream?.getTracks?.() || []) { track.onended = null; track.stop(); } }
  async function openMicrophone(m) {
    const stream = await navigator.mediaDevices.getUserMedia(constraints());
    if (!live(m)) { stopStream(stream); return false; }
    stopStream(m.stream); m.stream = stream;
    // Voice typing started while the browser asked gives way to a live seat (join() stopped only what ran at the press).
    if (!m.muted) window.cancelVoiceInput?.();
    for (const track of stream.getAudioTracks()) { track.enabled = !m.muted; track.onended = () => microphoneEnded(m, track); }
    m.probe?.release(); m.probe = callWave.probe(stream);
    listDevices();
    return true;
  }
  // A microphone that went (unplugged, taken by the system): the default one
  // takes its place; with none, the seat stays and says so.
  async function microphoneEnded(m, track) {
    if (!live(m) || m.stream?.getAudioTracks()[0] !== track) return;
    device = "";
    try { if (await openMicrophone(m)) await carry(m); }
    catch { m.warning = "The microphone stopped. Choose another one under the arrow beside Mute."; }
    render();
  }
  async function listDevices() {
    try { devices = (await navigator.mediaDevices.enumerateDevices()).filter(d => d.kind === "audioinput").map(d => ({ id: d.deviceId, label: d.label })); }
    catch { devices = []; }
    render();
  }
  async function useDevice(id) {
    const m = current;
    if (!m?.stream || typeof id !== "string") return;
    const before = device;
    device = id;
    try {
      if (!await openMicrophone(m)) return;
      await carry(m); m.warning = "";
    } catch (error) { device = before; m.warning = callSignals.mediaFailure(error); }
    render();
  }

  // ---- Joining, the seat, the end ----------------------------------------
  function create(room, phase) {
    return { room, phase, seat: null, n: 0, pc: null, stream: null, probe: null, sendLine: null, slots: [], epoch: 0,
      muted: false, mutedBy: "", hand: false, warning: "", doing: "", startedAt: 0, joinedAt: 0, timer: null, lostTimer: null,
      lostSince: 0, lastResync: 0, resyncTimer: null, retried: false, levels: null, speaking: new Map(), mine: null,
      watch: null, watchTimer: null, mic: Promise.resolve(false), timing: { pressedAt: 0, offerAt: 0, answerAt: 0, connectedAt: 0, firstSoundMs: null },
      key: "", micPending: false, returning: false, awaitingList: false, awaitingMedia: false, answered: false, supersededAt: 0,
      playBlocked: false, lastHeard: false, measured: false, mineShown: false };
  }
  // `restore`: the tab's record after a reload, whose mute and hand come back before anything is sent.
  // `called`: a call into this meeting was accepted (meetingcall.js).
  async function join(room, { replace = false, restore = null, called = false } = {}) {
    if (current) { if (current.room === room) showPanel(); else { setNotice(room, "You are in a meeting in another loca. Leave it to join this one."); render(); } return; }
    if (!offered() || !meetingLoca(room)) return;
    if (!supported) { setNotice(room, unsupported()); render(); return; }
    if (inCall()) { setNotice(room, C.refusal("busy")); render(); return; }
    // A talk with an agent holds the microphone (talk.js): it ends first.
    if (locaTalk.listening()) { setNotice(room, "End the talk with the agent before you join the meeting."); render(); return; }
    // A call ringing here is answered or declined first: two microphones would be open.
    if (window.locaAudioCall?.ringing()) { setNotice(room, "A call is ringing: answer or decline it before you join the meeting."); render(); return; }
    notice = null; resume = null; minimized = false;
    const m = current = create(room, "microphone");
    if (restore) { m.muted = restore.muted === true; m.hand = restore.hand === true; m.returning = true; }
    // The Birebir phone, Talk and voice typing give way from this press on.
    document.dispatchEvent(new CustomEvent("loca-meeting"));
    // The press asks for the microphone and the seat at once: the offer may
    // come while the browser still asks, and waits for its answer there
    // (applyOffer). A microphone refused gives the seat back.
    m.timing.pressedAt = performance.now();
    // The microphone becomes the meeting's: dictation and read-aloud stop now (not on a later device change).
    window.cancelVoiceInput?.(); window.cancelSpeechOutput?.();
    m.micPending = true;
    m.mic = openMicrophone(m).finally(() => { m.micPending = false; if (live(m)) render(); }).catch(error => { if (live(m)) { if (m.phase !== "microphone") send({ t: "meeting_leave", room }); finish(m, callSignals.mediaFailure(error)); } return false; });
    if (called) callTones.ask(); // after the microphone's prompt, as an audio call does
    m.phase = "joining"; m.doing = "join";
    // A return (a reload's Rejoin, by a press or by itself) and an accepted call never start a meeting: rejoin.
    if (!send(joinFrame(m, { ...(replace ? { replace: true } : {}), ...(restore || called ? { rejoin: true } : {}) }))) { finish(m, "The meeting service is disconnected. Try again."); return; }
    m.timer = setTimeout(() => { if (live(m) && m.phase === "joining") finish(m, "The meeting service did not answer. Try again."); }, 15000);
    render();
  }
  function release(m) {
    clearTimeout(m.timer); clearTimeout(m.lostTimer); clearTimeout(m.resyncTimer); clearInterval(m.watchTimer); clearTimeout(m.levels);
    m.levels = null;
    locaMeetingScreen.over(); locaMeetingStage.over(); locaMeetingVoice.over();
    dropPeer(m);
    m.probe?.release(); m.probe = null;
    stopStream(m.stream); m.stream = null;
  }
  // The seat's connection to media goes; the seat stays. A step of the old
  // connection still running finds a newer epoch and does nothing.
  function dropPeer(m) {
    m.epoch += 1;
    for (const slot of m.slots) { slot.audio.pause(); slot.audio.srcObject = null; }
    m.slots = []; m.sendLine = null; m.speaking = new Map(); locaMeetingScreen.dropped(); locaMeetingVoice.dropped();
    if (m.pc) { m.pc.onconnectionstatechange = null; m.pc.close(); m.pc = null; }
  }
  // `text`: the sentence left on the loca's strip; none for one's own Leave.
  function finish(m, text = "", action = "") {
    if (!live(m)) return;
    current = null;
    release(m);
    forgetTab();
    if (m.phase === "connected" || m.joinedAt) callTones.play("ended");
    if (text) setNotice(m.room, text, action); else say("You left the meeting.");
    document.dispatchEvent(new CustomEvent("loca-meeting"));
    render();
  }
  function leave() {
    const m = current;
    if (!m) return;
    if (m.phase !== "microphone") send({ t: "meeting_leave", room: m.room });
    finish(m);
  }
  // Leaving the page: the server is told, and this tab may take the seat
  // back on its next load, for as long as the server would hold it.
  function unload() {
    unloading = true;
    const m = current;
    if (!m) return;
    if (m.phase !== "microphone") {
      locaMeetingScreen.stop();
      send({ t: "meeting_leave", room: m.room, unload: true });
      // Where storage is off or full, the next load simply does not offer it.
      writeTab(m, { until: Date.now() + 20000 });
    }
    current = null; release(m);
  }
  // The tab's one record (beside its `conn`): the seat and its key from
  // meeting_joined, the person's own mute and hand, and after a page
  // leaves, until when a reload may take the seat back. In memory, and in
  // this tab's storage only; written on every change of mute or hand.
  function writeTab(m, extra = {}) {
    const seat = m.key ? { seat: m.seat, key: m.key } : readTab(m.room);
    const record = { owner, room: m.room, ...(seat ? { seat: seat.seat, key: seat.key } : {}), muted: m.muted, hand: m.hand, ...extra };
    try { sessionStorage.setItem(TAB_KEY, JSON.stringify(record)); return true; } catch { return false; }
  }
  function readTab(room) {
    let record = null;
    try { record = JSON.parse(sessionStorage.getItem(TAB_KEY) || "null"); } catch { record = null; }
    if (!record || record.owner !== owner || typeof record.room !== "string" || (room && record.room !== room)) return null;
    return Number.isInteger(record.seat) && typeof record.key === "string" ? record : { ...record, seat: undefined, key: undefined };
  }
  function forgetTab() { try { sessionStorage.removeItem(TAB_KEY); return true; } catch { return false; } }
  // A return (a dropped channel, a server that restarted, a reload): the seat
  // and key it was given, and its own mute and hand.
  function joinFrame(m, extra = {}) {
    const kept = m.key ? { seat: m.seat, key: m.key } : readTab(m.room);
    const back = kept?.key ? { seat: kept.seat, key: kept.key, muted: m.muted, hand: m.hand } : {};
    return { t: "meeting_join", room: m.room, conn, ...(features.includes("meeting_screen") ? { screen: true } : {}), ...extra, ...back };
  }
  // Taken once: the record stays (its seat and key serve the join) without its `until`.
  function takeResume() {
    const record = readTab();
    if (!record || !(Number(record.until) > Date.now())) return null;
    const { until, ...kept } = record;
    try { sessionStorage.setItem(TAB_KEY, JSON.stringify(kept)); } catch { return record; }
    return record;
  }
  async function microphoneKept() {
    try { return (await navigator.permissions.query({ name: "microphone" })).state === "granted"; } catch { return false; }
  }
  async function offerResume() {
    const record = current ? null : takeResume();
    if (!record || !meetingLoca(record.room)) return;
    // The meeting it was in has ended: nothing to go back to.
    if (!summaryOf(record.room)) { forgetTab(); return; }
    resume = record;
    render();
    setTimeout(() => { if (resume === record) { resume = null; render(); } }, Math.max(0, record.until - Date.now()));
    if (await microphoneKept() && resume === record) join(record.room, { replace: true, restore: record });
  }

  // ---- The connection to media ------------------------------------------
  async function applyOffer(m, frame) {
    dropPeer(m);
    const epoch = m.epoch, ok = () => live(m) && m.epoch === epoch;
    m.n = frame.n;
    if (!m.timing.offerAt) m.timing.offerAt = performance.now();
    // No STUN or TURN: media's own address is in the offer, and a server would only add gathering time.
    const pc = new RTCPeerConnection({ iceServers: [], bundlePolicy: "max-bundle" });
    m.pc = pc;
    pc.onconnectionstatechange = () => linkChanged(m, pc);
    await pc.setRemoteDescription({ type: "offer", sdp: frame.sdp });
    if (!ok()) return;
    const lines = C.sdpLines(frame.sdp), transceivers = pc.getTransceivers();
    const byMid = mid => transceivers.find(t => t.mid === mid);
    const sendLine = byMid(lines.send?.mid);
    if (!sendLine) throw new Error("the offer has no line for the microphone");
    sendLine.direction = "sendonly";
    if (!await m.mic || !ok()) return;
    // Muted, the line carries no track at all: nothing is sent, not silence.
    // The line is the seat's before the await: a mute pressed meanwhile acts
    // on it, and its state is read again after.
    m.sendLine = sendLine;
    await carry(m);
    if (!ok()) return;
    if (m.muted && sendLine.sender.track) await carry(m);
    m.slots = lines.receive.map((line, index) => {
      const t = byMid(line.mid);
      t.direction = "recvonly";
      const audio = new Audio();
      audio.autoplay = true;
      audio.srcObject = new MediaStream([t.receiver.track]);
      return { index, receiver: t.receiver, audio };
    });
    locaMeetingScreen.lines(pc, lines.screen, byMid);
    applyVolumes(m);
    for (const slot of m.slots) slot.audio.play().catch(() => { if (ok()) { m.playBlocked = true; m.warning = PLAY_BLOCKED; render(); } });
    const answer = await pc.createAnswer();
    if (!ok()) return;
    await pc.setLocalDescription(answer);
    if (!ok()) return;
    const sdp = pc.localDescription.sdp;
    if (sdp.length > MAX_ANSWER) throw new Error("answer too long");
    // Answered at once: media is ICE-lite with its candidates in the offer and
    // never uses ours, so waiting for gathering would only delay the sound.
    if (!send({ t: "meeting_answer", room: m.room, n: frame.n, sdp })) return;
    m.answered = frame.n;
    if (!m.timing.answerAt) m.timing.answerAt = performance.now();
    // No connection within fifteen seconds of the answer is a lost one.
    clearTimeout(m.lostTimer);
    m.lostTimer = setTimeout(() => { if (ok() && pc.connectionState !== "connected") lost(m); }, 15000);
  }
  function linkChanged(m, pc) {
    if (!live(m) || m.pc !== pc) return;
    const s = pc.connectionState;
    if (s === "connected") {
      clearTimeout(m.lostTimer); clearTimeout(m.resyncTimer);
      const first = !m.joinedAt;
      m.phase = "connected"; m.lostSince = 0; m.retried = false;
      if (m.warning === SETUP_FAILED) m.warning = "";
      if (first) { m.joinedAt = Date.now(); m.timing.connectedAt = performance.now(); callTones.play("connected"); say(`You joined the meeting in ${roomName(m.room)}.`); }
      startLevels(m); startWatch(m); locaMeetingScreen.connected();
    } else if (s === "disconnected") {
      // Disconnected for five seconds is lost: never wait for "failed".
      clearTimeout(m.lostTimer);
      m.lostTimer = setTimeout(() => { if (live(m) && m.pc === pc && pc.connectionState !== "connected") lost(m); }, LOST_AFTER);
    } else if (s === "failed") lost(m);
    render();
  }
  // Ask the server for a fresh offer for this seat: at most once in three
  // seconds, and again while none connects, for two minutes.
  function lost(m) {
    if (!live(m)) return;
    m.phase = "reconnecting";
    if (!m.lostSince) m.lostSince = Date.now();
    render();
    resync(m);
  }
  function resync(m) {
    clearTimeout(m.resyncTimer);
    if (!live(m) || m.phase === "connected") return;
    if (Date.now() - m.lostSince >= GIVE_UP) { leaveLost(m); return; }
    const wait = m.lastResync + RESYNC_EVERY - Date.now();
    if (wait > 0) { m.resyncTimer = setTimeout(() => resync(m), wait); return; }
    if (channel && send({ t: "meeting_resync", room: m.room })) m.lastResync = Date.now();
    m.resyncTimer = setTimeout(() => resync(m), Math.max(RESYNC_EVERY, Math.min(15000, (Date.now() - m.lostSince) / 2)));
  }
  function leaveLost(m) {
    send({ t: "meeting_leave", room: m.room });
    finish(m, "The meeting's connection was lost and did not come back. Join again when your network is back.", "join");
  }
  function applyVolumes(m) {
    const room = rosterOf(m.room);
    for (const slot of m.slots) {
      const seat = C.seatOfSlot(slot.index, m.seat);
      const person = room?.people.find(p => p.seat === seat);
      slot.audio.muted = heardOff || (!!person && silenced.has(person.principal_id));
    }
  }

  // A browser that refused to play before a press plays on the next one
  // (a pointer or a key anywhere): every slot again, and the warning goes.
  const SETUP_FAILED = "This browser could not set up the meeting audio. Trying again…";
  const SWITCH_FAILED = "The microphone could not be switched. Leave and join again.";
  const PLAY_BLOCKED = "This browser blocked the meeting's sound. Press anywhere on the page to hear it.";
  function retryPlay() {
    const m = current;
    if (!m?.playBlocked) return;
    m.playBlocked = false;
    Promise.all(m.slots.map(slot => slot.audio.play()))
      .then(() => { if (live(m) && m.warning === PLAY_BLOCKED) { m.warning = ""; render(); } })
      .catch(() => { if (live(m)) m.playBlocked = true; });
  }
  for (const kind of ["pointerdown", "keydown"]) document.addEventListener(kind, retryPlay, { capture: true });

  // ---- Who is speaking -------------------------------------------------
  // Read ten times a second while the panel or pill can be seen, once a
  // second in a hidden tab; a face lights only when the set changes.
  function startLevels(m) { if (!m.levels) levelTick(m); }
  function levelTick(m) {
    m.levels = null;
    if (!live(m) || m.phase !== "connected") return;
    const now = Date.now(), perf = performance.now(), before = [...m.speaking].filter(([, s]) => s.on).map(([seat]) => seat).join();
    for (const slot of m.slots) {
      const seat = C.seatOfSlot(slot.index, m.seat);
      if (!seat) continue;
      const level = C.freshLevel(slot.receiver.getSynchronizationSources?.() || [], perf, now);
      m.speaking.set(seat, C.speaking(m.speaking.get(seat), level, now));
    }
    // The time from the press to the first packet heard on any slot: kept for tests and the console, not shown.
    if (m.timing.firstSoundMs === null && m.slots.some(slot => (slot.receiver.getSynchronizationSources?.() || []).length > 0)) {
      m.timing.firstSoundMs = Math.round(perf - m.timing.pressedAt);
      console.debug(`[meeting] first sound ${m.timing.firstSoundMs} ms after Join (offer ${Math.round(m.timing.offerAt - m.timing.pressedAt)} ms, answer ${Math.round(m.timing.answerAt - m.timing.pressedAt)} ms, connected ${Math.round(m.timing.connectedAt - m.timing.pressedAt)} ms)`);
    }
    const own = m.muted ? null : m.probe?.read() ?? null;
    m.mine = locaMeetingVoice.mine(C.speaking(m.mine, own, now), own, now);
    // A browser that reports no level at all cannot tell silence from speech.
    m.measured = own !== null || m.slots.some(slot => (slot.receiver.getSynchronizationSources?.() || []).length > 0);
    m.lastHeard = [...m.speaking.values()].some(s => s.on) || m.mine.on;
    const after = [...m.speaking].filter(([, s]) => s.on).map(([seat]) => seat).join();
    if (after !== before || m.mine.on !== m.mineShown) { m.mineShown = m.mine.on; render(); }
    m.levels = setTimeout(() => levelTick(m), document.hidden && !locaMeetingVoice.active() ? 1000 : 100);
  }
  function startWatch(m) {
    if (m.watch) return;
    const now = Date.now();
    m.watch = { lastSound: now, lastCheck: now, aloneSince: null, asking: null, since: null };
    m.watchTimer = setInterval(() => {
      if (!live(m) || m.phase !== "connected") return;
      const people = rosterOf(m.room)?.people || [];
      const was = m.watch.asking;
      m.watch = C.watchStep(m.watch, { alone: !people.some(p => p.principal_id !== owner), heard: !!m.lastHeard, measured: !!m.measured }, Date.now());
      if (m.watch.leave) { send({ t: "meeting_leave", room: m.room }); finish(m, "You left the meeting: nobody answered \"Still there?\".", "join"); return; }
      if (m.watch.asking && !was) { callTones.play("ring"); say("Still there? You leave the meeting in a minute unless you answer."); }
      if (m.watch.asking !== was) render();
    }, 5000);
  }
  function stillHere() {
    const m = current;
    if (!m?.watch?.asking) return;
    const now = Date.now();
    m.watch = { ...m.watch, asking: null, since: null, lastSound: now, lastCheck: now, aloneSince: m.watch.aloneSince === null ? null : now };
    render();
  }

  // ---- The frames ------------------------------------------------------
  // Every frame of the audio channel comes here first; true for a Meeting's.
  function heard(frame, sender) {
    if (sender) send = sender;
    // `ready` comes here only once the channel accepted it (audiocall.js
    // judges whose it is); the meeting's step follows, as a microtask.
    if (frame?.t === "ready") { queueMicrotask(() => ready(frame)); return false; }
    // The channel closed (a refused one renews its session in audiocall.js, the page's one way).
    if (frame?.t === "closed") { locaMeetingCall.gone(); locaMeetingVoice.gone(); if (channel) channelDownAt = Date.now(); channel = false; render(); return true; }
    // The channel was refused for good (audiocall.js gave up on a named refusal): a held seat ends, and says why.
    if (frame?.t === "refused") {
      if (current) finish(current, frame.code === "capacity" ? "Too many of your tabs or devices hold Loca's audio channel: close one, then join again."
        : "This page cannot open Loca's audio channel now. Join again later.", "join");
      return true;
    }
    if (typeof frame?.t !== "string" || !frame.t.startsWith("meeting")) return false;
    if (!channel) return true;
    if (frame.t === "meetings") onList(frame);
    else if (frame.t === "meeting_roster") onRoster(frame);
    else if (frame.t === "meeting_joined") onJoined(frame);
    else if (frame.t === "meeting_offer") onOffer(frame);
    else if (frame.t === "meeting_reset") onReset(frame);
    else if (frame.t === "meeting_muted_by") onMutedBy(frame);
    else if (frame.t === "meeting_left") onLeft(frame);
    else if (frame.t === "meeting_screen_stopped") { if (frame.room === current?.room) locaMeetingScreen.stoppedBy(String(frame.by || "someone").slice(0, 64)); }
    else if (frame.t === "meeting_screen_paused") { if (frame.room === current?.room) locaMeetingScreen.paused(frame.paused === true); }
    else if (frame.t === "meeting_error" && frame.for === "meeting_screen") { if (frame.room === current?.room) locaMeetingScreen.refused(frame.code); }
    else if (frame.t === "meeting_stage") { if (frame.room === current?.room) locaMeetingStage.heard(frame); }
    else if (locaMeetingVoice.heard(frame, current?.room)) { render(); return true; }
    else if (locaMeetingCall.heard(frame)) document.dispatchEvent(new CustomEvent("loca-meeting"));
    else if (frame.t === "meeting_error" && ["meeting_agent", "meeting_stage_give", "meeting_stage_take"].includes(frame.for)) locaMeetingTable.refused(frame, locaMeetingStage.refusals(frame));
    else if (frame.t === "meeting_error" && ["meeting_transcript", "meeting_leave_out"].includes(frame.for)) locaMeetingText.refused(frame.code);
    else if (frame.t === "meeting_text") locaMeetingText.heard(frame);
    else if (frame.t === "meeting_error") onError(frame);
    else if (frame.t === "meeting_available") onAvailable(frame);
    render();
    return true;
  }
  const named = list => Array.isArray(list) ? list.filter(f => typeof f === "string") : [];
  function ready(frame) {
    owner = String(frame.principal_id || "");
    building = { gen: state.buildingGen, server: state.server };
    features = named(frame.features);
    channel = true; listSeenAt = 0;
    // A new socket counts its rosters' rev from its own start.
    for (const roster of rosters.values()) roster.rev = -1;
    locaMeetingText.reconnected();
    const m = current;
    // Back on a channel that dropped: the seat is taken back by this tab's id,
    // once the server's first list says the meeting still runs (returnAfterList).
    if (m && m.phase !== "microphone") {
      if (offered()) m.awaitingList = true;
      // No media now: the seat waits for meeting_available, and returns then.
      else { m.awaitingMedia = true; m.warning = C.refusal("unavailable"); }
    }
    render();
  }
  // The first `meetings` after ready: a return goes only where the meeting
  // still runs (marked rejoin, so the server never starts one for it); where
  // none runs, the seat or the reload's record is let go, and it is said.
  function returnAfterList() {
    const m = current;
    if (m?.awaitingList) {
      m.awaitingList = false;
      if (summaryOf(m.room)) rejoin(m);
      else finish(m, C.leftText("ended"), "");
    }
    if (!current && offered()) offerResume();
  }
  function rejoin(m) { m.doing = "join"; m.returning = true; send(joinFrame(m, { rejoin: true })); }
  function onList(frame) {
    const rooms = Array.isArray(frame.rooms) ? frame.rooms.filter(r => r && typeof r.room === "string") : [];
    const before = new Map(list.map(entry => [entry.room, entry.started_at])), first = !listSeenAt;
    list = rooms.map(r => ({ room: r.room, count: Math.max(0, Math.min(C.CAP, Number(r.count) || 0)), started_at: startMs(Number(r.started_at) || 0), full: r.full === true, agents: Math.max(0, Number(r.agents) || 0), transcript: r.transcript === true, calls: r.calls === true }));
    listSeenAt = listSeenAt || Date.now();
    // A meeting that ended takes its roster with it (a roster may come before its loca is listed: that one stays).
    for (const room of [...rosters.keys()]) if (before.has(room) && !list.some(e => e.room === room) && room !== current?.room) rosters.delete(room);
    // A start in another loca where one sits is told on the page (meetingstart.js); the first list is what already runs.
    locaMeetingStart.listed(list, first ? null : before, imIn);
    if (first) { returnAfterList(); return; }
    // A Rejoin offered for a meeting that has since ended goes with it.
    if (resume && !summaryOf(resume.room)) { resume = null; forgetTab(); }
    // One soft tone where a meeting starts: not one's own, not while in a
    // call or a meeting, at most once a loca in five minutes. It rings nobody.
    for (const entry of list) {
      if (before.has(entry.room) || current || inCall()) continue;
      if (Date.now() - (toned.get(entry.room) ?? -Infinity) < TONE_AGAIN) continue;
      toned.set(entry.room, Date.now());
      callTones.play("meeting");
    }
  }
  function onRoster(frame) {
    if (typeof frame.room !== "string" || !Array.isArray(frame.people)) return;
    const old = rosterOf(frame.room);
    // rev only rises on a socket: a lower one is older than what is shown (the server repairs any it could not send).
    if (old && Number(frame.rev) <= old.rev) return;
    const people = frame.people.filter(p => p && typeof p.principal_id === "string" && Number.isInteger(p.seat) && p.seat >= 1 && p.seat <= C.CAP)
      .map(p => ({ principal_id: p.principal_id, name: String(p.name || ""), seat: p.seat, state: ["connecting", "connected", "away"].includes(p.state) ? p.state : "connecting",
        muted: p.muted === true, muted_by: typeof p.muted_by === "string" ? p.muted_by : "", hand_at: Number(p.hand_at) || 0,
        rank: [0, 1, 2, 3].includes(p.rank) ? p.rank : undefined }))
      .sort((a, b) => a.seat - b.seat);
    rosters.set(frame.room, { rev: Number(frame.rev) || 0, started_at: Number(frame.started_at) || 0, started_by_rank: Number(frame.started_by_rank) || 1, people, agents: locaMeetingTable.agentsFrom(frame.room, frame.agents) });
    const m = current;
    locaMeetingText.roster(frame.room, frame.transcript, Number(frame.started_at) || 0, m?.room === frame.room && !!m.joinedAt);
    if (m?.room !== frame.room) return;
    const me = people.find(p => p.principal_id === owner);
    if (me) {
      if (m.seat !== me.seat && m.seat) { m.seat = me.seat; m.speaking = new Map(); }
      if (m.hand !== !!me.hand_at) { m.hand = !!me.hand_at; if (m.seat) writeTab(m); }
      // Being muted by someone comes as meeting_muted_by alone: a roster written
      // before the server read one's own Unmute must not mute the page again.
    }
    if (old && m.joinedAt) sayQuietly(C.rosterChanges(old.people, people, owner));
    if (old && m.joinedAt && locaMeetingTable.added(old.agents, rosterOf(frame.room).agents)) callTones.play("meeting");
    applyVolumes(m);
    const sharer = people.find(p => p.principal_id === frame.screen);
    locaMeetingStage.roster(rosterOf(frame.room).agents); locaMeetingVoice.roster();
    locaMeetingScreen.roster(sharer ? { id: sharer.principal_id, name: sharer.name, me: sharer.principal_id === owner } : null);
  }
  function onJoined(frame) {
    const m = current;
    if (!m || frame.room !== m.room || frame.conn !== conn || !Number.isInteger(frame.seat)) return;
    clearTimeout(m.timer);
    const same = !!m.pc && m.seat === frame.seat && m.returning;
    // A page with no connection (a reload) given its old seat back: media may
    // still hold that seat, and then no offer comes. It asks for one.
    // Only a return: a fresh Join beside an old record of the same seat waits for its offer.
    const back = !m.pc && m.returning && readTab(m.room)?.seat === frame.seat;
    m.returning = false; m.doing = "";
    if (typeof frame.key === "string" && frame.key.length <= 512) m.key = frame.key;
    // The same seat back on a return: media still holds its connection, no
    // offer comes, and the sound never stopped. A new seat: a new connection,
    // from the offer that follows.
    if (!same && m.pc) { dropPeer(m); m.phase = "reconnecting"; }
    m.seat = frame.seat;
    writeTab(m);
    locaMeetingScreen.seated(); locaMeetingStage.seated(); locaMeetingVoice.seated();
    if (same) return;
    if (m.phase === "joining") m.phase = "connecting";
    m.timer = setTimeout(() => { if (live(m) && !m.pc) lost(m); }, back ? 1000 : 10000);
    // A muted page says so before it answers the offer.
    if (m.muted) send({ t: "meeting_mute", room: m.room, muted: true });
  }
  function onOffer(frame) {
    const m = current;
    if (!m || frame.room !== m.room || !Number.isInteger(frame.n) || typeof frame.sdp !== "string") return;
    clearTimeout(m.timer); clearTimeout(m.resyncTimer);
    // An answer already sent to an older offer may be refused (bad_answer) now: that refusal is not this offer's.
    if (m.answered && m.answered !== frame.n) m.supersededAt = Date.now();
    if (m.phase !== "connected") m.phase = m.joinedAt ? "reconnecting" : "connecting";
    const epoch = m.epoch + 1;
    applyOffer(m, frame).catch(() => {
      if (!live(m) || m.epoch !== epoch) return;
      dropPeer(m);
      m.warning = SETUP_FAILED;
      lost(m);
    });
  }
  function onReset(frame) {
    const m = current;
    if (!m || frame.room !== m.room) return;
    // Media restarted: the server admits every seat again, and an offer comes.
    dropPeer(m);
    m.phase = "reconnecting"; m.lostSince = m.lostSince || Date.now();
    clearTimeout(m.timer);
    m.timer = setTimeout(() => { if (live(m) && !m.pc) resync(m); }, 10000);
  }
  // The media process came or went: every Meeting control shows or hides at once.
  function onAvailable(frame) {
    const available = frame.available === true;
    features = named(frame.features ?? (available ? ["meeting"] : []));
    const m = current;
    if (!m) return;
    m.warning = available ? (m.warning === C.refusal("unavailable") ? "" : m.warning) : C.refusal("unavailable");
    // A seat not yet taken back (the channel returned while media was gone) is taken back now; a
    // seat the server kept gets meeting_reset and a new offer from it.
    if (available && m.awaitingMedia) { m.awaitingMedia = false; rejoin(m); }
  }
  function onMutedBy(frame) {
    const m = current;
    if (!m || frame.room !== m.room) return;
    setMuted(m, true, typeof frame.by === "string" ? frame.by.slice(0, 64) : "someone");
    say(`@${m.mutedBy} muted you. Unmute when you are ready.`);
  }
  function onLeft(frame) {
    const m = current;
    if (!m || frame.room !== m.room) return;
    if (frame.reason === "evicted") removed.set(m.room, summaryOf(m.room)?.started_at || 0);
    // The seat went to this tab's copy: what this tab kept is the copy's now; it starts afresh and does not rejoin.
    if (frame.reason === "replaced") { resume = null; conn = newConn(); }
    // lost: the seat was let go while away; no rejoin by itself, Join is offered.
    finish(m, frame.reason === "left" ? "" : C.leftText(frame.reason, frame.by), ["ended", "evicted", "replaced"].includes(frame.reason) ? "" : "join");
  }
  const FOR = { meeting_join: "join", meeting_end: "end", meeting_answer: "answer", meeting_mute_person: "person", meeting_screen_stop: "person",
    meeting_evict: "person", meeting_hand_lower: "person", meeting_mute_all: "person" };
  function onError(frame) {
    const m = current;
    // A refusal with no seat asked for answers nothing this tab still waits on (a Leave after a reload).
    if (!m || frame.room !== m.room) return;
    // What the refusal answers: its `for` (the refused frame's t), else this page's last step.
    const told = typeof frame.for === "string", doing = told ? FOR[frame.for] || "other" : m.doing;
    if (!told || doing === m.doing) m.doing = "";
    // A refused answer names its offer: one since replaced changes nothing.
    if (frame.code === "bad_answer" && Number.isInteger(frame.n) && frame.n !== m.n) return;
    if (told ? doing === "join" && !m.joinedAt : ["joining", "microphone"].includes(m.phase) || (doing === "join" && !m.joinedAt)) {
      // Removed from this very meeting: said as such. Join here moves it from
      // the other tab; where trying again cannot help (full, removed or not allowed, off), Dismiss alone.
      const wasRemoved = frame.code === "forbidden" && removed.has(m.room) && removed.get(m.room) === (summaryOf(m.room)?.started_at || 0);
      finish(m, C.refusal(frame.code, wasRemoved ? "evicted" : "join"), frame.code === "elsewhere" ? "replace" : ["full", "forbidden", "off"].includes(frame.code) ? "" : "join");
      return;
    }
    if (frame.code === "not_seated" && doing === "end") { m.warning = C.refusal("not_seated", "end"); return; }
    // A refused answer to an offer since replaced changes nothing (by its `n`; a server that sends none, by time).
    if (frame.code === "bad_answer" && !Number.isInteger(frame.n) && m.supersededAt && Date.now() - m.supersededAt < 5000) return;
    // The seat this tab held is gone (a server that restarted, a hold run out):
    // taken back once by the same id, then given up.
    if (frame.code === "not_seated") {
      if (!m.retried) { m.retried = true; rejoin(m); return; }
      finish(m, C.leftText("lost"), "join"); return;
    }
    if (frame.code === "bad_answer" && !m.retried) { m.retried = true; dropPeer(m); lost(m); return; }
    warn(C.refusal(frame.code, doing));
  }
  // A sentence under the panel's faces for a moment.
  function warn(text) {
    const m = current;
    if (!m) return;
    m.warning = text;
    setTimeout(() => { if (live(m) && m.warning === text) { m.warning = ""; render(); } }, 8000);
  }

  // ---- What a person does in the meeting --------------------------------
  // Muted, the microphone's line sends no packet at all (the track is taken
  // off it, as replaceTrack(null)), rather than encoded silence; the track is
  // also disabled, so the browser's own indicator says it is off. Unmuting
  // puts the track back first, so the first words are not cut.
  async function setMuted(m, muted, by = "") {
    m.muted = muted; m.mutedBy = muted ? by : ""; locaMeetingVoice.switched();
    if (m.seat) writeTab(m);
    const track = m.stream?.getAudioTracks()[0] || null;
    if (track) track.enabled = !muted;
    try { await carry(m); return true; }
    catch { m.warning = SWITCH_FAILED; return false; }
  }
  async function toggleMute() {
    const m = current;
    if (!m?.stream) return;
    const muted = !m.muted;
    if (!muted) window.cancelVoiceInput?.();
    // An unmute the browser refuses leaves the person muted, and says so (setMuted's warning). A mute it
    // refuses still mutes: the track is off and the server is told, so nothing of theirs is forwarded.
    if (!await setMuted(m, muted) && !muted) { if (live(m)) { await setMuted(m, true); render(); } return; }
    if (!live(m) || m.muted !== muted) return;
    if (m.seat) send({ t: "meeting_mute", room: m.room, muted });
    say(muted ? "Your microphone is muted." : "Your microphone is on.");
    render();
  }
  function act(frame, doing) {
    const m = current;
    if (!m?.seat) return;
    m.doing = doing;
    if (!send({ ...frame, room: m.room })) m.warning = "The meeting service is disconnected. It reconnects by itself.";
    render();
  }
  const presses = {
    join: arg => join(arg || state.room),
    replace: arg => join(arg || state.room, { replace: true }),
    rejoin: () => { if (resume) join(resume.room, { replace: true, restore: resume }); },
    forget: () => { if (resume) send({ t: "meeting_leave", room: resume.room }); resume = null; forgetTab(); render(); },
    dismiss: () => { notice = null; render(); },
    // A notice of a start elsewhere (meetingstart.js): Join opens its loca and joins as the strip's Join does.
    startJoin: room => { if (room) locaMeetingStart.join(room); render(); },
    startDismiss: room => { locaMeetingStart.drop(room); render(); },
    leave,
    end: () => act({ t: "meeting_end" }, "end"),
    mute: toggleMute,
    hand: () => { const m = current; if (m) { m.hand = !m.hand; if (m.seat) writeTab(m); act({ t: "meeting_hand", raised: m.hand }, "hand"); } },
    lower: id => act({ t: "meeting_hand_lower", principal: id }, "person"),
    mutePerson: id => act({ t: "meeting_mute_person", principal: id }, "person"),
    muteAll: () => act({ t: "meeting_mute_all" }, "person"),
    share: () => { const m = current; if (locaMeetingScreen.sharing()) locaMeetingScreen.stop(); else if (m) locaMeetingScreen.start(() => live(m)); },
    stopScreen: id => act({ t: "meeting_screen_stop", principal: id }, "person"),
    evict: id => act({ t: "meeting_evict", principal: id }, "person"),
    agentAdd: id => act({ t: "meeting_agent", agent: id, seated: true }, "agent"),
    agentRemove: id => act({ t: "meeting_agent", agent: id, seated: false }, "agent"),
    transcript: on => act({ t: "meeting_transcript", on: on === "on" }, "transcript"),
    leaveOut: out => act({ t: "meeting_leave_out", out: out === "out" }, "transcript"),
    silence: id => { if (silenced.has(id)) silenced.delete(id); else silenced.add(id); if (current) applyVolumes(current); render(); },
    hear: () => { heardOff = !heardOff; if (current) applyVolumes(current); locaMeetingVoice.muffle(); render(); },
    device: useDevice, devices: listDevices, still: stillHere,
    retryNow: () => window.locaAudioCall?.retryNow(),
    minimize: () => { minimized = true; render(); },
    show: showPanel,
  };
  function press(name, arg) {
    if (Object.hasOwn(presses, name)) presses[name](arg);
    else if (locaMeetingText.press(name, arg) || locaMeetingCall.press(name, arg)) return;
    else if (current?.seat && (locaMeetingStage.press(name, arg) || locaMeetingVoice.press(name, arg))) return;
    else if (current) locaMeetingTable.press(name, arg, { room: current.room, agents: rosterOf(current.room)?.agents || [] });
  }
  // The panel and the pill bring back the meeting where it belongs: its loca, the panel open.
  function showPanel() {
    const room = current?.room;
    if (!room) return;
    minimized = false;
    if (isBuildingView()) switchTab("chat");
    if (room !== state.room) joinRoom(room);
    closePersonCard(false); closeThread();
    render();
  }

  // ---- What is shown ---------------------------------------------------
  function unsupported() {
    return desktopLinux ? "This desktop app cannot join meetings on Linux: it has no WebRTC. Open this loca in a browser to join."
      : "Meetings need HTTPS or localhost, microphone access, and a browser with WebRTC audio.";
  }
  function personView(m, p, room, rank) {
    const you = p.principal_id === owner, seat = p.seat;
    // A muted seat lights no ring, whatever level is left on its slot.
    const spoken = you ? !!m?.mine?.on && !m.muted : !!m?.speaking.get(seat)?.on && !p.muted;
    const may = !you && !!m?.seat && C.mayModerate(rank, rankOf(p.principal_id));
    return { id: p.principal_id, name: p.name, seat, you, card: personCardById(p.principal_id), speaking: spoken && p.state === "connected",
      muted: you ? !!m?.muted : p.muted, mutedBy: p.muted_by, away: p.state === "away", connecting: p.state === "connecting",
      hand: p.hand_at > 0, silenced: silenced.has(p.principal_id), sharing: locaMeetingScreen.sharerId() === p.principal_id,
      actions: { mute: may && !p.muted, evict: may, stopScreen: may && locaMeetingScreen.sharerId() === p.principal_id, lower: may && p.hand_at > 0, silence: !you && !!m?.seat } };
  }
  const channelLong = () => !channel && !!channelDownAt && Date.now() - channelDownAt >= 60_000;
  function panelView(m) {
    const room = rosterOf(m.room), rank = myRank(m.room), people = room?.people || [];
    const started = room?.started_at || summaryOf(m.room)?.started_at || 0;
    const phases = { microphone: "Waiting for microphone permission…", joining: "Joining…", connecting: "Connecting audio…",
      reconnecting: "Reconnecting the meeting's audio…", connected: `Connected · ${people.length || 1} ${people.length === 1 ? "person" : "people"}` };
    return {
      room: m.room, roomName: roomName(m.room), phase: m.phase,
      // The pill: put away, another screen, or a profile or thread in the side column.
      folded: minimized || m.room !== state.room || isBuildingView() || !$("personCard").classList.contains("hidden") || threadOpen(),
      status: !channel && m.phase !== "microphone" ? (channelLong() ? "Loca's audio channel is not answering. Your seat is held for a few minutes." : "Reconnecting to Loca… the meeting goes on")
        : m.micPending ? phases.microphone : phases[m.phase],
      // After a minute without the channel, a way to try at once.
      retryNow: !channel && m.phase !== "microphone" && channelLong(),
      elapsed: started ? C.clock(Date.now() - startMs(started)) : "",
      people: people.map(p => personView(m, p, room, rank)),
      hands: C.handQueue(people).map(p => ({ id: p.principal_id, name: p.name, you: p.principal_id === owner,
        lower: p.principal_id === owner || (C.mayModerate(rank, rankOf(p.principal_id)) && !!m.seat) })),
      muted: m.muted, mutedBy: m.mutedBy, hand: m.hand, heardOff, seated: !!m.seat,
      muteAll: !!m.seat && rank >= 1 && people.some(p => p.principal_id !== owner && !p.muted && C.mayModerate(rank, rankOf(p.principal_id))),
      end: !!m.seat && C.mayEnd(rank, room?.started_by_rank),
      devices: devices.map(d => ({ id: d.id, label: d.label || "Microphone", chosen: d.id === device || (!device && d.id === "default") })),
      screen: locaMeetingScreen.view(), warning: m.warning, asking: m.watch?.asking || null, connected: m.phase === "connected",
      calls: locaMeetingCall.view(m.room, !!m.seat, summaryOf(m.room)?.calls === true, people),
      table: locaMeetingTable.view(m.room, room?.agents || [], !!m.seat),
      text: locaMeetingText.view(m.room, !!m.seat, room?.agents || []),
    };
  }
  // The strip on the loca in front of the person: the meeting here, how to
  // join it, or why one cannot.
  function stripView() {
    const room = state.room;
    if (!meetingLoca(room) || isBuildingView() || !signedIn()) return null;
    if (current?.room === room) return { seatedHere: true, shownPanel: !minimized };
    if (resume?.room === room && summaryOf(room)) return { resume: true };
    if (notice?.room === room) return { notice: notice.text, action: offered() && supported ? notice.action : "" };
    const summary = offered() ? summaryOf(room) : null;
    if (!summary) return null;
    const people = rosterOf(room)?.people || [];
    const started = summary.started_at;
    const why = !supported ? unsupported() : summary.full ? "This meeting is full (12)" : isWatchingDoor() ? "Take a seat to join" : current ? "You are in a meeting in another loca" : "";
    return { count: summary.count, agents: summary.agents, transcript: summary.transcript, full: summary.full, elapsed: started ? C.clock(Date.now() - started) : "",
      faces: people.slice(0, 3).map(p => ({ id: p.principal_id, name: p.name, card: personCardById(p.principal_id) })),
      why, joinable: !why, linux: desktopLinux };
  }
  function describe() {
    const room = state.room;
    const startable = offered() && meetingLoca(room) && !isBuildingView() && extensionOn("meeting") && !summaryOf(room) && !current && !isWatchingDoor() && !isMyLoca(room);
    return {
      offered: offered(),
      start: { shown: startable, disabled: !supported || inCall(), title: !supported ? unsupported() : inCall() ? C.refusal("busy") : "Start a meeting in this loca" },
      strip: stripView(),
      marks: offered() ? list.map(entry => ({ room: entry.room, count: entry.count, mine: current?.room === entry.room })) : [],
      // Kept through a channel that drops and returns: only a Building without meetings shows none.
      starts: locaMeetingStart.view(signedIn() && features.includes("meeting"), imIn),
      panel: current ? panelView(current) : locaMeetingCall.none(),
      transcript: locaMeetingText.page(),
      speech,
    };
  }
  function render() {
    const model = describe();
    meetingPanel.paint(model);
    const inLoca = current?.room === state.room && !isBuildingView();
    locaMeetingScreen.stage(inLoca); locaMeetingStage.stage(inLoca);
    const ticking = !!model.panel || !!model.strip?.elapsed;
    if (ticking && !clockTimer) clockTimer = setInterval(() => { if (!document.hidden) render(); }, 1000);
    else if (!ticking && clockTimer) { clearInterval(clockTimer); clockTimer = null; }
  }

  // The page around the meeting: who is signed in, which loca is open.
  // The audio channel is torn down (sign-out, a Building or identity switch,
  // leaving the page's scope): the seat ends here as a Birebir call does. It
  // gives the Leave for the closing channel to send, lets go of everything,
  // and keeps nothing for a next channel to take back.
  // The same person on the same Building, only the session renewed (or
  // being renewed: no session for a moment): the seat is kept as through a
  // dropped channel, and the next ready takes it back with its key.
  function samePerson() {
    if (!building || building.gen !== state.buildingGen || building.server !== state.server) return false;
    if (state.authStatus === "unknown") return true;
    return signedIn() && !!owner && state.principalId === owner;
  }
  // `ending`: the page itself ends this identity here (sign-out, a Building switch): never kept.
  function teardown(ending = false) {
    if (!ending && current && samePerson()) { if (channel) channelDownAt = Date.now(); channel = false; locaMeetingVoice.gone(); render(); return null; }
    const m = current, leave = m && m.phase !== "microphone" ? { t: "meeting_leave", room: m.room } : null;
    if (m) { current = null; release(m); }
    // A page that is leaving keeps its tab's record for the reload (unload wrote it).
    if (!unloading) forgetTab();
    channel = false; owner = ""; features = []; list = []; rosters.clear(); locaMeetingStart.clear(); locaMeetingCall.gone(); notice = null; resume = null; hush();
    render();
    return leave;
  }
  function sync() {
    if ((!signedIn() && state.authStatus !== "unknown") || (owner && state.principalId && owner !== state.principalId)) {
      if (current) { send({ t: "meeting_leave", room: current.room }); const m = current; current = null; release(m); }
      list = []; rosters.clear(); locaMeetingStart.clear(); notice = null; resume = null; channel = channel && signedIn(); hush();
    }
    render();
  }
  // Loaded before audiocall.js, which reads seated(): the first paint waits for the page's first event.
  meetingPanel.onPress(press);
  locaMeetingText.paintWith(render);
  locaMeetingStart.wire({ join, offered, render, runs: room => !!summaryOf(room), say: (room, text, action) => { setNotice(room, text, action); render(); } });
  locaMeetingTable.paintWith(render);
  locaMeetingCall.wire({ send: frame => channel && send(frame), cannot: supported ? "" : unsupported(), changed: () => { render(); document.dispatchEvent(new CustomEvent("loca-meeting")); } });
  // `on`: where Meeting is turned off in the loca on screen its agents are offered no stage and no voice, though the meeting goes on.
  const hooks = { send: frame => !!current && channel && send({ ...frame, room: current.room }), warn: text => { warn(text); say(text); render(); }, say, changed: render, fold: () => { minimized = true; },
    on: feature => features.includes(feature) && (current?.room !== state.room || extensionOn("meeting")), muffled: () => heardOff,
    measure: () => { if (current?.levels) { clearTimeout(current.levels); levelTick(current); } }, carry: () => { const m = current; if (m) Promise.resolve(carry(m)).catch(() => { m.warning = SWITCH_FAILED; render(); }); } };
  locaMeetingScreen.wire(hooks); locaMeetingStage.wire(hooks); locaMeetingVoice.wire(hooks);
  window.addEventListener("pagehide", unload);
  window.addEventListener("pageshow", () => { unloading = false; });
  // Not every mediaDevices is an event target (an embedded browser, a test's stand-in): the list is then read at Join only.
  navigator.mediaDevices?.addEventListener?.("devicechange", listDevices);
  for (const kind of ["loca-view", "loca-rooms", "loca-members", "loca-locked", "loca-building-cleared"]) document.addEventListener(kind, sync);
  new MutationObserver(sync).observe($("curRoom"), { childList: true });
  return {
    heard, describe, press, teardown, render,
    get conn() { return conn; },
    // When the seat's steps happened (performance.now()), and Join to first sound in ms.
    timing: () => (current ? { ...current.timing } : null),
    // For the rest of the page: the microphone is the meeting's while one is
    // joined and not muted (voice.js), and one is held at all (talk.js, the Birebir phone).
    seated: () => !!current,
    microphone: () => !!current && !current.muted && !!current.stream,
    // What a slot plays, by person: tests listen to it, the panel never does.
    streamOf: id => {
      const m = current, p = m && rosterOf(m.room)?.people.find(x => x.principal_id === id);
      const slot = p && m.slots.find(s => C.seatOfSlot(s.index, m.seat) === p.seat);
      return slot?.audio.srcObject || null;
    },
  };
})();
