// A meeting that starts in another loca where one has a seat: the page-wide notice (Join, Dismiss), the desktop one, the Profile switch.
//
// Each person's page has its own audio channel played by the test
// (support/meeting.js): the server's `meetings` list is sent to every page
// as the server would, and the starter's Join is answered on its own channel.
// The notice is the loca showing that a meeting is on; nobody is called.
const { test, expect } = require("./support/suite")(__filename);
const { MASTER, stage, openAs, fakeChannel, fakeMedia, joinAndConnect, roster } = require("./support/meeting");

// Room X from stage (the Smaster opened it; ada and bora are seated by
// invite) and a second loca Y that the same people sit in.
async function twoLocas(request) {
  const s = await stage(request, { members: ["ada", "bora"] });
  const other = `${s.room}-yan`;
  const opened = await request.post("/rooms", { headers: { "x-session-token": s.people.smaster.session.session_token }, data: { name: other } });
  expect(opened.status(), await opened.text()).toBe(201);
  for (const who of ["ada", "bora"]) {
    const invited = await request.post(`/rooms/${other}/invites`, { headers: MASTER, data: { name: s.people[who].name } });
    expect(invited.ok(), await invited.text()).toBeTruthy();
  }
  return { ...s, other };
}

// One person's page in its own browser context, on `room`, its channel ready.
async function pageOf(browser, who, room, { before = null, viewport = undefined, features = ["meeting"] } = {}) {
  const context = await browser.newContext(viewport ? { viewport } : {});
  const page = await context.newPage();
  if (before) await before(page);
  await fakeMedia(page);
  const signal = await fakeChannel(page, who, { features });
  await openAs(page, who, room);
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(features.includes("meeting"));
  return { page, signal, context };
}
// The loca sockets of `page` pass through the test: while `hold.room` names a
// loca, the `members` frames of its socket (the seat, told to the page) wait.
async function holdSeat(page) {
  const hold = { room: "", waiting: [], release() { hold.room = ""; for (const send of hold.waiting.splice(0)) send(); } };
  await page.routeWebSocket(/\/ws\?room=/, ws => {
    const server = ws.connectToServer(), room = new URL(ws.url()).searchParams.get("room");
    server.onMessage(message => {
      const send = () => ws.send(message);
      if (room === hold.room && String(message).startsWith('{"t":"members"')) hold.waiting.push(send); else send();
    });
  });
  return hold;
}

const toasts = page => page.locator("#meetingStarts .meetingstart");
const toastOf = (page, room) => page.locator(`#meetingStarts .meetingstart[data-room="${room}"]`);
const listed = (rooms, { count = 1, started_at = Date.now() } = {}) => ({ t: "meetings", rooms: rooms.map(room => ({ room, count, started_at, full: false, agents: 0, transcript: false })) });
const joinIn = (page, room) => toastOf(page, room).getByRole("button", { name: `Join the meeting in ${room}` });
const strip = page => page.locator("#meetingStrip");

