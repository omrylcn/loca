// Calling a person into a Meeting, one page against a server the test plays (support/meeting.js): what each frame draws, the keyboard, names that try to be markup, refusals, a dropped channel and an older server.
const { test, expect } = require("./support/suite")(__filename);
const { stage, openAs, fakeChannel, fakeMedia, offerSdp, roster, joinAndConnect } = require("./support/meeting");

const ADA = { principal_id: "p-ada", name: "ada", seated: true, calling: false };
const LALE = { principal_id: "p-lale", name: "lale", seated: false, calling: false };
const EVIL = { principal_id: "p-evil", name: '<img src=x onerror="window.hit=1">', seated: false, calling: false };
const summary = (room, calls) => ({ t: "meetings", rooms: [{ room, count: 1, started_at: Date.now() - 60_000, full: false, agents: 0, transcript: false, ...(calls === null ? {} : { calls }) }] });
const panel = page => page.locator("#meetingPanel");
const callKey = page => panel(page).getByRole("button", { name: "Call someone" });
const find = page => panel(page).getByRole("searchbox", { name: "Find a person" });
const rows = page => panel(page).locator(".meeting-callrow");
const row = (page, id) => panel(page).locator(`.meeting-callrow[data-call="${id}"]`);
const stateOf = (page, id) => row(page, id).locator(".meeting-callstate");
const incoming = page => page.locator("#audioCallPanel");
const status = page => page.locator("#audioCallStatus");

async function seated(page, request, { calls = true } = {}) {
  const s = await stage(request, { members: ["ece"] }), me = s.people.ece;
  await fakeMedia(page);
  const signal = await fakeChannel(page, me);
  await openAs(page, me, s.room);
  signal.send(summary(s.room, calls));
  await joinAndConnect(page, signal, s.room, { people: [[me.name, me.id, 1]] });
  return { ...s, me, signal };
}
async function listed(page, s, people = [ADA, LALE], seats_full = false) {
  const asked = s.signal.sent("meeting_callable").length;
  await callKey(page).click();
  await expect.poll(() => s.signal.sent("meeting_callable").length).toBe(asked + 1);
  s.signal.send({ t: "meeting_callable", room: s.room, people, seats_full });
  await expect(rows(page)).toHaveCount(people.length);
}
const told = (s, who, state) => s.signal.send({ t: "meeting_call_state", room: s.room, principal: who.principal_id, name: who.name, state });

