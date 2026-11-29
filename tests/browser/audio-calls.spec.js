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
      async getStats() {
        const [mine, theirs] = audioMock.levels || [0.2, 0.2];
        const reports = new Map();
        if (mine !== null) reports.set("m", { type: "media-source", kind: "audio", audioLevel: mine });
        if (theirs !== null) reports.set("i", { type: "inbound-rtp", kind: "audio", audioLevel: theirs });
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
    HTMLMediaElement.prototype.play = () => Promise.resolve();
    HTMLMediaElement.prototype.pause = () => {};
    window.SpeechRecognition = class { constructor() { audioMock.recognition++; } start() { this.onstart?.(); } abort() { this.onend?.(); } };
    window.SpeechSynthesisUtterance = class { constructor(text) { this.text = text; } };
    Object.defineProperty(window, "speechSynthesis", { configurable: true, value: { getVoices: () => [], speak() { audioMock.synthesis++; }, cancel() {}, addEventListener() {} } });
  }, { unsupported });
}
async function mockSignaling(page, who) {
  const connections = [], frames = [];
  await page.routeWebSocket("**/audio/ws", ws => {
    connections.push(ws);
    ws.onMessage(message => frames.push(JSON.parse(message)));
    ws.send(JSON.stringify({ t: "ready", principal_id: who.id, ice_servers: [], connectivity: "direct-only", negotiation_timeout_ms: 45000 }));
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
  await expect(page.locator("#audioCallConnectivity")).toBeHidden();
  await page.getByText("Call information", { exact: true }).click();
  await expect(page.locator("#audioCallConnectivity")).toBeVisible();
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
  const p = await pair(request);
  await page.clock.install();
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true, ice_servers: [] });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  await page.evaluate(() => audioMock.pcs[0].connected());
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  const minutes = n => page.clock.runFor(n * 60 * 1000);
  // People talking: nothing is asked, however long.
  await minutes(25);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  // Ten minutes in which neither side made a sound.
  await page.evaluate(() => { audioMock.levels = [0, 0.001]; });
  await minutes(9);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  await minutes(1.2);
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
  await minutes(10.2);
  await page.locator("#audioCallStill").click();
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
  await minutes(9);
  await expect(page.locator("#audioCallStill")).toBeHidden();
  // Nobody answers: a minute later the call is over and the microphone free.
  await minutes(1.2);
  await expect(page.locator("#audioCallStill")).toBeVisible();
  expect((await stateOfMedia(page)).live).toBe(1);
  await minutes(1.2);
  await expect(page.locator("#audioCallStatus")).toContainText("nobody answered");
  expect(signal.frames).toContainEqual({ t: "end", call_id: "call-test" });
  expect((await stateOfMedia(page)).live).toBe(0);
  await expect(page).toHaveTitle("loca");
});

test("a noisy room is asked every two hours and only the button answers; a browser without levels is asked nothing sooner", async ({ page, request }) => {
  const p = await pair(request);
  await page.clock.install();
  await mockMedia(page);
  const signal = await mockSignaling(page, p.caller);
  await openAs(page, p.caller, p.room);
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => signal.frames.some(f => f.t === "invite")).toBe(true);
  signal.send(ringing(p));
  signal.send({ t: "accepted", call_id: "call-test", room: p.room, initiator: true, ice_servers: [] });
  await expect.poll(() => signal.frames.some(f => f.t === "offer")).toBe(true);
  signal.send({ t: "answer", call_id: "call-test", sdp: "stub-answer" });
  // No level is reported at all: silence cannot be told from speech.
  await page.evaluate(() => { audioMock.levels = [null, null]; audioMock.pcs[0].connected(); });
  await expect(page.locator("#audioCallStatus")).toHaveText("Connected");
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
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 3, live: 1, pcs: 0 });
  signal.send(ringing(p));
  await page.evaluate(() => moveBuildingOn());
  expect((await stateOfMedia(page)).live).toBe(0);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#audioCallBtn")).toBeEnabled();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => stateOfMedia(page)).toEqual({ requests: 4, live: 1, pcs: 0 });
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
  await page.locator("#audioCallMinimize").click();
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