test("a meeting starts in another loca where one sits: a notice names it, Join opens and joins it, Dismiss and the end take it away; the starter gets none", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const a = await pageOf(browser, s.people.ada, s.room);
  const b = await pageOf(browser, s.people.bora, s.other);

  // ada starts the meeting in X, then looks at Y while it runs.
  await a.page.locator("#meetingStartBtn").click();
  await expect.poll(() => a.signal.sent("meeting_join").length).toBe(1);
  const join = a.signal.last("meeting_join");
  expect(join.room).toBe(s.room);
  a.signal.send({ t: "meeting_joined", room: s.room, conn: join.conn, seat: 1, key: "key-1" });
  await a.page.evaluate(room => joinRoom(room), s.other);
  await expect.poll(() => a.page.evaluate(() => state.room)).toBe(s.other);

  // The server lists it to everyone who may see X.
  a.signal.send(listed([s.room]));
  b.signal.send(listed([s.room]));

  // bora, on Y, is told: which loca, Join, Dismiss. Focus stays where it was.
  const toast = toastOf(b.page, s.room);
  await expect(toast).toBeVisible();
  await expect(toast).toContainText("Meeting started in");
  await expect(toast).toContainText(s.room);
  await expect(b.page.locator("#meetingStarts")).toHaveAttribute("role", "status");
  expect(await b.page.evaluate(() => document.activeElement?.closest("#meetingStarts") ? "toast" : "page")).toBe("page");
  // The sidebar's mark shows a meeting is on, with its live dot.
  await expect(b.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark .meeting-dot.on`)).toBeVisible();

  // The starter, in the meeting, is told nothing.
  await expect(a.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`)).toBeVisible();
  await expect(toasts(a.page)).toHaveCount(0);

  // Dismiss hides it; nothing is sent.
  await toast.getByRole("button", { name: "Dismiss" }).click();
  await expect(toasts(b.page)).toHaveCount(0);
  expect(b.signal.sent("meeting_join")).toHaveLength(0);

  // It ends and starts again: a new notice; the end takes it away.
  b.signal.send(listed([]));
  b.signal.send(listed([s.room]));
  await expect(toast).toBeVisible();
  b.signal.send(listed([]));
  await expect(toasts(b.page)).toHaveCount(0);

  // A third start: Join opens X and joins its meeting, as the strip's Join does.
  b.signal.send(listed([s.room]));
  await toast.getByRole("button", { name: `Join the meeting in ${s.room}` }).click();
  await expect.poll(() => b.page.evaluate(() => state.room)).toBe(s.room);
  await expect.poll(() => b.signal.sent("meeting_join").map(f => f.room)).toEqual([s.room]);
  await expect(toasts(b.page)).toHaveCount(0);

  await a.context.close();
  await b.context.close();
});

test("with Profile → Meetings off no notice comes; on again, the next start shows one", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const b = await pageOf(browser, s.people.bora, s.other);

  await b.page.locator("#whoami .profilemenu > summary").click();
  const section = b.page.locator("#profileSecMeetings");
  await expect(section.getByRole("heading", { name: "Meetings" })).toBeVisible();
  await expect(b.page.locator('[data-profile-jump="profileSecMeetings"]')).toHaveText("Meetings");
  const toggle = section.getByRole("switch", { name: "Show when a meeting starts" });
  await expect(toggle).toBeChecked();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await b.page.locator("#whoami .profilemenu > summary").click();

  b.signal.send(listed([s.room]));
  await expect(b.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`)).toBeVisible();
  await expect(toasts(b.page)).toHaveCount(0);

  // Kept on this device: a reload still says off.
  expect(await b.page.evaluate(() => localStorage.getItem("loca-meeting-starts"))).toBe("off");
  await b.page.evaluate(() => localStorage.setItem("loca-meeting-starts", "on"));
  b.signal.send(listed([]));
  b.signal.send(listed([s.room]));
  await expect(toastOf(b.page, s.room)).toBeVisible();
  await b.context.close();
});

test("a rank watching X from the door gets no notice; seated at its table, the next start shows one", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const deniz = s.people.smaster;
  // The Smaster sits at Y's table and watches X from the door, kept on the server.
  const kept = await request.put("/profile/seats", { headers: { "x-session-token": deniz.session.session_token },
    data: { seats: [{ room: s.room, seated: false }, { room: s.other, seated: true }] } });
  expect(kept.ok(), await kept.text()).toBeTruthy();
  const c = await pageOf(browser, deniz, s.other);
  await expect.poll(() => c.page.evaluate(room => roomSet(SEATED_ROOMS_KEY).has(room), s.room)).toBe(false);

  c.signal.send(listed([s.room]));
  await expect(c.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`)).toBeVisible();
  await expect(toasts(c.page)).toHaveCount(0);

  await c.page.evaluate(room => setSeatedHere(room, true), s.room);
  c.signal.send(listed([]));
  c.signal.send(listed([s.room]));
  await expect(toastOf(c.page, s.room)).toBeVisible();
  await c.context.close();
});

