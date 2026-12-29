// A shared screen in the Meeting's page, the server's side of the audio channel played by the test and media faked
// (support/meeting.js): who gets the key, one screen at a time, everything that stops one, what a refusal, a reload, a
// restart and an older server do, and the stage as the sharer and the others see it. meeting-real.spec.js moves real pictures.
const { test, expect } = require("./support/suite")(__filename);
const { stage, openAs, fakeChannel, fakeMedia, offerSdp, roster, joinAndConnect } = require("./support/meeting");

const KEREM = ["kerem", "p-kerem", 2], LALE = ["lale", "p-lale", 3];
async function seated(page, request, { as = "ada", screens = true, screen = true, sharer = "", ranks = {}, before = null } = {}) {
  const s = await stage(request, { members: ["ada"] });
  const me = as === "smaster" ? s.people.smaster : s.people.ada;
  await fakeMedia(page);
  if (before) await before();
  const signal = await fakeChannel(page, me, { screens });
  await openAs(page, me, s.room);
  if (as === "smaster") { await page.evaluate(() => setSeat(true)); await expect.poll(() => page.evaluate(() => isWatchingDoor())).toBe(false); }
  const people = [[me.name, me.id, 1], [...KEREM, ranks.kerem], [...LALE, ranks.lale]].map(p => p.filter(x => x !== undefined));
  let rev = 1;
  await joinAndConnect(page, signal, s.room, { people, rev, screen, sharer });
  // The server's word on whose screen it is.
  const shows = (who, list = people) => signal.send(roster(s.room, ++rev, list, { screen: who }));
  return { ...s, me, signal, people, shows };
}
const panel = page => page.locator("#meetingPanel");
const key = page => panel(page).locator('[data-meeting="share"]');
const picture = page => page.locator("#screenStage");
const warning = page => panel(page).locator(".meeting-warning");
const asked = signal => signal.sent("meeting_screen").map(f => f.on);
const live = page => page.evaluate(() => meetingMock.screens.filter(t => t.readyState === "live").length);
// What is on this page's own video line.
const sending = page => page.evaluate(() => meetingMock.pcs.at(-1)?.transceivers.find(t => t.mid === "12")?.sender.track?.label || "");
// How that line is held: the rate, the frames and the place after the voices.
const held = page => page.evaluate(() => meetingMock.pcs.at(-1).transceivers.find(t => t.mid === "12").sender.encodings);
const HELD = [{ maxBitrate: 2_500_000, maxFramerate: 15, priority: "very-low" }];
const watched = page => page.evaluate(() => $("screenStageVideo")?.srcObject?.getTracks()[0].label || "");
async function sharing(page, s) {
  await key(page).click();
  await expect.poll(() => asked(s.signal).at(-1)).toBe(true);
  s.shows(s.me.id);
  await expect.poll(() => sending(page)).toBe("screen");
}

// The page's channel goes and comes back; `missed` is what the server says to the page before its seat.
async function away(page, s, missed = []) {
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 3, started_at: Date.now() - 134_000, full: false }] });
  const joins = s.signal.sent("meeting_join").length;
  await s.signal.connections.at(-1).close({ code: 1012 });
  await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 20_000 }).toBeGreaterThan(joins);
  for (const frame of missed) s.signal.send(frame);
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
}

