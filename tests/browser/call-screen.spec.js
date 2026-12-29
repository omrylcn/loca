// Screen sharing in a Birebir call between two real pages: the real server, real WebRTC on loopback with Chromium's
// fake microphone, and a moving canvas standing in for the screen a person would choose.
const { test, expect } = require("./support/suite")(__filename);
const { closePagesAfterEach } = require("./support/pages");
const { personKnown } = require("./support/ready");
closePagesAfterEach(test);
const MASTER = { "x-admin-token": "MASTER" };

test.use({
  launchOptions: {
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH } : {}),
    args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required",
      "--allow-loopback-in-peer-connection"],
  },
});

async function pair(request) {
  const tag = Math.random().toString(36).slice(2, 8);
  const people = [];
  for (const first of ["ada", "deniz"]) {
    const name = `${first}-${tag}`;
    const admitted = await request.post("/smasters", { headers: MASTER, data: { name } });
    expect(admitted.ok(), await admitted.text()).toBeTruthy();
    const { token } = await admitted.json();
    const response = await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } });
    expect(response.ok(), await response.text()).toBeTruthy();
    people.push({ name, session: await response.json() });
  }
  const dm = await request.post("/birebirs", { headers: { "x-session-token": people[0].session.session_token }, data: { name: people[1].name } });
  expect(dm.ok(), await dm.text()).toBeTruthy();
  return { ada: people[0], deniz: people[1], room: (await dm.json()).birebir.room };
}
// What an older page knows of screens: nothing. It neither offers a video line nor answers one. This stands in for its
// screen part alone: its connection's own settings (no max-bundle) and the rest of its code are the present page's.
const OLD_PAGE = `"use strict"; const callScreen = { wire() {}, line() {}, connected() {}, theirsIs() {}, refused() {}, lost() {}, over() {}, model: () => null, stage() {}, unseen: () => false, covers: () => false };`;
// `share`: "canvas" (a 1280x720 picture that changes ten times a second), "sound" (the same, and a sound track nobody
// asked for), "held" (the chooser stays open until
// screens.choose()), "none" (a browser without getDisplayMedia, as on a phone) or "native".
async function openAs(browser, who, room, { share = "canvas", old = false, route = null, viewport = { width: 1280, height: 800 }, touch = false } = {}) {
  const context = await browser.newContext({ viewport, hasTouch: touch, isMobile: touch });
  await context.grantPermissions(["microphone"]);
  const page = await context.newPage();
  if (route) await route(page);
  if (old) await page.route("**/assets/callscreen.js", route => route.fulfill({ contentType: "text/javascript", body: OLD_PAGE }));
  await page.addInitScript(({ session, name, share }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-overview-start", "off");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
    window.screens = { asked: [], tracks: [], peers: [], fail: null, choose: null };
    const Peer = window.RTCPeerConnection;
    window.RTCPeerConnection = class extends Peer { constructor(config) { super(config); screens.peers.push(this); } };
    if (share === "native") return;
    if (share === "none") { Object.defineProperty(MediaDevices.prototype, "getDisplayMedia", { configurable: true, value: undefined }); return; }
    const picture = () => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 1280, height: 720 }), g = canvas.getContext("2d");
      let n = 0;
      const draw = () => {
        g.fillStyle = "#f4f1ea"; g.fillRect(0, 0, 1280, 720);
        g.fillStyle = "#23405c"; g.fillRect(0, 0, 1280, 64); g.fillRect(48, 560 - (n % 40) * 4, 120, 120);
        g.font = "40px sans-serif"; g.fillText(`Release plan, step ${++n}`, 48, 140);
      };
      draw(); setInterval(draw, 100);
      const stream = canvas.captureStream(10);
      if (share === "sound") stream.addTrack(new AudioContext().createMediaStreamDestination().stream.getAudioTracks()[0]);
      screens.tracks.push(...stream.getTracks());
      return stream;
    };
    Object.defineProperty(MediaDevices.prototype, "getDisplayMedia", { configurable: true, value: options => {
      screens.asked.push(options);
      if (screens.fail) return Promise.reject(Object.assign(new Error(screens.fail.message), { name: screens.fail.name }));
      if (share === "held") return new Promise(resolve => { screens.choose = () => resolve(picture()); });
      return Promise.resolve(picture());
    } });
  }, { ...who, share });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate(async room => { await fetchDms(); joinRoom(room); }, room);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(room);
  return page;
}
const status = page => page.locator("#audioCallStatus");
async function call(from, to) {
  await expect(from.locator("#audioCallBtn")).toBeEnabled();
  await from.locator("#audioCallBtn").click();
  await to.locator("#audioCallAccept").click();
  for (const page of [from, to]) await expect(status(page)).toHaveText("Connected", { timeout: 30_000 });
}
// Two people in a call: ada called, deniz answered.
async function inCall(browser, request, { ada = {}, deniz = {} } = {}) {
  const p = await pair(request);
  const a = await openAs(browser, p.ada, p.room, ada), b = await openAs(browser, p.deniz, p.room, deniz);
  await call(a, b);
  return { p, a, b, close: () => Promise.all([a, b].map(page => page.context().close())) };
}
const share = page => page.locator("#audioCallShare");
const stage = page => page.locator("#screenStage");
// Whether the picture is what the person sees: nothing lies over any quarter of it (toBeVisible does not ask that).
const stageSeen = page => page.evaluate(() => {
  const box = document.querySelector("#screenStage .screenstage-picture")?.getBoundingClientRect();
  return !!box?.width && [[1, 1], [3, 1], [2, 2], [1, 3], [3, 3]].every(([x, y]) =>
    $("screenStage").contains(document.elementFromPoint(box.x + box.width * x / 4, box.y + box.height * y / 4)));
});
// The picture on this page's stage: its size, and that it moves.
async function watching(page) {
  await expect(stage(page)).toBeVisible();
  const frames = () => page.evaluate(() => $("screenStageVideo").getVideoPlaybackQuality().totalVideoFrames);
  await expect.poll(frames, { timeout: 20_000 }).toBeGreaterThan(0);
  const before = await frames();
  await expect.poll(frames, { timeout: 20_000 }).toBeGreaterThan(before + 3);
  return page.evaluate(() => [$("screenStageVideo").videoWidth, $("screenStageVideo").videoHeight]);
}
const heard = page => page.evaluate(async () => Array.from((await screens.peers.at(-1).getStats()).values())
  .filter(r => r.type === "inbound-rtp" && r.kind === "audio").reduce((sum, r) => sum + (r.packetsReceived || 0), 0));
