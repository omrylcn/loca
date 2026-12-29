const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { personKnown } = require("./support/ready");

// The Loca Overview is the page's welcome screen, as VS Code's Welcome page:
// it shows first after sign-in and on a fresh load (a reload too), unless
// the person turned "Show at start" off; the `loca` brand opens it again.
// The sidebar holds locas only: Search above Home, then the Lobby, the floors
// and Messages. Home opens My loca's chat, the person's talk with their
// coworker agents; My loca has no Overview tab.
//
// The suite's other specs keep "Show at start" off (playwright.config.js);
// this one starts from a browser that has never chosen.
test.use({ storageState: { cookies: [], origins: [] } });

const MASTER = { "x-admin-token": "MASTER" };
const SOURCE = "https://github.com/omrylcn/loca";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
});

async function memberIn(request, rooms, name) {
  await provisionRooms(request, rooms);
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const key = (await admitted.json()).token;
  for (const room of rooms) {
    const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
    expect(invited.ok(), await invited.text()).toBeTruthy();
  }
  return key;
}

async function signIn(page, name, key) {
  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await personKnown(page);
}

test("sign-in opens the Loca Overview; the brand opens it again and Home opens My loca's chat", async ({ page, request }) => {
  const tag = Date.now().toString(36);
  const rooms = [`ov-a-${tag}`];
  const member = `ov-ana-${tag}`;
  const key = await memberIn(request, rooms, member);
  await signIn(page, member, key);

  // The Overview first, over the loca it landed in, which stays connected.
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  expect(await page.evaluate(() => [state.tab, state.room])).toEqual(["home", rooms[0]]);
  await expect(page.locator("#curRoom")).toHaveText("Overview");
  await expect(page.locator("#composer")).toBeHidden();
  // Continue: the loca it landed in, as the big card.
  await expect(page.locator(`#overviewContinue .homecard.big[data-home-room="${rooms[0]}"]`)).toBeVisible();
  // Start: only what this person may do.
  await expect(page.locator("#overviewStart [data-start='myloca']")).toBeVisible();
  await expect(page.locator("#overviewStart [data-start='newloca']")).toBeVisible();
  // Learn: the guide, the source (AGPL), the version and what is new.
  const learn = page.locator("#overviewLearn");
  await expect(learn.locator("a[href$='/docs/getting-started.md']")).toHaveCount(1);
  await expect(learn.locator(`a[href='${SOURCE}']`)).toHaveText(/source code/i);
  const health = await (await page.request.get("/health")).json();
  await expect(learn.locator("#overviewVersion")).toHaveText(`v${health.version}`);
  await expect(learn.locator("#overviewNews")).toHaveAttribute("href", `${SOURCE}/releases/tag/v${health.version}`);
  await expect(page.locator("#overviewAtStart")).toBeChecked();

  // The brand is the Overview's entry, current while it is open; Home is not.
  const brand = page.getByRole("button", { name: "Loca Overview" });
  await expect(brand).toHaveAttribute("aria-current", "page");
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "false");
  await expect(page.locator(".brandlink[href]")).toHaveCount(0);

  // The sidebar: Search, then Home, then the Lobby and the locas.
  const order = await page.evaluate(() => {
    const at = el => [...document.querySelectorAll("#sideBuildingView *")].indexOf(el);
    return [at(document.querySelector(".sidesearch")), at($("homeLink")), at($("lobbyRoomLink")), at($("roomList"))];
  });
  expect(order[0]).toBeGreaterThanOrEqual(0);
  expect([...order].sort((a, b) => a - b)).toEqual(order);

  // Continue goes back into the loca, as it was.
  await page.locator(`#overviewContinue [data-home-room="${rooms[0]}"]`).click();
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#composer")).toBeVisible();
  expect(await page.evaluate(() => [state.tab, state.room])).toEqual(["chat", rooms[0]]);
  await expect(brand).not.toHaveAttribute("aria-current", "page");

  // The brand opens the Overview again.
  await brand.click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(brand).toHaveAttribute("aria-current", "page");

  // Home: My loca's chat, with no Overview tab.
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  await page.locator("#homeLink").click();
  await expect.poll(() => page.evaluate(() => isMyLoca(state.room))).toBe(true);
  expect(await page.evaluate(() => state.tab)).toBe("chat");
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#composer")).toBeVisible();
  await expect(page.locator("#tabChat")).toHaveText("My loca");
  await expect(page.locator("#tabChat")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".tabs [data-tab='home']")).toHaveCount(0);
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "page");
  await expect(brand).not.toHaveAttribute("aria-current", "page");

  // From My loca the Overview opens over it, and Continue is My loca.
  await brand.click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "false");
  await expect(page.locator("#overviewContinue .homecard.big")).toContainText("My loca");
});

test("with Show at start off the next sign-in lands in the loca; a reload with it on shows the Overview", async ({ page, request }) => {
  const tag = Date.now().toString(36);
  const rooms = [`ovs-a-${tag}`];
  const member = `ovs-ana-${tag}`;
  const key = await memberIn(request, rooms, member);
  await signIn(page, member, key);
  await expect(page.locator("#homePanel")).toBeVisible();

  // A reload starts at the Overview too, with the loca behind it.
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(rooms[0]);
  await expect(page.locator("#homePanel")).toBeVisible();
  expect(await page.evaluate(() => state.tab)).toBe("home");

  // Off: kept for this person on this server.
  await page.locator("#overviewAtStart").uncheck();
  await expect.poll(() => page.evaluate(() => overviewAtStart())).toBe(false);
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  expect(await page.evaluate(() => [state.tab, state.room])).toEqual(["chat", rooms[0]]);
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#composer")).toBeVisible();

  // On again: the next start shows it.
  await page.getByRole("button", { name: "Loca Overview" }).click();
  await page.locator("#overviewAtStart").check();
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(rooms[0]);
  await expect(page.locator("#homePanel")).toBeVisible();
});

