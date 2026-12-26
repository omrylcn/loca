// A room-server of a spec's own with Meeting on, for specs of two and three pages: the real server and the real audio channel, media's control socket answered here.
//
// `test` is Playwright's with a worker's `stack` (the server, its database in
// a temporary folder, and the socket LOCA_MEDIA_SOCKET names). The control
// socket speaks docs of crates/protocol/src/media.rs: a 4-byte length, then
// one JSON object. It holds nobody's sound: it offers a seat its lines and
// calls it connected once its answer came. The pages' peer connections are
// support/meeting.js's fakes, which connect by themselves here.
const base = require("@playwright/test");
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { MASTER, tagOf, principalOf, fakeMedia, offerSdp } = require("./meeting");
const { expect } = base;

const SERVER_BIN = process.env.LOCA_SERVER_BIN || path.join(__dirname, "..", "..", "..", "target", "debug", "room-server");

function mediaSocket(file) {
  const offers = new Map();
  const server = net.createServer(socket => {
    const say = message => {
      const body = Buffer.from(JSON.stringify(message)), head = Buffer.alloc(4);
      head.writeUInt32BE(body.length);
      socket.write(Buffer.concat([head, body]));
    };
    const heard = message => {
      if (message.t === "hello") say({ t: "hello", proto: 3, media_boot: 1, calls: [] });
      if (message.t === "admit") {
        const at = `${message.call} ${message.seat}`, n = (offers.get(at) || 0) + 1;
        offers.set(at, n);
        say({ t: "offer", call: message.call, seat: message.seat, n, sdp: offerSdp({ screen: message.screen }) });
      }
      if (message.t === "answer") say({ t: "seat_state", call: message.call, seat: message.seat, state: "connected" });
    };
    let kept = Buffer.alloc(0);
    socket.on("error", () => {});
    socket.on("data", chunk => {
      kept = Buffer.concat([kept, chunk]);
      while (kept.length >= 4 && kept.length >= 4 + kept.readUInt32BE(0)) {
        const end = 4 + kept.readUInt32BE(0);
        heard(JSON.parse(kept.subarray(4, end).toString()));
        kept = kept.subarray(end);
      }
    });
  });
  return new Promise((resolve, reject) => { server.once("error", reject); server.listen(file, () => resolve(server)); });
}
const freePort = () => new Promise((resolve, reject) => {
  const probe = net.createServer().once("error", reject);
  probe.listen(0, "127.0.0.1", () => { const { port } = probe.address(); probe.close(() => resolve(port)); });
});

const test = base.test.extend({
  stack: [async ({}, use) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "loca-call-house-"));
    let child = null, media = null;
    try {
      media = await mediaSocket(path.join(dir, "ctl.sock"));
      const port = await freePort(), url = `http://127.0.0.1:${port}`;
      const log = fs.openSync(path.join(process.env.LOCA_SERVER_LOG_DIR || dir, "call-house-server.log"), "a");
      child = spawn(SERVER_BIN, [], { stdio: ["ignore", log, log], env: { PATH: process.env.PATH, NO_COLOR: "1", PORT: String(port), BIND_ADDR: "127.0.0.1",
        ADMIN_TOKEN: "MASTER", DB_PATH: path.join(dir, "loca.sqlite3"), REQUIRE_SESSIONS: "1", REQUIRE_INVITE: "1", LOCA_CAPACITY: "40",
        LOCA_MEDIA_SOCKET: path.join(dir, "ctl.sock") } });
      await expect.poll(() => fetch(`${url}/health`).then(r => r.ok, () => false), { timeout: 30_000 }).toBe(true);
      await use({ url });
    } finally {
      if (child && child.exitCode === null && child.signalCode === null) {
        const gone = new Promise(resolve => child.once("exit", resolve));
        child.kill("SIGKILL");
        await gone;
      }
      media?.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, { scope: "worker", timeout: 60_000 }],
  baseURL: async ({ stack }, use) => use(stack.url),
});

// A Floor and its loca with Meeting on; `people`: { first: "seated" | "floor" | "outside" }.
async function house(request, people) {
  const tag = tagOf(), room = `atelier-${tag}`;
  const ask = async (method, url, data) => {
    const answer = await request.fetch(url, { method, headers: MASTER, ...(data ? { data } : {}) });
    expect(answer.ok(), `${method} ${url}: ${answer.status()} ${await answer.text()}`).toBeTruthy();
    return answer.headers()["content-type"]?.includes("json") ? answer.json() : null;
  };
  const floor = await ask("POST", "/groups", { name: `workshop-${tag}` });
  await ask("POST", "/rooms", { name: room, group: floor.id, extensions: ["meeting"] });
  const all = {};
  for (const [first, where] of Object.entries(people)) {
    const name = `${first}-${tag}`;
    const { token } = await ask("POST", "/members", { name, kind: "user" });
    const session = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "user" } })).json();
    all[first] = { name, key: token, session, id: await principalOf(request, name) };
    if (where !== "outside") await ask("PUT", `/groups/${floor.id}/members/${all[first].id}`);
    if (where === "seated") await ask("POST", `/rooms/${room}/invites`, { name });
  }
  return { tag, room, floor: floor.id, people: all, ask,
    seats: async () => (await ask("GET", `/rooms/${room}/invites`)).map(row => row.name),
    lines: async () => (await ask("GET", `/rooms/${room}/messages`)).filter(m => m.kind === "call").map(m => m.text) };
}
// A page of `who` in a browser context of its own, signed in, its audio channel open; in `room` when one is given.
async function pageOf(browser, who, { room = "", viewport = { width: 1280, height: 800 } } = {}) {
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  page.on("pageerror", error => { throw error; });
  await fakeMedia(page);
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-overview-start", "off");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
    // An answer the server takes, and a connection that comes up by itself.
    const Peer = window.RTCPeerConnection;
    Peer.prototype.createAnswer = async function () {
      return { type: "answer", sdp: this.remoteDescription.sdp.split("a=ice-lite\r\n").join("") };
    };
    const set = Peer.prototype.setLocalDescription;
    Peer.prototype.setLocalDescription = async function (desc) { await set.call(this, desc); queueMicrotask(() => this.state("connected")); };
  }, who);
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  if (room) await enter(page, room);
  return page;
}
async function enter(page, room) {
  await expect.poll(() => page.evaluate(r => (state.rooms || []).some(x => x.room === r), room)).toBe(true);
  await page.evaluate(r => joinRoom(r), room);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
}
const phase = page => page.evaluate(() => locaMeeting.describe().panel?.phase || "");
// Into the meeting from the loca's own keys: the first starts it.
async function sitDown(page) {
  await page.locator('#meetingStrip:not(.hidden) button[data-meeting="join"], #meetingStartBtn:not(.hidden)').first().click();
  await expect.poll(() => phase(page)).toBe("connected");
}

module.exports = { test, expect, house, pageOf, enter, sitDown, phase };
