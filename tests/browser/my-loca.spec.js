// My loca, behind Home, uses the ordinary live chat and composer (its My loca
// tab), including when no agent has joined yet. Home is its only entry.
const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");
const { askCoworker } = require("./support/rules");

const MASTER = { "x-admin-token": "MASTER" };
// An agent asks a person only where the coworker rules can be on.
test.use({ baseURL: process.env.INVITE_ONLY_URL });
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
  const asked = await askCoworker(request, agentH, person);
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

for (const viewport of [{ width: 1280, height: 800 }, { width: 390, height: 844 }]) {
  test(`My loca opens the normal live chat at ${viewport.width}px`, async ({ browser, request }, testInfo) => {
    const t = tag();
    const person = `ml-wren-${t}`, agent = `ml-tern-${t}`;
    const personKey = await admit(request, person, "user");
    const agentKey = await admit(request, agent, "agent");
    const agentH = await sessionOf(request, agentKey, agent, "agent");
    const personH = await sessionOf(request, personKey, person, "user");
    await askAndAccept(request, agentH, personH, person);
    const mine = (await (await request.get("/profile?my_loca=true", { headers: personH })).json()).my_loca;
    expect(mine.agents).toEqual([agent]);
    const page = await signIn(browser, person, personKey, viewport);
    if (viewport.width < 760) await page.locator("#sideToggle").click();
    await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
    await page.locator("#homeLink").click();
    await page.locator("#tabChat").click();
    await expect(page.locator("#curRoom")).toHaveText("Home");
    await expect(page.locator("#homePanel")).toBeHidden();
    await expect(page.locator("#tabChat")).toHaveText("My loca");
    await expect(page.locator("#myLocaLink")).toHaveCount(0);
    await expect(page.locator("#feed")).toBeVisible();
    await expect(page.locator("#msg")).toBeVisible();
    await expect(page.locator("#dmBar")).toBeHidden();
    await expect(page.locator("#roomNote")).toContainText(`@${agent}`);
    await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
    await page.locator("#msg").fill(`@${agent} **The report**, please.`);
    await page.locator("#sendBtn").click();
    await expect(page.locator("#feed")).toContainText("The report");
    await expect(page.locator("#feed strong")).toContainText("The report");
    const read = await (await request.get(`/rooms/${encodeURIComponent(mine.room)}/messages`, { headers: agentH })).json();
    expect(read.map(m => m.text)).toContain(`@${agent} **The report**, please.`);
    const answer = await request.post(`/rooms/${encodeURIComponent(mine.room)}/messages`,
      { headers: agentH, data: { sender: agent, sender_type: "agent", text: "The report is ready." } });
    expect(answer.ok()).toBeTruthy();
    await expect(page.locator("#feed")).toContainText("The report is ready.");
    await expect(page.locator("#myLocaForm")).toHaveCount(0);
    await expect(page.locator(`#roomList [data-room="${mine.room}"]`)).toHaveCount(0);
    expect(await page.evaluate(room => state.dms.some(dm => dm.room === room), mine.room)).toBe(false);
    const box = await page.locator("#sendBtn").boundingBox();
    expect(box.x + box.width).toBeLessThanOrEqual(viewport.width);
    await page.screenshot({ path: testInfo.outputPath(`my-loca-${viewport.width}.png`) });
    let nulled = 0;
    await page.route("**/profile?my_loca=true", route => {
      nulled++;
      return route.fulfill({ status: 200, json: { my_loca: null, principal: { kind: "user" } } });
    });
    await expect.poll(async () => {
      await page.evaluate(() => ensureMyLoca());
      return nulled;
    }).toBeGreaterThan(0);
    await expect(page.locator("#curRoom")).toHaveText("Home");
    await expect(page.locator("#roomNote")).toContainText(`@${agent}`);
    expect(await page.evaluate(() => isDm(state.room))).toBe(false);
    await page.unroute("**/profile?my_loca=true");
    await page.reload();
    await expect(page.locator("#curRoom")).toHaveText("Home");
    await expect(page.locator("#feed")).toContainText("The report is ready.");
    await expect(page.locator("#dmBar")).toBeHidden();
    expect(page.errors).toEqual([]);
    await page.context().close();
  });
}

