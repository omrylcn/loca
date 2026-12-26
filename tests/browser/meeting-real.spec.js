// The Meeting end to end in real Chromium: a room-server and a loca-media of this build, started here beside each other,
// one browser context per person with Chromium's fake microphone, real WebRTC on loopback. Nothing is faked.
//
// It runs where LOCA_MEDIA_BIN names the loca-media binary (LOCA_SERVER_BIN the room-server, default
// target/debug/room-server); without it every test is skipped and says so. The two are this worker's own
// (the `stack` fixture): a room-server with its own database in a temporary folder, whose LOCA_MEDIA_SOCKET
// is the media's control socket, and loca-media on 127.0.0.1 (UDP and ICE-TCP), which the browsers reach
// because loopback is allowed in their peer connections. Both ports are the operating system's choice. Both
// children are killed and the folder removed however the worker ends, a failed start included.
// Each test opens its own loca with invented names.
// Who hears whom is read per receive slot: the receiver of the slot meeting.js maps to a person
// (meetingCore.seatOfSlot, the contract's slot_of) and its getStats() packets; everyone but one is
// muted where that matters, so a packet on a slot can only be that one person's.
const base = require("@playwright/test");
const { expect } = base;
const { spawn } = require("node:child_process");
const dgram = require("node:dgram");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { stage, MASTER } = require("./support/meeting");

const MEDIA_BIN = process.env.LOCA_MEDIA_BIN || "";
const SERVER_BIN = process.env.LOCA_SERVER_BIN || path.join(__dirname, "..", "..", "target", "debug", "room-server");

// A port the system hands out for TCP that is free for UDP too (media takes both).
async function freePort({ udp = false } = {}) {
  for (let tries = 0; tries < 20; tries++) {
    const port = await new Promise((resolve, reject) => {
      const probe = net.createServer().once("error", reject);
      probe.listen(0, "127.0.0.1", () => { const { port } = probe.address(); probe.close(() => resolve(port)); });
    });
    if (!udp) return port;
    const free = await new Promise(resolve => {
      const probe = dgram.createSocket("udp4").once("error", () => resolve(false));
      probe.bind(port, "127.0.0.1", () => probe.close(() => resolve(true)));
    });
    if (free) return port;
  }
  throw new Error("no free port for loca-media");
}
async function until(what, check, ms) {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise(r => setTimeout(r, 100))) if (await check()) return;
  throw new Error(`${what} did not come up in ${ms / 1000} s`);
}
const test = base.test.extend({
  stack: [async ({}, use) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "loca-meeting-real-"));
    const logDir = process.env.LOCA_SERVER_LOG_DIR || dir;
    const log = name => fs.openSync(path.join(logDir, `meeting-real-${name}.log`), "a");
    const children = [];
    const exited = child => child.exitCode !== null || child.signalCode !== null;
    try {
      const port = await freePort(), mediaPort = await freePort({ udp: true });
      const media = spawn(MEDIA_BIN, [], { stdio: ["ignore", "ignore", log("media")], env: { PATH: process.env.PATH,
        LOCA_MEDIA_PUBLIC_IP: "127.0.0.1", LOCA_MEDIA_BIND: "127.0.0.1", LOCA_MEDIA_PORT: String(mediaPort), LOCA_MEDIA_SOCKET_DIR: dir } });
      children.push(media);
      await until("loca-media", () => { if (exited(media)) throw new Error("loca-media exited at start"); return fs.existsSync(path.join(dir, "ctl.sock")); }, 20_000);
      const server = spawn(SERVER_BIN, [], { stdio: ["ignore", "ignore", log("server")], env: { PATH: process.env.PATH, NO_COLOR: "1",
        PORT: String(port), BIND_ADDR: "127.0.0.1", ADMIN_TOKEN: "MASTER", DB_PATH: path.join(dir, "loca.sqlite3"), ROOM_TOKEN: "building",
        REQUIRE_SESSIONS: "1", LEGACY_WS_QUERY_AUTH: "0", NOTIFICATION_RATE_LIMIT: "1000", LOCA_CAPACITY: "40", LOCA_MEDIA_SOCKET: path.join(dir, "ctl.sock") } });
      children.push(server);
      const url = `http://127.0.0.1:${port}`;
      await until("room-server", async () => {
        if (exited(server)) throw new Error("room-server exited at start");
        try { return (await fetch(`${url}/health`)).ok; } catch { return false; }
      }, 30_000);
      await use({ url });
    } finally {
      for (const child of children) if (!exited(child)) child.kill("SIGKILL");
      await Promise.all(children.map(child => exited(child) ? null : new Promise(r => child.once("exit", r))));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, { scope: "worker", timeout: 60_000 }],
  baseURL: async ({ stack }, use) => use(stack.url),
});

