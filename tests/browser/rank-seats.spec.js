// A rank's seats are kept on the server (seats.js, PUT /profile/seats): a
// Smaster's choice holds in a browser that has forgotten everything, a
// browser's old lists are added once without turning a step out into a seat,
// two tabs of one browser follow each other, and a rank with nothing to keep
// keeps Care.
const crypto = require("node:crypto");
const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");

const MASTER = { "x-admin-token": "MASTER" };

// Invented names, fresh on every run, so a reused server holds no seat of
// an earlier one.
function fresh(stem) {
  return `${stem}-${crypto.randomUUID().slice(0, 8)}`;
}

async function newSmaster(request, name) {
  const made = await request.post("/smasters", { headers: MASTER, data: { name } });
  expect(made.ok(), await made.text()).toBe(true);
  const { token } = await made.json();
  const signedIn = await request.post("/sessions", {
    headers: { "x-admin-token": token }, data: { name, kind: "user" },
  });
  expect(signedIn.ok(), await signedIn.text()).toBe(true);
  return signedIn.json();
}

// The session is the page's; `oldSeated`, when given, is this browser's list
// from before the server kept seats, there on the first load only.
async function signInScript(context, info, name, oldSeated) {
  await context.addInitScript(({ token, expiresAt, name, oldSeated }) => {
    if (location.protocol === "about:") return;
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
    if (oldSeated && !sessionStorage.getItem("seats-old-lists")) {
      localStorage.setItem("loca-seated-rooms", JSON.stringify(oldSeated));
      sessionStorage.setItem("seats-old-lists", "1");
    }
  }, { token: info.session_token, expiresAt: info.expires_at, name, oldSeated });
}

async function opened(page) {
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => seatsAppliedFor !== "")).toBe(true);
}

async function kept(request, info) {
  const r = await request.get("/profile", { headers: { "x-session-token": info.session_token } });
  const seats = (await r.json()).seats;
  return Object.fromEntries((seats?.seats || []).map(s => [s.room, s.seated]));
}

async function roster(request, room) {
  const r = await request.get(`/rooms/${room}/members`, { headers: MASTER });
  return (await r.json()).map(m => m.name);
}

async function show(page, room) {
  await page.evaluate(r => joinRoom(r), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
}

const watching = page => page.evaluate(() => /[?&]watch=1/.test(state.ws?.url || ""));

test("a seat and a step out hold in a browser that has forgotten them", async ({ browser, request }) => {
  const name = fresh("pelin");
  const [sitHere, watchThere] = [fresh("tezgah"), fresh("avlu")];
  await provisionRooms(request, [sitHere, watchThere]);
  const info = await newSmaster(request, name);
  const context = await browser.newContext();
  await signInScript(context, info, name);
  const page = await context.newPage();
  await opened(page);

  await show(page, sitHere);
  await expect(page.locator("#doorBar")).toBeVisible();
  await page.locator("#doorTakeSeat").click();
  await expect.poll(() => roster(request, sitHere)).toContain(name);
  await show(page, watchThere);
  await page.locator("#doorTakeSeat").click();
  await expect(page.locator("#doorBar")).toBeHidden();
  await page.locator("#seatToggle").click();
  await expect(page.locator("#doorBar")).toBeVisible();
  await expect.poll(() => kept(request, info)).toEqual(expect.objectContaining({ [sitHere]: true, [watchThere]: false }));

  // Everything this browser remembered is gone: the server's copy decides.
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await show(page, sitHere);
  await expect.poll(() => watching(page)).toBe(false);
  await expect(page.locator("#doorBar")).toBeHidden();
  await expect.poll(() => roster(request, sitHere)).toContain(name);
  await show(page, watchThere);
  await expect.poll(() => watching(page)).toBe(true);
  await expect(page.locator("#doorBar")).toBeVisible();
  await context.close();
});

test("a browser's old lists are added once, and a step out stays a step out", async ({ browser, request }) => {
  const name = fresh("defne");
  const [seated, steppedOut] = [fresh("ocak"), fresh("sundurma")];
  await provisionRooms(request, [seated, steppedOut]);
  const info = await newSmaster(request, name);
  // Words in both: nothing is kept yet, so the server offers both as seats.
  for (const room of [seated, steppedOut]) {
    const said = await request.post(`/rooms/${room}/messages`, {
      headers: { "x-session-token": info.session_token },
      data: { sender: name, sender_type: "user", text: "a word at the table" },
    });
    expect(said.status(), await said.text()).toBeLessThan(300);
  }
  expect(await kept(request, info)).toEqual({ [seated]: true, [steppedOut]: true });

  // This browser had sat in one and stepped out of the other.
  const context = await browser.newContext();
  await signInScript(context, info, name, [seated]);
  const page = await context.newPage();
  await opened(page);
  await expect.poll(() => kept(request, info)).toEqual({ [seated]: true, [steppedOut]: false });
  await show(page, steppedOut);
  await expect(page.locator("#doorBar")).toBeVisible();
  await show(page, seated);
  await expect.poll(() => watching(page)).toBe(false);

  // Another device steps out of the first; this browser's old list, still
  // naming it, is not added again at the next sign-in.
  const elsewhere = await request.put("/profile/seats", {
    headers: { "x-session-token": info.session_token },
    data: { seats: [{ room: seated, seated: false }] },
  });
  expect(elsewhere.ok(), await elsewhere.text()).toBe(true);
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => seatsAppliedFor !== "")).toBe(true);
  await show(page, seated);
  await expect.poll(() => watching(page)).toBe(true);
  await expect(page.locator("#doorBar")).toBeVisible();
  expect(await kept(request, info)).toEqual({ [seated]: false, [steppedOut]: false });
  await context.close();
});

