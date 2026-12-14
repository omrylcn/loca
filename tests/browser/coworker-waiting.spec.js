// What the page says while the coworker rules hold something (the coverage
// analysis's D4 and D14): a call, a seat and a floor add the rules hold
// answer 202, and the page says whom it asked (session.js
// `coworkerWaitText`), never "called", "added" or "invited"; a human's
// accept that waits for the Master is in the Master's Coworker tab, where
// Approve records it. Runs on the suite's invite-only server
// (playwright.config.js), as coworker-rules.spec.js does. Every name is
// invented per test, and each test leaves the switch off.
const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");

const MASTER = { "x-admin-token": "MASTER" };
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

test.use({ baseURL: process.env.INVITE_ONLY_URL });

async function setRules(request, on) {
  const r = await request.put("/building/settings", { headers: MASTER, data: { coworker_rules: on } });
  expect(r.ok()).toBeTruthy();
}

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const context = await browser.newContext();
  const page = await context.newPage();
  page.dialogs = [];
  page.on("dialog", dialog => { page.dialogs.push(dialog.message()); dialog.dismiss().catch(() => {}); });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  return page;
}

async function openPerson(browser, request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
  return page;
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

/// An agent admitted and signed in: its session header.
async function agentSession(request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const info = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json();
  return { "x-session-token": info.session_token };
}

test("D4: a held call, seat and floor add say whom they asked, never that it was done", async ({ browser, request }) => {
  const t = tag();
  const human = `cw-sandpiper-${t}`, name = `cw-turnstone-${t}`;
  const rooms = [`cw-shingle-${t}`, `cw-dune-${t}`];
  await setRules(request, false);
  await provisionRooms(request, rooms);
  const floor = (await (await request.post("/groups", { headers: MASTER, data: { name: `Spit ${t}` } })).json()).id;
  const page = await openPerson(browser, request, human);
  await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  const agent = await principalOf(request, name);
  expect((await request.put(`/people/${agent}/coworker`, {
    headers: MASTER, data: { principal_id: await principalOf(request, human) },
  })).ok()).toBeTruthy();
  const master = await masterPage(browser, request);
  const asked = `Asked @${human}, waiting`;
  try {
    await setRules(request, true);
    // The call dialog's call: its line and the conversation's.
    const called = await master.evaluate(([room, who]) => callOneIntoLoca(room, who), [rooms[0], name]);
    expect(called).toEqual({ state: "asked", why: asked });
    const line = await master.evaluate(r => callResultHtml(r), { name, ...called });
    expect(line).toContain(asked);
    expect(line).not.toMatch(/called in|invited|added/);
    // "Seat in loca" (the People row menu and Add people).
    const seated = await master.evaluate(([who, room]) => seatInLoca(who, room), [name, rooms[1]]);
    expect(seated.text).toContain(asked);
    expect(seated.text).not.toMatch(/invited|called|added/);
    // A floor add, from the Floors tab and the person card alike.
    const added = await master.evaluate(([group, who]) => addToGroup(group, who), [floor, agent]);
    expect(added).toBe(asked);
    // Nothing was done: the agent holds no seat and is on no floor.
    const view = await (await request.get(`/groups/${floor}`, { headers: MASTER })).json();
    expect((view.members || []).map(m => m.principal_id)).not.toContain(agent);
    expect(master.dialogs).toEqual([]);
  } finally {
    await setRules(request, false);
    await master.context().close();
    await page.context().close();
  }
});

test("D14: an accept that waits for the Master is in its Coworker tab, and Approve records it", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-whimbrel-${t}`, name = `cw-redshank-${t}`;
  await setRules(request, false);
  const page = await openPerson(browser, request, human);
  const agent = await agentSession(request, name);
  const asked = await request.put("/profile/coworker", { headers: agent, data: { name: human } });
  expect(asked.status()).toBe(202);
  const id = (await asked.json()).pending.id;
  const master = await masterPage(browser, request);
  try {
    await setRules(request, true);
    const said = await page.evaluate(async id => (await requestJson("POST", `/coworker-requests/${id}/accept`)).json(), id);
    expect(said.state).toBe("awaiting_master");

    await master.evaluate(() => switchTab("people"));
    await master.evaluate(() => fetchCoworkerDesk());
    await master.locator("#btabCoworker").click();
    const row = master.locator("#coworkerPane .cwapproval", { hasText: `@${name}` });
    await expect(row).toContainText(`@${human} accepted to be @${name}'s coworker`);
    await expect(row).toContainText("unanswered");
    await master.screenshot({ path: testInfo.outputPath("coworker-approval-master-1280.png") });
    await row.locator("[data-cw-act=accept]").click();
    await expect(master.locator("#cwNotice")).toHaveText("Approved: the new coworker takes effect.");
    await expect(row).toHaveCount(0);
    const view = await (await request.get(`/people/${await principalOf(request, name)}/coworker`, { headers: MASTER })).json();
    expect(view.coworker.name).toBe(human);
    expect(master.dialogs).toEqual([]);
  } finally {
    await setRules(request, false);
    await master.context().close();
    await page.context().close();
  }
});