test("Loca in the background: the desktop says which loca, and a click brings the page to it without joining", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const stub = page => page.addInitScript(() => {
    window.__shown = [];
    class StandIn {
      constructor(title, options = {}) { this.title = title; Object.assign(this, options); window.__shown.push(this); }
      close() { this.closed = true; }
      static requestPermission() { return Promise.resolve("granted"); }
    }
    StandIn.permission = "granted";
    window.Notification = StandIn;
    localStorage.setItem("loca-desktop-notify", "on");
  });
  const b = await pageOf(browser, s.people.bora, s.other, { before: stub });
  await b.page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    document.hasFocus = () => false;
  });

  b.signal.send(listed([s.room]));
  await expect.poll(() => b.page.evaluate(() => window.__shown.map(n => n.title))).toEqual([`Meeting started in ${s.room}`]);
  expect(await b.page.evaluate(() => window.__shown[0].tag)).toBe(`loca-meeting-${s.room}`);
  await b.page.evaluate(() => window.__shown[0].onclick());
  await expect.poll(() => b.page.evaluate(() => state.room)).toBe(s.room);
  expect(b.signal.sent("meeting_join")).toHaveLength(0);
  // The end closes it.
  b.signal.send(listed([]));
  await expect.poll(() => b.page.evaluate(() => window.__shown[0].closed === true)).toBe(true);
  await b.context.close();
});

test("Join asks for the meeting only once the loca has seated the person, and once", async ({ browser, request }) => {
  const s = await twoLocas(request);
  let hold;
  const b = await pageOf(browser, s.people.bora, s.other, { before: async page => { hold = await holdSeat(page); } });
  b.signal.send(listed([s.room]));
  hold.room = s.room;
  await joinIn(b.page, s.room).click();
  await expect.poll(() => b.page.evaluate(() => state.room)).toBe(s.room);
  // The loca's socket is open and its seat has not come to the page: nothing is asked.
  await expect.poll(() => hold.waiting.length).toBeGreaterThan(0);
  await expect(toasts(b.page)).toHaveCount(0);
  await expect(strip(b.page)).toContainText("Meeting in progress");
  expect(b.signal.sent("meeting_join")).toHaveLength(0);
  hold.release();
  await expect.poll(() => b.signal.sent("meeting_join").map(f => f.room)).toEqual([s.room]);
  // A later change at the table asks for nothing more.
  await b.page.evaluate(() => membersArrived(state.members));
  expect(b.signal.sent("meeting_join")).toHaveLength(1);
  await b.context.close();
});

test("a Join still waiting for the seat is let go when another loca opens, when the meeting ends, and after a while with a sentence", async ({ browser, request }) => {
  const s = await twoLocas(request);
  let hold;
  const b = await pageOf(browser, s.people.bora, s.other, { before: async page => { await page.clock.install(); hold = await holdSeat(page); } });
  const press = async () => {
    b.signal.send(listed([]));
    b.signal.send(listed([s.room]));
    hold.room = s.room;
    await joinIn(b.page, s.room).click();
    await expect.poll(() => hold.waiting.length).toBeGreaterThan(0);
  };
  // Another loca opened meanwhile, then the first again: the wish is gone.
  await press();
  await b.page.evaluate(room => joinRoom(room), s.other);
  hold.release();
  await b.page.evaluate(room => joinRoom(room), s.room);
  await expect.poll(() => b.page.evaluate(id => state.members.some(m => m.principal_id === id), s.people.bora.id)).toBe(true);
  expect(b.signal.sent("meeting_join")).toHaveLength(0);

  // The meeting ended before the seat came: a press on Join starts none.
  await b.page.evaluate(room => joinRoom(room), s.other);
  await press();
  b.signal.send(listed([]));
  await expect(strip(b.page)).toBeHidden();
  hold.release();
  await expect(strip(b.page)).toContainText("The meeting ended.");
  await strip(b.page).getByRole("button", { name: "Dismiss" }).click();
  expect(b.signal.sent("meeting_join")).toHaveLength(0);

  // No seat at all: given up, and said, with a way to try again.
  await b.page.evaluate(room => joinRoom(room), s.other);
  await press();
  await b.page.clock.fastForward(16_000);
  await expect(strip(b.page)).toContainText("Loca did not give you your seat here in time. Try again.");
  await expect(strip(b.page).getByRole("button", { name: "Join again" })).toBeVisible();
  expect(b.signal.sent("meeting_join")).toHaveLength(0);
  await b.context.close();
});