test.skip(!MEDIA_BIN, "LOCA_MEDIA_BIN is not set: these specs need the loca-media binary (cargo build -p server -p loca-media) and start it beside a room-server of their own");
test.use({
  launchOptions: {
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH } : {}),
    args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required",
      "--allow-loopback-in-peer-connection"],
  },
});
test.describe.configure({ mode: "serial" });

// A person's own browser, signed in, in the loca, the Meeting offered there.
async function personIn(browser, who, room) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await context.grantPermissions(["microphone"]);
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    // As playwright.config.js does for the suite's own ports: the welcome screen, opening at the first seat after a
    // load, would cover the loca (and its strip) a test has just opened. This server's port is nobody's to know before.
    localStorage.setItem("loca-overview-start", "off");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
    // Every peer connection the page makes, to read its receivers.
    const Real = window.RTCPeerConnection;
    window.realPcs = [];
    window.RTCPeerConnection = class extends Real { constructor(config) { super(config); realPcs.push(this); } };
    // The screen a person would choose: a 1280x720 picture that changes ten times a second, or stands still: then
    // the same picture comes once a second, as Chromium repeats a captured tab nothing moves in (a canvas would send none).
    window.screenStill = false; window.screenTracks = [];
    Object.defineProperty(MediaDevices.prototype, "getDisplayMedia", { configurable: true, value: async () => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 1280, height: 720 }), g = canvas.getContext("2d");
      let n = 0, idle = 0;
      const draw = () => {
        if (window.screenStill) { if (++idle % 10) return; n--; }
        g.fillStyle = "#f4f1ea"; g.fillRect(0, 0, 1280, 720);
        g.fillStyle = "#23405c"; g.fillRect(0, 0, 1280, 64); g.fillRect(48, 560 - (n % 40) * 4, 120, 120);
        g.font = "40px sans-serif"; g.fillText(`Release plan, step ${++n}`, 48, 140);
      };
      draw(); setInterval(draw, 100);
      const stream = canvas.captureStream(10);
      screenTracks.push(...stream.getTracks());
      return stream;
    } });
  }, who);
  await openLoca(page, room);
  return { context, page, errors, who };
}
async function openLoca(page, room) {
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(r => (state.rooms || []).some(x => x.room === r), room), { timeout: 15_000 }).toBe(true);
  await page.evaluate(r => joinRoom(r), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered), { timeout: 15_000 }).toBe(true);
}
// A loca with the Meeting extension and `members` seated by invite, plus its Smaster (deniz) seated.
async function meetingLoca(browser, request, members) {
  const s = await stage(request, { members });
  const on = await request.put(`/rooms/${s.room}/extensions/meeting`, { headers: MASTER });
  expect(on.ok(), await on.text()).toBeTruthy();
  const deniz = await personIn(browser, s.people.smaster, s.room);
  await deniz.page.evaluate(() => setSeat(true));
  await expect.poll(() => deniz.page.evaluate(() => isWatchingDoor())).toBe(false);
  const others = [];
  for (const first of members) others.push(await personIn(browser, s.people[first], s.room));
  return { s, deniz, others };
}
const phase = page => page.evaluate(() => locaMeeting.describe().panel?.phase || "");
// The first in starts it from the header; everyone after waits for the strip's Join. (One locator for both
// raced: it could take Start before the page heard of the meeting, and a click then waits on that button,
// hidden a moment later, until the meeting it never joined has ended.)
async function join(person, { starts = false } = {}) {
  const button = starts ? person.page.locator("#meetingStartBtn") : person.page.locator('#meetingStrip button[data-meeting="join"]');
  await expect(button).toBeVisible({ timeout: 20_000 });
  await button.click();
  await expect.poll(() => phase(person.page), { timeout: 30_000 }).toBe("connected");
}
// Packets received so far on each other person's slot, by name.
const heard = page => page.evaluate(async () => {
  const out = {};
  const pc = realPcs.filter(p => p.connectionState !== "closed").at(-1);
  for (const p of locaMeeting.describe().panel?.people.filter(x => !x.you) || []) {
    const track = locaMeeting.streamOf(p.id)?.getAudioTracks()[0];
    const t = pc?.getTransceivers().find(x => x.receiver.track === track);
    let packets = 0;
    if (t) for (const r of (await t.receiver.getStats()).values()) if (r.type === "inbound-rtp") packets += r.packetsReceived || 0;
    out[p.name] = packets;
  }
  return out;
});
// Packets that arrived on each slot over the next two seconds.
async function arriving(page) {
  const before = await heard(page);
  await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 2000)));
  const after = await heard(page);
  return Object.fromEntries(Object.keys(after).map(name => [name, after[name] - (before[name] || 0)]));
}
// Join pressed to the first packet heard: counted for those who join a meeting already running
// (the first in hears nobody until the second comes).
const firstSounds = [];
async function firstSound(person) {
  await expect.poll(() => person.page.evaluate(() => locaMeeting.timing()?.firstSoundMs ?? null), { timeout: 20_000 }).not.toBeNull();
  const ms = await person.page.evaluate(() => locaMeeting.timing().firstSoundMs);
  firstSounds.push(ms);
  return ms;
}
test.afterAll(() => {
  if (!firstSounds.length) return;
  const sorted = [...firstSounds].sort((a, b) => a - b);
  console.log(`MEETING-FIRST-SOUND n=${sorted.length} p50=${sorted[Math.floor((sorted.length - 1) / 2)]} max=${sorted.at(-1)} all=${sorted.join(",")}`);
});
const muteKey = page => page.locator("#meetingPanel").getByRole("button", { name: "Mute microphone" });