test("without a coworker My loca still has the normal chat; failed metadata retries", async ({ browser, request }) => {
  const person = `ml-heron-${tag()}`;
  const key = await admit(request, person, "user");
  const context = await browser.newContext();
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", error => errors.push(String(error)));
  let failed = 0;
  await page.route("**/profile?my_loca=true", route => {
    if (failed++ === 0) return route.fulfill({ status: 503, body: "busy" });
    return route.continue();
  });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(person);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  // Home opens my loca once a later read has found it (the first failed).
  await expect.poll(() => page.evaluate(() => !!myLocaRoom()), { timeout: 15000 }).toBe(true);
  await page.locator("#homeLink").click();
  await page.locator("#tabChat").click();
  await expect(page.locator("#msg")).toBeVisible();
  await expect(page.locator("#curRoom")).toHaveText("Home");
  await expect(page.locator("#roomNote")).toContainText("No agents yet");
  await page.locator("#msg").fill("My own note.");
  await page.locator("#sendBtn").click();
  await expect(page.locator("#feed")).toContainText("My own note.");
  expect(failed).toBeGreaterThan(1);
  expect(errors).toEqual([]);
  await context.close();
});

test("My loca: a delayed script cannot let reload bootstrap run without its dependencies", async ({ browser, request }) => {
  const person = `ml-swift-${tag()}`;
  const key = await admit(request, person, "user");
  const page = await signIn(browser, person, key);
  await expect.poll(() => page.evaluate(() => !!localStorage.getItem("loca-seat"))).toBe(true);
  let release;
  let held;
  const ready = new Promise(resolve => { held = resolve; });
  const gate = new Promise(resolve => { release = resolve; });
  await page.route("**/assets/myloca.js", async route => {
    held();
    await gate;
    await route.continue();
  });
  try {
    await page.reload({ waitUntil: "commit" });
    await ready;
    await page.locator('script[src="/assets/myloca.js"]').waitFor({ state: "attached" });
    // While that script is held, bootstrap must not yet be defined: it
    // calls this module even when the remembered room is an ordinary loca.
    expect(await page.evaluate(() => typeof doConnect)).toBe("undefined");
  } finally { release(); }
  await page.waitForLoadState("load");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  expect(page.errors).toEqual([]);
  await page.context().close();
});

for (const rank of ["Master", "Smaster"]) {
  test(`My loca: ${rank} writes from its own seat with no management panel at 1500px`, async ({ browser, request }, testInfo) => {
    let page, session;
    if (rank === "Master") {
      const paired = await request.post("/pairings?ttl_hours=1", { headers: MASTER });
      const { pairing_code } = await paired.json();
      const signedIn = await request.post("/sessions", {
        headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
      });
      expect(signedIn.ok()).toBeTruthy();
      session = await signedIn.json();
      const context = await browser.newContext({ viewport: { width: 1500, height: 900 } });
      page = await context.newPage();
      page.errors = [];
      page.on("pageerror", e => page.errors.push(String(e)));
      await page.addInitScript(info => {
        localStorage.setItem("loca-gs-seen", "1");
        localStorage.setItem("loca-admin-session", JSON.stringify({ token: info.session_token, expiresAt: info.expires_at, name: "Master" }));
      }, session);
      await page.goto("/");
      await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
    } else {
      const name = `ml-rook-${tag()}`;
      const r = await request.post("/smasters", { headers: MASTER, data: { name } });
      expect(r.ok()).toBeTruthy();
      const { token } = await r.json();
      page = await signIn(browser, name, token, { width: 1500, height: 900 });
    }
    try {
      expect(await page.evaluate(() => state.adminSession)).toBe(true);
      await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
      await page.locator("#homeLink").click();
      await page.locator("#tabChat").click();
      await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
      await expect(page.locator("#msg")).toBeEnabled();
      expect(await page.evaluate(() => state.ws.url)).not.toContain("watch=1");
      await expect(page.locator("#doorBar")).toBeHidden();
      await expect(page.locator("#seatToggle")).toBeHidden();
      await expect(page.locator("#adminToggle")).toBeHidden();
      await expect(page.locator("#adminbar")).not.toHaveClass(/on/);
      await expect(page.locator("#leadSelect")).toBeHidden();
      await expect(page.locator(".sideviewtabs")).toHaveCount(0);
      // Like any loca, its table stands beside the chat at this width; it
      // says whose loca it is, not who operates or leads it.
      await expect(page.locator("body")).toHaveClass(/locainfo-on/);
      await expect(page.locator("#locaInfo")).toBeVisible();
      await expect(page.locator("#locaInfoBtn")).toBeHidden();
      await expect(page.locator("#locaSummary")).toContainText("Agents tab");
      await expect(page.locator("#locaSummary")).not.toContainText("Operator");
      const note = `A private note from my own seat ${tag()}.`;
      await page.locator("#msg").fill(note);
      await page.locator("#sendBtn").click();
      await expect(page.locator("#feed")).toContainText(note);
      const room = await page.evaluate(() => state.room);
      await expect(page.locator(`#roomList [data-room="${room}"]`)).toHaveCount(0);
      expect(await page.evaluate(room => state.dms.some(dm => dm.room === room), room)).toBe(false);
      await page.screenshot({ path: testInfo.outputPath(`my-loca-${rank.toLowerCase()}-1500.png`) });
      expect(page.errors).toEqual([]);
    } finally {
      await page.context().close();
      if (session) await request.delete("/sessions", { headers: { "x-session-token": session.session_token } });
    }
  });
}

