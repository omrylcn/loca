const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { provisionRooms } = require("./support/building");
const { closePagesAfterEach } = require("./support/pages");
const { ownClock, pass } = require("./support/clock");
const { personKnown, sessionOnly } = require("./support/ready");
closePagesAfterEach(test);
const MASTER = { "x-admin-token": "MASTER" };

async function pair(request) {
  const tag = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
  const people = [];
  for (const suffix of ["a", "b"]) {
    const name = `audio-${tag}-${suffix}`;
    const admitted = await request.post("/smasters", { headers: MASTER, data: { name } });
    expect(admitted.ok(), await admitted.text()).toBeTruthy();
    const { token } = await admitted.json();
    const response = await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } });
    expect(response.ok(), await response.text()).toBeTruthy();
    const session = await response.json();
    const profile = await (await request.get("/profile", { headers: { "x-session-token": session.session_token } })).json();
    people.push({ name, session, id: profile.principal.id });
  }
  const dm = await request.post("/birebirs", { headers: { "x-session-token": people[0].session.session_token }, data: { name: people[1].name } });
  expect(dm.ok(), await dm.text()).toBeTruthy();
  return { caller: people[0], callee: people[1], room: (await dm.json()).birebir.room };
}
async function openAs(page, who, room = "lobby") {
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
  }, who);
  await page.goto("/");
  await personKnown(page);
  await finished(page, async room => { await fetchDms(); joinRoom(room); }, room);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(room);
  await expect.poll(() => page.evaluate(() => state.principalId)).toBe(who.id);
}
// `voice`: the microphone and what arrives are real MediaStreams carrying a
// tone (Web Audio oscillators), so the page's analysers measure a voice;
// audioMock.remote() delivers the other side's.
async function mockMedia(page, { unsupported = false, voice = false } = {}) {
  await page.addInitScript(({ unsupported, voice }) => {
    window.audioMock = { requests: [], tracks: [], pcs: [], mode: "ok", pending: [], synthesis: 0, recognition: 0 };
    window.__soundLog = [];
    class Track {
      constructor() { this.kind = "audio"; this.enabled = true; this.readyState = "live"; audioMock.tracks.push(this); }
      stop() { this.readyState = "ended"; }
    }
    class Stream {
      constructor(tracks = [new Track()]) { this.tracks = tracks; }
      getTracks() { return this.tracks; }
      getAudioTracks() { return this.tracks.filter(t => t.kind === "audio"); }
    }
    class Peer {
      constructor(config) { this.config = config; this.connectionState = "new"; this.remoteDescription = null; this.localDescription = null; this.candidates = []; audioMock.pcs.push(this); }
      addTrack() {}
      async createOffer() { return { type: "offer", sdp: "stub-offer" }; }
      async createAnswer() { return { type: "answer", sdp: "stub-answer" }; }
      async setLocalDescription(value) {
        this.localDescription = value;
        // A candidate may fire before setLocalDescription resolves: it must
        // stay behind the offer/answer on the signaling socket.
        this.onicecandidate?.({ candidate: { toJSON: () => ({ candidate: "stub-candidate", sdpMid: "0", sdpMLineIndex: 0 }) } });
      }
      async setRemoteDescription(value) { this.remoteDescription = value; }
      async addIceCandidate(value) { this.candidates.push(value); }
      connected() { this.connectionState = "connected"; this.onconnectionstatechange?.(); }
      // What the two ends are heard at; a test sets audioMock.levels.
      // audioMock.growing makes packets arrive; a fixed audioMock.packets
      // stops them.
      // audioMock.hang: a read that never settles.
      async getStats() {
        audioMock.statsCalls = (audioMock.statsCalls || 0) + 1;
        // audioMock.alternate: every other read never settles.
        if (audioMock.hang || (audioMock.alternate && audioMock.statsCalls % 2 === 0)) return new Promise(() => {});
        const [mine, theirs] = audioMock.levels || [0.2, 0.2];
        if (audioMock.growing) audioMock.packets = (audioMock.packets || 0) + 10;
        const packets = typeof audioMock.packets === "number" ? { packetsReceived: audioMock.packets } : {};
        const reports = new Map();
        if (mine !== null) reports.set("m", { type: "media-source", kind: "audio", audioLevel: mine });
        if (theirs !== null) reports.set("i", { type: "inbound-rtp", kind: "audio", audioLevel: theirs, ...packets });
        return reports;
      }
      close() { this.connectionState = "closed"; }
    }
    // A tone as a real stream, made after the press that asked for it, so
    // the browser lets its audio context run.
    let tones = null;
    const tone = (frequency, level) => {
      tones ||= new AudioContext();
      tones.resume().catch(() => {});
      const oscillator = tones.createOscillator(), gain = tones.createGain(), out = tones.createMediaStreamDestination();
      oscillator.frequency.value = frequency;
      // Rising and falling like speech: the level swings between 0 and `level`.
      gain.gain.value = level / 2;
      const swing = tones.createOscillator(), depth = tones.createGain();
      swing.frequency.value = 2.3; depth.gain.value = level / 2;
      swing.connect(depth).connect(gain.gain); swing.start();
      oscillator.connect(gain).connect(out); oscillator.start();
      audioMock.tracks.push(...out.stream.getAudioTracks());
      return out.stream;
    };
    audioMock.remote = (level = 0.3) => {
      const stream = tone(330, level);
      audioMock.pcs[0].ontrack({ track: stream.getAudioTracks()[0], streams: [stream] });
    };
    if (!voice) Object.defineProperty(window, "MediaStream", { configurable: true, value: Stream });
    Object.defineProperty(window, "RTCPeerConnection", { configurable: true, value: unsupported ? undefined : Peer });
    const microphone = () => (voice ? tone(220, audioMock.micLevel ?? 0.3) : new Stream());
    Object.defineProperty(navigator.mediaDevices, "getUserMedia", { configurable: true, value: options => {
      audioMock.requests.push(options);
      (window.requestOrder ||= []).push("microphone");
      if (audioMock.mode === "denied") return Promise.reject(Object.assign(new Error("denied"), { name: "NotAllowedError" }));
      if (audioMock.mode === "defer") return new Promise(resolve => audioMock.pending.push(() => resolve(microphone())));
      return Promise.resolve(microphone());
    } });
    Object.defineProperty(HTMLMediaElement.prototype, "srcObject", { configurable: true, get() { return this.__audioStream || null; }, set(value) { this.__audioStream = value; } });
    // Playing as far as the panel can tell: paused until play() succeeds.
    Object.defineProperty(HTMLMediaElement.prototype, "paused", { configurable: true, get() { return this.__paused !== false; } });
    HTMLMediaElement.prototype.play = function () { this.__paused = false; return Promise.resolve(); };
    HTMLMediaElement.prototype.pause = function () { this.__paused = true; };
    window.SpeechRecognition = class { constructor() { audioMock.recognition++; } start() { this.onstart?.(); } abort() { this.onend?.(); } };
    window.SpeechSynthesisUtterance = class { constructor(text) { this.text = text; } };
    Object.defineProperty(window, "speechSynthesis", { configurable: true, value: { getVoices: () => [], speak() { audioMock.synthesis++; }, cancel() {}, addEventListener() {} } });
  }, { unsupported, voice });
}
// `holdReady`: the channel opens but says ready only when the test calls
// ready(), as a slow server would.
// `control.retries`: that many next channels answer `error {retry}` (the server could not read its store) and close.
async function mockSignaling(page, who, connectivity = "direct-only", { holdReady = false } = {}) {
  const connections = [], frames = [], control = { retries: 0, retried: 0 };
  const readyFrame = () => JSON.stringify({ t: "ready", principal_id: who.id, ice_servers: [], connectivity, negotiation_timeout_ms: 45000, rejoin_ms: 20000 });
  await page.routeWebSocket("**/audio/ws", ws => {
    if (control.retries > 0) { control.retries--; control.retried++; ws.send(JSON.stringify({ t: "error", code: "retry" })); ws.close(); return; }
    connections.push(ws);
    ws.onMessage(message => frames.push(JSON.parse(message)));
    if (!holdReady) ws.send(readyFrame());
  });
  return Object.assign(control, { frames, connections, send: frame => connections.at(-1).send(JSON.stringify(frame)), ready: () => connections.at(-1).send(readyFrame()) });
}
// A person card that can be opened: the page knows who they are (the list
// it resolves them from has loaded), and the card shows them.
async function openCard(page, person) {
  await expect.poll(() => page.evaluate(id => !!personIdentityById(id), person.id)).toBe(true);
  await page.evaluate(id => openPersonCardById(id), person.id);
  await expect(page.locator("#personCard")).toBeVisible();
  await expect(page.locator("#personCardHero")).toContainText(`@${person.name}`);
}
// This page's call channel is ready: a card offers Call.
const callChannelReady = page => expect.poll(() => page.evaluate(() => !!locaAudioCall.phone("probe", "user").shown)).toBe(true);
function ringing(p, incoming = false, id = "call-test") {
  return { t: "ringing", call_id: id, room: p.room, caller: { principal_id: p.caller.id, name: p.caller.name }, callee: { principal_id: p.callee.id, name: p.callee.name }, incoming };
}
// A browser's Notification as far as Loca uses it, with the permission the
// test gives and Profile's Desktop notifications switch on, or as `wanted`
// says; window.__away reports the tab hidden and unfocused.
async function mockNotifications(page, permission, wanted = "on") {
  await page.addInitScript(({ permission, wanted }) => {
    if (wanted) localStorage.setItem("loca-desktop-notify", wanted);
    window.notices = { shown: [], requests: 0 };
    class FakeNotification {
      constructor(title, options = {}) { this.title = title; this.options = options; this.closed = false; notices.shown.push(this); }
      close() { this.closed = true; }
      static requestPermission() {
        notices.requests += 1;
        (window.requestOrder ||= []).push("notification");
        return Promise.resolve(FakeNotification.permission);
      }
    }
    FakeNotification.permission = permission;
    Object.defineProperty(window, "Notification", { configurable: true, value: FakeNotification });
    window.__away = false;
    Object.defineProperty(document, "hidden", { configurable: true, get: () => window.__away });
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => (window.__away ? "hidden" : "visible") });
    document.hasFocus = () => !window.__away;
  }, { permission, wanted });
}
const notices = page => page.evaluate(() => ({
  requests: notices.requests,
  shown: notices.shown.map(n => ({ title: n.title, body: n.options.body, tag: n.options.tag, requireInteraction: n.options.requireInteraction, closed: n.closed })),
}));
const stateOfMedia = page => page.evaluate(() => ({ requests: audioMock.requests.length, live: audioMock.tracks.filter(t => t.readyState === "live").length, pcs: audioMock.pcs.length }));

test("return to the current call from its header without opening a second microphone or sending another invite", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  await page.locator("#audioCallMinimize").click();
  await expect(page.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await expect(page.locator("#audioCallBtn")).toBeEnabled();
  await expect(page.locator("#audioCallBtn")).toHaveAccessibleName("Return to call");
  await expect(page.locator("#audioCallBtn svg")).toHaveCount(1);
  await page.locator("#audioCallBtn").click();
  await expect(page.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  expect((await stateOfMedia(page)).requests).toBe(1);
  expect(signal.frames.filter(f => f.t === "invite")).toHaveLength(1);
  await page.locator("#audioCallEnd").click();
});

test("mobile incoming call keeps its primary actions visible and call information expandable", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 700 });
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallAccept")).toBeInViewport();
  await expect(page.locator("#audioCallReject")).toBeInViewport();
  for (const id of ["audioCallAccept", "audioCallReject"]) {
    expect((await page.locator(`#${id}`).boundingBox()).height).toBeGreaterThanOrEqual(44);
  }
  // The relay sentence is in view without a relay (below); the explanation
  // waits under Call information.
  const explanation = page.getByText("Only the two people in this Birebir join the audio.");
  await expect(explanation).toBeHidden();
  await page.getByText("Call information", { exact: true }).click();
  await expect(explanation).toBeVisible();
  expect((await stateOfMedia(page)).requests).toBe(0);
  await page.screenshot({ path: test.info().outputPath("incoming-mobile.png") });
  await page.locator("#audioCallReject").click();
});