test("two tabs of one browser follow each other's seat", async ({ browser, request }) => {
  const name = fresh("ilkin");
  const room = fresh("cardak");
  await provisionRooms(request, [room]);
  const info = await newSmaster(request, name);
  const context = await browser.newContext();
  await signInScript(context, info, name);
  const first = await context.newPage();
  await opened(first);
  const second = await context.newPage();
  await opened(second);
  await show(first, room);
  await show(second, room);
  await expect(first.locator("#doorBar")).toBeVisible();
  await expect(second.locator("#doorBar")).toBeVisible();

  await first.locator("#doorTakeSeat").click();
  await expect.poll(() => watching(second)).toBe(false);
  await expect(second.locator("#doorBar")).toBeHidden();
  await expect.poll(() => kept(request, info)).toEqual(expect.objectContaining({ [room]: true }));

  await second.locator("#seatToggle").click();
  await expect.poll(() => watching(first)).toBe(true);
  await expect(first.locator("#doorBar")).toBeVisible();
  await expect.poll(() => kept(request, info)).toEqual(expect.objectContaining({ [room]: false }));
  await expect.poll(() => roster(request, room)).not.toContain(name);
  await context.close();
});

test("a rank with nothing to keep keeps Care, so its locas written in are not searched for again", async ({ browser, request }) => {
  const name = fresh("selin");
  const [one, two] = [fresh("dehliz"), fresh("taslik")];
  await provisionRooms(request, [one, two]);
  const info = await newSmaster(request, name);
  const seatsOf = async () => (await (await request.get("/profile", {
    headers: { "x-session-token": info.session_token },
  })).json()).seats;
  expect(await seatsOf()).toEqual({ stored: false, seats: [] });

  const context = await browser.newContext();
  await signInScript(context, info, name);
  const page = await context.newPage();
  await opened(page);
  await show(page, one);
  await show(page, two);
  const care = (await (await request.get("/health")).json()).loca_agent_room;
  expect(await page.evaluate(() => state.homeRoom)).toBe(care);
  await expect.poll(seatsOf).toEqual({ stored: true, seats: [{ room: care, seated: true }] });
  await context.close();
});

test("a loca opened before the page knows its person is sat in as soon as it does", async ({ browser, request }) => {
  const name = fresh("early-sm"), room = fresh("early-room");
  await provisionRooms(request, [room]);
  const info = await newSmaster(request, name);
  const put = await request.put("/profile/seats", {
    headers: { "x-session-token": info.session_token }, data: { seats: [{ room, seated: true }] },
  });
  expect(put.ok(), await put.text()).toBe(true);
  const context = await browser.newContext();
  await signInScript(context, info, name);
  const page = await context.newPage();
  // The start's own read and the opened loca's, each answered when told to.
  const gate = () => { let open; const opened = new Promise(done => { open = done; }); return { open, opened }; };
  const start = gate(), loca = gate();
  await page.route(url => url.pathname === "/profile", async route => {
    await (new URL(route.request().url()).searchParams.has("room") ? loca : start).opened;
    await route.continue();
  });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(id => joinRoom(id), room);
  start.open();
  // The start is over: /health is answered, and nobody is known yet.
  await expect.poll(() => page.evaluate(() => state.epoch !== null)).toBe(true);
  expect(await page.evaluate(() => [state.principalId, seatsAppliedFor])).toEqual([null, ""]);
  loca.open();
  await expect(page.locator("#msg")).toBeEnabled();
  await expect(page.locator("#doorBar")).toBeHidden();
  await expect.poll(() => roster(request, room)).toContain(name);
  await context.close();
});