async function soundGoesOn(...pages) {
  for (const page of pages) {
    const before = await heard(page);
    await expect.poll(() => heard(page), { timeout: 15_000 }).toBeGreaterThan(before + 10);
  }
}
const liveScreens = page => page.evaluate(() => screens.tracks.filter(t => t.readyState === "live").length);

test("a shared screen arrives moving and whole, says whose it is, leaves the chat usable, and goes when it is stopped", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const { p, a, b, close } = await inCall(browser, request);
  await expect(share(a)).toHaveAccessibleName("Share screen");
  await expect(stage(a)).toHaveCount(0);
  await share(a).click();
  expect(await watching(b)).toEqual([1280, 720]);
  // Whoever shares sees it too, moving and as large as the other does, and can write under it.
  expect(await watching(a)).toEqual([1280, 720]);
  const pictureOf = async page => { const { width, height } = await page.locator("#screenStage .screenstage-picture").boundingBox(); return [width, height].map(Math.round); };
  expect(await pictureOf(a)).toEqual(await pictureOf(b));
  expect(await stageSeen(a)).toBe(true);
  expect((await a.locator("#feed").boundingBox()).height).toBeGreaterThanOrEqual(128);
  await expect(a.locator("#screenStageStop")).toBeInViewport({ ratio: 1 });
  await expect(a.locator("#screenStageFull")).toBeHidden();
  await a.screenshot({ path: test.info().outputPath("sharing-own.png") });
  await b.screenshot({ path: test.info().outputPath("sharing-theirs.png") });
  // Video only, no sound of the tab; not larger or faster than a call beside it bears.
  expect(await a.evaluate(() => screens.asked)).toEqual([expect.objectContaining({ audio: false,
    video: { width: { max: 1920 }, height: { max: 1080 }, frameRate: { max: 15 } } })]);
  await expect(b.locator("#screenStageWho")).toHaveText(`@${p.ada.name}'s screen`);
  await expect(b.locator("#audioCallScreen")).toHaveText(`@${p.ada.name} is sharing their screen`);
  await expect(share(b)).toBeDisabled();
  // The key keeps its name and its words; why it is off is its title.
  await expect(share(b)).toHaveAccessibleName("Share screen");
  await expect(share(b)).toHaveText("Share screen");
  await expect(share(b)).toHaveAttribute("title", `@${p.ada.name} is sharing their screen`);
  // The picture is held to a rate, and the voices go before it.
  const sending = kind => a.evaluate(kind => screens.peers.at(-1).getSenders().find(s => s.track?.kind === kind).getParameters().encodings[0], kind);
  await expect.poll(async () => (await sending("video")).maxBitrate).toBe(2_500_000);
  await expect.poll(async () => (await sending("audio")).priority).toBe("high");
  // Above the conversation, and the conversation still there to read and write in.
  const [picture, feed] = [await stage(b).boundingBox(), await b.locator("#feed").boundingBox()];
  expect(picture.y + picture.height).toBeLessThanOrEqual(feed.y + 1);
  expect(feed.height).toBeGreaterThanOrEqual(128);
  // With the panel folded the picture grows, and still leaves room to read.
  await b.locator("#audioCallMinimize").click();
  await expect.poll(async () => (await stage(b).boundingBox()).width).toBeGreaterThan(picture.width);
  expect((await b.locator("#feed").boundingBox()).height).toBeGreaterThanOrEqual(128);
  await b.locator("#audioCallRestore").click();
  await b.locator("#msg").fill("I can read it from here");
  await b.locator("#sendBtn").click();
  await expect(a.locator("#feed")).toContainText("I can read it from here");
  // The whole screen, and back.
  await b.locator("#screenStageFull").click();
  await expect.poll(() => b.evaluate(() => document.fullscreenElement?.id)).toBe("screenStage");
  await expect(b.locator("#screenStageFull")).toHaveText("Exit full screen");
  await b.locator("#screenStageFull").click();
  await expect.poll(() => b.evaluate(() => document.fullscreenElement)).toBeNull();
  // A question that needs an answer ends it too.
  await b.locator("#screenStageFull").click();
  await expect.poll(() => b.evaluate(() => document.fullscreenElement?.id)).toBe("screenStage");
  await b.evaluate(() => callTones.play("ring"));
  await expect.poll(() => b.evaluate(() => document.fullscreenElement)).toBeNull();
  await soundGoesOn(a, b);

  // The person sharing knows it, everywhere in Loca, and can stop it there.
  await expect(a.locator("#screenStageWho")).toHaveText("You are sharing your screen");
  await a.evaluate(() => joinRoom("lobby"));
  await expect(a.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await expect(stage(a)).toBeHidden();
  await expect(a.locator("#audioCallBarHost #audioCallScreen")).toHaveText("Sharing your screen");
  await a.getByRole("button", { name: "Stop sharing your screen" }).click();
  await expect(stage(b)).toHaveCount(0);
  expect(await liveScreens(a)).toBe(0);
  await expect(share(b)).toBeEnabled();
  await expect(status(b)).toHaveText("Connected");

  // The other's turn, from the side that answered the call; the browser's own bar stops it too.
  await share(b).click();
  await a.locator("#audioCallRestore").click();
  expect(await watching(a)).toEqual([1280, 720]);
  await b.evaluate(() => { const track = screens.tracks.at(-1); track.stop(); track.dispatchEvent(new Event("ended")); });
  await expect(stage(a)).toHaveCount(0);
  await expect(stage(b)).toHaveCount(0);
  // The call's end ends a screen as well.
  await share(b).click();
  await watching(a);
  await a.locator("#audioCallEnd").click();
  await expect(status(b)).toHaveText("Call ended.");
  for (const page of [a, b]) await expect(stage(page)).toHaveCount(0);
  expect(await liveScreens(b)).toBe(0);
  await expect(share(b)).toBeHidden();
  await close();
});

