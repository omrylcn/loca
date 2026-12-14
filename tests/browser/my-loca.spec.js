// My loca in Home (myloca.js): a person's own conversation with their
// coworker agents. It shows when the page opens on Home after a sign-in,
// carries what an agent said there, sends what the person writes, and fits
// a phone. Every name is invented per test, so the spec runs again on a
// server already used.
const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");

const MASTER = { "x-admin-token": "MASTER" };
const tag = () => Math.random().toString(36).slice(2, 7);

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok()).toBeTruthy();
  return (await r.json()).token;
}

async function sessionOf(request, key, name, kind) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind } });
  expect(r.ok()).toBeTruthy();
  return { "x-session-token": (await r.json()).session_token };
}

// The agent asks the person to be its coworker and the person accepts: the
// one relation that seats an agent in a person's loca.
async function askAndAccept(request, agentH, personH, person) {
  const asked = await request.put("/profile/coworker", { headers: agentH, data: { name: person } });
  expect(asked.status()).toBe(202);
  const id = (await asked.json()).pending.id;
  const accepted = await request.post(`/coworker-requests/${id}/accept`, { headers: personH });
  expect(accepted.ok()).toBeTruthy();
}

async function signIn(browser, name, key, viewport) {
  const context = await browser.newContext(viewport ? { viewport } : {});
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", e => page.errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  return page;
}

test("a person's loca opens on Home with their agent: it reads, sends, and fits a phone", async ({ browser, request }, testInfo) => {
  const t = tag();
  const person = `ml-wren-${t}`, agent = `ml-tern-${t}`;
  const personKey = await admit(request, person, "user");
  const agentKey = await admit(request, agent, "agent");
  const agentH = await sessionOf(request, agentKey, agent, "agent");
  const personH = await sessionOf(request, personKey, person, "user");
  await askAndAccept(request, agentH, personH, person);
  const mine = (await (await request.get("/profile?my_loca=true", { headers: personH })).json()).my_loca;
  expect(mine.agents).toEqual([agent]);
  const said = await request.post(`/rooms/${encodeURIComponent(mine.room)}/messages`,
    { headers: agentH, data: { sender: agent, sender_type: "agent", text: "Which job first today?" } });
  expect(said.ok()).toBeTruthy();

  // The page opens on Home after the sign-in: the pane is there, no button pressed.
  const page = await signIn(browser, person, personKey);
  await page.evaluate(() => { if (state.tab !== "home") switchTab("home"); });
  const pane = page.locator("#myLoca");
  await expect(pane).toBeVisible();
  await expect(page.locator("#myLocaWho")).toHaveText(`Only you and @${agent} read this.`);
  await expect(page.locator("#myLocaLog")).toContainText("Which job first today?");
  await page.locator("#myLocaInput").fill("The report, please.");
  await page.locator("#myLocaForm button[type=submit]").click();
  await expect(page.locator("#myLocaLog .mylocaline.mine")).toContainText("The report, please.");
  await expect(page.locator("#myLocaInput")).toHaveValue("");
  await page.screenshot({ path: testInfo.outputPath("my-loca-1280.png") });
  // The agent reads it there.
  const read = await (await request.get(`/rooms/${encodeURIComponent(mine.room)}/messages`, { headers: agentH })).json();
  expect(read.map(m => m.text)).toContain("The report, please.");
  // Not in the loca list of the sidebar.
  await expect(page.locator(`#roomList [data-room="${mine.room}"]`)).toHaveCount(0);
  expect(page.errors).toEqual([]);
  await page.context().close();

  // On a phone the pane and its send button fit the screen.
  const phone = { width: 390, height: 844 };
  const small = await signIn(browser, person, personKey, phone);
  await small.evaluate(() => { if (state.tab !== "home") switchTab("home"); });
  await expect(small.locator("#myLoca")).toBeVisible();
  const box = await small.locator("#myLocaForm button[type=submit]").boundingBox();
  expect(box.x + box.width).toBeLessThanOrEqual(phone.width);
  await small.screenshot({ path: testInfo.outputPath("my-loca-390.png") });
  await small.context().close();
});

test("a failed read of a person's loca is asked again while Home stays open", async ({ browser, request }) => {
  const t = tag();
  const person = `ml-heron-${t}`;
  const personKey = await admit(request, person, "user");
  const context = await browser.newContext();
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", e => page.errors.push(String(e)));
  // The first read fails as a server error would; the ones after it pass.
  let failed = 0;
  await page.route("**/profile?my_loca=true", route => {
    if (failed++ === 0) return route.fulfill({ status: 503, body: "busy" });
    return route.continue();
  });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(person);
  await page.locator("#roomToken").fill(personKey);
  await page.locator("#doorEmail").fill(doorEmail(personKey));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(() => { if (state.tab !== "home") switchTab("home"); });
  await expect(page.locator("#myLoca")).toBeVisible({ timeout: 15000 });
  expect(failed).toBeGreaterThan(1);
  await expect(page.locator("#myLocaWho")).toHaveText("Only you read this. An agent you accept as your coworker sits here with you.");
  expect(page.errors).toEqual([]);
  await context.close();
});