test("a person shares from the panel: asked of the server first, sent once it names them, and stopped from the panel", async ({ page, request }) => {
  const s = await seated(page, request);
  expect(s.signal.last("meeting_join").screen).toBe(true);
  await expect(key(page)).toHaveAccessibleName("Share screen");
  await expect(key(page)).toHaveAttribute("title", "Share your screen, a window or a tab");
  await expect(picture(page)).toHaveCount(0);
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true]);
  expect(s.signal.last("meeting_screen").room).toBe(s.room);
  // Not one picture before the server has said whose screen it is.
  expect(await sending(page)).toBe("");
  s.shows(s.me.id);
  await expect.poll(() => sending(page)).toBe("screen");
  await expect.poll(() => held(page)).toEqual(HELD);
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).transceivers[0].sender.encodings)).toEqual([{ priority: "high" }]);
  await expect(page.locator("#screenStageWho")).toHaveText("You are sharing your screen");
  await expect(key(page)).toHaveAccessibleName("Stop sharing your screen");
  await expect(key(page)).toHaveAttribute("aria-pressed", "true");
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true, false]);
  await expect(picture(page)).toHaveCount(0);
  expect([await sending(page), await live(page)]).toEqual(["", 0]);
  s.shows("");
  await expect(key(page)).toHaveAttribute("aria-pressed", "false");
  // Again, stopped on the stage, and again, by the browser's own bar.
  await sharing(page, s);
  await page.locator("#screenStageStop").click();
  await expect(picture(page)).toHaveCount(0);
  s.shows("");
  await expect(key(page)).toHaveAttribute("aria-pressed", "false");
  await sharing(page, s);
  await page.evaluate(() => { const track = meetingMock.screens.at(-1); track.stop(); track.onended(); });
  await expect.poll(() => asked(s.signal)).toEqual([true, false, true, false, true, false]);
  await expect(picture(page)).toHaveCount(0);
  expect([await sending(page), await live(page)]).toEqual(["", 0]);
});

test("someone else's screen stands above the conversation with whose it is, and nobody else can share meanwhile", async ({ page, request }) => {
  const s = await seated(page, request);
  s.shows("p-kerem");
  await expect(picture(page)).toBeVisible();
  await expect(page.locator("#screenStageWho")).toHaveText("@kerem's screen");
  expect(await watched(page)).toBe("remote-13");
  await expect(page.locator("#screenStageFull")).toBeVisible();
  await expect(page.locator("#screenStageStop")).toBeHidden();
  // Five keys, and none over the panel's edge.
  const [around, ...keys] = await panel(page).evaluate(el => [el, ...el.querySelectorAll(".meeting-keys .meeting-key:not([data-meeting=show])")]
    .map(x => { const { left, right } = x.getBoundingClientRect(); return { left, right }; }));
  expect(keys).toHaveLength(5);
  for (const k of keys) { expect(k.left).toBeGreaterThan(around.left + 16); expect(k.right).toBeLessThan(around.right - 16); }
  await expect(panel(page).locator('[data-person="p-kerem"] .meeting-badges')).toHaveText("sharing screen");
  await expect(key(page)).toHaveAttribute("aria-disabled", "true");
  // The key keeps its name, whole; whose screen is on is its reason.
  await expect(key(page)).toHaveAccessibleName("Share screen");
  await expect(key(page).locator(".meeting-caption")).toHaveText("Share screen");
  await expect(key(page)).toHaveAttribute("title", "@kerem is sharing their screen");
  await key(page).click({ force: true });
  // Elsewhere in Loca the stage waits out of view, and is there again on the way back.
  await page.evaluate(() => joinRoom("lobby"));
  await expect(picture(page)).toBeHidden();
  await page.evaluate(r => joinRoom(r), s.room);
  await expect(picture(page)).toBeVisible();
  // The sharer changes without a gap, then stops.
  s.shows("p-lale");
  await expect(page.locator("#screenStageWho")).toHaveText("@lale's screen");
  s.shows("");
  await expect(picture(page)).toHaveCount(0);
  await expect(key(page)).not.toHaveAttribute("aria-disabled", "true");
  expect([asked(s.signal), await page.evaluate(() => meetingMock.screens.length)]).toEqual([[], 0]);
});

test("someone who joins while a screen is shared sees it at once", async ({ page, request }) => {
  await seated(page, request, { sharer: "p-kerem" });
  await expect(page.locator("#screenStageWho")).toHaveText("@kerem's screen");
  expect(await watched(page)).toBe("remote-13");
});