test("Home counts my loca's unread words while you are in another loca", async ({ browser, request }) => {
  const { provisionRooms } = require("./support/building");
  const t = tag();
  const person = `ml-finch-${t}`, agent = `ml-heron-${t}`, other = `ml-elsewhere-${t}`;
  await provisionRooms(request, [other]);
  const personKey = await admit(request, person, "user");
  const agentKey = await admit(request, agent, "agent");
  const agentH = await sessionOf(request, agentKey, agent, "agent");
  const personH = await sessionOf(request, personKey, person, "user");
  await askAndAccept(request, agentH, personH, person);
  expect((await request.post(`/rooms/${other}/invites`, { headers: MASTER, data: { name: person } })).ok()).toBeTruthy();
  const mine = (await (await request.get("/profile?my_loca=true", { headers: personH })).json()).my_loca;
  const page = await signIn(browser, person, personKey);
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  await page.evaluate(room => joinRoom(room), other);
  await expect(page.locator("#curRoom")).toHaveText(new RegExp(other));
  // Nothing new yet: the read point is where the person first saw my loca.
  await expect.poll(() => page.evaluate(room => room in state.readCursors, mine.room), { timeout: 20000 }).toBe(true);
  await expect(page.locator("#homeLinkUnread")).toBeHidden();
  for (const text of ["The summary is ready.", "And the gate is green."]) {
    const said = await request.post(`/rooms/${encodeURIComponent(mine.room)}/messages`,
      { headers: agentH, data: { sender: agent, sender_type: "agent", text } });
    expect(said.ok()).toBeTruthy();
  }
  await expect(page.locator("#homeLinkUnread")).toHaveText("2", { timeout: 20000 });
  await expect(page.locator("#homeLink")).toHaveClass(/has-unread/);
  // Reading it in my loca's chat clears the count.
  await page.locator("#homeLink").click();
  await page.locator("#tabChat").click();
  await expect(page.locator("#feed")).toContainText("And the gate is green.");
  await expect(page.locator("#homeLinkUnread")).toBeHidden();
  await expect(page.locator("#homeLink")).not.toHaveClass(/has-unread/);
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("My loca shows who is at its table beside the chat, and Info brings it on a narrower screen", async ({ browser, request }) => {
  const t = tag();
  const person = `ml-heron-${t}`, agent = `ml-ibis-${t}`;
  const personKey = await admit(request, person, "user");
  const agentKey = await admit(request, agent, "agent");
  const agentH = await sessionOf(request, agentKey, agent, "agent");
  const personH = await sessionOf(request, personKey, person, "user");
  await askAndAccept(request, agentH, personH, person);
  const page = await signIn(browser, person, personKey, { width: 1500, height: 900 });
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  await page.locator("#homeLink").click();
  await page.locator("#tabChat").click();
  await expect(page.locator("#curRoom")).toHaveText("Home");
  // Wide: the panel stands beside the chat, says whose loca it is and lists
  // the table; agents are added in the Agents tab, so there is no "+ call".
  await expect(page.locator("#locaInfo")).toBeVisible();
  await expect(page.locator("#locaSummary")).toContainText("Home");
  await expect(page.locator("#locaSummary")).toContainText("Agents tab");
  await expect(page.locator("#locaSummary")).not.toContainText("Lead");
  await expect(page.locator("#onlineList")).toContainText(agent);
  await expect(page.locator("#onlineList")).toContainText(person);
  await expect(page.locator("#callBtn")).toBeHidden();
  // Narrower: Info puts the same panel in the sidebar's place.
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator("#locaInfo")).toBeHidden();
  await expect(page.locator("#locaInfoBtn")).toBeVisible();
  await page.locator("#locaInfoBtn").click();
  await expect(page.locator("#sideLocaView")).toBeVisible();
  await expect(page.locator("#sideLocaView #onlineList")).toContainText(agent);
  expect(page.errors).toEqual([]);
  await page.context().close();
});