// Native media is stubbed in these cases; the last test exercises real WebRTC
// over fake audio devices, separately from hardware and Internet/NAT testing.
test("incoming ringing remains visible in another room; declining captures no microphone", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  await expect(page.locator("#audioCallPeer")).toHaveText(`@${p.caller.name}`);
  // Both faces from the first ring, so nothing moves when the call connects;
  // no bars yet. Accept and Decline are spelled out under their buttons.
  await expect(page.locator("#audioCallMine .avatar")).toBeVisible();
  await expect(page.locator("#audioCallTheirs .avatar")).toBeVisible();
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "incoming");
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  await expect(page.getByRole("button", { name: "Accept audio call" })).toContainText("Accept");
  await expect(page.getByRole("button", { name: "Decline" })).toContainText("Decline");
  expect(await page.evaluate(() => state.room)).toBe("lobby");
  expect((await stateOfMedia(page)).requests).toBe(0);
  await page.locator("#audioCallMinimize").click();
  await expect(page.locator("#audioCallBarHost #audioCallPanel")).toBeVisible();
  await page.locator("#audioCallReject").click();
  expect(signal.frames).toContainEqual({ t: "decline", call_id: "call-test" });
  expect((await stateOfMedia(page)).requests).toBe(0);
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: false });
  expect((await stateOfMedia(page)).pcs).toBe(0);
});

test("accepting a call opens the caller's Messages beside it, from a loca and from the Building page; leaving folds the call into the pill", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  await provisionRooms(request, ["call-from-notes"]);
  for (const [id, start, tab] of [["call-loca", "lobby", "chat"], ["call-building", "lobby", "people"],
    ["call-notes", "call-from-notes", "notes"], ["call-files", p.room, "files"]]) {
    await page.evaluate(room => joinRoom(room), start);
    // A tab a loca has is there once its settings are read.
    if (["notes", "files"].includes(tab)) await expect(page.locator(tab === "notes" ? "#tabNotes" : "#tabFiles")).toBeVisible();
    await expect(page.locator("#connDot")).toHaveAttribute("aria-label", "connected");
    await page.evaluate(tab => { switchTab(tab); setMobileSidebar(true); $("searchView").classList.toggle("hidden", tab !== "files"); }, tab);
    await page.evaluate(room => updateRoomPreference("hide", room), p.room);
    signal.send(ringing(p, true, id));
    await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
    // Ringing moves nobody: only the answer does.
    expect(await page.evaluate(() => [state.room, state.tab])).toEqual([start, tab]);
    await page.getByRole("button", { name: "Accept audio call" }).click();
    await expect.poll(() => page.evaluate(() => [state.room, state.tab])).toEqual([p.room, "chat"]);
    await expect(page.locator("#feed")).toBeVisible();
    // Neither search results nor, on a phone, the open navigation cover them.
    await expect(page.locator("#searchView")).toBeHidden();
    await expect(page.locator("#sideToggle")).toHaveAttribute("aria-expanded", "false");
    await expect(page.locator("#curRoom")).toHaveText(p.caller.name);
    await expect(page.locator("#audioCallPanel")).toBeVisible();
    await expect(page.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
    await expect.poll(() => signal.frames.some(f => f.t === "accept" && f.call_id === id)).toBe(true);
    // The way back into it stands in the sidebar, although it was hidden.
    expect(await page.evaluate(room => loadRoomPreferences().hidden.includes(room), p.room)).toBe(false);
    // They can write to each other during the call.
    await expect(page.locator("#msg")).toBeEnabled();
    await page.evaluate(() => joinRoom("lobby"));
    await expect(page.locator("#audioCallBarHost #audioCallPanel")).toBeVisible();
    signal.send({ t: "ended", call_id: id, reason: "ended" });
    await expect(page.locator("#audioCallEnd")).toBeHidden();
  }
});

test("accepting a call over a key that is shown once leaves the key where it is", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  await page.evaluate(() => {
    joinRoom("lobby");
    switchTab("people");
    // As personkeys.js shows it; the box stands on the page whoever looks.
    const box = document.getElementById("peopleKeyIssued");
    document.getElementById("peoplePanel").append(box);
    box.innerHTML = '<div class="keysecret"><code>shown-once</code></div>';
    box.classList.remove("hidden");
  });
  const key = page.locator("#peopleKeyIssued code");
  await expect(key).toBeVisible();
  signal.send(ringing(p, true, "call-key"));
  await page.getByRole("button", { name: "Accept audio call" }).click();
  await expect.poll(() => signal.frames.some(f => f.t === "accept" && f.call_id === "call-key")).toBe(true);
  await expect(key).toHaveText("shown-once");
  expect(await page.evaluate(() => state.tab)).toBe("people");
  // With the key put away, the call's own way opens the Messages.
  await page.evaluate(() => forgetShownKeys());
  await page.locator("#audioCallMinimize").click();
  await page.locator("#audioCallRestore").click();
  await expect.poll(() => page.evaluate(() => [state.room, state.tab])).toEqual([p.room, "chat"]);
});

// A folded Messages in the sidebar (dm.js) hides no call: the incoming
// panel is the page's own, wherever one is in the Building.
test("an incoming call shows its panel while Messages is folded", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  await page.locator("#dmHead").click();
  await expect(page.locator("#dmHead")).toHaveAttribute("aria-expanded", "false");
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  await expect(page.locator("#audioCallPanel")).toBeVisible();
  await expect(page.getByRole("button", { name: "Accept audio call" })).toBeVisible();
  await expect(page.locator("#dmHead")).toHaveAttribute("aria-expanded", "false");
});

// Messages stands under every floor: a call opens it and brings the conversation into view, also when one is in it already.
test("a call shows its conversation in the sidebar, from a folded Messages and from under a long list of locas", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await page.setViewportSize({ width: 1280, height: 420 });
  await provisionRooms(request, Array.from({ length: 14 }, (_, i) => `call-side-${i}`));
  await openAs(page, p.caller, p.room);
  const head = page.locator("#dmHead"), row = page.locator('#dmList button.dm[aria-current="page"]');
  await head.click();
  await expect(head).toHaveAttribute("aria-expanded", "false");
  // A search left in the sidebar that does not match the person called.
  await page.locator("#sideSearch").fill("call-side");
  await page.evaluate(() => { for (let el = $("dmSection"); el; el = el.parentElement) el.scrollTop = 0; });
  await expect(row).toBeHidden();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  await expect(head).toHaveAttribute("aria-expanded", "true");
  await expect(row).toContainText(p.callee.name);
  await expect(row).toBeInViewport({ ratio: 1 });
  await expect(page.locator("#sideSearch")).toHaveValue("");
  await expect(page.locator("#audioCallPanel")).toBeVisible();
  await page.screenshot({ path: test.info().outputPath("call-side.png") });
});

test("explicit start negotiates in order, mute works, navigation preserves the call, and End releases media", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await expect(page.locator("#audioCallBtn")).toBeEnabled();
  expect((await stateOfMedia(page)).requests).toBe(0);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  expect(await page.evaluate(() => audioMock.requests[0])).toEqual({ audio: true, video: false });
  signal.send(ringing(p));
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  const offerAt = signal.frames.findIndex(f => f.t === "offer");
  const iceAt = signal.frames.findIndex(f => f.t === "ice");
  expect(iceAt).toBeGreaterThan(offerAt);
  expect(await page.evaluate(() => audioMock.pcs[0].config)).toEqual({ iceServers: [], bundlePolicy: "max-bundle" });
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs[0].connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  await page.locator("#audioCallMute").click();
  expect(await page.evaluate(() => audioMock.tracks[0].enabled)).toBe(false);
  await expect(page.locator("#audioCallMute")).toHaveAttribute("aria-pressed", "true");
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#audioCallStatus")).toContainText("Connected");
  expect((await stateOfMedia(page)).live).toBe(1);
  await page.locator("#audioCallMute").click();
  expect(await page.evaluate(() => audioMock.tracks[0].enabled)).toBe(true);
  await page.locator("#audioCallEnd").click();
  expect(signal.frames).toContainEqual({ t: "end", call_id: "call-test" });
  expect((await stateOfMedia(page)).live).toBe(0);
  expect(await page.evaluate(() => audioMock.pcs[0].connectionState)).toBe("closed");
});

test("a call nobody is on ends by itself: silence asks Still there, a sound or the button answers, no answer ends it", async ({ page, request }) => {
  // The page's time moves only when the test moves it. Stretches in which
  // nothing is due are jumped over (each due callback runs once, as in a tab
  // the browser slowed); each boundary is stepped through callback by
  // callback. The watch goes by timestamps, so a jump ends where the same
  // minutes stepped through would, without replaying thousands of callbacks.
  const { signal } = await connectedCall(page, request, [0.2, 0.2]);
  const jump = n => page.clock.fastForward(n * 60 * 1000);
  const step = n => page.clock.runFor(n * 60 * 1000);
  // People talking: nothing is asked, however long.
  await jump(24);
  await step(1);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  // Ten minutes in which neither side made a sound.
  await page.evaluate(() => { audioMock.levels = [0, 0.001]; });
  await jump(9);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  await step(1.2);
  await expect(page.locator("#audioCallStill")).toBeVisible();
  await expect(page.locator("#audioCallStatus")).toContainText("Still there?");
  await expect(page).toHaveTitle("📞 Still there?");
  // A voice answers the question about silence.
  await page.evaluate(() => { audioMock.levels = [0, 0.3]; });
  await page.clock.runFor(6000);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  await expect(page).toHaveTitle("loca");
  // Silent again; the button answers too, and the count starts over.
  await page.evaluate(() => { audioMock.levels = [0, 0]; });
  await jump(10.2);
  await page.locator("#audioCallStill").click();
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  await jump(9);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  // Nobody answers: a minute later the call is over and the microphone free.
  await step(1.2);
  await expect(page.locator("#audioCallStill")).toBeVisible();
  expect((await stateOfMedia(page)).live).toBe(1);
  await step(1.2);
  await expect(page.locator("#audioCallStatus")).toContainText("nobody answered");
  expect(signal.frames).toContainEqual({ t: "end", call_id: "call-test" });
  expect((await stateOfMedia(page)).live).toBe(0);
  await expect(page).toHaveTitle("loca");
});

test("a noisy room is asked every two hours and only the button answers; a browser without levels is asked nothing sooner", async ({ page, request }) => {
  // No level is reported at all: silence cannot be told from speech. The
  // page's time is paused once connected, so the minute-long answer window
  // below is not eaten by a slow runner between steps.
  await connectedCall(page, request, [null, null]);
  // This test checks the two-hour boundary, not every five-second poll in
  // the preceding idle period. Jump over that period, then exercise every
  // callback around the boundary below. Replaying all 1,428 polls can use
  // the entire 30-second test budget on a loaded runner.
  await page.clock.fastForward(119 * 60 * 1000);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  await page.evaluate(() => { audioMock.levels = [0.4, 0.4]; });
  await page.clock.runFor(70 * 1000);
  await expect(page.locator("#audioCallStill")).toBeVisible();
  // The television goes on talking; that is not an answer.
  await page.clock.runFor(20 * 1000);
  await expect(page.locator("#audioCallStill")).toBeVisible();
  await page.locator("#audioCallStill").click();
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  await page.clock.runFor(3 * 60 * 1000);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  expect((await stateOfMedia(page)).live).toBe(1);
});

test("Accept is explicit; ending while permission is pending stops a late stream and never accepts", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallAccept")).toBeVisible();
  await page.evaluate(() => { audioMock.mode = "defer"; });
  await page.locator("#audioCallAccept").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 1, live: 0, pcs: 0 });
  await page.locator("#audioCallEnd").click();
  await page.evaluate(() => audioMock.pending.shift()());
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 1, live: 0, pcs: 0 });
  expect(signal.frames.some(f => f.t === "accept")).toBe(false);
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: false });
  signal.send({ t: "offer", call_id: "call-test", sdp: "late-offer" });
  expect((await stateOfMedia(page)).pcs).toBe(0);
});