test("two meetings start at once: both are told; Dismiss by keyboard goes to the next, and the last gives the focus back", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const third = `${s.room}-uc`;
  const opened = await request.post("/rooms", { headers: { "x-session-token": s.people.smaster.session.session_token }, data: { name: third } });
  expect(opened.status(), await opened.text()).toBe(201);
  expect((await request.post(`/rooms/${third}/invites`, { headers: MASTER, data: { name: s.people.bora.name } })).ok()).toBeTruthy();
  const b = await pageOf(browser, s.people.bora, s.other);
  // The region a screen reader follows is there, and shown, before the first notice.
  await expect(toasts(b.page)).toHaveCount(0);
  expect(await b.page.locator("#meetingStarts").evaluate(el => getComputedStyle(el).display)).not.toBe("none");

  await b.page.locator("#msg").focus();
  b.signal.send(listed([s.room, third]));
  await expect(toasts(b.page)).toHaveCount(2);
  await expect(toastOf(b.page, s.room)).toBeVisible();
  await expect(toastOf(b.page, third)).toBeVisible();
  await expect(b.page.locator("#msg")).toBeFocused();
  // Back from the composer to the first notice's Dismiss, then twice Enter.
  await b.page.evaluate(() => document.querySelector("#meetingStarts .meetingstart-x").focus());
  await b.page.keyboard.press("Enter");
  await expect(toasts(b.page)).toHaveCount(1);
  await expect(toasts(b.page).getByRole("button", { name: "Dismiss" })).toBeFocused();
  await b.page.keyboard.press("Enter");
  await expect(toasts(b.page)).toHaveCount(0);
  await expect(b.page.locator("#msg")).toBeFocused();
  // A count that moves brings neither back.
  b.signal.send(listed([s.room, third], { count: 2, started_at: 1 }));
  await expect(b.page.locator(`#roomList .roomitem:has([data-room="${third}"]) .meetingmark`)).toContainText("2");
  await expect(toasts(b.page)).toHaveCount(0);
  await b.context.close();
});

test("a notice coming or going leaves what one reads where it is, up in the feed and at its end", async ({ browser, request }) => {
  const s = await twoLocas(request);
  for (let i = 0; i < 6; i++) {
    const said = await request.post(`/rooms/${s.other}/messages`, { headers: { "x-session-token": s.people.smaster.session.session_token },
      data: { sender: s.people.smaster.name, sender_type: "user", text: Array.from({ length: 12 }, (_, n) => `page ${i}, line ${n}`).join("\n\n") } });
    expect(said.ok(), await said.text()).toBeTruthy();
  }
  const b = await pageOf(browser, s.people.bora, s.other);
  await expect(b.page.locator("#feed")).toContainText("page 5, line 11");
  // Opening a loca sends its feed to the end once more, 250 ms on (chat.js
  // scrollFeed): a later timer of the page's own comes after that one.
  await b.page.evaluate(() => new Promise(done => setTimeout(done, 251)));
  const third = () => b.page.locator("#feed .row", { hasText: "page 2, line 0" }).evaluate(el => Math.round(el.getBoundingClientRect().top));
  const left = () => b.page.evaluate(() => { const f = document.getElementById("feed"); return Math.round(f.scrollHeight - f.clientHeight - f.scrollTop); });
  // 120 px from the end is reading too, and the end is the end.
  for (const [place, from] of [["up", 900], ["near", 120], ["end", 0]]) {
    await b.page.evaluate(px => { const f = document.getElementById("feed"); f.scrollTop = f.scrollHeight - f.clientHeight - px; }, from);
    const before = [await third(), await left()];
    b.signal.send(listed([s.room]));
    await expect(toastOf(b.page, s.room)).toBeVisible();
    const during = [await third(), await left()];
    if (place === "end") expect(during[1]).toBeLessThanOrEqual(1);
    else expect(Math.abs(during[0] - before[0]), place).toBeLessThanOrEqual(1);
    b.signal.send(listed([]));
    await expect(toasts(b.page)).toHaveCount(0);
    expect(Math.abs((await third()) - before[0]), `${place}, gone`).toBeLessThanOrEqual(1);
  }
  await b.page.context().close();
});