test("in a narrow window the panel folds away from over one's own picture, and the pill stops it", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const { a, b, close } = await inCall(browser, request, { ada: { viewport: { width: 900, height: 700 } } });
  await expect(a.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  await share(a).click();
  expect(await watching(a)).toEqual([1280, 720]);
  await expect(a.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await expect.poll(() => stageSeen(a)).toBe(true);
  await a.screenshot({ path: test.info().outputPath("sharing-own-narrow.png") });
  // Back from elsewhere by the pill: the picture, not the panel over it. A press while seeing it opens the panel.
  await a.evaluate(() => joinRoom("lobby"));
  await expect(stage(a)).toBeHidden();
  await a.locator("#audioCallRestore").click();
  await expect.poll(() => stageSeen(a)).toBe(true);
  await expect(a.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await a.locator("#audioCallRestore").click();
  await expect(a.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  await share(a).click();
  for (const page of [a, b]) await expect(stage(page)).toHaveCount(0);
  expect(await liveScreens(a)).toBe(0);
  await close();
});

test("a reload: the one who stays goes on sharing, and a sharer who reloads shares nothing until they press again", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const { p, a, b, close } = await inCall(browser, request);
  await share(a).click();
  await watching(b);
  await b.reload();
  await expect(status(b)).toHaveText("Connected", { timeout: 30_000 });
  // The page came back to another loca: the pill says whose screen is on, and a press on it shows it.
  await expect(b.locator("#audioCallBarHost #audioCallScreen")).toHaveText(`@${p.ada.name} is sharing their screen`);
  await b.locator("#audioCallRestore").click();
  expect(await watching(b)).toEqual([1280, 720]);
  expect(await a.evaluate(() => screens.asked.length)).toBe(1);
  await a.reload();
  await expect(status(a)).toHaveText("Connected", { timeout: 30_000 });
  await expect(status(b)).toHaveText("Connected", { timeout: 30_000 });
  for (const page of [a, b]) await expect(stage(page)).toHaveCount(0);
  expect(await a.evaluate(() => screens.asked.length)).toBe(0);
  await expect(share(a)).toHaveAttribute("aria-pressed", "false");
  await share(b).click();
  await a.locator("#audioCallRestore").click();
  await watching(a);
  await soundGoesOn(a, b);
  await close();
});

test("a sharer whose channel drops lets the screen go at once; the call comes back, sharing waits for a new press", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const p = await pair(request);
  const channels = [];
  const a = await openAs(browser, p.ada, p.room, { route: page => page.routeWebSocket("**/audio/ws", ws => {
    channels.push({ page: ws, server: ws.connectToServer() });
  }) });
  const b = await openAs(browser, p.deniz, p.room);
  await call(a, b);
  await share(a).click();
  await watching(b);
  const { page: near, server: far } = channels.at(-1);
  await Promise.all([near.close(), far.close()]);
  await expect.poll(() => liveScreens(a)).toBe(0);
  await expect(stage(a)).toHaveCount(0);
  await expect(stage(b)).toHaveCount(0);
  for (const page of [a, b]) await expect(status(page)).toHaveText("Connected", { timeout: 30_000 });
  await expect(share(a)).toHaveAttribute("aria-pressed", "false");
  await expect(stage(b)).toHaveCount(0);
  await share(a).click();
  await watching(b);
  await Promise.all([a, b].map(page => page.context().close()));
});

for (const older of ["caller", "answerer"]) {
  test(`with an older page as the ${older} the sound goes both ways and Share screen says what is missing`, async ({ browser, request }) => {
    test.setTimeout(90_000);
    const old = { old: true };
    const { p, a, b, close } = await inCall(browser, request, older === "caller" ? { ada: old } : { deniz: old });
    const [page, theirs] = older === "caller" ? [b, p.ada] : [a, p.deniz];
    await soundGoesOn(a, b);
    await expect(share(page)).toBeDisabled();
    await expect(share(page)).toHaveAccessibleName("Share screen");
    await expect(share(page)).toHaveAttribute("title", `@${theirs.name}'s page cannot show a screen yet: ask them to reload it`);
    await close();
  });
}

test("a phone that cannot share still watches: no Share button, and the panel folds away from over the picture", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { p, a, b, close } = await inCall(browser, request, { deniz: { share: "none", viewport: { width: 390, height: 780 } } });
  await expect(share(b)).toBeHidden();
  await expect(b.locator("#audioCallPanel")).not.toHaveClass(/minimized/);
  await share(a).click();
  expect(await watching(b)).toEqual([1280, 720]);
  await expect(b.locator("#audioCallPanel")).toHaveClass(/minimized/);
  await expect(b.locator("#audioCallScreen")).toHaveText(`@${p.ada.name} is sharing their screen`);
  await expect(b.locator("#msg")).toBeInViewport();
  const box = await stage(b).boundingBox();
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(390);
  await close();
});