test("permission failure and busy/error states are readable, and generation/sign-out close all media", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.evaluate(() => { audioMock.mode = "denied"; });
  await page.locator("#audioCallBtn").click();
  await expect(page.locator("#audioCallStatus")).toContainText("permission was denied");
  expect(signal.frames.some(f => f.t === "invite")).toBe(false);
  await page.evaluate(() => { audioMock.mode = "ok"; });
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send({ t: "error", code: "busy" });
  await expect(page.locator("#audioCallStatus")).toContainText("already on a call");
  expect((await stateOfMedia(page)).live).toBe(0);
  // A call that could not ring is answered by a tone, never by silence.
  expect(await tones(page, "unreachable")).toBe(1);
  // The person called sits in a meeting: said as such, not as a call.
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(2);
  signal.send({ t: "error", code: "in_meeting" });
  await expect(page.locator("#audioCallStatus")).toHaveText("They are in a meeting right now. Try again when it ends.");
  expect(await tones(page, "unreachable")).toBe(2);
  expect((await stateOfMedia(page)).live).toBe(0);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(3);
  signal.send({ t: "error", code: "offline" });
  await expect(page.locator("#audioCallStatus")).toContainText("Not reachable right now. They will see that you called.");
  expect(await tones(page, "unreachable")).toBe(3);
  expect(await tones(page, "ringback")).toBe(0);
  expect((await stateOfMedia(page)).live).toBe(0);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 5, live: 1, pcs: 0 });
  signal.send(ringing(p));
  await page.evaluate(() => moveBuildingOn());
  expect((await stateOfMedia(page)).live).toBe(0);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#audioCallBtn")).toBeEnabled();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 6, live: 1, pcs: 0 });
  await page.evaluate(() => signOutHere());
  expect((await stateOfMedia(page)).live).toBe(0);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("call owns media and yields its side panel to a profile", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 1, live: 1, pcs: 0 });
  signal.send(ringing(p));
  // Their @name in the panel opens their card (personref.js), as any name does.
  const peer = page.locator("#audioCallPeer");
  await expect(peer).toHaveAttribute("data-person-ref", p.callee.id);
  await expect(peer).toHaveAttribute("role", "button");
  await peer.click();
  await expect(page.locator("#personCard")).toBeVisible();
  await expect(page.locator("#personCardHero .personcardhandle")).toHaveText(`@${p.callee.name}`);
  await expect(page.locator("#audioCallBarHost #audioCallPanel")).toBeVisible();
  await page.locator("#personCardClose").click();
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLive")).toContainText("Mute your microphone in the call to use voice typing.");
  expect(await page.evaluate(() => audioMock.recognition)).toBe(0);
  // Muted in the call, the microphone is free for voice typing; unmuting
  // gives it back to the call and stops the typing.
  await page.locator("#audioCallMute").click();
  await page.locator("#voiceBtn").click();
  await expect.poll(() => page.evaluate(() => audioMock.recognition)).toBe(1);
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "true");
  await page.locator("#audioCallMute").click();
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "false");
  await page.locator("#audioCallEnd").click();
});

test("the call button is a phone icon named Audio call", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  const phone = page.getByRole("button", { name: "Audio call", exact: true });
  await expect(phone).toBeVisible();
  await expect(phone).toBeEnabled();
  await expect(page.locator("#audioCallBtn svg")).toHaveCount(1);
  await expect(page.locator("#audioCallBtn")).toHaveText("");
});

test("a call ringing in a background tab is announced by one system notification, gone when the ringing ends", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockNotifications(page, "granted");
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  await page.evaluate(() => { window.__away = true; });
  signal.send(ringing(p, true, "call-one"));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  // Exactly one, naming the caller and nothing else, whatever redraws follow.
  await page.locator("#audioCallMinimize").click();
  expect((await notices(page)).shown).toEqual([{ title: `@${p.caller.name} is calling`, body: "Loca audio call", tag: "loca-call-call-one", requireInteraction: true, closed: false }]);
  // Declined: it goes.
  await page.locator("#audioCallReject").click();
  expect((await notices(page)).shown.map(n => n.closed)).toEqual([true]);
  // The next call rings; the caller cancels it: that one goes too.
  signal.send(ringing(p, true, "call-two"));
  await expect.poll(async () => (await notices(page)).shown.length).toBe(2);
  signal.send({ t: "ended", call_id: "call-two", reason: "cancelled" });
  await expect.poll(async () => (await notices(page)).shown.map(n => n.closed)).toEqual([true, true]);
  // Clicking one brings the tab forward and closes it.
  signal.send(ringing(p, true, "call-three"));
  await expect.poll(async () => (await notices(page)).shown.length).toBe(3);
  expect(await page.evaluate(() => { notices.shown[2].onclick(); return notices.shown[2].closed; })).toBe(true);
  expect((await notices(page)).requests).toBe(0);
  expect((await stateOfMedia(page)).requests).toBe(0);
});

test("no notification in a tab in view, and the permission is asked for only at a call gesture", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockNotifications(page, "default");
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  // Not allowed yet: a ring in the background shows nothing and asks nothing.
  await page.evaluate(() => { window.__away = true; });
  signal.send(ringing(p, true, "call-one"));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  expect(await notices(page)).toEqual({ requests: 0, shown: [] });
  // Accept is a gesture: the permission is asked for then.
  await page.evaluate(() => { window.__away = false; });
  await page.locator("#audioCallAccept").click();
  await expect.poll(async () => (await notices(page)).requests).toBe(1);
  await expect.poll(() => signal.frames.some(f => f.t === "accept")).toBe(true);
  // The microphone is asked for first: its prompt must not wait behind this one.
  expect(await page.evaluate(() => window.requestOrder)).toEqual(["microphone", "notification"]);
  signal.send({ t: "ended", call_id: "call-one", reason: "ended" });
  // Allowed now, but the tab is in view and focused: the panel is enough.
  await page.evaluate(() => { Notification.permission = "granted"; });
  signal.send(ringing(p, true, "call-two"));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  expect((await notices(page)).shown).toEqual([]);
  await page.locator("#audioCallReject").click();
});

test("starting a call asks for the notification permission when it was never given", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockNotifications(page, "default");
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.waitForTimeout(500);
  expect((await notices(page)).requests).toBe(0);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  expect(await notices(page)).toEqual({ requests: 1, shown: [] });
  expect(await page.evaluate(() => window.requestOrder)).toEqual(["microphone", "notification"]);
});

for (const [how, wanted] of [["turned off", "off"], ["never turned on", null]]) {
  test(`Desktop notifications ${how}: a ringing call shows none, and a call asks for no permission`, async ({ page, request }) => {
    const p = await pair(request);
    await mockMedia(page);
    await mockNotifications(page, "granted", wanted);
    const signal = await mockSignaling(page, p.callee);
    await openAs(page, p.callee);
    await page.evaluate(() => { window.__away = true; });
    signal.send(ringing(p, true, "call-one"));
    await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
    // The page draws the ring and announces it in one step: nothing is left to come.
    expect((await notices(page)).shown).toEqual([]);
    await page.evaluate(() => { window.__away = false; Notification.permission = "default"; });
    await page.locator("#audioCallAccept").click();
    await expect.poll(() => signal.frames.some(f => f.t === "accept")).toBe(true);
    expect(await page.evaluate(() => window.requestOrder)).toEqual(["microphone"]);
  });
}

test("a ringing call shows no notification while another Loca tab is in front", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockNotifications(page, "granted");
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  await page.evaluate(() => {
    window.__away = true;
    localStorage.setItem("loca-front-tab", `another-tab ${Date.now() + 60_000}`);
  });
  signal.send(ringing(p, true, "call-one"));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  expect((await notices(page)).shown).toEqual([]);
  // That tab is left too: the ring, still on, is announced here at the next look.
  await page.evaluate(() => { localStorage.removeItem("loca-front-tab"); document.dispatchEvent(new Event("visibilitychange")); });
  expect((await notices(page)).shown.map(n => n.title)).toEqual([`@${p.caller.name} is calling`]);
});

test("the notification follows the tab: it comes when a ringing tab is left and goes when the person is back", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockNotifications(page, "granted");
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  const leave = () => page.evaluate(() => { window.__away = true; document.dispatchEvent(new Event("visibilitychange")); });
  const come = () => page.evaluate(() => { window.__away = false; document.dispatchEvent(new Event("visibilitychange")); window.dispatchEvent(new Event("focus")); });
  const closedFlags = async () => (await notices(page)).shown.map(n => n.closed);
  // Rings in view: the panel is enough; the tab is left while it rings.
  signal.send(ringing(p, true, "call-one"));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  expect((await notices(page)).shown).toEqual([]);
  await leave();
  expect(await closedFlags()).toEqual([false]);
  // Back at the tab: it goes, and redraws do not bring it back.
  await come();
  expect(await closedFlags()).toEqual([true]);
  await page.locator("#audioCallMinimize").click();
  await page.locator("#audioCallRestore").click();
  expect(await closedFlags()).toEqual([true]);
  // Left again while it still rings: announced again.
  await leave();
  expect(await closedFlags()).toEqual([true, false]);
  // Answered on another device: it goes.
  signal.send({ t: "ended", call_id: "call-one", reason: "answered_elsewhere" });
  await expect.poll(closedFlags).toEqual([true, true]);
  // Ringing in the background, then the person signs out: it goes.
  signal.send(ringing(p, true, "call-two"));
  await expect.poll(async () => (await notices(page)).shown.length).toBe(3);
  await page.evaluate(() => signOutHere());
  await expect.poll(closedFlags).toEqual([true, true, true]);
});

// A connected call as the caller sees it, with the page's clock in the test's
// hands. `meter`: "bars" (reduced motion: the five bars these tests read) or
// "wave" (the live trace).
async function connectedCall(page, request, levels, { meter = "bars" } = {}) {
  const p = await pair(request);
  if (meter === "bars") await page.emulateMedia({ reducedMotion: "reduce" });
  await page.clock.install();
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.evaluate(levels => { audioMock.levels = levels; }, levels);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  // Before the call is connected: both faces, no light, no bars, no time.
  await expect(page.locator("#audioCallStatus")).toHaveText("Ringing…");
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "calling");
  await expect(page.locator("#audioCallDot")).not.toHaveClass(/\bon\b/);
  await expect(page.locator("#audioCallMine")).toBeVisible();
  await expect(page.locator("#audioCallTheirs")).toBeVisible();
  await expect(page.locator("#audioCallMineBars")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  await expect(page.locator("#audioCallElapsed")).toHaveText("");
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  // From here the page's time moves only when the test moves it: the call
  // has lasted exactly one second when this returns.
  const connectedAt = await page.evaluate(() => { audioMock.pcs[0].connected(); return Date.now(); });
  await page.clock.pauseAt(connectedAt + 1000);
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  return { p, signal };
}
// Five bars, oldest first: each one reading's height (0..1), as drawn.
const barsOf = (page, id) => page.evaluate(id => {
  const meter = document.getElementById(id);
  const heights = Array.from(meter.querySelectorAll("i"), bar => Number(bar.style.getPropertyValue("--h") || -1));
  return { word: meter.getAttribute("aria-valuetext"), heights, newest: heights.at(-1), px: Array.from(meter.querySelectorAll("i"), bar => bar.getBoundingClientRect().height) };
}, id);
const ringOf = (page, id) => page.evaluate(id => parseFloat(document.querySelector(`#${id} .audio-call-face`).style.getPropertyValue("--ring")), id);
const tones = (page, kind) => page.evaluate(kind => window.__soundLog.filter(entry => entry.kind === kind).length, kind);

