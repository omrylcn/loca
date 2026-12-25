const { test, expect } = require("@playwright/test");

// "+ call" offers only whom a call would take: the server answers
// GET /rooms/{loca}/callable with the call's own checks, so a full loca
// offers nobody and says why (and İye only its caretaker, tested on the
// server), and a call the coworker rules would hold says whom it asks: the
// agent's coworker, or the Master. A seat the agent is kept out of is
// offered too, for the call opens it; a suspended member is not. A
// birebir, which takes no third seat, shows no "+ call": its This Loca panel
// is not shown there (a guard; that held before the callable list too).

const MASTER = { "x-admin-token": "MASTER" };

// Letters only: keeps each test's names apart on the suite's one server.
const tagOf = () => Date.now().toString(36).replace(/\d/g, d => "abcdefghij"[d]);

async function rankSession(request, name) {
  if (!name) {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    return (await request.post("/sessions", {
      headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
    })).json();
  }
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.status(), await r.text()).toBe(201);
}

async function openAs(browser, info, name, room) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await page.evaluate(() => setSidebarView("loca"));
  return page;
}

const dialog = page => page.locator("#callDialog");
const row = (page, name) => dialog(page).locator(".callcand").filter({ hasText: name });

test("a full loca offers nobody: every member a call would refuse is left out", async ({ browser, request }) => {
  const tag = tagOf();
  const master = await rankSession(request, "");
  const room = `${tag}-full`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  // Seven seats, seven invites: the loca is full.
  for (let i = 0; i < 7; i++) {
    const name = `${tag}-seat${"abcdefg"[i]}`;
    await admit(request, name, "agent");
    expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  }
  const spare = `${tag}-spare`;
  await admit(request, spare, "agent");
  const page = await openAs(browser, master, "", room);
  await page.locator("#callBtn").click();
  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page).locator(".callnone")).toHaveText("Nobody can be called: this loca is full — no free seat.");
  await expect(row(page, spare)).toHaveCount(0);
  await page.close();
});

test("a full floor loca says it is full, not that nobody is on the floor", async ({ browser, request }) => {
  const tag = tagOf();
  const master = await rankSession(request, "");
  const as = { "x-session-token": master.session_token };
  const made = await request.post("/groups", { headers: as, data: { name: `${tag}-floor` } });
  expect(made.ok(), await made.text()).toBeTruthy();
  const floor = (await made.json()).id;
  const room = `${tag}-booth`;
  const opened = await request.post("/rooms", { headers: as, data: { name: room, group: floor, seats: 2 } });
  expect(opened.status(), await opened.text()).toBe(201);
  const names = [`${tag}-one`, `${tag}-two`, `${tag}-three`];
  for (const name of names) await admit(request, name, "agent");
  const profiles = await (await request.get("/profiles", { headers: as })).json();
  for (const name of names) {
    const id = profiles.find(p => p.display_name === name).id;
    expect((await request.put(`/groups/${floor}/members/${id}`, { headers: as })).ok()).toBeTruthy();
  }
  // One seat left: the two on the floor without one are offered.
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: names[0] } })).ok()).toBeTruthy();
  const page = await openAs(browser, master, "", room);
  await page.locator("#callBtn").click();
  await expect(dialog(page).locator(".callcand")).toHaveCount(2);
  await page.locator("#callCancel").click();
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: names[1] } })).ok()).toBeTruthy();
  await page.locator("#callBtn").click();
  await expect(dialog(page).locator(".callnone")).toHaveText("Nobody can be called: this loca is full — no free seat.");
  await page.close();
});

test("a suspended member is not offered, and is again once resumed", async ({ browser, request }) => {
  const tag = tagOf();
  const master = await rankSession(request, "");
  const room = `${tag}-yard`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  const [present, away] = [`${tag}-present`, `${tag}-away`];
  for (const name of [present, away]) await admit(request, name, "agent");
  const members = await (await request.get("/members", { headers: MASTER })).json();
  const id = members.find(m => m.name === away).id;
  const suspend = async suspended => {
    const r = await request.post(`/members/${encodeURIComponent(id)}/suspension`, { headers: MASTER, data: { suspended } });
    expect(r.ok(), await r.text()).toBeTruthy();
  };
  await suspend(true);
  const page = await openAs(browser, master, "", room);
  await page.locator("#callBtn").click();
  await expect(row(page, present)).toBeVisible();
  await expect(row(page, away)).toHaveCount(0);
  await page.locator("#callCancel").click();
  await suspend(false);
  await page.locator("#callBtn").click();
  await expect(row(page, away)).toBeVisible();
  await page.close();
});

test("an ordinary loca offers the callable rows, and one the coworker rules would hold says whom it asks", async ({ browser, request }) => {
  const tag = tagOf();
  const master = await rankSession(request, "");
  const room = `${tag}-yard`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  const [plain, held, lone, shut, refused] = ["plain", "held", "lone", "shut", "refused"].map(n => `${tag}-${n}`);
  for (const name of [plain, held, lone, shut, refused]) await admit(request, name, "agent");
  const page = await openAs(browser, master, "", room);
  // The server's answer for this loca, with rows the rules would hold (one
  // asks its coworker, one the Master), a seat they keep shut and one the
  // call would refuse (synthetic: the switch stays off on the suite's shared
  // server); every other member is as the server said.
  await page.route(`**/rooms/${room}/callable`, async (route) => {
    const real = await (await route.fetch()).json();
    const rows = real.map(r => r.name === held ? { ...r, asks: true, waits_for: "@wren" }
      : r.name === lone ? { ...r, asks: true, waits_for: "the Master" }
      : r.name === shut ? { ...r, seated: true }
      : r.name === refused ? { ...r, callable: false, why: "not a member of this loca's group" } : r);
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(rows) });
  });
  await page.locator("#callBtn").click();
  await expect(row(page, plain)).toBeVisible();
  await expect(row(page, plain).locator(".callasks")).toHaveCount(0);
  await expect(row(page, held).locator(".callasks")).toHaveText("asks @wren");
  await expect(row(page, lone).locator(".callasks")).toHaveText("asks the Master");
  await expect(row(page, shut).locator(".callheld")).toHaveText("kept out of its seat");
  await expect(row(page, refused)).toHaveCount(0);
  // The call that opens a seat's door answers `already`: the agent is in.
  await page.route(`**/rooms/${room}/call`, route => route.fulfill({
    status: 200, contentType: "application/json", body: JSON.stringify({ already: true, name: shut }) }));
  await row(page, shut).getByRole("checkbox").check();
  await page.locator("#callSubmit").click();
  await expect(dialog(page).locator(".callresult")).toHaveCount(1);
  await expect(dialog(page).locator(".callresult")).toContainText("called in");
  await page.close();
});

test("a birebir has no + call: it takes no third seat", async ({ browser, request }) => {
  const tag = tagOf();
  const [a, b] = [`${tag}-sma`, `${tag}-smb`];
  const aInfo = await rankSession(request, a);
  await rankSession(request, b);
  const opened = await request.post("/birebirs", { headers: { "x-session-token": aInfo.session_token }, data: { name: b } });
  expect(opened.ok(), await opened.text()).toBeTruthy();
  const dm = (await opened.json()).birebir.room;
  const room = `${tag}-loca`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  const page = await openAs(browser, aInfo, a, room);
  await expect(page.locator("#callBtn")).toBeVisible();
  await page.evaluate(() => fetchDms());
  await page.evaluate(dm => joinRoom(dm), dm);
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
  await expect(page.locator("#callBtn")).toBeHidden();
  await page.close();
});