test("a phone turned on its side gives the picture most of it, and the conversation is back upright", async ({ browser, request }, testInfo) => {
  test.setTimeout(90_000);
  const { a, b, close } = await inCall(browser, request, { deniz: { share: "none", viewport: { width: 390, height: 844 }, touch: true } });
  await b.locator("#msg").fill("half a sentence");
  await share(a).click();
  await watching(b);
  await b.setViewportSize({ width: 844, height: 390 });
  await expect.poll(() => stageSeen(b)).toBe(true);
  // Most of the phone is the picture's; the call's keys and Full screen are in reach.
  await expect.poll(async () => (await b.locator(".screenstage-picture").boundingBox()).height).toBeGreaterThan(230);
  const box = async (selector) => b.locator(selector).boundingBox();
  const pill = await box("#audioCallPanel");
  expect((await box(".screenstage")).y).toBeGreaterThanOrEqual(pill.y + pill.height);
  await expect(b.locator("#audioCallEnd")).toBeInViewport({ ratio: 1 });
  await expect(b.locator("#screenStageFull")).toBeInViewport({ ratio: 1 });
  await b.screenshot({ path: testInfo.outputPath("phone-on-its-side.png") });
  await b.setViewportSize({ width: 390, height: 844 });
  await expect(b.locator("#msg")).toBeInViewport();
  await expect(b.locator("#msg")).toHaveValue("half a sentence");
  await close();
});