test("while connected: a green light, the time since it connected, two faces, and bars for each side that follow the levels", async ({ page, request }) => {
  const { p, signal } = await connectedCall(page, request, [0.3, 0.02]);
  await expect(page.locator("#audioCallDot")).toHaveClass(/\bon\b/);
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "live");
  await expect(page.locator("#audioCallMine")).toContainText("You");
  await expect(page.locator("#audioCallMine .avatar")).toBeVisible();
  await expect(page.locator("#audioCallTheirs .avatar")).toBeVisible();
  // No full name on this card: the @name alone, in its place.
  await expect(page.locator("#audioCallPeer")).toHaveText(`@${p.callee.name}`);
  await expect(page.locator("#audioCallFullName")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toHaveAttribute("aria-label", `@${p.callee.name}'s sound`);
  await expect.poll(async () => (await barsOf(page, "audioCallMineBars")).word).toBe("sound");
  const mine = await barsOf(page, "audioCallMineBars"), theirs = await barsOf(page, "audioCallTheirsBars");
  expect(mine.newest).toBeGreaterThan(theirs.newest);
  expect(theirs.newest).toBeGreaterThan(0);
  // A level above zero is a bar taller than a silent one (2 px), and a ring.
  expect(Math.max(...mine.px)).toBeGreaterThan(2.5);
  expect(await ringOf(page, "audioCallMine")).toBeGreaterThan(await ringOf(page, "audioCallTheirs"));
  // The bars move with the sound: the other side speaks up, yours goes quiet.
  await page.evaluate(() => { audioMock.levels = [0.001, 0.4]; });
  await page.clock.runFor(500);
  await expect.poll(async () => (await barsOf(page, "audioCallTheirsBars")).word).toBe("sound");
  expect((await barsOf(page, "audioCallMineBars")).newest).toBeLessThan((await barsOf(page, "audioCallTheirsBars")).newest);
  expect((await barsOf(page, "audioCallTheirsBars")).newest).toBeGreaterThan(theirs.newest);
  // They are a short history: silence enters on the right while the older
  // readings are still standing.
  await page.evaluate(() => { audioMock.levels = [0.001, 0]; });
  await page.clock.runFor(200);
  await expect.poll(async () => {
    const { heights } = await barsOf(page, "audioCallTheirsBars");
    return heights[4] === 0 && heights[0] > 0;
  }).toBe(true);
  await page.evaluate(() => { audioMock.levels = [0.3, 0.02]; });
  // The time runs from the moment of connecting (1.7 s of it ran above).
  await page.clock.runFor(63_300);
  await expect(page.locator("#audioCallElapsed")).toHaveText("1:05");
  // Muted: a slashed microphone, and your face says so instead of moving.
  await page.getByRole("button", { name: "Mute microphone" }).click();
  await expect(page.getByRole("button", { name: "Unmute microphone" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#audioCallMute .mic-off")).toBeVisible();
  await expect(page.locator("#audioCallMute .mic-live")).toBeHidden();
  await expect(page.locator("#audioCallMuted")).toBeVisible();
  await expect(page.locator("#audioCallMuted")).toHaveText("muted");
  await expect(page.locator("#audioCallMineBars")).toBeHidden();
  await expect(page.locator("#audioCallMine")).toHaveClass(/\bmuted\b/);
  expect(await ringOf(page, "audioCallMine")).toBe(0);
  await expect(page.locator("#audioCallTheirsBars")).toBeVisible();
  await page.getByRole("button", { name: "Unmute microphone" }).click();
  await expect(page.locator("#audioCallMuted")).toBeHidden();
  await expect(page.locator("#audioCallMineBars")).toBeVisible();
  // Ended: the light goes off, the time stays as it was, and nothing more is read.
  await page.getByRole("button", { name: "End call" }).click();
  expect(signal.frames).toContainEqual({ t: "end", call_id: "call-test" });
  await expect(page.locator("#audioCallStatus")).toHaveText("Call ended.");
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "ended");
  await expect(page.locator("#audioCallElapsed")).toHaveText("1:05");
  await expect(page.locator("#audioCallDot")).not.toHaveClass(/\bon\b/);
  await expect(page.locator("#audioCallMineBars")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  const reads = await page.evaluate(() => audioMock.statsCalls);
  await page.clock.runFor(20_000);
  expect(await page.evaluate(() => audioMock.statsCalls)).toBe(reads);
  await expect(page.locator("#audioCallElapsed")).toHaveText("1:05");
  // One rising tone when it connected, one falling when it ended.
  expect(await tones(page, "connected")).toBe(1);
  expect(await tones(page, "ended")).toBe(1);
});

test("a call that never connected makes no connected or ended tone", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  await expect.poll(() => tones(page, "ring")).toBe(1);
  await page.locator("#audioCallReject").click();
  await expect(page.locator("#audioCallStatus")).toHaveText("Call declined.");
  expect(await tones(page, "connected")).toBe(0);
  expect(await tones(page, "ended")).toBe(0);
});

test("what is wrong with the sound is said after five seconds and goes when it ends, in the panel and in the strip", async ({ page, request }) => {
  const { p, signal } = await connectedCall(page, request, [0.2, 0.2]);
  const warning = page.locator("#audioCallWarning");
  const holds = async (levels, packets) => {
    await page.evaluate(([levels, packets]) => {
      audioMock.levels = levels;
      if (packets === "growing") audioMock.growing = true; else { audioMock.growing = false; audioMock.packets = packets; }
    }, [levels, packets]);
    await page.clock.runFor(4_000);
  };
  await holds([0.2, 0.2], "growing");
  await expect(warning).toBeHidden();
  // The warning is a live region from the start, empty and taking no room,
  // so a sentence written into it later is announced.
  await expect(warning).toHaveAttribute("role", "status");
  expect(await warning.evaluate(element => getComputedStyle(element).display)).not.toBe("none");
  await expect(warning).toHaveText("");
  // Own microphone silent (not muted).
  await holds([0, 0.2], "growing");
  await expect(warning).toBeHidden();
  await page.clock.runFor(1_500);
  await expect(warning).toHaveText("Your microphone is silent. Check which microphone the browser uses.");
  await holds([0.2, 0.2], "growing");
  await expect(warning).toBeHidden();
  // Muted is not silent.
  await page.locator("#audioCallMute").click();
  await holds([0, 0.2], "growing");
  await page.clock.runFor(1_500);
  await expect(warning).toBeHidden();
  await page.locator("#audioCallMute").click();
  // No packets arrive: the connection.
  await holds([0.2, 0.2], 500);
  await page.clock.runFor(1_500);
  await expect(warning).toHaveText(`No sound is arriving from @${p.callee.name}.`);
  // Packets arrive, silent: their microphone.
  await holds([0.2, 0], "growing");
  await page.clock.runFor(1_500);
  await expect(warning).toHaveText(`@${p.callee.name}'s microphone is silent.`);
  // They say they muted it: their face shows it and the sentence goes.
  signal.send({ t: "peer_muted", call_id: "call-test", muted: true });
  await expect(page.locator("#audioCallTheirsMuted")).toBeVisible();
  // The warnings follow the next reading (a tenth of a second; this clock is held).
  await page.clock.runFor(500);
  await expect(warning).toBeHidden();
  signal.send({ t: "peer_muted", call_id: "call-test", muted: false });
  await expect(page.locator("#audioCallTheirsMuted")).toBeHidden();
  // Sound arrives and this browser does not play it: offered to play.
  await holds([0.2, 0.2], "growing");
  await expect(warning).toBeHidden();
  await page.evaluate(() => {
    const track = new MediaStream().getAudioTracks()[0];
    audioMock.pcs[0].ontrack({ track, streams: [] });
    $("audioCallRemote").pause();
  });
  await page.clock.runFor(5_500);
  await expect(warning).toHaveText("Sound is arriving but this browser blocked playback.");
  await expect(page.locator("#audioCallPlay")).toBeVisible();
  // A paused element is not decoded, so the level it reports is 0: that is
  // the blocked playback, not the other person's microphone.
  await holds([0.2, 0], "growing");
  await page.clock.runFor(1_500);
  await expect(warning).toHaveText("Sound is arriving but this browser blocked playback.");
  // The strip keeps the warning and the other side's bars, without the
  // faces; its controls are round buttons named as in the panel.
  await page.getByRole("button", { name: "Minimize call panel" }).click();
  const strip = page.locator("#audioCallBarHost");
  await expect(strip.locator("#audioCallWarning")).toBeVisible();
  await expect(strip.locator("#audioCallStripBars")).toBeVisible();
  await expect(strip.locator("#audioCallStripPeer")).toHaveText(`@${p.callee.name}`);
  await expect(page.locator("#audioCallMine")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  await expect(page.locator("#audioCallTitle")).toBeHidden();
  for (const name of ["Mute microphone", "Turn their sound off", "End call", "Show call panel"]) {
    const button = strip.getByRole("button", { name, exact: true });
    await expect(button).toBeVisible();
    const box = await button.boundingBox();
    expect(Math.round(box.width)).toBe(Math.round(box.height));
  }
  await expect(strip.getByRole("button", { name: "Play call audio" })).toBeVisible();
  await expect(strip.getByRole("button", { name: "Minimize call panel" })).toBeHidden();
  // Tab goes through the buttons in the order they are drawn.
  const order = await strip.evaluate(host => Array.from(host.querySelectorAll("button"))
    .filter(button => button.getClientRects().length).map(button => [button.getAttribute("aria-label") || button.textContent.trim(), button.getBoundingClientRect().x]));
  expect(order.map(([name]) => name)).toEqual(["Play call audio", "Mute microphone", "Turn their sound off", "End call", "Show call panel"]);
  expect(order.map(([, x]) => x)).toEqual([...order.map(([, x]) => x)].sort((a, b) => a - b));
  await strip.getByRole("button", { name: "Show call panel" }).click();
  await expect(page.locator("#audioCallMine")).toBeVisible();
  await page.locator("#audioCallPlay").click();
  await expect(page.locator("#audioCallPlay")).toBeHidden();
  await page.clock.runFor(1_000);
  await expect(warning).toBeHidden();
});

test("a browser that reports no levels shows no meters, but the light and the time", async ({ page, request }) => {
  await connectedCall(page, request, [null, null]);
  await page.clock.runFor(2_500);
  await expect(page.locator("#audioCallMine")).toBeVisible();
  await expect(page.locator("#audioCallMineBars")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  await expect(page.locator("#audioCallDot")).toHaveClass(/\bon\b/);
  await expect(page.locator("#audioCallElapsed")).toHaveText("0:03");
  // Nothing changes in the readings, so they slow down; the time does not.
  await page.clock.runFor(40_000);
  await expect(page.locator("#audioCallElapsed")).toHaveText("0:43");
  for (const shown of ["0:44", "0:45", "0:46"]) {
    await page.clock.runFor(1_000);
    await expect(page.locator("#audioCallElapsed")).toHaveText(shown);
  }
});

// A side the browser reports no level for is unknown, not silent: its face
// stays, with no bars, no ring and no meter for a screen reader.
for (const [levels, unknown, known] of [[[null, 0.2], "Mine", "Theirs"], [[0.2, null], "Theirs", "Mine"]]) {
  test(`a side without a reported level shows no bars and no ring (levels ${JSON.stringify(levels)})`, async ({ page, request }) => {
    await connectedCall(page, request, levels);
    await page.clock.runFor(500);
    await expect(page.locator(`#audioCall${known}Bars`)).toBeVisible();
    await expect.poll(async () => (await barsOf(page, `audioCall${known}Bars`)).word).toBe("sound");
    expect(await ringOf(page, `audioCall${known}`)).toBeGreaterThan(0);
    await expect(page.locator(`#audioCall${unknown} .avatar`)).toBeVisible();
    await expect(page.locator(`#audioCall${unknown}Bars`)).toBeHidden();
    expect(await ringOf(page, `audioCall${unknown}`)).toBe(0);
    await expect(page.getByRole("meter")).toHaveCount(1);
    if (unknown === "Theirs") {
      await page.getByRole("button", { name: "Minimize call panel" }).click();
      await expect(page.locator("#audioCallStripBars")).toBeHidden();
    }
  });
}

test("a reading that never settles does not stop the call's time or its Still there question", async ({ page, request }) => {
  await connectedCall(page, request, [0.2, 0.2]);
  await page.evaluate(() => { audioMock.hang = true; });
  await page.clock.runFor(10_000);
  await expect(page.locator("#audioCallElapsed")).toHaveText("0:11");
  const reads = await page.evaluate(() => audioMock.statsCalls);
  await page.clock.runFor(10_000);
  // Each read is given up after two seconds, and the next is made.
  expect(await page.evaluate(() => audioMock.statsCalls)).toBeGreaterThan(reads + 1);
  await expect(page.locator("#audioCallElapsed")).toHaveText("0:21");
  // Nothing is reported, so silence cannot be told: only the two-hour question.
  await page.clock.fastForward(119 * 60 * 1000);
  await page.clock.runFor(90_000);
  await expect(page.locator("#audioCallStill")).toBeVisible();
});

test("a slow read is not a reading: with every other read timing out, the warnings still come after five seconds", async ({ page, request }) => {
  const { p } = await connectedCall(page, request, [0.2, 0.2]);
  // Own microphone silent, and no packets arriving.
  await page.evaluate(() => { audioMock.levels = [0, 0.2]; audioMock.growing = false; audioMock.packets = 500; audioMock.alternate = true; });
  await page.clock.runFor(9_000);
  const warning = page.locator("#audioCallWarning");
  await expect(warning).toContainText("Your microphone is silent. Check which microphone the browser uses.");
  await expect(warning).toContainText(`No sound is arriving from @${p.callee.name}.`);
  // The bars keep the readings that were made, with no gaps for the slow ones.
  await expect(page.locator("#audioCallTheirsBars")).toBeVisible();
  await expect(page.locator("#audioCallTheirsBars i.unknown")).toHaveCount(0);
});

test("focus follows the call: fold and unfold, accept, decline, end and dismiss", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee, p.room);
  signal.send(ringing(p, true, "call-one"));
  await expect(page.locator("#audioCallAccept")).toBeVisible();
  await page.getByRole("button", { name: "Minimize call panel" }).click();
  await expect(page.getByRole("button", { name: "Show call panel" })).toBeFocused();
  await page.getByRole("button", { name: "Show call panel" }).click();
  await expect(page.getByRole("button", { name: "Minimize call panel" })).toBeFocused();
  await page.getByRole("button", { name: "Accept audio call" }).click();
  await expect(page.getByRole("button", { name: "Mute microphone" })).toBeFocused();
  // End: to the message box, never to a control that starts something.
  await page.getByRole("button", { name: "End call" }).click();
  await expect(page.locator("#audioCallStatus")).toHaveText("Call ended.");
  await expect(page.locator("#msg")).toBeFocused();
  // Dismiss: the same.
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#msg")).toBeFocused();
  // Decline: the same.
  signal.send(ringing(p, true, "call-two"));
  await page.getByRole("button", { name: "Decline" }).click();
  await expect(page.locator("#audioCallStatus")).toHaveText("Call declined.");
  await expect(page.locator("#msg")).toBeFocused();
});

test("an Enter held on End call ends the call and starts no other", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  await expect(page.locator("#audioCallStatus")).toHaveText("Ringing…");
  await page.getByRole("button", { name: "End call" }).focus();
  // The key goes down, ends the call, and repeats while it is held.
  await page.keyboard.down("Enter");
  await expect.poll(() => signal.frames.some(f => f.t === "end")).toBe(true);
  await page.keyboard.down("Enter");
  await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  await page.waitForTimeout(300);
  expect(signal.frames.filter(f => f.t === "invite")).toHaveLength(1);
  expect((await stateOfMedia(page)).requests).toBe(1);
  await expect(page.getByRole("button", { name: "Accept audio call" })).toBeHidden();
});

test("in the Lobby, a call that ends leaves focus in the message box", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee, p.room);
  await page.evaluate(() => joinRoom("lobby"));
  await expect.poll(() => page.evaluate(() => state.room)).toBe("lobby");
  // In the Lobby a member watches from the door until they take a seat.
  const seat = page.getByRole("button", { name: "Take a seat", exact: true });
  if (await seat.isVisible()) await seat.click();
  const box = page.locator("#msg");
  await expect(box).toBeEditable();
  signal.send(ringing(p, true));
  await page.getByRole("button", { name: "Decline" }).click();
  await expect(box).toBeFocused();
});