test("of two who press at once the second is told, and their capture ends", async ({ page, request }) => {
  const s = await seated(page, request);
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true]);
  s.signal.send({ t: "meeting_error", room: s.room, for: "meeting_screen", code: "sharing" });
  await expect(warning(page)).toHaveText("Someone else started sharing first.");
  expect([await live(page), await sending(page)]).toEqual([0, ""]);
  s.shows("p-kerem");
  await expect(page.locator("#screenStageWho")).toHaveText("@kerem's screen");
  // The roster's word may come before the refusal.
  s.shows("");
  await expect(picture(page)).toHaveCount(0);
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true, true]);
  s.shows("p-lale");
  await expect(warning(page)).toHaveText("@lale started sharing first.");
  expect([await live(page), await sending(page)]).toEqual([0, ""]);
});

test("the browser's chooser: cancelled, held open while another starts or the meeting ends, and refused by the system", async ({ page, request }) => {
  const s = await seated(page, request);
  await page.evaluate(() => { meetingMock.screen = { name: "NotAllowedError", message: "Permission denied" }; });
  await key(page).click();
  await expect(key(page)).not.toHaveAttribute("aria-disabled", "true");
  await expect(warning(page)).toBeHidden();
  await page.evaluate(() => { meetingMock.screen = { name: "NotAllowedError", message: "Permission denied by system" }; });
  await key(page).click();
  await expect(warning(page)).toHaveText("Your screen could not be shared. Check that the browser and the system allow it.");
  // Open: a second press opens no second one.
  await page.evaluate(() => { meetingMock.screen = "held"; });
  await key(page).click();
  await expect(key(page)).toHaveAttribute("aria-disabled", "true");
  s.shows("p-kerem");
  await expect(picture(page)).toBeVisible();
  await page.evaluate(() => meetingMock.choose());
  await expect(warning(page)).toHaveText("@kerem started sharing first.");
  expect(await live(page)).toBe(0);
  s.shows("");
  await expect(key(page)).not.toHaveAttribute("aria-disabled", "true");
  await key(page).click();
  await expect(key(page)).toHaveAttribute("aria-disabled", "true");
  s.signal.send({ t: "meeting_left", room: s.room, reason: "ended", by: "kerem" });
  await expect(panel(page)).toBeHidden();
  await page.evaluate(() => meetingMock.choose());
  await expect.poll(() => page.evaluate(() => meetingMock.screens.length)).toBe(2);
  await expect.poll(() => live(page)).toBe(0);
  expect(asked(s.signal)).toEqual([]);
});

test("a rank may stop the screen of someone they may mute; the one stopped is told who did it", async ({ page, request }) => {
  const s = await seated(page, request, { as: "smaster" });
  s.shows("p-kerem");
  await panel(page).locator('[data-person="p-kerem"]').getByRole("button", { name: "Actions for @kerem" }).click();
  // Every item is in view as the menu opens, with the panel's list at its foot.
  await expect(page.getByRole("menuitem")).toHaveCount(4);
  for (const item of await page.getByRole("menuitem").all()) await expect(item).toBeInViewport({ ratio: 1 });
  await page.getByRole("menuitem", { name: "Stop their screen" }).click();
  await expect.poll(() => s.signal.sent("meeting_screen_stop")).toEqual([{ t: "meeting_screen_stop", room: s.room, principal: "p-kerem" }]);
  s.shows("");
  await expect(picture(page)).toHaveCount(0);
  await panel(page).locator('[data-person="p-kerem"]').getByRole("button", { name: "Actions for @kerem" }).click();
  await expect(page.getByRole("menuitem", { name: "Mute" })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "Stop their screen" })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await sharing(page, s);
  s.signal.send({ t: "meeting_screen_stopped", room: s.room, by: "lale" });
  await expect(warning(page)).toHaveText("@lale stopped your screen.");
  await expect(picture(page)).toHaveCount(0);
  expect([await live(page), await sending(page)]).toEqual([0, ""]);
  // Stopped by the server: nothing is asked of it again.
  expect(asked(s.signal)).toEqual([true]);
});