test("on a phone the pill brings the picture into view from another loca and from under the search; a press while watching opens the panel", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { p, a, b, close } = await inCall(browser, request, { deniz: { share: "none", viewport: { width: 390, height: 844 } } });
  const panel = b.locator("#audioCallPanel"), pill = b.locator("#audioCallRestore");
  await b.evaluate(() => joinRoom("lobby"));
  await share(a).click();
  await expect(b.locator("#audioCallBarHost #audioCallScreen")).toHaveText(`@${p.ada.name} is sharing their screen`);
  expect(await stageSeen(b)).toBe(false);
  await pill.click();
  await expect.poll(() => stageSeen(b)).toBe(true);
  expect(await watching(b)).toEqual([1280, 720]);
  expect(await b.evaluate(() => [state.room, state.tab])).toEqual([p.room, "chat"]);
  await expect(panel).toHaveClass(/minimized/);
  // Already watching: the press is for the panel.
  await pill.click();
  await expect(panel).not.toHaveClass(/minimized/);
  await b.locator("#audioCallMinimize").click();
  await expect.poll(() => stageSeen(b)).toBe(true);
  // The search lies over the same Birebir; so does the Building's page.
  for (const cover of [() => openSearchView("plan"), () => switchTab("people")]) {
    await b.evaluate(cover);
    await expect.poll(() => stageSeen(b)).toBe(false);
    await pill.click();
    await expect.poll(() => stageSeen(b)).toBe(true);
    await expect(panel).toHaveClass(/minimized/);
    await expect(b.locator("#searchView")).toBeHidden();
  }
  // With no screen on, the pill opens the panel as it always did.
  await share(a).click();
  await expect(stage(b)).toHaveCount(0);
  await b.evaluate(() => joinRoom("lobby"));
  await pill.click();
  await expect(panel).not.toHaveClass(/minimized/);
  await close();
});

test("a screen the server does not take is let go at once, with the reason, and the call goes on", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const p = await pair(request);
  let refusal = null;
  const a = await openAs(browser, p.ada, p.room, { route: page => page.routeWebSocket("**/audio/ws", ws => {
    const server = ws.connectToServer();
    ws.onMessage(text => {
      const frame = JSON.parse(text);
      if (refusal && frame.t === "screen" && frame.on) ws.send(JSON.stringify({ t: "error", code: refusal, message: "no", call_id: frame.call_id }));
      else server.send(text);
    });
  }) });
  const b = await openAs(browser, p.deniz, p.room);
  await call(a, b);
  for (const [code, words] of [["invalid_state", "Your screen could not be shared just now. Try again."],
    ["screen_taken", `@${p.deniz.name} started sharing first.`]]) {
    refusal = code;
    await share(a).click();
    await expect(a.locator("#audioCallWarning")).toHaveText(words);
    expect(await liveScreens(a)).toBe(0);
    await expect(share(a)).toHaveAttribute("aria-pressed", "false");
    await expect(stage(a)).toHaveCount(0);
    await expect(status(a)).toHaveText("Connected");
  }
  refusal = null;
  await share(a).click();
  await watching(b);
  await expect(a.locator("#audioCallWarning")).toHaveText("");
  await Promise.all([a, b].map(page => page.context().close()));
});