// On a phone the strip keeps what decides and what happened in words.
async function phoneStrip(page, request, who) {
  await page.setViewportSize({ width: 390, height: 844 });
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p[who]);
  await openAs(page, p[who]);
  return { p, signal };
}
test("phone strip, incoming: the status and the Accept and Decline captions are shown", async ({ page, request }) => {
  const { p, signal } = await phoneStrip(page, request, "callee");
  signal.send(ringing(p, true));
  await page.getByRole("button", { name: "Minimize call panel" }).click();
  const strip = page.locator("#audioCallBarHost");
  await expect(strip.locator("#audioCallStatus")).toBeVisible();
  await expect(strip.locator("#audioCallStatus")).toHaveText("Incoming audio call");
  await expect(strip.getByText("Accept", { exact: true })).toBeVisible();
  await expect(strip.getByText("Decline", { exact: true })).toBeVisible();
  for (const name of ["Accept audio call", "Decline"]) await expect(strip.getByRole("button", { name, exact: true })).toBeInViewport();
  await page.screenshot({ path: test.info().outputPath("phone-strip-incoming.png") });
  await strip.getByRole("button", { name: "Decline" }).click();
  // Ended, still in the strip: why it ended is said.
  await expect(strip.locator("#audioCallStatus")).toBeVisible();
  await expect(strip.locator("#audioCallStatus")).toHaveText("Call declined.");
});

test("phone strip, ended and live: the reason stays in view; while live the status is still read out", async ({ page, request }) => {
  const { p, signal } = await phoneStrip(page, request, "caller");
  await page.evaluate(room => joinRoom(room), p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs[0].connected());
  await page.getByRole("button", { name: "Minimize call panel" }).click();
  const status = page.locator("#audioCallBarHost #audioCallStatus");
  // Live: the light, the name, the time and the bars carry it; the words are
  // there for a screen reader, not drawn.
  await expect(status).toHaveText("Connected");
  expect(await status.evaluate(element => getComputedStyle(element).display)).not.toBe("none");
  await expect(page.locator("#audioCallBarHost #audioCallElapsed")).toBeVisible();
  signal.send({ t: "ended", call_id: "call-test", reason: "disconnected" });
  await expect(status).toBeVisible();
  await expect(status).toHaveText("The call connection was lost. Start a new call when ready.");
  await expect(page.getByRole("button", { name: "Dismiss" })).toBeInViewport();
  await page.screenshot({ path: test.info().outputPath("phone-strip-ended.png") });
});

test("on a phone, Call information is a full-size touch target", async ({ page, request }) => {
  const { p, signal } = await phoneStrip(page, request, "callee");
  signal.send(ringing(p, true));
  const summary = page.getByText("Call information", { exact: true });
  expect((await summary.boundingBox()).height).toBeGreaterThanOrEqual(44);
  await page.locator("#audioCallReject").click();
});

test("a remote stream that has no audio track yet is not played empty: the track itself is", async ({ page, request }) => {
  await connectedCall(page, request, [0.2, 0.2]);
  expect(await page.evaluate(() => {
    const track = new MediaStream().getAudioTracks()[0];
    audioMock.pcs[0].ontrack({ track, streams: [new MediaStream([])] });
    return $("audioCallRemote").srcObject.getAudioTracks().map(one => one === track);
  })).toEqual([true]);
});

test("unsupported incoming audio remains rejectable without requesting a microphone", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page, { unsupported: true });
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallAccept")).toBeDisabled();
  await expect(page.locator("#audioCallSupport")).toContainText("WebRTC audio support");
  await page.locator("#audioCallReject").click();
  expect((await stateOfMedia(page)).requests).toBe(0);
});

// What a person needs now is in view; the explanation is one click away.
const ABOUT = [
  "Only the two people in this Birebir join the audio.",
  "Loca creates no recording or transcription of a call.",
  "With browser notifications allowed, an incoming call is announced",
  "The call stays visible while you browse.",
];
test("the explanation is closed under Call information; a Building without a relay says so in view", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  const about = page.locator("#audioCallAbout");
  await expect(about).toBeVisible();
  await expect(about).toHaveJSProperty("open", false);
  for (const text of ABOUT) await expect(about.getByText(text)).toBeHidden();
  await expect(page.locator("#audioCallDirect")).toHaveText("Direct connection only: this Building has no relay configured. Calls between different networks may fail.");
  await expect(page.locator("#audioCallDirect")).toBeVisible();
  await about.locator("summary").click();
  for (const text of ABOUT) await expect(about.getByText(text)).toBeVisible();
  await expect(about.locator("#audioCallConnectivity")).toBeHidden();
  await page.locator("#audioCallReject").click();
});

test("with a relay, the relay sentence is the fifth text under Call information", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee, "relay");
  await openAs(page, p.callee);
  signal.send(ringing(p, true));
  const about = page.locator("#audioCallAbout");
  await expect(about).toHaveJSProperty("open", false);
  await expect(page.locator("#audioCallDirect")).toBeHidden();
  await about.locator("summary").click();
  for (const text of [...ABOUT, "This Building has a relay: calls also connect between networks that have no direct path."]) {
    await expect(about.getByText(text)).toBeVisible();
  }
  await page.locator("#audioCallReject").click();
});

test("real WebRTC connects two browsers using fake audio devices, stays across navigation, and ends both sides", async ({ browser, request }) => {
  test.setTimeout(90000);
  test.skip(!process.env.LOCA_AUDIO_REAL_PEER, "Run with LOCA_AUDIO_REAL_PEER=1 and Chromium fake audio devices for actual loopback WebRTC.");
  const p = await pair(request);
  const aContext = await browser.newContext(), bContext = await browser.newContext();
  for (const context of [aContext, bContext]) await context.addInitScript(() => {
    window.audioRealPeers = [];
    const Peer = window.RTCPeerConnection;
    window.RTCPeerConnection = class extends Peer { constructor(config) { super(config); audioRealPeers.push(this); } };
  });
  await aContext.grantPermissions(["microphone"]); await bContext.grantPermissions(["microphone"]);
  const a = await aContext.newPage(), b = await bContext.newPage();
  // The bars, read below, are the meter with reduced motion.
  for (const page of [a, b]) await page.emulateMedia({ reducedMotion: "reduce" });
  await openAs(a, p.caller, p.room);
  await openAs(b, p.callee);
  await expect(a.locator("#audioCallBtn")).toBeEnabled();
  await a.locator("#audioCallBtn").click();
  await expect(b.locator("#audioCallAccept")).toBeVisible();
  expect(await b.evaluate(() => state.room)).toBe("lobby");
  await b.locator("#audioCallAccept").click();
  await expect(a.locator("#audioCallStatus")).toHaveText("Connected", { timeout: 30000 });
  await expect(b.locator("#audioCallStatus")).toHaveText("Connected", { timeout: 30000 });
  await expect.poll(() => a.evaluate(() => $("audioCallRemote").srcObject?.getAudioTracks().length || 0)).toBe(1);
  await expect.poll(() => b.evaluate(() => $("audioCallRemote").srcObject?.getAudioTracks().length || 0)).toBe(1);
  for (const page of [a, b]) await expect.poll(() => page.evaluate(async () => {
    const stats = await audioRealPeers[0].getStats();
    return Array.from(stats.values()).filter(r => r.type === "inbound-rtp" && r.kind === "audio")
      .reduce((sum, r) => sum + (r.packetsReceived || 0), 0);
  }), { timeout: 30000 }).toBeGreaterThan(0);
  // Chromium's fake microphone beeps: the other side's bars rise above silence.
  for (const page of [a, b]) await expect.poll(() => barsOf(page, "audioCallTheirsBars").then(bars => Math.max(...bars.heights)), { timeout: 15000 }).toBeGreaterThan(0);
  await a.evaluate(() => joinRoom("lobby"));
  await expect(a.locator("#audioCallStatus")).toHaveText("Connected");
  await a.locator("#audioCallMute").click();
  await expect(a.locator("#audioCallMute")).toHaveAttribute("aria-pressed", "true");
  await a.locator("#audioCallEnd").click();
  await expect(b.locator("#audioCallStatus")).toHaveText("Call ended.");
  expect(await a.evaluate(() => $("audioCallRemote").srcObject)).toBeNull();
  expect(await b.evaluate(() => $("audioCallRemote").srcObject)).toBeNull();
  await aContext.close(); await bContext.close();
});

// A call with sound in it, as the caller sees it: the microphone and what
// arrives carry a tone, and the page's own clock runs (the trace is drawn
// every frame). `levels`: what getStats reports, if anything.
async function liveCall(page, request, { reduced = false, levels = [null, null], micLevel = 0.3, remoteLevel = 0.3 } = {}) {
  const p = await pair(request);
  if (reduced) await page.emulateMedia({ reducedMotion: "reduce" });
  await mockMedia(page, { voice: true });
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.evaluate(([levels, micLevel]) => { audioMock.levels = levels; audioMock.micLevel = micLevel; }, [levels, micLevel]);
  await page.locator("#audioCallBtn").click();
  // Pressing Call is answered at once, before the server: "Calling…", the
  // other face pulsing, the call travelling from you between the faces.
  await expect(page.locator("#audioCallStatus")).toHaveText("Calling…");
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "calling");
  await expect(page.locator("#audioCallLink")).toHaveAttribute("data-way", "out");
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  await expect(page.locator("#audioCallStatus")).toHaveText("Ringing…");
  await expect(page.locator("#audioCallBtn")).toHaveClass(/\bringing\b/);
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(level => { audioMock.pcs[0].connected(); audioMock.remote(level); }, remoteLevel);
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  await expect(page.locator("#audioCallBtn")).not.toHaveClass(/\bringing\b/);
  return { p, signal };
}
const traceOf = (page, id) => page.locator(`#${id}`).getAttribute("data-flat");