// The notice of a start elsewhere (meetingstart.js): the server refuses a join from someone the loca has not
// seated, so its Join must open the loca, wait for the seat and only then ask. Here both sides are real.
test("Join on the notice of a meeting started in another loca opens that loca and is in its meeting", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const { s, deniz, others: [bora] } = await meetingLoca(browser, request, ["bora"]);
  const other = `${s.room}-yan`;
  const opened = await request.post("/rooms", { headers: { "x-session-token": s.people.smaster.session.session_token }, data: { name: other } });
  expect(opened.status(), await opened.text()).toBe(201);
  expect((await request.post(`/rooms/${other}/invites`, { headers: MASTER, data: { name: s.people.bora.name } })).ok()).toBeTruthy();
  await expect.poll(() => bora.page.evaluate(r => state.rooms.some(x => x.room === r), other), { timeout: 15_000 }).toBe(true);
  await bora.page.evaluate(r => joinRoom(r), other);
  // bora's seat in the first loca is let go: only opening it again gives one.
  await expect.poll(() => deniz.page.evaluate(id => state.members.some(m => m.principal_id === id), s.people.bora.id)).toBe(false);
  await join(deniz, { starts: true });
  const notice = bora.page.locator(`#meetingStarts .meetingstart[data-room="${s.room}"]`);
  await expect(notice).toBeVisible({ timeout: 20_000 });
  await notice.getByRole("button", { name: `Join the meeting in ${s.room}` }).click();
  await expect.poll(() => phase(bora.page), { timeout: 30_000 }).toBe("connected");
  expect(await bora.page.evaluate(() => state.room)).toBe(s.room);
  await expect.poll(() => deniz.page.evaluate(() => locaMeeting.describe().panel?.people.length)).toBe(2);
  expect([...bora.errors, ...deniz.errors]).toEqual([]);
  await bora.context.close();
  await deniz.context.close();
});