test("a seat given while a meeting runs is no start, and neither is a meeting found again after a reconnect", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const b = await pageOf(browser, s.people.bora, s.other);
  const mark = b.page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`);
  // New in the list, and running for ten minutes: the loca was given to this person just now.
  const old = Date.now() - 10 * 60_000;
  b.signal.send(listed([s.room], { started_at: old }));
  await expect(mark).toBeVisible();
  await expect(toasts(b.page)).toHaveCount(0);
  // It ended and another began between two lists: that one is a start.
  const at = Date.now();
  b.signal.send(listed([s.room], { started_at: at }));
  await expect(toastOf(b.page, s.room)).toBeVisible();

  // The channel drops and returns while it runs: the notice stays, one of it.
  const before = b.signal.connections.length;
  await b.signal.connections.at(-1).close();
  await expect.poll(() => b.signal.connections.length, { timeout: 20_000 }).toBeGreaterThan(before);
  await expect.poll(() => b.page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  await expect(toasts(b.page)).toHaveCount(1);
  // Dismissed, it does not come back with the next connection.
  await toastOf(b.page, s.room).getByRole("button", { name: "Dismiss" }).click();
  const again = b.signal.connections.length;
  await b.signal.connections.at(-1).close();
  await expect.poll(() => b.signal.connections.length, { timeout: 20_000 }).toBeGreaterThan(again);
  await expect.poll(() => b.page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  b.signal.send(listed([s.room], { started_at: at, count: 3 }));
  await expect(mark).toContainText("3");
  await expect(toasts(b.page)).toHaveCount(0);
  await b.context.close();
});

test("one's own start on another device: the notice goes once that meeting's roster names this person", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const b = await pageOf(browser, s.people.bora, s.other);
  b.signal.send(listed([s.room]));
  await expect(toastOf(b.page, s.room)).toBeVisible();
  b.signal.send(roster(s.room, 1, [[s.people.bora.name, s.people.bora.id, 1]]));
  await expect(toasts(b.page)).toHaveCount(0);
  await b.context.close();
});

test("Join during another meeting or a Birebir call opens the loca and says what to end first; what runs goes on", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const b = await pageOf(browser, s.people.bora, s.other);
  // In Y's meeting already.
  b.signal.send(listed([s.other]));
  await joinAndConnect(b.page, b.signal, s.other, { people: [[s.people.bora.name, s.people.bora.id, 1]] });
  b.signal.send(listed([s.other, s.room]));
  await joinIn(b.page, s.room).click();
  await expect.poll(() => b.page.evaluate(() => state.room)).toBe(s.room);
  await expect(strip(b.page)).toContainText("You are in a meeting in another loca. Leave it to join this one.");
  expect(b.signal.sent("meeting_join").map(f => f.room)).toEqual([s.other]);
  expect(b.signal.sent("meeting_leave")).toHaveLength(0);
  expect(await b.page.evaluate(() => locaMeeting.describe().panel.room)).toBe(s.other);
  await b.context.close();

  // In a Birebir call.
  const c = await pageOf(browser, s.people.ada, s.other);
  await c.page.evaluate(() => { locaAudioCall.busy = () => true; });
  c.signal.send(listed([s.room]));
  await joinIn(c.page, s.room).click();
  await expect.poll(() => c.page.evaluate(() => state.room)).toBe(s.room);
  await expect(strip(c.page).locator(".meetingstrip-notice")).toContainText("call");
  expect(c.signal.sent("meeting_join")).toHaveLength(0);
  await c.context.close();
});

test("signing out with a notice up, or with its Join on the way, leaves neither", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const a = await pageOf(browser, s.people.ada, s.other);
  a.signal.send(listed([s.room]));
  await expect(toastOf(a.page, s.room)).toBeVisible();
  await a.page.evaluate(() => signOutHere());
  await expect(a.page.locator("body")).toHaveClass(/locked/);
  await expect(toasts(a.page)).toHaveCount(0);
  await a.context.close();

  let hold;
  const b = await pageOf(browser, s.people.bora, s.other, { before: async page => { hold = await holdSeat(page); } });
  b.signal.send(listed([s.room]));
  hold.room = s.room;
  await joinIn(b.page, s.room).click();
  await expect.poll(() => hold.waiting.length).toBeGreaterThan(0);
  await b.page.evaluate(() => signOutHere());
  await expect(b.page.locator("body")).toHaveClass(/locked/);
  hold.release();
  await expect(strip(b.page)).toBeHidden();
  expect(b.signal.sent("meeting_join")).toHaveLength(0);
  expect(await b.page.evaluate(() => meetingMock.requests.length)).toBe(0);
  await b.context.close();
});

test("where the Building offers no meetings there is no notice and no Meetings section in the profile", async ({ browser, request }) => {
  const s = await twoLocas(request);
  const b = await pageOf(browser, s.people.bora, s.other, { features: [] });
  b.signal.send(listed([s.room]));
  await b.page.locator("#whoami .profilemenu > summary").click();
  await expect(b.page.locator("#profileSecAbout")).toBeVisible();
  await expect(b.page.locator("#profileSecMeetings")).toBeHidden();
  await expect(b.page.locator('[data-profile-jump="profileSecMeetings"]')).toBeHidden();
  await expect(toasts(b.page)).toHaveCount(0);
  // The media service comes, with no reload: the section is there.
  b.signal.send({ t: "meeting_available", available: true });
  await expect(b.page.locator("#profileSecMeetings")).toBeVisible();
  await expect(b.page.locator('[data-profile-jump="profileSecMeetings"]')).toBeVisible();
  await b.context.close();
});

// The most the page can show at once: this loca's own meeting (the strip), an
// open poll (the bar) and three starts elsewhere. Nothing lies on anything.
for (const viewport of [{ width: 1280, height: 800 }, { width: 390, height: 844 }]) {
  test(`the notices cover neither the strip's Join nor the poll bar at ${viewport.width}`, async ({ browser, request }) => {
    const s = await twoLocas(request);
    const as = { "x-session-token": s.people.smaster.session.session_token };
    const more = [`${s.room}-uc`, `${s.room}-dort`];
    for (const name of more) {
      expect((await request.post("/rooms", { headers: as, data: { name } })).status()).toBe(201);
      expect((await request.post(`/rooms/${name}/invites`, { headers: MASTER, data: { name: s.people.bora.name } })).ok()).toBeTruthy();
    }
    const poll = await request.post(`/rooms/${s.other}/polls`, { headers: as, data: { question: "Which day suits the walk?", options: ["Saturday", "Sunday"] } });
    expect(poll.status(), await poll.text()).toBe(201);
    const b = await pageOf(browser, s.people.bora, s.other, { viewport });
    b.signal.send(listed([s.other]));
    await expect(strip(b.page).getByRole("button", { name: "Join" })).toBeVisible();
    await expect(b.page.locator("#pollBar .pollvote")).toBeVisible();
    b.signal.send(listed([s.other, s.room]));
    await expect(toasts(b.page)).toHaveCount(1);
    if (process.env.LOCA_SHOTS) await b.page.screenshot({ path: `${process.env.LOCA_SHOTS}/start-${viewport.width}-one.png`, animations: "disabled" });
    b.signal.send(listed([s.other, s.room, ...more]));
    await expect(toasts(b.page)).toHaveCount(3);
    if (process.env.LOCA_SHOTS) await b.page.screenshot({ path: `${process.env.LOCA_SHOTS}/start-${viewport.width}-three.png`, animations: "disabled" });
    const boxes = await b.page.evaluate(() => ["#meetingStarts", "#meetingStrip", "#pollBar", "#feed", "#composer"].map(id => {
      const box = document.querySelector(id).getBoundingClientRect();
      return { id, top: box.top, bottom: box.bottom, left: box.left, right: box.right };
    }));
    for (let i = 1; i < boxes.length; i++) expect(boxes[i].top, `${boxes[i].id} under ${boxes[i - 1].id}`).toBeGreaterThanOrEqual(boxes[i - 1].bottom - 1);
    expect(boxes.at(-1).bottom).toBeLessThanOrEqual(viewport.height);
    // A press reaches each: the button is what lies at its own middle.
    for (const target of ["#meetingStrip .meetingstrip-join", "#pollBar .pollvote", "#meetingStarts .meetingstrip-join", "#meetingStarts .meetingstart-x"]) {
      expect(await b.page.locator(target).first().evaluate(el => {
        const box = el.getBoundingClientRect();
        return el.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2));
      }), target).toBe(true);
    }
    expect(await b.page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(viewport.width);
    await b.context.close();
  });
}