test("connected, the live trace under each face moves with what is measured on the streams, though the browser reports no level", async ({ page, request }) => {
  const { p, signal } = await liveCall(page, request);
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "live");
  // The server is told once that the audio connected: the call's line
  // measures from here, as the panel's time does.
  await expect.poll(() => signal.frames.filter(f => f.t === "connected")).toEqual([{ t: "connected", call_id: "call-test" }]);
  await expect(page.locator("#audioCallElapsed")).toHaveText(/^0:0\d$/);
  for (const id of ["audioCallMineWave", "audioCallTheirsWave"]) {
    await expect(page.locator(`#${id}`)).toBeVisible();
    await expect.poll(() => traceOf(page, id)).toBe("false");
  }
  await expect(page.locator("#audioCallTheirsWave")).toHaveAttribute("aria-label", `@${p.callee.name}'s sound`);
  await expect(page.locator("#audioCallMineBars")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  // The speaking ring follows the same measured level.
  await expect.poll(() => ringOf(page, "audioCallTheirs")).toBeGreaterThan(0);
  await expect.poll(() => ringOf(page, "audioCallMine")).toBeGreaterThan(0);
  // Muted: your trace gives way to the muted mark; a flat line would read
  // as silence. Theirs goes on.
  await page.getByRole("button", { name: "Mute microphone" }).click();
  await expect(page.locator("#audioCallMineWave")).toBeHidden();
  await expect(page.locator("#audioCallMuted")).toBeVisible();
  await expect(page.locator("#audioCallTheirsWave")).toBeVisible();
  await page.getByRole("button", { name: "Unmute microphone" }).click();
  await expect(page.locator("#audioCallMineWave")).toBeVisible();
  // Minimized, the pill keeps a small trace of the other person.
  await page.getByRole("button", { name: "Minimize call panel" }).click();
  await expect(page.locator("#audioCallBarHost #audioCallStripWave")).toBeVisible();
  await expect.poll(() => traceOf(page, "audioCallStripWave")).toBe("false");
  await expect(page.locator("#audioCallBarHost #audioCallStripBars")).toBeHidden();
  // Ended: no trace, and nothing is measured any more.
  await page.getByRole("button", { name: "End call" }).click();
  expect(signal.frames).toContainEqual({ t: "end", call_id: "call-test" });
  for (const id of ["audioCallMineWave", "audioCallTheirsWave", "audioCallStripWave"]) await expect(page.locator(`#${id}`)).toBeHidden();
  expect(await page.evaluate(() => audioMock.tracks.filter(t => t.readyState === "live" && t.kind === "audio").length)).toBeLessThanOrEqual(1);
});

test("with reduced motion the five bars stand in for the trace, from the same measured level", async ({ page, request }) => {
  await liveCall(page, request, { reduced: true });
  await expect(page.locator("#audioCallMineBars")).toBeVisible();
  await expect(page.locator("#audioCallTheirsBars")).toBeVisible();
  await expect(page.locator("#audioCallMineWave")).toBeHidden();
  await expect(page.locator("#audioCallTheirsWave")).toBeHidden();
  await expect.poll(async () => (await barsOf(page, "audioCallTheirsBars")).word).not.toBe("silent");
  await page.getByRole("button", { name: "End call" }).click();
});

test("the call follows the person: the pill stays at the top right on every screen, and a press on it opens the Birebir with the panel", async ({ page, request }) => {
  const { p } = await liveCall(page, request);
  const pill = page.locator("#audioCallBarHost #audioCallPanel");
  const atTopRight = async () => {
    await expect(pill).toBeVisible();
    await expect(pill).toBeInViewport();
    const box = await pill.boundingBox();
    const width = page.viewportSize().width;
    expect(box.x + box.width).toBeGreaterThan(width - 40);
    expect(box.y).toBeLessThan(60);
    await expect(pill.locator("#audioCallStripPeer")).toHaveText(`@${p.callee.name}`);
    await expect(pill.locator("#audioCallElapsed")).toBeVisible();
    await expect(pill.locator("#audioCallStripWave")).toBeVisible();
  };
  // Another loca: the panel folds into the pill.
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await atTopRight();
  // The Loca Overview and People.
  await page.evaluate(() => openOverview());
  await expect(page.locator("#homePanel")).toBeVisible();
  await atTopRight();
  await page.evaluate(() => switchTab("people"));
  await atTopRight();
  // A press on the pill: the Birebir, and the panel, in one step.
  await pill.locator("#audioCallLine").click();
  await expect.poll(() => page.evaluate(() => [state.room, state.tab])).toEqual([p.room, "chat"]);
  await expect(page.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  await expect(page.locator("#audioCallMine")).toBeVisible();
  // Show call panel does the same from another loca, for the keyboard.
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await page.getByRole("button", { name: "Show call panel" }).press("Enter");
  await expect.poll(() => page.evaluate(() => state.room)).toBe(p.room);
  await expect(page.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  await page.getByRole("button", { name: "End call" }).click();
});

test("an attempt that ended without connecting closes by itself after eight seconds; a pointer or the focus in it holds it", async ({ page, request }) => {
  const p = await pair(request);
  await page.clock.install();
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  // The page's time moves only when the test moves it: a running clock let
  // a loaded machine's slow steps count toward the eight seconds.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 5000));
  const panel = page.locator("#audioCallPanel");
  const attempt = async code => {
    const invites = signal.frames.filter(f => f.t === "invite").length;
    await page.locator("#audioCallBtn").click();
    await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(invites + 1);
    signal.send({ t: "error", code });
    await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "ended");
    await page.mouse.move(5, 300);
  };
  // Busy: the sentence, the ✕, then gone.
  await attempt("busy");
  await expect(page.locator("#audioCallStatus")).toHaveText("The other person is already on a call.");
  await expect(page.getByRole("button", { name: "Dismiss" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Minimize call panel" })).toBeHidden();
  await page.clock.runFor(7_800);
  await expect(panel).toBeVisible();
  await page.clock.runFor(400);
  await expect(panel).toBeHidden();
  // Not reachable, with the pointer over it for a while: the time waits.
  await page.clock.runFor(3_000); // past the two-second spacing of invites
  await attempt("offline");
  await page.clock.runFor(3_000);
  await page.locator("#audioCallStatus").hover();
  await page.clock.runFor(20_000);
  await expect(panel).toBeVisible();
  await page.mouse.move(5, 300);
  await page.clock.runFor(4_800);
  await expect(panel).toBeVisible();
  await page.clock.runFor(400);
  await expect(panel).toBeHidden();
  // The focus in it holds it too; ✕ closes it at once.
  await page.clock.runFor(3_000);
  await attempt("busy");
  await page.getByRole("button", { name: "Dismiss" }).focus();
  await page.clock.runFor(20_000);
  await expect(panel).toBeVisible();
  await page.getByRole("button", { name: "Dismiss" }).press("Enter");
  await expect(panel).toBeHidden();
  // A call that was connected stays until it is dismissed.
  await page.clock.runFor(3_000);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(4);
  signal.send(ringing(p));
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  signal.send({ t: "ended", call_id: "call-test", reason: "ended" });
  await expect(page.locator("#audioCallStatus")).toHaveText("Call ended.");
  await page.mouse.move(5, 300);
  await page.clock.runFor(20_000);
  await expect(panel).toBeVisible();
});

test("a pointer that leaves the panel before the browser has drawn it under it does not hold it", async ({ page, request }) => {
  const p = await pair(request);
  await page.clock.install();
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 5000));
  // The browser tells enter and leave from what it has drawn: gone before
  // the first drawing, the pointer gets neither.
  await page.evaluate(() => {
    for (const type of ["pointerenter", "pointerleave"]) window.addEventListener(type, event => {
      if (event.target.id === "audioCallPanel") event.stopImmediatePropagation();
    }, true);
  });
  const panel = page.locator("#audioCallPanel");
  const button = await page.locator("#audioCallBtn").boundingBox();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(1);
  // The panel opened over the button, under the pointer.
  const box = await panel.boundingBox();
  expect(button.x + button.width / 2).toBeGreaterThan(box.x);
  expect(button.y + button.height / 2).toBeGreaterThan(box.y);
  signal.send({ t: "error", code: "busy" });
  await expect(panel).toHaveAttribute("data-stage", "ended");
  // Resting there it holds the panel; the move away lets it go.
  await page.clock.runFor(20_000);
  await expect(panel).toBeVisible();
  await page.mouse.move(5, 300);
  await page.clock.runFor(7_800);
  await expect(panel).toBeVisible();
  await page.clock.runFor(400);
  await expect(panel).toBeHidden();
});

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 800 } });
  test("the finger that pressed Call does not hold the panel that opened under it", async ({ page, request }) => {
    const p = await pair(request);
    await page.clock.install();
    await mockMedia(page);
    const signal = await mockSignaling(page, p.caller);
    await openAs(page, p.caller, p.room);
    await page.clock.pauseAt(await page.evaluate(() => Date.now() + 5000));
    const panel = page.locator("#audioCallPanel");
    const button = await page.locator("#audioCallBtn").boundingBox();
    await page.locator("#audioCallBtn").tap();
    await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(1);
    const box = await panel.boundingBox();
    expect(button.x + button.width / 2).toBeGreaterThan(box.x);
    expect(button.y + button.height / 2).toBeGreaterThan(box.y);
    signal.send({ t: "error", code: "busy" });
    await expect(panel).toHaveAttribute("data-stage", "ended");
    await page.clock.runFor(7_800);
    await expect(panel).toBeVisible();
    await page.clock.runFor(400);
    await expect(panel).toBeHidden();
  });
});

test("a person card offers Message and Call: Call opens the Birebir and calls, Message lands in it with the box focused", async ({ page, request }) => {
  const p = await pair(request);
  const third = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, "lobby");
  await callChannelReady(page);
  const actions = page.locator("#personCardActions button");
  // One's own card has neither.
  await openCard(page, p.caller);
  await expect(actions).toHaveCount(0);
  await page.locator("#personCardClose").click();
  // Another person: both, Call ready.
  await openCard(page, p.callee);
  await expect(actions).toHaveText(["Message", "Call"]);
  await expect(page.getByRole("button", { name: `Call ${p.callee.name}` })).toBeEnabled();
  await page.getByRole("button", { name: `Call ${p.callee.name}` }).click();
  await expect(page.locator("#personCard")).toBeHidden();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(p.room);
  await expect.poll(() => signal.frames.filter(f => f.t === "invite")).toEqual([{ t: "invite", room: p.room }]);
  await expect(page.locator("#audioCallStatus")).toHaveText("Calling…");
  signal.send(ringing(p));
  // While it is on: their card returns to it; anyone else's says another call is open.
  await openCard(page, p.callee);
  await expect(actions.nth(1)).toHaveText("Return to call");
  await page.locator("#personCardClose").click();
  await openCard(page, third.callee);
  await expect(actions.nth(1)).toHaveText("On another call");
  await expect(actions.nth(1)).toBeDisabled();
  await expect(actions.nth(1)).toHaveAttribute("title", "An audio call is already open.");
  await page.locator("#personCardClose").click();
  await page.locator("#audioCallEnd").click();
  // Message: the Birebir, ready to type in.
  await page.evaluate(() => joinRoom("lobby"));
  await expect.poll(() => page.evaluate(() => state.room)).toBe("lobby");
  await openCard(page, p.callee);
  await page.getByRole("button", { name: `Message ${p.callee.name}` }).click();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(p.room);
  await expect(page.locator("#msg")).toBeFocused();
  expect(signal.frames.filter(f => f.t === "invite")).toHaveLength(1);
});