test("the list is searched, a call goes by the keyboard, and each state reads as the server says", async ({ page, request }) => {
  const s = await seated(page, request);
  await listed(page, s);
  await expect(find(page)).toBeFocused();
  await expect(row(page, "p-ada").getByText("seated here")).toBeVisible();
  await expect(row(page, "p-lale").getByText("seated here")).toBeHidden();
  await page.keyboard.type("LAL");
  await expect(rows(page)).toHaveCount(1);
  await expect(row(page, "p-lale")).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(row(page, "p-lale").getByRole("button", { name: "Call @lale" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => s.signal.sent("meeting_call")).toEqual([{ t: "meeting_call", room: s.room, principal: "p-lale" }]);
  await expect(stateOf(page, "p-lale")).toHaveText("Calling…");
  // The same button takes it back, the focus still on it.
  await expect(row(page, "p-lale").getByRole("button", { name: "Cancel the call to @lale" })).toBeFocused();
  told(s, LALE, "ringing");
  for (const [state, text] of [["declined", "Declined"], ["no_answer", "No answer"], ["busy", "Busy"], ["away", "Not here"], ["full", "The meeting is full"], ["accepted", "Joining…"]]) {
    told(s, LALE, state);
    await expect(stateOf(page, "p-lale")).toHaveText(text);
  }
  // Escape closes the list and gives the focus back; the call that goes on stays in view.
  await find(page).focus();
  await page.keyboard.press("Escape");
  await expect(find(page)).toBeHidden();
  await expect(callKey(page)).toBeFocused();
  await expect(stateOf(page, "p-lale")).toHaveText("Joining…");
  await expect(panel(page)).toBeVisible();
  s.signal.send(roster(s.room, 9, [[s.me.name, s.me.id, 1], ["lale", "p-lale", 2]]));
  await expect(rows(page)).toHaveCount(0);
});

test("after a channel that dropped the list says who rings, and a Cancel that finds no ring clears the row", async ({ page, request }) => {
  const s = await seated(page, request);
  await listed(page, s, [ADA, LALE]);
  const list = (...who) => s.signal.send({ t: "meeting_callable", room: s.room, people: [ADA, LALE].map(p => ({ ...p, calling: who.includes(p) })), seats_full: false });
  list(ADA);
  await expect(stateOf(page, "p-ada")).toHaveText("Calling…");
  list(LALE);
  await expect(stateOf(page, "p-ada")).toHaveText("");
  await expect(stateOf(page, "p-lale")).toHaveText("Calling…");
  // Someone on their way does not ring, and stays as they are.
  told(s, ADA, "accepted");
  list(LALE);
  await expect(stateOf(page, "p-ada")).toHaveText("Joining…");
  await row(page, "p-lale").getByRole("button", { name: "Cancel the call to @lale" }).click();
  await expect.poll(() => s.signal.sent("meeting_call_cancel")).toEqual([{ t: "meeting_call_cancel", room: s.room, principal: "p-lale" }]);
  s.signal.send({ t: "meeting_call_state", room: s.room, principal: "p-lale", name: "", state: "cancelled" });
  await expect(stateOf(page, "p-lale")).toHaveText("");
  await expect(row(page, "p-lale").getByRole("button", { name: "Call @lale" })).toBeVisible();
});

test("a refusal says why and leaves the person as they were", async ({ page, request }) => {
  const s = await seated(page, request);
  await listed(page, s, [ADA], true);
  await expect(panel(page).locator(".meeting-callnote")).toHaveText("This loca has no free seat: only people seated here can be called.");
  const refuse = async (code, text) => {
    await row(page, "p-ada").getByRole("button").click();
    await expect(stateOf(page, "p-ada")).toHaveText("Calling…");
    s.signal.send({ t: "meeting_error", room: s.room, code, for: "meeting_call" });
    await expect(panel(page).locator(".meeting-callwarn")).toHaveText(text);
    await expect(stateOf(page, "p-ada")).toHaveText("");
  };
  await refuse("full", "This meeting is full (12).");
  await refuse("too_many", "Wait for an answer before you call someone else.");
  await refuse("rate", "Wait a moment, then call again.");
  await refuse("forbidden", "That person cannot be called into this meeting.");
});

test("names and a loca's name are text, never markup, in the list and in the ring", async ({ page, request }) => {
  const s = await seated(page, request);
  await listed(page, s, [EVIL]);
  await expect(row(page, "p-evil")).toContainText(`@${EVIL.name}`);
  await expect(panel(page).locator(".meeting-call img[src=x]")).toHaveCount(0);
  await panel(page).locator('[data-meeting="leave"]').click();
  s.signal.send({ t: "meeting_left", room: s.room, reason: "left" });
  await expect(panel(page)).toBeHidden();
  s.signal.send({ t: "meeting_ring", ring: "mr_1", caller: { principal_id: EVIL.principal_id, name: EVIL.name }, loca: "<b>desk</b>", left_ms: 45000 });
  await expect(status(page)).toHaveText(`@${EVIL.name} calls you into the Meeting in #<b>desk</b>`);
  await expect(incoming(page).locator("img[src=x], b")).toHaveCount(0);
  expect(await page.evaluate(() => window.hit)).toBeUndefined();
});

test("a server that says nothing of calls, or says no, shows no key and is asked nothing", async ({ page, request }) => {
  const s = await seated(page, request, { calls: null });
  await expect(callKey(page)).toBeHidden();
  const about = panel(page).locator(".meeting-details");
  await about.locator("summary").click();
  await expect(about.getByText("a person in it may call another in")).toBeHidden();
  s.signal.send(summary(s.room, false));
  await expect(callKey(page)).toBeHidden();
  s.signal.send(summary(s.room, true));
  await expect(callKey(page)).toBeVisible();
  await expect(about.getByText("a person in it may call another in")).toBeVisible();
  s.signal.send(summary(s.room, false));
  await expect(callKey(page)).toBeHidden();
  expect(s.signal.sent("meeting_callable")).toEqual([]);
});

test.describe("a ring", () => {
  async function rung(page, request) {
    const s = await stage(request, { members: ["ada"] }), me = s.people.ada;
    await fakeMedia(page);
    const signal = await fakeChannel(page, me);
    await openAs(page, me, s.room);
    const ring = (extra = {}) => signal.send({ t: "meeting_ring", ring: "mr_1", caller: { principal_id: "p-deniz", name: "deniz" }, loca: "atelier", left_ms: 45000, ...extra });
    ring();
    await expect(status(page)).toHaveText("@deniz calls you into the Meeting in #atelier");
    return { ...s, me, signal, ring };
  }
  test("is the call panel's, with its title; Join asks the server, a refusal rings on, and the accept opens the loca and joins", async ({ page, request }) => {
    const s = await rung(page, request);
    await expect(incoming(page)).toHaveAttribute("data-stage", "incoming");
    await expect(page.locator("#audioCallTitle")).toHaveText("Meeting");
    await expect(page).toHaveTitle(/deniz/);
    await expect(page.locator("#audioCallMute")).toBeHidden();
    // The words about a call between two are not this call's, and the pill says who calls once.
    await expect(page.locator("#audioCallAbout")).toBeHidden();
    await page.locator("#audioCallMinimize").click();
    await expect(page.locator("#audioCallPanel.minimized .audio-call-line")).toHaveText("@deniz calls you into the Meeting in #atelier");
    await page.locator("#audioCallAccept").click();
    await expect.poll(() => s.signal.sent("meeting_call_accept")).toEqual([{ t: "meeting_call_accept", ring: "mr_1" }]);
    expect(s.signal.sent("meeting_join")).toEqual([]);
    s.ring({ refused: "unavailable" });
    await expect(page.locator("#audioCallWarning")).toHaveText("Loca could not take your answer just now. Try again.");
    await page.locator("#audioCallAccept").click();
    await expect.poll(() => s.signal.sent("meeting_call_accept").length).toBe(2);
    s.signal.send({ t: "meeting_call_accepted", ring: "mr_1", room: s.room });
    await expect.poll(() => s.signal.last("meeting_join")?.rejoin).toBe(true);
    expect(s.signal.last("meeting_join").room).toBe(s.room);
    const { conn } = s.signal.last("meeting_join");
    s.signal.send({ t: "meeting_joined", room: s.room, conn, seat: 2, key: "key-2" });
    s.signal.send({ t: "meeting_offer", room: s.room, n: 1, sdp: offerSdp() });
    await expect(panel(page)).toBeVisible();
    await expect(incoming(page)).toBeHidden();
  });
  test("ends when the server says so, and the panel goes when it is dismissed", async ({ page, request }) => {
    const s = await rung(page, request);
    // Another ring's end, or a late one, changes nothing.
    s.signal.send({ t: "meeting_ring_ended", ring: "mr_0", reason: "cancelled" });
    s.signal.send({ t: "meeting_ring_ended", ring: "mr_1", reason: "ended" });
    await expect(status(page)).toHaveText("The meeting ended.");
    await expect(page.locator("#audioCallAccept")).toBeHidden();
    await page.locator("#audioCallDismiss").click();
    await expect(incoming(page)).toBeHidden();
    expect(s.signal.sent("meeting_call_accept")).toEqual([]);
  });
  test("is not joined over a key shown once: it says so, rings on, and joins once the key is put away", async ({ page, request }) => {
    const s = await rung(page, request);
    await page.evaluate(() => {
      joinRoom("lobby");
      switchTab("people");
      const box = document.getElementById("peopleKeyIssued");
      document.getElementById("peoplePanel").append(box);
      box.innerHTML = '<div class="keysecret"><code>shown-once</code></div>';
      box.classList.remove("hidden");
    });
    await page.locator("#audioCallAccept").click();
    await expect(page.locator("#audioCallWarning")).toHaveText("A key on this page is shown once. Save it and close it, then join.");
    await expect(page.locator("#peopleKeyIssued code")).toHaveText("shown-once");
    await expect(incoming(page)).toHaveAttribute("data-stage", "incoming");
    expect(s.signal.sent("meeting_call_accept")).toEqual([]);
    await page.evaluate(() => forgetShownKeys());
    await page.locator("#audioCallAccept").click();
    await expect.poll(() => s.signal.sent("meeting_call_accept").length).toBe(1);
    await expect(page.locator("#audioCallWarning")).toHaveText("");
  });
  test("holds every phone until it is answered or over, and a refusal meanwhile names the right side", async ({ page, request }) => {
    const s = await rung(page, request);
    const phone = () => page.evaluate(() => { const { disabled, title } = locaAudioCall.phone("p-kerem", "user"); return [disabled, title]; });
    expect(await phone()).toEqual([true, "Answer the call into the Meeting first."]);
    expect(await page.evaluate(() => callSignals.refusedText("busy", "", { called: true }))).toBe("Answer the call into the Meeting first.");
    s.signal.send({ t: "meeting_ring_ended", ring: "mr_1", reason: "cancelled" });
    await expect.poll(phone).toEqual([false, "Start an audio call"]);
  });
  test("asks for desktop notices after the microphone, never before the answer", async ({ page, request }) => {
    const s = await rung(page, request);
    await page.evaluate(() => {
      window.asked = [];
      window.Notification = class { static permission = "default"; static requestPermission() { asked.push(`notices after ${meetingMock.requests.length} microphone`); return Promise.resolve("denied"); } };
      window.__LOCA_NOTIFY__ = () => {};
    });
    await page.locator("#audioCallAccept").click();
    await expect.poll(() => s.signal.sent("meeting_call_accept").length).toBe(1);
    expect(await page.evaluate(() => asked)).toEqual([]);
    s.signal.send({ t: "meeting_call_accepted", ring: "mr_1", room: s.room });
    await expect.poll(() => s.signal.sent("meeting_join").length).toBe(1);
    expect(await page.evaluate(() => asked)).toEqual(["notices after 1 microphone"]);
  });
  test("Decline is said once and closes the panel; a channel that drops takes the ring with it", async ({ page, request }) => {
    const s = await rung(page, request);
    await page.locator("#audioCallReject").click();
    await expect.poll(() => s.signal.sent("meeting_call_decline")).toEqual([{ t: "meeting_call_decline", ring: "mr_1" }]);
    await expect(incoming(page)).toBeHidden();
    s.signal.send({ t: "meeting_ring_ended", ring: "mr_1", reason: "declined" });
    s.ring({ ring: "mr_2" });
    await expect(incoming(page)).toBeVisible();
    s.signal.connections.at(-1).close({ code: 1012, reason: "restart" });
    await expect(incoming(page)).toBeHidden();
  });
});

test("in a phone's pill the light stands beside the sentence, however long", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 780 });
  const s = await stage(request, { members: ["ada"] }), me = s.people.ada;
  await fakeMedia(page);
  const signal = await fakeChannel(page, me);
  await openAs(page, me, s.room);
  signal.send({ t: "meeting_ring", ring: "mr_1", caller: { principal_id: "p-deniz", name: "deniz-with-a-long-name" }, loca: "atelier-of-many-words", left_ms: 45000 });
  await expect(incoming(page)).toBeVisible();
  await page.locator("#audioCallMinimize").click();
  await expect(page.locator("#audioCallPanel.minimized")).toBeVisible();
  const dot = await page.locator("#audioCallDot").boundingBox(), words = await status(page).boundingBox();
  expect(dot.x + dot.width).toBeLessThanOrEqual(words.x);
  expect(Math.abs(dot.y + dot.height / 2 - (words.y + words.height / 2))).toBeLessThan(2);
});

test("the list and the ring fit a phone, and every key of theirs is on the screen", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 780 });
  const s = await seated(page, request);
  const many = Array.from({ length: 14 }, (_, i) => ({ principal_id: `p-${i}`, name: `someone-with-a-long-name-${i}`, seated: i < 3, calling: false }));
  await listed(page, s, many);
  told(s, many[0], "ringing");
  await expect(stateOf(page, "p-0")).toHaveText("Calling…");
  const wide = await page.evaluate(() => [...document.querySelectorAll("#meetingPanel .meeting-call *")].filter(el => el.getClientRects().length && el.getBoundingClientRect().right > innerWidth + 0.5).length);
  expect(wide).toBe(0);
  const last = row(page, "p-13").getByRole("button", { name: /^Call/ });
  await last.scrollIntoViewIfNeeded();
  await expect(last).toBeInViewport({ ratio: 1 });
  expect((await last.boundingBox()).height).toBeGreaterThanOrEqual(32);
});