test("a member has no way to stop another's screen", async ({ page, request }) => {
  const s = await seated(page, request);
  s.shows("p-kerem");
  await panel(page).locator('[data-person="p-kerem"]').getByRole("button", { name: "Actions for @kerem" }).click();
  await expect(page.getByRole("menuitem")).toHaveText(["Silence for me"]);
});

test("a new connection carries the screen on; a server that came back is asked again", async ({ page, request }) => {
  const s = await seated(page, request);
  await sharing(page, s);
  // Media made the connection anew: the same picture goes on the new line.
  s.signal.send({ t: "meeting_reset", room: s.room });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp({ screen: true }) });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.length)).toBe(2);
  await expect.poll(() => sending(page)).toBe("screen");
  expect(await live(page)).toBe(1);
  // The socket went and came back to a server that knows no sharer.
  await away(page, s);
  await expect.poll(() => asked(s.signal)).toEqual([true, true]);
  s.shows("");
  await expect(key(page)).toHaveAttribute("aria-pressed", "true");
  s.shows(s.me.id);
  await expect(page.locator("#screenStageWho")).toHaveText("You are sharing your screen");
  expect(await live(page)).toBe(1);
  // The server says it is nobody's although it had been ours: the capture ends.
  s.shows("");
  await expect(warning(page)).toHaveText("Your screen is no longer shared.");
  expect(await live(page)).toBe(0);
});

test("a screen stopped by a rank while its sharer was away stays stopped when they are back", async ({ page, request }) => {
  const s = await seated(page, request);
  await sharing(page, s);
  await away(page, s, [{ t: "meeting_screen_stopped", room: s.room, by: "lale" }]);
  await expect(warning(page)).toHaveText("@lale stopped your screen.");
  await expect(picture(page)).toHaveCount(0);
  s.shows("");
  await expect(key(page)).toHaveAttribute("aria-pressed", "false");
  expect([await live(page), await sending(page), asked(s.signal)]).toEqual([0, "", [true]]);
  // Shared again by a press, not before.
  await sharing(page, s);
  expect(asked(s.signal)).toEqual([true, true]);
});

test("a new connection's picture is held to the same rate, also where the browser has nothing to hold before it is up", async ({ page, request }) => {
  const s = await seated(page, request);
  await sharing(page, s);
  await page.evaluate(() => { meetingMock.lateEncodings = true; });
  s.signal.send({ t: "meeting_reset", room: s.room });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp({ screen: true }) });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.length)).toBe(2);
  await expect.poll(() => sending(page)).toBe("screen");
  await expect.poll(() => s.signal.last("meeting_answer").n).toBe(2);
  expect(await held(page)).toEqual([]);
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  await expect.poll(() => held(page)).toEqual(HELD);
});

test("Share works at once after one's own Stop, before the roster has said so", async ({ page, request }) => {
  const s = await seated(page, request);
  await sharing(page, s);
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true, false]);
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true, false, true]);
  expect(await live(page)).toBe(1);
});

test("a picture held for a slow line says so, alone, until it moves again", async ({ page, request }) => {
  const s = await seated(page, request, { sharer: "p-kerem" });
  const still = page.locator("#screenStagePaused");
  const pause = paused => s.signal.send({ t: "meeting_screen_paused", room: s.room, paused });
  await expect(picture(page)).toBeVisible();
  await expect(still).toBeHidden();
  pause(true);
  await expect(still).toHaveText("Paused: your connection is slow");
  await expect(still).toBeInViewport({ ratio: 1 });
  // A roster that comes meanwhile changes nothing of it.
  s.shows("p-kerem", s.people.slice(0, 2));
  await expect(panel(page).locator("[data-person]")).toHaveCount(2);
  await expect(still).toBeVisible();
  pause(false);
  await expect(still).toBeHidden();
  // A new connection starts with nothing held.
  pause(true);
  await expect(still).toBeVisible();
  s.signal.send({ t: "meeting_reset", room: s.room });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp({ screen: true }) });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.length)).toBe(2);
  await expect(still).toBeHidden();
  // Back from a server that restarted: only what is said after the seat counts.
  pause(true);
  await expect(still).toBeVisible();
  await away(page, s);
  await expect(still).toBeHidden();
  pause(true);
  await expect(still).toBeVisible();
  // And one's own screen is never called paused.
  s.shows("");
  await sharing(page, s);
  pause(true);
  await expect(page.locator("#screenStageWho")).toHaveText("You are sharing your screen");
  await expect(still).toBeHidden();
});