test("silence on both sides is a calm row of dots under each face, measured, not unknown", async ({ page, request }) => {
  await liveCall(page, request, { micLevel: 0, remoteLevel: 0 });
  for (const id of ["audioCallMineWave", "audioCallTheirsWave"]) {
    await expect(page.locator(`#${id}`)).toBeVisible();
    await expect.poll(() => traceOf(page, id)).toBe("true");
  }
  await page.waitForTimeout(800);
  for (const id of ["audioCallMineWave", "audioCallTheirsWave"]) expect(await traceOf(page, id)).toBe("true");
  await expect(page.locator("#audioCallTheirsWave")).toHaveAttribute("aria-valuetext", "silent");
  await page.getByRole("button", { name: "End call" }).click();
});

test("an ended attempt moved from under a resting pointer is not held by it: it closes on time", async ({ page, request }) => {
  const p = await pair(request);
  await page.clock.install();
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send({ t: "error", code: "busy" });
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "ended");
  // The pointer rests on the panel: held.
  await page.locator("#audioCallStatus").hover();
  await page.clock.runFor(10_000);
  await expect(page.locator("#audioCallPanel")).toBeVisible();
  // Another loca folds it into the pill, away from the pointer, which does
  // not move: the hold is asked again, and the time runs.
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#audioCallBarHost #audioCallPanel")).toBeVisible();
  await page.clock.runFor(8_200);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("Call on a card rings only the person on it: a Birebir the server refuses sends no invite to the one left open", async ({ page, request }) => {
  const p = await pair(request);
  const other = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  // In the Birebir with one person, then on People with the other's card.
  await openAs(page, p.caller, p.room);
  await page.route("**/birebirs", route => (route.request().method() === "POST"
    ? route.fulfill({ status: 403, body: "you share no table with them" }) : route.continue()));
  await page.evaluate(() => switchTab("people"));
  await callChannelReady(page);
  await openCard(page, other.callee);
  await page.getByRole("button", { name: `Call ${other.callee.name}` }).click();
  // The refusal has been read and said (openDm's line) before anything
  // more could be sent.
  await expect(page.locator("#feed .sysline", { hasText: `could not open a conversation with ${other.callee.name}` })).toHaveCount(1);
  await expect(page.locator("#personCard")).toBeHidden();
  expect(signal.frames.filter(f => f.t === "invite")).toEqual([]);
  expect((await stateOfMedia(page)).requests).toBe(0);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("Call on a card for a read-only Birebir is disabled and says why, as the header's phone does", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await mockSignaling(page, p.caller);
  // The other side has left (or is suspended): the server marks it read-only.
  await page.route("**/birebirs", async route => {
    if (route.request().method() !== "GET") { await route.continue(); return; }
    const response = await route.fetch();
    const list = await response.json();
    for (const b of list) if (b.peer_principal === p.callee.id) b.read_only = true;
    await route.fulfill({ response, json: list });
  });
  await openAs(page, p.caller, "lobby");
  // A read-only Birebir does not vouch for the person (profile.js); a
  // Smaster finds them in the Building's list, as on People.
  await page.evaluate(() => fetchGroups(false));
  await callChannelReady(page);
  await openCard(page, p.callee);
  const call = page.locator("#personCardActions [data-card-action='call']");
  await expect(call).toBeDisabled();
  await expect(call).toHaveAttribute("title", "This conversation is read-only.");
});

test("a card opened before the call channel is ready offers Call as soon as it is", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller, "direct-only", { holdReady: true });
  await openAs(page, p.caller, "lobby");
  await expect.poll(() => signal.connections.length).toBe(1);
  await openCard(page, p.callee);
  const actions = page.locator("#personCardActions button");
  await expect(actions).toHaveText(["Message"]);
  signal.ready();
  await expect(actions).toHaveText(["Message", "Call"]);
  await expect(page.getByRole("button", { name: `Call ${p.callee.name}` })).toBeEnabled();
});

// Connected, as far as the panel can tell: ringing, accepted, offered,
// answered and the peer connection connected.
async function connect(page, signal, p, id = "call-test") {
  signal.send(ringing(p, false, id));
  signal.send({ t: "accepted", call_id: id, room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer" && f.call_id === id)).toBe(true);
  signal.send({ t: "answer", call_id: id, sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
}
const invites = signal => signal.frames.filter(f => f.t === "invite");

test("an ended call offers Call again: it rings the same person, from the panel or the pill; not where the call cannot be", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  const again = page.getByRole("button", { name: "Call again" });
  // Nothing to call again before a call, nor while one is on.
  await expect(again).toBeHidden();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => invites(signal).length).toBe(1);
  await expect(again).toBeHidden();
  // Busy: the reason, and Call again beside it, which calls them once more.
  signal.send({ t: "error", code: "busy" });
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "ended");
  await expect(again).toBeVisible();
  await expect(again).toBeEnabled();
  await again.click();
  await expect.poll(() => invites(signal).length).toBe(2);
  expect(invites(signal)[1]).toEqual({ t: "invite", room: p.room });
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "calling");
  await expect(again).toBeHidden();
  // A conversation that does not allow the call (the server's
  // `unavailable`, hub/audio.rs audio_invite): no Call again.
  signal.send({ t: "error", code: "unavailable" });
  await expect(page.locator("#audioCallStatus")).toHaveText("This conversation does not allow an audio call.");
  await expect(again).toBeHidden();
  await page.getByRole("button", { name: "Dismiss" }).click();
  // A call that connected and ended, seen from another loca in the pill:
  // Call again opens their Birebir with the panel and calls from there.
  // The phone pressed from Files brings their Messages beside the call.
  await page.evaluate(() => switchTab("files"));
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => page.evaluate(() => state.tab)).toBe("chat");
  await expect.poll(() => invites(signal).length).toBe(3);
  await connect(page, signal, p, "call-two");
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#audioCallPanel")).toHaveClass(/minimized/);
  signal.send({ t: "ended", call_id: "call-two", reason: "ended" });
  await expect(page.locator("#audioCallStatus")).toHaveText("Call ended.");
  await expect(again).toBeVisible();
  await again.click();
  await expect.poll(() => invites(signal).length).toBe(4);
  expect(await page.evaluate(() => state.room)).toBe(p.room);
  await expect(page.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  // A press that started the call leaves no focus on End: a held Enter
  // must not end it.
  await expect(page.locator("#audioCallEnd")).not.toBeFocused();
  // Taken on another device: nothing to call again.
  signal.send(ringing(p, false, "call-three"));
  signal.send({ t: "ended", call_id: "call-three", reason: "answered_elsewhere" });
  await expect(page.locator("#audioCallStatus")).toHaveText("This call was answered on another device.");
  await expect(again).toBeHidden();
});

test("a missed incoming call offers Call back, which calls the caller; it waits while the call channel is down", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee, p.room);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "incoming");
  await expect(page.getByRole("button", { name: "Call back" })).toBeHidden();
  signal.send({ t: "ended", call_id: "call-test", reason: "timeout" });
  const back = page.getByRole("button", { name: "Call back" });
  await expect(back).toBeVisible();
  await expect(page.locator("#audioCallAgainCaption")).toHaveText("Call back");
  await back.click();
  await expect.poll(() => invites(signal).length).toBe(1);
  expect(invites(signal)[0]).toEqual({ t: "invite", room: p.room });
  // The channel closes while ending: Call back is there but waits for it.
  signal.send({ t: "error", code: "offline" });
  await expect(page.getByRole("button", { name: "Call again" })).toBeEnabled();
  await signal.connections.at(-1).close();
  await expect(page.getByRole("button", { name: "Call again" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Call again" })).toHaveAttribute("title", "Connecting to the audio call service…");
  // Back (the channel is opened again by itself): it can call.
  await expect(page.getByRole("button", { name: "Call again" })).toBeEnabled({ timeout: 10000 });
});

test("their sound can be turned off and on during a call, on this side only, and is on again for the next call", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  const hear = page.locator("#audioCallHear");
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => invites(signal).length).toBe(1);
  // Ringing, there is nothing to hear yet.
  signal.send(ringing(p));
  await expect(page.locator("#audioCallStatus")).toHaveText("Ringing…");
  await expect(hear).toBeHidden();
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(hear).toBeVisible();
  await expect(hear).toHaveAttribute("aria-pressed", "false");
  await expect(hear).toHaveAccessibleName("Turn their sound off");
  // Each key says what it does under it in the panel; the pill keeps them round.
  await expect(page.locator("#audioCallMuteCaption")).toHaveText("Mute");
  await expect(page.locator("#audioCallHearCaption")).toHaveText("Their sound");
  await expect(page.locator("#audioCallEndCaption")).toHaveText("End");
  await page.getByRole("button", { name: "Minimize call panel" }).click();
  await expect(page.locator("#audioCallMuteCaption")).toBeHidden();
  await expect(page.locator("#audioCallEndCaption")).toBeHidden();
  await page.getByRole("button", { name: "Show call panel" }).click();
  const sent = signal.frames.length;
  await hear.click();
  expect(await page.evaluate(() => $("audioCallRemote").muted)).toBe(true);
  await expect(hear).toHaveAttribute("aria-pressed", "true");
  await expect(hear).toHaveAccessibleName("Turn their sound on");
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected · their sound is off");
  await page.locator("#audioCallMute").click();
  await expect(page.locator("#audioCallMuteCaption")).toHaveText("Unmute");
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected · your microphone is muted · their sound is off");
  // Nobody is told of their sound: no frame leaves this page for it (your
  // own mute is told, as "mute"), and your microphone follows only its key.
  await page.locator("#audioCallMute").click();
  expect(await page.evaluate(() => audioMock.tracks[0].enabled)).toBe(true);
  expect(signal.frames.slice(sent).map(f => f.t)).toEqual(["mute", "mute"]);
  await hear.click();
  expect(await page.evaluate(() => $("audioCallRemote").muted)).toBe(false);
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  // Off when the call ends: the next call is heard.
  await hear.click();
  await page.locator("#audioCallEnd").click();
  expect(await page.evaluate(() => $("audioCallRemote").muted)).toBe(false);
});

test("your mute is told to the other side, once accepted if you muted while it rang; theirs shows on their face", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  const mutes = () => signal.frames.filter(f => f.t === "mute");
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => invites(signal).length).toBe(1);
  signal.send(ringing(p));
  await expect(page.locator("#audioCallStatus")).toHaveText("Ringing…");
  // Muted while it rings: said, and said again once they are in the call.
  await page.locator("#audioCallMute").click();
  await expect.poll(mutes).toEqual([{ t: "mute", call_id: "call-test", muted: true }]);
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true });
  await expect.poll(() => mutes().length).toBe(2);
  expect(mutes()[1]).toEqual({ t: "mute", call_id: "call-test", muted: true });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await page.locator("#audioCallMute").click();
  await expect.poll(() => mutes().at(-1)).toEqual({ t: "mute", call_id: "call-test", muted: false });
  // Theirs: the mark under their face, as yours is under yours.
  await expect(page.locator("#audioCallTheirsMuted")).toBeHidden();
  signal.send({ t: "peer_muted", call_id: "call-test", muted: true });
  await expect(page.locator("#audioCallTheirsMuted")).toBeVisible();
  await expect(page.locator("#audioCallTheirsMuted")).toHaveText("muted");
  await expect(page.locator("#audioCallTheirs")).toHaveClass(/muted/);
  // Another call's frame changes nothing here.
  signal.send({ t: "peer_muted", call_id: "call-other", muted: false });
  await page.waitForTimeout(200);
  await expect(page.locator("#audioCallTheirsMuted")).toBeVisible();
  await page.locator("#audioCallEnd").click();
});

// The browser's word on the microphone permission, as a reload finds it.
async function micPermission(page, state) {
  await page.addInitScript(state => {
    Object.defineProperty(navigator, "permissions", { configurable: true, value: { query: async () => ({ state }) } });
  }, state);
}
// A call this page placed, answered with a rejoin key and connected.
async function keyedCall(page, signal, p) {
  const from = signal.frames.length;
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.slice(from).some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true, resume: "key-one" });
  await expect.poll(() => signal.frames.slice(from).some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
}