test("three people join through the page and each hears the other two on their own slot; the ring follows who speaks", async ({ browser, request }) => {
  test.setTimeout(180_000);
  const { s, deniz, others: [ada, kerem] } = await meetingLoca(browser, request, ["ada", "kerem"]);
  await join(deniz, { starts: true });
  // Nobody is rung: the others see the strip and the sidebar mark.
  for (const p of [ada, kerem]) {
    await expect(p.page.locator("#meetingStrip")).toContainText("Meeting in progress");
    await expect(p.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`)).toBeVisible();
  }
  await join(ada);
  await join(kerem);
  for (const p of [deniz, ada, kerem]) await expect(p.page.locator("#meetingPanel [data-person]")).toHaveCount(3);
  // Everyone hears both others.
  for (const p of [deniz, ada, kerem]) {
    await expect.poll(async () => Object.values(await arriving(p.page)).filter(n => n > 10).length, { timeout: 20_000 }).toBe(2);
  }
  for (const p of [ada, kerem]) await firstSound(p);
  // Only Kerem speaks: Deniz and Ada mute. On each page, only Kerem's slot carries packets, and only his ring lights.
  await muteKey(deniz.page).click();
  await muteKey(ada.page).click();
  for (const [p, silent] of [[deniz, ada], [ada, deniz]]) {
    await expect.poll(async () => { const a = await arriving(p.page); return [a[kerem.who.name] > 10, a[silent.who.name]]; }, { timeout: 20_000 }).toEqual([true, 0]);
    await expect(p.page.locator(`#meetingPanel [data-person="${kerem.who.id}"]`)).toHaveClass(/speaking/, { timeout: 15_000 });
    await expect(p.page.locator(`#meetingPanel [data-person="${silent.who.id}"]`)).not.toHaveClass(/speaking/);
    await expect(p.page.locator(`#meetingPanel [data-person="${silent.who.id}"] .meeting-mutedmark`)).toBeVisible();
  }
  // Ada unmutes: Deniz hears her again.
  await ada.page.locator("#meetingPanel").getByRole("button", { name: "Unmute microphone" }).click();
  await expect.poll(async () => (await arriving(deniz.page))[ada.who.name], { timeout: 20_000 }).toBeGreaterThan(10);
  for (const p of [kerem, ada, deniz]) await p.page.locator("#meetingPanel").getByRole("button", { name: "Leave meeting" }).click();
  for (const p of [deniz, ada, kerem]) { expect(p.errors).toEqual([]); await p.context.close(); }
});

test("an Operator mutes a person and removes another; End for everyone leaves the one line in the loca", async ({ browser, request }) => {
  test.setTimeout(240_000);
  const { s, deniz, others: [ada, kerem, lale] } = await meetingLoca(browser, request, ["ada", "kerem", "lale"]);
  const seat = await (await request.get(`/rooms/${s.room}/operators`, { headers: MASTER })).json();
  const appointed = await request.post(`/rooms/${s.room}/operators`, { headers: MASTER,
    data: { principal_id: ada.who.id, ...(seat.appointed ? { replaces: seat.appointed.principal_id } : {}) } });
  expect(appointed.ok(), await appointed.text()).toBeTruthy();
  await openLoca(ada.page, s.room);
  await join(deniz, { starts: true });
  for (const p of [ada, kerem, lale]) await join(p);
  for (const p of [ada, kerem, lale]) await firstSound(p);
  // The roster's ranks: Ada (Operator) may act on Kerem and Lale, never on the Smaster.
  await ada.page.locator(`#meetingPanel [data-person="${deniz.who.id}"]`).hover();
  await expect(ada.page.locator(`#meetingPanel [data-person="${deniz.who.id}"]`).getByRole("button", { name: /Actions for/ })).toBeVisible();
  await ada.page.locator(`#meetingPanel [data-person="${deniz.who.id}"]`).getByRole("button", { name: /Actions for/ }).click();
  await expect(ada.page.getByRole("menu").getByRole("menuitem")).toHaveText(["Silence for me"]);
  await ada.page.keyboard.press("Escape");
  await ada.page.locator(`#meetingPanel [data-person="${kerem.who.id}"]`).getByRole("button", { name: /Actions for/ }).click();
  await ada.page.getByRole("menuitem", { name: "Mute" }).click();
  await expect(kerem.page.locator(".meeting-mutednote")).toContainText(`@${ada.who.name} muted you`);
  await expect.poll(async () => (await arriving(deniz.page))[kerem.who.name], { timeout: 20_000 }).toBe(0);
  await ada.page.locator(`#meetingPanel [data-person="${lale.who.id}"]`).getByRole("button", { name: /Actions for/ }).click();
  await ada.page.getByRole("menuitem", { name: "Remove from meeting" }).click();
  await ada.page.locator("#meetingPanel .meeting-confirm").getByRole("button", { name: "Remove" }).click();
  await expect(lale.page.locator(".meetingstrip-notice")).toHaveText(`@${ada.who.name} removed you from the meeting.`);
  await lale.page.locator("#meetingStrip").getByRole("button", { name: "Dismiss" }).click();
  await lale.page.locator('#meetingStrip button[data-meeting="join"]').click();
  await expect(lale.page.locator(".meetingstrip-notice")).toContainText("removed");
  // The server writes a line only for a meeting of half a minute or more: it runs that long first.
  await deniz.page.evaluate(() => new Promise(resolve => setTimeout(resolve, 31_000)));
  await deniz.page.locator("#meetingPanel").getByRole("button", { name: "End meeting for everyone" }).click();
  await deniz.page.locator("#meetingPanel .meeting-confirm").getByRole("button", { name: "End meeting" }).click();
  for (const p of [ada, kerem]) await expect(p.page.locator(".meetingstrip-notice")).toHaveText(`@${deniz.who.name} ended the meeting for everyone.`);
  await expect(ada.page.locator("#feed .meetingline")).toHaveCount(1, { timeout: 15_000 });
  await expect(ada.page.locator("#feed .meetingline")).toContainText(/^Meeting · [34] people · 1 min/);
  await expect(ada.page.locator("#feed .meetingline .callback")).toHaveCount(0);
  for (const p of [deniz, ada, kerem, lale]) { expect(p.errors).toEqual([]); await p.context.close(); }
});

test("a reload returns to the same seat; a duplicated tab takes it, and the old tab shows it moved; the strip for one not in it", async ({ browser, request }) => {
  test.setTimeout(240_000);
  const { s, deniz, others: [ada, kerem] } = await meetingLoca(browser, request, ["ada", "kerem"]);
  await join(deniz, { starts: true });
  await join(ada);
  await firstSound(ada);
  const seatOf = (page, id) => page.evaluate(id => locaMeeting.describe().panel.people.find(p => p.id === id)?.seat, id);
  const before = await seatOf(deniz.page, ada.who.id);
  // Kerem is not in it: the strip says who is, with Join, and the sidebar marks the loca.
  await expect(kerem.page.locator("#meetingStrip")).toContainText("2 people");
  await expect(kerem.page.locator("#meetingStrip .meeting-face")).toHaveCount(2);
  await expect(kerem.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`)).toHaveText("2");
  // Ada reloads: the browser keeps her microphone, so the page takes the same seat back by itself.
  await ada.page.reload();
  await expect.poll(() => ada.page.evaluate(() => state.authStatus)).toBe("authenticated");
  await ada.page.evaluate(r => joinRoom(r), s.room);
  await expect.poll(() => phase(ada.page), { timeout: 30_000 }).toBe("connected");
  expect(await seatOf(deniz.page, ada.who.id)).toBe(before);
  await expect.poll(async () => (await arriving(deniz.page))[ada.who.name], { timeout: 20_000 }).toBeGreaterThan(10);
  await firstSound(ada);
  // A duplicate of Ada's tab: it carries the tab's id and seat, takes the seat, and the old tab is told.
  const stored = await ada.page.evaluate(() => ({ conn: sessionStorage.getItem("loca-meeting-conn"), tab: sessionStorage.getItem("loca-meeting-tab") }));
  const copy = await ada.context.newPage();
  await copy.addInitScript(kept => { if (!sessionStorage.getItem("loca-meeting-conn")) { sessionStorage.setItem("loca-meeting-conn", kept.conn); sessionStorage.setItem("loca-meeting-tab", kept.tab); } }, stored);
  await openLoca(copy, s.room);
  await join({ page: copy });
  await expect(ada.page.locator(".meetingstrip-notice")).toHaveText("The meeting moved to your other tab or device.");
  expect(await seatOf(deniz.page, ada.who.id)).toBe(before);
  await expect.poll(async () => (await arriving(deniz.page))[ada.who.name], { timeout: 20_000 }).toBeGreaterThan(10);
  for (const p of [deniz, ada, kerem]) { expect(p.errors).toEqual([]); await p.context.close(); }
});

// The picture on this page's stage: it is decoded, and it moves.
async function watching(page) {
  await expect(page.locator("#screenStage")).toBeVisible();
  const frames = () => page.evaluate(() => $("screenStageVideo").getVideoPlaybackQuality().totalVideoFrames);
  await expect.poll(frames, { timeout: 20_000 }).toBeGreaterThan(0);
  const before = await frames();
  await expect.poll(frames, { timeout: 20_000 }).toBeGreaterThan(before + 3);
  return page.evaluate(() => [$("screenStageVideo").videoWidth, $("screenStageVideo").videoHeight]);
}
const shareKey = page => page.locator('#meetingPanel [data-meeting="share"]');
test("a shared screen moves on every other page, also of someone who joins later and while it stands still; the sound goes on", async ({ browser, request }) => {
  test.setTimeout(240_000);
  const { deniz, others: [ada, kerem] } = await meetingLoca(browser, request, ["ada", "kerem"]);
  await join(deniz, { starts: true });
  await join(ada);
  await shareKey(ada.page).click();
  // As large as the network has shown it can take: the shape is the screen's.
  const [width, height] = await watching(deniz.page);
  expect(Math.abs(width / height - 16 / 9)).toBeLessThan(0.02);
  await expect(deniz.page.locator("#screenStageWho")).toHaveText(`@${ada.who.name}'s screen`);
  await expect(ada.page.locator("#screenStageWho")).toHaveText("You are sharing your screen");
  await expect(shareKey(deniz.page)).toHaveAttribute("aria-disabled", "true");
  // Kerem joins a screen that has stopped changing: he is shown it all the same.
  await ada.page.evaluate(() => { screenStill = true; });
  await join(kerem);
  await expect(kerem.page.locator("#screenStage")).toHaveClass(/arrived/, { timeout: 20_000 });
  await ada.page.evaluate(() => { screenStill = false; });
  await watching(kerem.page);
  await watching(deniz.page);
  for (const p of [deniz, ada, kerem]) {
    await expect.poll(async () => Object.values(await arriving(p.page)).filter(n => n > 10).length, { timeout: 20_000 }).toBe(2);
  }
  // Ada stops: it ends for everyone. The next is Kerem's, and a reload of his page ends it.
  await shareKey(ada.page).click();
  for (const p of [deniz, kerem]) await expect(p.page.locator("#screenStage")).toHaveCount(0);
  expect(await ada.page.evaluate(() => screenTracks.every(t => t.readyState === "ended"))).toBe(true);
  await shareKey(kerem.page).click();
  await watching(ada.page);
  await watching(deniz.page);
  await kerem.page.reload();
  await expect(deniz.page.locator("#screenStage")).toHaveCount(0, { timeout: 20_000 });
  await expect(shareKey(deniz.page)).not.toHaveAttribute("aria-disabled", "true");
  // The Smaster stops a member's.
  await shareKey(ada.page).click();
  await watching(deniz.page);
  await deniz.page.locator(`#meetingPanel [data-person="${ada.who.id}"]`).getByRole("button", { name: /Actions for/ }).click();
  await deniz.page.getByRole("menuitem", { name: "Stop their screen" }).click();
  await expect(ada.page.locator(".meeting-warning")).toHaveText(`@${deniz.who.name} stopped your screen.`);
  await expect(deniz.page.locator("#screenStage")).toHaveCount(0);
  for (const p of [deniz, ada, kerem]) { expect(p.errors).toEqual([]); await p.context.close(); }
});

test("twelve people, one browser each, all hear each other", async ({ browser, request }) => {
  test.setTimeout(540_000);
  const many = Number(process.env.LOCA_MEETING_REAL_PEOPLE || 12);
  const names = ["ada", "kerem", "lale", "ece", "oya", "sena", "tuna", "umut", "vera", "yusuf", "mira"].slice(0, many - 1);
  const { deniz, others } = await meetingLoca(browser, request, names);
  const everyone = [deniz, ...others];
  await join(deniz, { starts: true });
  for (const p of others) await join(p);
  for (const p of everyone) await expect(p.page.locator("#meetingPanel [data-person]")).toHaveCount(many, { timeout: 30_000 });
  for (const p of [everyone[0], everyone[Math.floor(many / 2)], everyone.at(-1)]) {
    await expect.poll(async () => Object.values(await arriving(p.page)).filter(n => n > 10).length, { timeout: 30_000 }).toBe(many - 1);
  }
  for (const p of others) await firstSound(p);
  for (const p of everyone) { expect(p.errors).toEqual([]); await p.context.close(); }
});