test("the next person's name never stands over the last one's picture", async ({ page, request }) => {
  const s = await seated(page, request, { sharer: "p-kerem" });
  await expect(picture(page)).toBeVisible();
  const waiting = page.locator(".screenstage-wait");
  await page.evaluate(() => {
    const video = $("screenStageVideo");
    for (const [side, size] of [["videoWidth", 1280], ["videoHeight", 720]]) Object.defineProperty(video, side, { value: size });
    video.dispatchEvent(new Event("loadeddata"));
  });
  await expect(waiting).toBeHidden();
  // Another name for the same person: the picture stays.
  s.shows("p-kerem", s.people.map(p => p[1] === "p-kerem" ? ["kerem-two", ...p.slice(1)] : p));
  await expect(page.locator("#screenStageWho")).toHaveText("@kerem-two's screen");
  await expect(waiting).toBeHidden();
  s.shows("p-lale");
  await expect(page.locator("#screenStageWho")).toHaveText("@lale's screen");
  await expect(waiting).toBeVisible();
  expect(await watched(page)).toBe("remote-13");
});

test("Still there? brings the page out of full screen, once, so it can be answered", async ({ page, request }) => {
  test.setTimeout(120_000);
  await page.clock.install();
  const s = await seated(page, request, { sharer: "p-kerem" });
  const whole = () => page.evaluate(() => document.fullscreenElement?.id || "");
  await page.locator("#screenStageFull").click();
  await expect.poll(whole).toBe("screenStage");
  await page.clock.fastForward(119 * 60_000);
  expect(await whole()).toBe("screenStage");
  await page.clock.runFor(70_000);
  await expect(panel(page).locator(".meeting-ask")).toContainText("Still there?");
  await expect.poll(whole).toBe("");
  // Back in full screen without an answer: it is asked once.
  await page.locator("#screenStageFull").click();
  await expect.poll(whole).toBe("screenStage");
  await page.clock.runFor(5000);
  expect(await whole()).toBe("screenStage");
});

test("a join asks for screens by the media process there is, also when that one came with the page open", async ({ page, request }) => {
  const s = await seated(page, request, { screens: false, screen: false });
  let joins = 1;
  const again = async features => {
    await panel(page).getByRole("button", { name: "Leave meeting" }).click();
    await expect(panel(page)).toBeHidden();
    s.signal.send({ t: "meeting_available", available: false, features: [] });
    await expect(page.locator("#meetingStartBtn")).toBeHidden();
    s.signal.send({ t: "meeting_available", available: true, features });
    await page.locator("#meetingStartBtn").click();
    await expect.poll(() => s.signal.sent("meeting_join").length).toBe(++joins);
    s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
    return s.signal.last("meeting_join").screen;
  };
  expect(s.signal.last("meeting_join").screen).toBe(undefined);
  expect(await again(["meeting", "meeting_screen"])).toBe(true);
  expect(await again(["meeting"])).toBe(undefined);
});

test("a page that shares nothing says so when the roster names it, as after a reload", async ({ page, request }) => {
  const s = await seated(page, request);
  s.shows(s.me.id);
  await expect.poll(() => asked(s.signal)).toEqual([false]);
  await expect(picture(page)).toHaveCount(0);
  await expect(key(page)).toHaveAttribute("aria-pressed", "false");
});