// Someone else who speaks in a loca: the Master, from a session of their own.
async function someoneSpeaking(request, room) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  return async text => {
    const said = await request.post(`/rooms/${room}/messages`, {
      headers: { "x-session-token": master.session_token }, data: { sender: "x", sender_type: "user", text },
    });
    expect(said.status(), await said.text()).toBe(201);
  };
}

// What is new in the loca one lands in stays new behind the Overview: it is
// read when its chat is on screen, not by the landing.
test("a reload behind the Overview leaves the landing loca's new messages unread", async ({ page, request }) => {
  const tag = Date.now().toString(36);
  const rooms = [`ovu-a-${tag}`];
  const member = `ovu-ana-${tag}`;
  const key = await memberIn(request, rooms, member);
  await signIn(page, member, key);
  // The Overview opens at sign-in; the loca is entered from it.
  await expect(page.locator("#homePanel")).toBeVisible();
  await page.evaluate(room => joinRoom(room), rooms[0]);
  await expect.poll(() => page.evaluate(() => [state.tab, state.room, state.ws && state.ws.readyState])).toEqual(["chat", rooms[0], 1]);
  await page.locator("#brandOverview").click();
  await expect(page.locator("#homePanel")).toBeVisible();
  const say = await someoneSpeaking(request, rooms[0]);
  for (const text of ["one", "two", `three @${member}`]) await say(text);
  await expect.poll(() => page.evaluate(room => homeUnread(room), rooms[0])).toBe(3);
  // The page is held where it has entered the loca and the Overview is still
  // to open: the loca list and a message that come then read nothing.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(/\/profile\?room=/, async route => { await held; await route.continue(); });
  await page.reload();
  await expect.poll(() => page.evaluate(() => [state.room, state.tab, state.ws && state.ws.readyState])).toEqual([rooms[0], "chat", 1]);
  expect(await page.evaluate(() => overviewPendingAtStart())).toBe(true);
  await finished(page, () => refreshRooms());
  await expect.poll(() => page.evaluate(room => homeUnread(room), rooms[0])).toBe(3);
  await say("four");
  await expect.poll(() => page.evaluate(room => homeUnread(room), rooms[0])).toBe(4);
  // It stands under the "unread" line, as one that came while away.
  await expect(page.locator("#unreadLine")).toHaveCount(1);
  release();
  await expect.poll(() => page.evaluate(() => state.tab)).toBe("home");
  await finished(page, () => refreshRooms());
  await expect.poll(() => page.evaluate(room => homeUnread(room), rooms[0])).toBe(4);
  // Opening its chat reads them.
  await page.evaluate(() => switchTab("chat"));
  await expect.poll(() => page.evaluate(room => homeUnread(room), rooms[0])).toBe(0);
});

// The chat is put behind the Overview, or behind the door, by the page itself
// as well: a sign-in from the Building view, a session that ended. Neither
// reads what is new there.
test("retaking the seat from the Building view, or a session that ended, reads nothing", async ({ page, request }) => {
  const tag = Date.now().toString(36);
  const rooms = [`ovr-a-${tag}`];
  const member = `ovr-ana-${tag}`;
  const key = await memberIn(request, rooms, member);
  await signIn(page, member, key);
  await expect(page.locator("#homePanel")).toBeVisible();
  const say = await someoneSpeaking(request, rooms[0]);
  const unread = () => page.evaluate(room => homeUnread(room), rooms[0]);
  await say("one");
  await expect.poll(unread).toBe(1);

  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#peoplePanel")).toBeVisible();
  await finished(page, room => doConnect(room), rooms[0]);
  await expect(page.locator("#homePanel")).toBeVisible();
  await finished(page, () => refreshRooms());
  expect(await unread()).toBe(1);

  // What this browser keeps as read stays before the message.
  const readThrough = () => page.evaluate(room => {
    const kept = Object.keys(localStorage).filter(k => k.startsWith("loca-read"));
    return kept.map(k => JSON.parse(localStorage.getItem(k))[room] ?? null);
  }, rooms[0]);
  const before = await readThrough();
  expect(before.length).toBeGreaterThan(0);
  await page.evaluate(() => lockRefusedSession());
  await expect(page.locator("body")).toHaveClass(/locked/);
  expect(await page.evaluate(() => state.tab)).toBe("chat");
  expect(await readThrough()).toEqual(before);
  // Nor when the person comes back to the browser tab and finds the door.
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  expect(await readThrough()).toEqual(before);
});

// No Overview comes where nobody signs in: an open house (the local sandbox)
// read without a seat. Waiting for one there would leave its chat unread for good.
test("a page nobody signed in to waits for no Overview", async ({ page, request }) => {
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  const waiting = () => page.evaluate(() => overviewPendingAtStart());
  await expect.poll(waiting).toBe(false);

  // Nor after a sign-out there.
  const tag = Date.now().toString(36);
  const key = await memberIn(request, [`ovn-a-${tag}`], `ovn-ana-${tag}`);
  await signIn(page, `ovn-ana-${tag}`, key);
  await expect(page.locator("#homePanel")).toBeVisible();
  await page.evaluate(() => signOutHere());
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  await expect.poll(waiting).toBe(false);
});