test("a reload during a connected call takes it back: no End, the tab's key rejoins, the time and the mute go on", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await micPermission(page, "granted");
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await keyedCall(page, signal, p);
  await page.locator("#audioCallMute").click();
  const before = signal.frames.length;
  await page.reload();
  // The page went without hanging up; the new one asks for its call back.
  await expect.poll(() => signal.frames.slice(before).find(f => f.t === "rejoin")).toEqual({ t: "rejoin", call_id: "call-test", resume: "key-one" });
  expect(signal.frames.slice(before).some(f => f.t === "end")).toBe(false);
  await expect(page.locator("#audioCallStatus")).toHaveText("Rejoining the call…");
  // The server gives both sides the call again, as it stands.
  const after = signal.frames.length;
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true, resume: "key-two",
    rejoined: { elapsed_ms: 65000, muted: true, peer_muted: true } });
  await expect.poll(() => signal.frames.slice(after).some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected · your microphone is muted");
  await expect(page.locator("#audioCallElapsed")).toHaveText(/^1:0\d$/);
  await expect(page.locator("#audioCallTheirsMuted")).toBeVisible();
  expect(await page.evaluate(() => audioMock.tracks.at(-1).enabled)).toBe(false);
  // Not a new call: no second `connected`, and no connected tone.
  expect(signal.frames.slice(after).some(f => f.t === "connected")).toBe(false);
  expect(await tones(page, "connected")).toBe(0);
  // A second reload in this tab finds nothing kept from the first.
  expect(await page.evaluate(() => sessionStorage.getItem("loca-call-resume"))).toBeNull();
});

test("without a kept microphone permission the reloaded page asks first: Rejoin, or Leave; a call that ended meanwhile says so", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await micPermission(page, "prompt");
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await keyedCall(page, signal, p);
  let before = signal.frames.length;
  await page.reload();
  const accept = page.locator("#audioCallAccept"), reject = page.locator("#audioCallReject");
  await expect(accept).toBeVisible();
  // Reloaded again before choosing: the call is still this tab's to take back.
  await page.reload();
  await expect(accept).toBeVisible();
  await expect(accept).toHaveAttribute("aria-label", "Rejoin the call");
  await expect(accept.locator(".audio-call-caption")).toHaveText("Rejoin");
  await expect(reject.locator(".audio-call-caption")).toHaveText("Leave");
  await expect(page.locator("#audioCallStatus")).toHaveText("This page was reloaded during the call.");
  await page.waitForTimeout(300);
  expect(signal.frames.slice(before).some(f => f.t === "rejoin")).toBe(false);
  expect((await stateOfMedia(page)).requests).toBe(0);
  await page.evaluate(() => { joinRoom("lobby"); switchTab("people"); });
  await accept.click();
  await expect.poll(() => signal.frames.slice(before).some(f => f.t === "rejoin")).toBe(true);
  // Rejoin is an answer too: the call's Messages open beside it.
  await expect.poll(() => page.evaluate(() => [state.room, state.tab])).toEqual([p.room, "chat"]);
  // The other side ended it while this page was away.
  signal.send({ t: "error", code: "forbidden_call", message: "This call is unavailable to this connection.", call_id: "call-test" });
  await expect(page.locator("#audioCallStatus")).toHaveText("The call ended while this page was away.");
  expect((await stateOfMedia(page)).live).toBe(0);
  // Leave: the call is put down here; nothing is sent for it.
  await page.locator("#audioCallDismiss").click();
  await page.evaluate(async room => { await fetchDms(); joinRoom(room); }, p.room);
  await keyedCall(page, signal, p);
  before = signal.frames.length;
  await page.reload();
  await expect(reject).toBeVisible();
  await reject.click();
  await expect(page.locator("#audioCallAccept")).toBeHidden();
  // Leave ends the call for the other side at once, with this tab's key.
  await expect.poll(() => signal.frames.slice(before).filter(f => f.call_id === "call-test"))
    .toEqual([{ t: "end", call_id: "call-test", resume: "key-one" }]);
});

test("a call channel that drops without a reload keeps the call: it rejoins when the channel is back", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await micPermission(page, "granted");
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await keyedCall(page, signal, p);
  const before = signal.frames.length, channels = signal.connections.length;
  await signal.connections.at(-1).close();
  await expect(page.locator("#audioCallStatus")).toHaveText("The connection dropped. Rejoining the call…");
  // The channel comes back by itself and the call is asked for again.
  await expect.poll(() => signal.connections.length, { timeout: 10000 }).toBe(channels + 1);
  await expect.poll(() => signal.frames.slice(before).find(f => f.t === "rejoin")).toEqual({ t: "rejoin", call_id: "call-test", resume: "key-one" });
  expect(signal.frames.slice(before).some(f => f.t === "end")).toBe(false);
});

// Dismissed while the channel was down, the call was put down here only:
// the server held it, and the other side waited out the whole hold.
test("a dropped call dismissed before its channel is back ends with its key when the channel returns", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await micPermission(page, "granted");
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await keyedCall(page, signal, p);
  const before = signal.frames.length, channels = signal.connections.length;
  await signal.connections.at(-1).close();
  await expect(page.locator("#audioCallStatus")).toHaveText("The connection dropped. Rejoining the call…");
  await page.locator("#audioCallDismiss").click();
  await expect.poll(() => signal.connections.length, { timeout: 10000 }).toBe(channels + 1);
  await expect.poll(() => signal.frames.slice(before).filter(f => f.call_id === "call-test"))
    .toEqual([{ t: "end", call_id: "call-test", resume: "key-one" }]);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("the person called reloads: their page rejoins and answers the caller's new offer", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await micPermission(page, "granted");
  const signal = await mockSignaling(page, p.callee);
  await openAs(page, p.callee, p.room);
  signal.send(ringing(p, true));
  await page.locator("#audioCallAccept").click();
  await expect.poll(() => signal.frames.some(f => f.t === "accept")).toBe(true);
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: false, resume: "callee-key" });
  signal.send({ t: "offer", call_id: "call-test", sdp: "stub-offer" });
  await expect.poll(() => signal.frames.some(f => f.t === "answer")).toBe(true);
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  const before = signal.frames.length;
  await page.reload();
  await expect.poll(() => signal.frames.slice(before).find(f => f.t === "rejoin")).toEqual({ t: "rejoin", call_id: "call-test", resume: "callee-key" });
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: false, resume: "callee-key-2",
    rejoined: { elapsed_ms: 5000, muted: false, peer_muted: false } });
  // Not the initiator: no offer of its own; it answers the caller's.
  await page.waitForTimeout(300);
  expect(signal.frames.slice(before).some(f => f.t === "offer")).toBe(false);
  signal.send({ t: "offer", call_id: "call-test", sdp: "stub-offer" });
  await expect.poll(() => signal.frames.slice(before).some(f => f.t === "answer")).toBe(true);
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
});

test("when the other side's page goes away the call waits: reconnecting, no End, then a new connection on the same call", async ({ page, request }) => {
  const p = await pair(request);
  await ownClock(page);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await keyedCall(page, signal, p);
  expect(await tones(page, "connected")).toBe(1);
  // The connection fails as their page goes; the server's word comes just after.
  await page.evaluate(() => { const pc = audioMock.pcs[0]; pc.connectionState = "failed"; pc.onconnectionstatechange(); });
  signal.send({ t: "away", call_id: "call-test", rejoin_ms: 20000 });
  await expect(page.locator("#audioCallStatus")).toHaveText(`@${p.callee.name} is reconnecting…`);
  expect(await page.evaluate(() => audioMock.pcs[0].connectionState)).toBe("closed");
  await pass(page, 3500);
  expect(signal.frames.some(f => f.t === "end")).toBe(false);
  await expect(page.locator("#audioCallElapsed")).not.toHaveText("");
  // They are back: this side offers again on a new connection.
  const after = signal.frames.length;
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true, resume: "key-two",
    rejoined: { elapsed_ms: 30000, muted: false, peer_muted: false } });
  await expect.poll(() => signal.frames.slice(after).some(f => f.t === "offer")).toBe(true);
  expect(await page.evaluate(() => audioMock.pcs.length)).toBe(2);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs.at(-1).connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  expect(await tones(page, "connected")).toBe(1);
  // Their wait ran out instead, another time: the call ends as lost.
  signal.send({ t: "away", call_id: "call-test", rejoin_ms: 20000 });
  signal.send({ t: "ended", call_id: "call-test", reason: "disconnected" });
  await expect(page.locator("#audioCallStatus")).toHaveText("The call connection was lost. Start a new call when ready.");
});

test("a reloaded page whose channel is first answered `retry` tries again and takes its call back, not ending it", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  await micPermission(page, "granted");
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await keyedCall(page, signal, p);
  const before = signal.frames.length;
  // The restarted server cannot read its store for the first two tries.
  signal.retries = 2;
  await page.reload();
  await expect.poll(() => signal.retried, { timeout: 20_000 }).toBe(2);
  await expect.poll(() => signal.frames.slice(before).find(f => f.t === "rejoin"), { timeout: 30_000 }).toEqual({ t: "rejoin", call_id: "call-test", resume: "key-one" });
  expect(signal.frames.slice(before).some(f => f.t === "end")).toBe(false);
  await expect(page.locator("#audioCallStatus")).toHaveText("Rejoining the call…");
});

test("`retry` never counts as a refusal: after eight of them, backing off to thirty seconds, the channel still opens", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  signal.retries = 8;
  await page.clock.install();
  await openAs(page, p.caller, p.room);
  // Eight `retry` answers, backing off to thirty seconds, then the channel opens.
  for (let i = 0; i < 12 && signal.connections.length === 0; i++) await page.clock.runFor(30_000);
  await expect.poll(() => signal.connections.length).toBe(1);
  expect(signal.retried).toBe(8);
});

test("a page signed in with the Building's shared key (no person behind it) never opens the call channel", async ({ page, request }) => {
  await ownClock(page);
  const name = `audio-key-${Date.now().toString(36)}`;
  const response = await request.post("/sessions", { headers: { "x-room-token": "building" }, data: { name, kind: "user" } });
  expect(response.ok(), await response.text()).toBeTruthy();
  const session = await response.json();
  const opened = [];
  page.on("websocket", ws => { if (ws.url().includes("/audio/ws")) opened.push(ws.url()); });
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
  }, { session, name });
  await page.goto("/");
  await sessionOnly(page);
  await page.evaluate(() => joinRoom("lobby"));
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await expect.poll(() => page.evaluate(() => isLocaContextReady("profile"))).toBe(true);
  expect(await page.evaluate(() => state.principalId)).toBeNull();
  await pass(page, 8000);
  expect(opened).toEqual([]);
});

test("a channel whose ready names another person is closed and given up, not tried every half minute", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  await page.clock.install();
  await openAs(page, p.caller, p.room);
  const tick = async ms => { for (let t = 0; t < ms; t += 1000) await page.clock.runFor(1000); };
  // Backing off 6 … 96 s, then the page stops.
  await tick(6 * 60_000);
  const tries = signal.connections.length;
  expect(tries).toBeGreaterThan(1);
  expect(tries).toBeLessThanOrEqual(7);
  await tick(10 * 60_000);
  expect(signal.connections.length).toBe(tries);
});

test("an invite the server could not place now (`retry`) says try again and offers Call again", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => invites(signal).length).toBe(1);
  signal.send({ t: "error", code: "retry" });
  await expect(page.locator("#audioCallStatus")).toHaveText("The call could not be placed just now. Try again.");
  const again = page.getByRole("button", { name: "Call again" });
  await expect(again).toBeVisible();
  await again.click();
  await expect.poll(() => invites(signal).length).toBe(2);
});

test("a /profile that fails at sign-in is read again by itself: without a loca switch the page gets its call channel and is rung", async ({ page, request }) => {
  const p = await pair(request);
  await mockMedia(page);
  const signal = await mockSignaling(page, p.callee);
  let failing = true, failed = 0;
  await page.route(/\/profile(\?|$)/, route => {
    if (!failing) return route.fallback();
    failed++;
    return route.fulfill({ status: 503, body: "The server could not read the profile now." });
  });
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
  }, p.callee);
  await page.goto("/");
  await sessionOnly(page);
  await page.evaluate(() => joinRoom("lobby"));
  await expect.poll(() => page.evaluate(() => isLocaContextReady("profile"))).toBe(true);
  expect(failed).toBeGreaterThan(0);
  expect(await page.evaluate(() => state.principalId)).toBeNull();
  expect(signal.connections).toHaveLength(0);
  // The store answers again; the person stays where they are.
  failing = false;
  await expect.poll(() => page.evaluate(() => state.principalId), { timeout: 15_000 }).toBe(p.callee.id);
  await expect.poll(() => signal.connections.length).toBe(1);
  signal.send(ringing(p, true));
  await expect(page.locator("#audioCallAccept")).toBeVisible();
});