test("a sound track that comes with the screen is stopped and never sent", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { a, b, close } = await inCall(browser, request, { ada: { share: "sound" } });
  await share(a).click();
  await watching(b);
  expect(await a.evaluate(() => screens.tracks.map(t => [t.kind, t.readyState]).sort())).toEqual([["audio", "ended"], ["video", "live"]]);
  await close();
});

for (const [how, leave] of [
  ["signs out", ({ a }) => a.evaluate(() => signOutHere())],
  ["loses the Birebir", async ({ p, request }) => {
    const closed = await request.post(`/building/birebirs/${encodeURIComponent(p.room)}/close`, { headers: MASTER, data: { archived: true } });
    expect(closed.ok(), await closed.text()).toBeTruthy();
  }],
]) {
  test(`a sharer who ${how} leaves no screen captured`, async ({ browser, request }) => {
    test.setTimeout(90_000);
    const { p, a, b, close } = await inCall(browser, request);
    await share(a).click();
    await watching(b);
    expect(await liveScreens(a)).toBe(1);
    await leave({ p, a, request });
    await expect.poll(() => liveScreens(a), { timeout: 20_000 }).toBe(0);
    expect(await a.evaluate(() => screens.tracks.length)).toBe(1); // the same page, its track ended
    for (const page of [a, b]) await expect(stage(page)).toHaveCount(0, { timeout: 20_000 });
    await close();
  });
}

test("two who press at the same moment: the first one's screen is on, the second's is let go and told why", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { a, b, close } = await inCall(browser, request, { ada: { share: "held" }, deniz: { share: "held" } });
  await share(a).click(); await share(b).click();
  for (const page of [a, b]) await expect.poll(() => page.evaluate(() => !!screens.choose)).toBe(true);
  await Promise.all([a, b].map(page => page.evaluate(() => screens.choose())));
  await expect.poll(async () => (await liveScreens(a)) + (await liveScreens(b))).toBe(1);
  const [first, second] = (await liveScreens(a)) ? [a, b] : [b, a];
  await watching(second);
  await expect(share(first)).toHaveAttribute("aria-pressed", "true");
  await expect(share(second)).toBeDisabled();
  await expect(status(first)).toHaveText("Connected");
  await close();
});

test("a chooser cancelled, refused or left open past the call shares nothing", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { a, b, close } = await inCall(browser, request, { ada: { share: "held" } });
  const fail = value => a.evaluate(value => { screens.fail = value; }, value);
  await fail({ name: "NotAllowedError", message: "Permission denied" });
  await share(a).click();
  await expect(share(a)).toBeEnabled();
  await expect(a.locator("#audioCallWarning")).toHaveText("");
  await fail({ name: "NotAllowedError", message: "Permission denied by system" });
  await share(a).click();
  await expect(a.locator("#audioCallWarning")).toHaveText("Your screen could not be shared. Check that the browser and the system allow it.");
  await expect(share(a)).toBeEnabled();
  await fail(null);
  await share(a).click();
  await expect(a.locator("#audioCallWarning")).toHaveText("");
  // One chooser at a time, and the other side sees nothing of it.
  await expect(share(a)).toBeDisabled();
  await expect(stage(b)).toHaveCount(0);
  await b.locator("#audioCallEnd").click();
  await expect(status(a)).toHaveText("Call ended.");
  await a.evaluate(() => screens.choose());
  await expect.poll(() => a.evaluate(() => screens.tracks.map(t => t.readyState))).toEqual(["ended"]);
  await expect(stage(a)).toHaveCount(0);
  await close();
});

test("the browser takes what the page asks for: its own chooser gives one picture track, at most 1920 by 1080", async ({ browser, request }) => {
  const p = await pair(request);
  const page = await openAs(browser, p.ada, p.room, { share: "native" });
  await page.locator("#msg").click(); // a chooser opens only after a press
  const track = await page.evaluate(async () => {
    const track = await screenView.pick();
    const { width, height } = track.getSettings();
    const told = { kind: track.kind, hint: track.contentHint, width, height };
    track.stop();
    return told;
  });
  expect(track).toMatchObject({ kind: "video", hint: "detail" });
  expect(track.width).toBeLessThanOrEqual(1920);
  expect(track.height).toBeLessThanOrEqual(1080);
  await page.context().close();
});
