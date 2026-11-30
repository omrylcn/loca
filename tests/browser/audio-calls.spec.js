const { test, expect } = require("@playwright/test");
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
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(async room => { await fetchDms(); joinRoom(room); }, room);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(room);
  await expect.poll(() => page.evaluate(() => state.principalId)).toBe(who.id);
}
async function mockMedia(page, { unsupported = false } = {}) {
  await page.addInitScript(({ unsupported }) => {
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
    Object.defineProperty(window, "MediaStream", { configurable: true, value: Stream });
    Object.defineProperty(window, "RTCPeerConnection", { configurable: true, value: unsupported ? undefined : Peer });
    Object.defineProperty(navigator.mediaDevices, "getUserMedia", { configurable: true, value: options => {
      audioMock.requests.push(options);
      (window.requestOrder ||= []).push("microphone");
      if (audioMock.mode === "denied") return Promise.reject(Object.assign(new Error("denied"), { name: "NotAllowedError" }));
      if (audioMock.mode === "defer") return new Promise(resolve => audioMock.pending.push(() => resolve(new Stream())));
      return Promise.resolve(new Stream());
    } });
    Object.defineProperty(HTMLMediaElement.prototype, "srcObject", { configurable: true, get() { return this.__audioStream || null; }, set(value) { this.__audioStream = value; } });
    // Playing as far as the panel can tell: paused until play() succeeds.
    Object.defineProperty(HTMLMediaElement.prototype, "paused", { configurable: true, get() { return this.__paused !== false; } });
    HTMLMediaElement.prototype.play = function () { this.__paused = false; return Promise.resolve(); };
    HTMLMediaElement.prototype.pause = function () { this.__paused = true; };
    window.SpeechRecognition = class { constructor() { audioMock.recognition++; } start() { this.onstart?.(); } abort() { this.onend?.(); } };
    window.SpeechSynthesisUtterance = class { constructor(text) { this.text = text; } };
    Object.defineProperty(window, "speechSynthesis", { configurable: true, value: { getVoices: () => [], speak() { audioMock.synthesis++; }, cancel() {}, addEventListener() {} } });
  }, { unsupported });
}
async function mockSignaling(page, who, connectivity = "direct-only") {
  const connections = [], frames = [];
  await page.routeWebSocket("**/audio/ws", ws => {
    connections.push(ws);
    ws.onMessage(message => frames.push(JSON.parse(message)));
    ws.send(JSON.stringify({ t: "ready", principal_id: who.id, ice_servers: [], connectivity, negotiation_timeout_ms: 45000 }));
  });
  return { frames, connections, send: frame => connections.at(-1).send(JSON.stringify(frame)) };
}
function ringing(p, incoming = false, id = "call-test") {
  return { t: "ringing", call_id: id, room: p.room, caller: { principal_id: p.caller.id, name: p.caller.name }, callee: { principal_id: p.callee.id, name: p.callee.name }, incoming };
}
// A browser's Notification as far as Loca uses it, with the permission the
// test gives; window.__away reports the tab hidden and unfocused.
async function mockNotifications(page, permission) {
  await page.addInitScript(permission => {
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
  }, permission);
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
  expect(await page.evaluate(() => audioMock.pcs[0].config)).toEqual({ iceServers: [] });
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
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.filter(f => f.t === "invite").length).toBe(2);
  signal.send({ t: "error", code: "offline" });
  await expect(page.locator("#audioCallStatus")).toContainText("Not reachable right now. They will see that you called.");
  expect(await tones(page, "unreachable")).toBe(2);
  expect(await tones(page, "ringback")).toBe(0);
  expect((await stateOfMedia(page)).live).toBe(0);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 4, live: 1, pcs: 0 });
  signal.send(ringing(p));
  await page.evaluate(() => moveBuildingOn());
  expect((await stateOfMedia(page)).live).toBe(0);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#audioCallBtn")).toBeEnabled();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 5, live: 1, pcs: 0 });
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
  await page.evaluate(id => openPersonCardById(id), p.caller.id);
  await expect(page.locator("#personCard")).toBeVisible();
  await expect(page.locator("#audioCallBarHost #audioCallPanel")).toBeVisible();
  await page.locator("#personCardClose").click();
  await page.locator("#voiceBtn").click();
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceStatus")).toContainText("End the audio call");
  expect(await page.evaluate(() => audioMock.recognition)).toBe(0);
  await page.locator("#voiceClose").click();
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

// A connected call as the caller sees it, with the page's clock in the test's hands.
async function connectedCall(page, request, levels) {
  const p = await pair(request);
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
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 1:05");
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
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 1:05");
  await expect(page.locator("#audioCallDot")).not.toHaveClass(/\bon\b/);
  await expect(page.locator("#audioCallMineBars")).toBeHidden();
  await expect(page.locator("#audioCallTheirsBars")).toBeHidden();
  const reads = await page.evaluate(() => audioMock.statsCalls);
  await page.clock.runFor(20_000);
  expect(await page.evaluate(() => audioMock.statsCalls)).toBe(reads);
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 1:05");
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
  const { p } = await connectedCall(page, request, [0.2, 0.2]);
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
  await expect(warning).toHaveText(`@${p.callee.name}'s microphone is muted or silent.`);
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
  for (const name of ["Mute microphone", "End call", "Show call panel"]) {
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
  expect(order.map(([name]) => name)).toEqual(["Play call audio", "Mute microphone", "End call", "Show call panel"]);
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
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 0:03");
  // Nothing changes in the readings, so they slow down; the time does not.
  await page.clock.runFor(40_000);
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 0:43");
  for (const shown of ["· 0:44", "· 0:45", "· 0:46"]) {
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
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 0:11");
  const reads = await page.evaluate(() => audioMock.statsCalls);
  await page.clock.runFor(10_000);
  // Each read is given up after two seconds, and the next is made.
  expect(await page.evaluate(() => audioMock.statsCalls)).toBeGreaterThan(reads + 1);
  await expect(page.locator("#audioCallElapsed")).toHaveText("· 0:21");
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