test("leaving, and a line that fails, end the capture", async ({ page, request }) => {
  const s = await seated(page, request);
  await page.evaluate(() => { meetingMock.lineFails = true; });
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true]);
  s.shows(s.me.id);
  await expect(warning(page)).toHaveText("Your screen could not be shared. Check that the browser and the system allow it.");
  await expect.poll(() => asked(s.signal).slice(0, 2)).toEqual([true, false]);
  expect(await live(page)).toBe(0);
  s.shows("");
  await page.evaluate(() => { meetingMock.lineFails = false; });
  await sharing(page, s);
  await panel(page).getByRole("button", { name: "Leave meeting" }).click();
  await expect(panel(page)).toBeHidden();
  await expect(picture(page)).toHaveCount(0);
  expect(await live(page)).toBe(0);
});

for (const [what, options] of [
  ["an older server", { screens: false, screen: false }],
  ["an older media process", { screens: true, screen: false }],
]) {
  test(`${what}: no key, no stage, and the meeting as before`, async ({ page, request }) => {
    const s = await seated(page, request, options);
    expect("screen" in s.signal.last("meeting_join")).toBe(options.screens);
    await expect(panel(page).getByRole("button", { name: "Raise hand" })).toBeVisible();
    await expect(key(page)).toHaveCount(0);
    await expect(picture(page)).toHaveCount(0);
  });
}

for (const size of [{ width: 1280, height: 900 }, { width: 390, height: 800 }]) {
  test(`the five keys stay inside the panel side by side in a wide font, and the people start at its top, at ${size.width}`, async ({ page, request }) => {
    await page.setViewportSize(size);
    const s = await seated(page, request, { as: "smaster" });
    await expect(key(page)).toBeVisible();
    // The faces some themes and people choose are monospaced, wider than the sans one.
    await page.addStyleTag({ content: "#meetingPanel, #meetingPanel * { font-family: 'DejaVu Sans Mono', 'Liberation Mono', monospace !important; }" });
    const room = await panel(page).evaluate(el => {
      const box = el.getBoundingClientRect(), style = getComputedStyle(el), of = e => e.getBoundingClientRect();
      const left = box.left + parseFloat(style.paddingLeft), right = box.right - parseFloat(style.paddingRight);
      const keys = [...el.querySelectorAll(".meeting-keys .meeting-key")].filter(k => k.getClientRects().length).map(k => {
        const parts = [...k.querySelectorAll(".meeting-disc, .meeting-caption")].map(of);
        return { left: Math.min(...parts.map(b => b.left)), right: Math.max(...parts.map(b => b.right)), top: Math.round(parts[0].top) };
      });
      return { keys: keys.length, tops: new Set(keys.map(k => k.top)).size,
        inside: keys.every(k => k.left >= left - 1 && k.right <= right + 1),
        apart: keys.every((k, i) => !i || k.left >= keys[i - 1].right),
        fits: el.scrollWidth <= el.clientWidth,
        faces: of(el.querySelector(".meeting-grid [data-person]")).top - of(el.querySelector(".meeting-head")).bottom };
    });
    expect(room).toMatchObject({ keys: 5, tops: 1, inside: true, apart: true, fits: true });
    expect(room.faces).toBeLessThan(60);
    if (process.env.SHOT_DIR) await page.screenshot({ path: `${process.env.SHOT_DIR}/keys-${size.width}.png` });
    expect(s.signal.sent("meeting_join").length).toBe(1);
  });
}

test("a browser that cannot capture a screen has no key and still watches", async ({ page, request }) => {
  const s = await seated(page, request, { before: () => page.addInitScript(() => { meetingMock.screen = "none"; }) });
  await expect(panel(page).getByRole("button", { name: "Raise hand" })).toBeVisible();
  await expect(key(page)).toHaveCount(0);
  s.shows("p-kerem");
  await expect(page.locator("#screenStageWho")).toHaveText("@kerem's screen");
});

