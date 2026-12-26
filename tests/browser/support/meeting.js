// The Meeting specs' stage: people and a loca on the suite's server, the audio channel answered frame by frame by the test, a fake peer connection.
//
// The server side of a meeting is played by the test (fakeChannel): it sees
// every frame the page sends and sends the contract's frames back
// (docs/protocol.md "Meeting"). The media side is a fake RTCPeerConnection
// (fakeMedia) that builds its transceivers from the offer's lines, reports
// levels the test sets per slot, and changes state when told. Every name is
// made for the test, so a spec runs again on a server already used.
const { expect } = require("@playwright/test");

const MASTER = { "x-admin-token": "MASTER" };
// Letters only, and apart for each test on the one server the suite shares.
const tagOf = () => (Date.now().toString(36) + Math.random().toString(36).slice(2, 7)).replace(/\d/g, d => "abcdefghij"[d]);

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name)?.id;
}
// A loca opened by a Smaster (who sits at its table), with members seated by
// invite. Returns each person with the session a page signs in with.
async function stage(request, { members = [], tag = tagOf() } = {}) {
  const room = `meet-${tag}`;
  const deputy = `deniz-${tag}`;
  const minted = await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json();
  const session = await (await request.post("/sessions", { headers: { "x-admin-token": minted.token }, data: { name: deputy, kind: "user" } })).json();
  const opened = await request.post("/rooms", { headers: { "x-session-token": session.session_token }, data: { name: room } });
  expect(opened.status(), await opened.text()).toBe(201);
  const people = { smaster: { name: deputy, session, id: await principalOf(request, deputy) } };
  for (const first of members) {
    const name = `${first}-${tag}`;
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
    expect(admitted.ok(), await admitted.text()).toBeTruthy();
    const { token } = await admitted.json();
    const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
    expect(invited.ok(), await invited.text()).toBeTruthy();
    const s = await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "user" } });
    expect(s.ok(), await s.text()).toBeTruthy();
    people[first] = { name, key: token, session: await s.json(), id: await principalOf(request, name) };
  }
  const master = (await (await request.get(`/rooms/${room}/operators`, { headers: MASTER })).json()).building_master;
  return { room, tag, people, masterId: master?.principal_id || "" };
}
// The page signed in as `who`, in `room`, with the Meeting extension on there
// as the server's settings frame would say it (this branch's server does not
// know the extension yet: meeting-real.spec.js runs against one that does).
async function openAs(page, who, room, { extension = true } = {}) {
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
  }, who);
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(r => (state.rooms || []).some(x => x.room === r), room), { timeout: 15000 }).toBe(true);
  await page.evaluate(r => joinRoom(r), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await expect.poll(() => page.evaluate(() => isLocaContextReady("settings"))).toBe(true);
  if (extension) await page.evaluate(() => { state.settings = { ...state.settings, extensions: [...(state.settings.extensions || []), "meeting"] }; renderSettings(); });
}
// The audio channel, answered by the test. `features`: what ready says.
// `refuse.now`: a new channel is closed before it says ready, as a server
// that no longer knows the session refuses it (401 at the handshake);
// with `refuse.code`, it first names its refusal (`error {code}`), as register does.
// `screens`: a server whose media process carries a shared screen names that feature too.
async function fakeChannel(page, who, { features = ["meeting"], holdReady = false, refuse = { now: false }, screens = false } = {}) {
  const connections = [], frames = [], refused = [], self = { rooms: [] };
  const ready = () => JSON.stringify({ t: "ready", principal_id: who.id, ice_servers: [], connectivity: "direct-only",
    negotiation_timeout_ms: 45000, rejoin_ms: 20000, features: screens ? [...features, "meeting_screen"] : features });
  await page.routeWebSocket("**/audio/ws", ws => {
    if (refuse.now) {
      refused.push(ws);
      if (refuse.code) ws.send(JSON.stringify({ t: "error", code: refuse.code }));
      ws.close({ code: 1008, reason: "unauthorized" });
      return;
    }
    connections.push(ws);
    ws.onMessage(message => frames.push(JSON.parse(message)));
    // The server lists the meetings right after ready, also when there are none (`self.rooms`).
    if (!holdReady) { ws.send(ready()); ws.send(JSON.stringify({ t: "meetings", rooms: self.rooms })); }
  });
  return Object.assign(self, {
    frames, connections, refused,
    // The list the test last sent is what the server lists after the next ready.
    send: frame => { if (frame.t === "meetings") self.rooms = frame.rooms; connections.at(-1).send(JSON.stringify(frame)); },
    ready: () => connections.at(-1).send(ready()),
    sent: t => frames.filter(f => f.t === t),
    last: t => frames.filter(f => f.t === t).at(-1),
  });
}
// Media's offer for a seat: the microphone's line, then eleven receive slots; with `screen`, the two video
// lines after them (12 takes this person's screen, 13 brings the shared one).
function offerSdp({ screen = false } = {}) {
  const video = (mid, dir) => `m=video 9 UDP/TLS/RTP/SAVPF 96\r\nc=IN IP4 127.0.0.1\r\na=mid:${mid}\r\na=${dir}\r\na=rtpmap:96 VP8/90000\r\n`;
  const line = (mid, dir) => `m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 127.0.0.1\r\na=mid:${mid}\r\na=${dir}\r\na=rtpmap:111 opus/48000/2\r\n`;
  return "v=0\r\no=- 7 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=ice-lite\r\n" + line("0", "recvonly")
    + Array.from({ length: 11 }, (_, i) => line(String(i + 1), "sendonly")).join("")
    + (screen ? video("12", "recvonly") + video("13", "sendonly") : "");
}
// Fake media in the page: getUserMedia, MediaStream, RTCPeerConnection with
// transceivers by the offer's mids, levels per receive mid, and audio
// elements that report what they would play.
async function fakeMedia(page, { linux = false } = {}) {
  await page.addInitScript(({ linux }) => {
    window.meetingMock = { requests: [], tracks: [], pcs: [], audios: [], levels: {}, mode: "ok", pending: [], log: [], devices: [
      { kind: "audioinput", deviceId: "default", label: "Built-in microphone" }, { kind: "audioinput", deviceId: "usb", label: "Headset (USB)" }] };
    window.__soundLog = [];
    if (linux) {
      Object.defineProperty(window, "__TAURI__", { configurable: true, value: { core: {} } });
      Object.defineProperty(navigator, "userAgent", { configurable: true, get: () => "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)" });
      delete window.RTCPeerConnection;
      return;
    }
    class Track {
      constructor(label = "", kind = "audio") { this.kind = kind; this.enabled = true; this.readyState = "live"; this.label = label; meetingMock.tracks.push(this); }
      stop() { this.readyState = "ended"; }
    }
    class Stream {
      constructor(tracks = [new Track()]) { this.tracks = tracks; }
      getTracks() { return this.tracks; }
      getAudioTracks() { return this.tracks.filter(t => t.kind === "audio"); }
      getVideoTracks() { return this.tracks.filter(t => t.kind === "video"); }
    }
    class Peer {
      // A slow gatherer: it starts gathering at the local description and never says it is complete.
      constructor(config) { this.config = config; this.connectionState = "new"; this.iceGatheringState = "new"; this.transceivers = []; this.closed = false; meetingMock.pcs.push(this); }
      async setRemoteDescription(desc) {
        this.remoteDescription = desc;
        const found = desc.sdp.split(/\r\n(?=m=)/).slice(1).map(text => ({ kind: /^m=(\w+)/.exec(text)[1], mid: /a=mid:(\S+)/.exec(text)[1] }));
        this.transceivers = found.map(({ kind, mid }) => ({
          mid, direction: "recvonly",
          // meetingMock.holdTrack: a replaceTrack that settles only when the test calls meetingMock.release().
          // meetingMock.lateEncodings: a sender has nothing to hold to a rate until the connection is up.
          sender: { track: null, encodings: meetingMock.lateEncodings ? [] : [{}], getParameters() { return { encodings: this.encodings.map(e => ({ ...e })) }; },
            async setParameters(p) { this.encodings = p.encodings; }, async replaceTrack(track) {
            if (kind === "video") {
              if (track && meetingMock.lineFails) throw new Error("the line is gone");
              this.track = track; return;
            }
            meetingMock.log.push(track ? "track:on" : "track:off");
            if (meetingMock.holdTrack) await new Promise(resolve => { meetingMock.release = resolve; });
            this.track = track;
          } },
          receiver: { track: new Track(`remote-${mid}`, kind), getSynchronizationSources: () => {
            const level = meetingMock.levels[mid];
            return typeof level === "number" ? [{ source: Number(mid), audioLevel: level, timestamp: performance.now() }] : [];
          } },
        }));
      }
      getTransceivers() { return this.transceivers; }
      getSenders() { return this.transceivers.map(t => t.sender); }
      async createAnswer() { return { type: "answer", sdp: `v=0\r\nanswer-of-${this.transceivers.length}-lines\r\n` }; }
      async setLocalDescription(desc) { this.localDescription = desc; this.iceGatheringState = "gathering"; }
      state(s) {
        if (s === "connected") for (const sender of this.getSenders()) if (!sender.encodings.length) sender.encodings = [{}];
        this.connectionState = s; this.onconnectionstatechange?.();
      }
      close() { this.closed = true; this.connectionState = "closed"; }
    }
    Object.defineProperty(window, "MediaStream", { configurable: true, value: Stream });
    Object.defineProperty(window, "RTCPeerConnection", { configurable: true, value: Peer });
    Object.defineProperty(navigator.mediaDevices, "getUserMedia", { configurable: true, value: options => {
      meetingMock.requests.push(options);
      if (meetingMock.mode === "denied") return Promise.reject(Object.assign(new Error("denied"), { name: "NotAllowedError" }));
      // "defer": the browser still asks; meetingMock.pending[i]() answers yes.
      if (meetingMock.mode === "defer") return new Promise(resolve => meetingMock.pending.push(() => resolve(new Stream([new Track("default")]))));
      return Promise.resolve(new Stream([new Track(options?.audio?.deviceId?.exact || "default")]));
    } });
    // The browser's own chooser: meetingMock.screen is "ok", "held" (open until meetingMock.choose()), an error's
    // { name, message }, or "none" (a phone has no such call).
    meetingMock.screen = "ok"; meetingMock.screens = [];
    Object.defineProperty(MediaDevices.prototype, "getDisplayMedia", { configurable: true, get: () => meetingMock.screen === "none" ? undefined : () => {
      const how = meetingMock.screen;
      const chosen = () => { const track = new Track("screen", "video"); meetingMock.screens.push(track); return new Stream([track]); };
      if (how === "held") return new Promise(resolve => { meetingMock.choose = () => resolve(chosen()); });
      return how === "ok" ? Promise.resolve(chosen()) : Promise.reject(Object.assign(new Error(how.message || ""), { name: how.name }));
    } });
    Object.defineProperty(navigator.mediaDevices, "enumerateDevices", { configurable: true, value: async () => meetingMock.devices });
    Object.defineProperty(HTMLMediaElement.prototype, "srcObject", { configurable: true,
      get() { return this.__stream || null; }, set(value) { this.__stream = value; if (value && !meetingMock.audios.includes(this)) meetingMock.audios.push(this); } });
    // meetingMock.playRejects: the browser refuses to play before a press, as an autoplay policy does.
    HTMLMediaElement.prototype.play = function () {
      meetingMock.plays = (meetingMock.plays || 0) + 1;
      if (meetingMock.playRejects) return Promise.reject(Object.assign(new Error("not allowed"), { name: "NotAllowedError" }));
      this.__playing = true; return Promise.resolve();
    };
    // The microphone permission the browser keeps, as the test set it for this tab (it outlives a reload).
    Object.defineProperty(navigator.permissions, "query", { configurable: true,
      value: async q => ({ state: q?.name === "microphone" ? sessionStorage.getItem("test-mic-permission") || "prompt" : "prompt" }) });
    HTMLMediaElement.prototype.pause = function () { this.__playing = false; };
  }, { linux });
}
// The roster frame: people as [name, id, seat, extra]. One meeting's frames carry one start time.
const STARTED = Date.now() - 134_000;
function roster(room, rev, people, { started_at = STARTED, started_by_rank = 1, screen = "" } = {}) {
  return { t: "meeting_roster", room, rev, started_at, started_by_rank, ...(screen ? { screen } : {}),
    people: people.map(([name, principal_id, seat, extra = {}]) => ({ principal_id, name, seat, state: "connected", muted: false, ...extra })) };
}
// Join from the strip, and be seated, offered and connected: returns the page's conn.
async function joinAndConnect(page, signal, room, { seat = 1, people = null, rev = 1, screen = false, sharer = "" } = {}) {
  // Join on the strip where a meeting runs, Start in the header where none does.
  await page.locator('#meetingStrip:not(.hidden) button[data-meeting="join"], #meetingStartBtn:not(.hidden)').first().click();
  await expect.poll(() => signal.sent("meeting_join").length).toBeGreaterThan(0);
  const join = signal.last("meeting_join");
  signal.send({ t: "meeting_joined", room, conn: join.conn, seat, key: `key-${seat}` });
  if (people) signal.send(roster(room, rev, people, { screen: sharer }));
  signal.send({ t: "meeting_offer", room, n: 1, sdp: offerSdp({ screen }) });
  await expect.poll(() => signal.sent("meeting_answer").length).toBeGreaterThan(0);
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  await expect(page.locator("#meetingPanel")).toBeVisible();
  return join.conn;
}

module.exports = { MASTER, tagOf, stage, openAs, fakeChannel, fakeMedia, offerSdp, roster, joinAndConnect, principalOf };