test("the pill keeps Stop sharing while one shares, and has no Share", async ({ page, request }) => {
  const s = await seated(page, request);
  await panel(page).getByRole("button", { name: "Minimize meeting panel" }).click();
  await expect(panel(page)).toHaveClass(/minimized/);
  await expect(key(page)).toBeHidden();
  await panel(page).getByRole("button", { name: "Show meeting panel" }).click();
  await sharing(page, s);
  await page.evaluate(() => joinRoom("lobby"));
  await expect(panel(page)).toHaveClass(/minimized/);
  await expect(key(page)).toBeVisible();
  await key(page).click();
  await expect.poll(() => asked(s.signal)).toEqual([true, false]);
  expect(await live(page)).toBe(0);
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 844 } });
  test("one's own screen stands as large as another's, with the panel folded away from over it", async ({ page, request }) => {
    const s = await seated(page, request);
    const box = () => page.locator("#screenStage .screenstage-picture").boundingBox();
    s.shows("p-kerem");
    await expect(picture(page)).toBeInViewport();
    const theirs = await box();
    s.shows("");
    await expect(picture(page)).toHaveCount(0);
    await panel(page).getByRole("button", { name: "Show meeting panel" }).click();
    await sharing(page, s);
    await expect(panel(page)).toHaveClass(/minimized/);
    await expect(page.locator("#screenStageWho")).toHaveText("You are sharing your screen");
    const own = await box();
    expect([own.width, own.height].map(Math.round)).toEqual([theirs.width, theirs.height].map(Math.round));
    await expect(page.locator("#screenStageStop")).toBeInViewport({ ratio: 1 });
    // Back from elsewhere by the pill: the picture again, not the panel over it.
    await page.evaluate(() => joinRoom("lobby"));
    await expect(picture(page)).toBeHidden();
    await panel(page).locator(".meeting-pillline").click();
    await expect(picture(page)).toBeVisible();
    await expect(panel(page)).toHaveClass(/minimized/);
    // Opened by the person, the panel stays open when the channel comes back and the screen is named again.
    await panel(page).getByRole("button", { name: "Show meeting panel" }).click();
    await away(page, s);
    await expect.poll(() => asked(s.signal)).toEqual([true, true]);
    s.shows(s.me.id);
    await expect.poll(() => sending(page)).toBe("screen");
    await expect(panel(page)).not.toHaveClass(/minimized/);
  });
  test("a screen that starts folds the panel, so the picture is in view", async ({ page, request }) => {
    const s = await seated(page, request);
    await expect(panel(page)).not.toHaveClass(/minimized/);
    s.shows("p-kerem");
    await expect(panel(page)).toHaveClass(/minimized/);
    await expect(picture(page)).toBeInViewport();
    // Opened again by the person, it stays open while the same screen goes on.
    await panel(page).getByRole("button", { name: "Show meeting panel" }).click();
    s.shows("p-kerem");
    await expect(panel(page)).not.toHaveClass(/minimized/);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    // Elsewhere in the Building, then back by the pill: the picture, with the panel folded, not over it.
    for (const away of [() => joinRoom("lobby"), () => switchTab("people")]) {
      await page.evaluate(away);
      await expect(picture(page)).toBeHidden();
      await panel(page).locator(".meeting-pillline").click();
      await expect(picture(page)).toBeVisible();
      await expect(panel(page)).toHaveClass(/minimized/);
      await expect(page.locator("#screenStageWho")).toBeInViewport({ ratio: 1 });
    }
    // With nobody sharing the pill brings the panel, as ever.
    s.shows("");
    await expect(picture(page)).toHaveCount(0);
    await page.evaluate(() => joinRoom("lobby"));
    await panel(page).locator(".meeting-pillline").click();
    await expect.poll(() => page.evaluate(() => state.room)).toBe(s.room);
    await expect(panel(page)).not.toHaveClass(/minimized/);
  });
});
