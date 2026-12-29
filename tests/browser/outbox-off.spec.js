// While the coworker rules are off, nothing in the page names the Outbox:
// not Settings, and there is no Coworker tab for the Master or a person; and no
// agent's message waits, whatever policy is stored.
// Runs on the suite's invite-only server, whose door lets the rules go on.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { doorEmail } = require("./support/door");
const { agentInvite } = require("./support/lobby");
const { setRules } = require("./support/rules");
const { agentCard, openAgentWindowOf, landed } = require("./support/agentwindow");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

const MASTER = { "x-admin-token": "MASTER" };
const TICK = { timeout: 15_000 };
const SHOTS = process.env.OUTBOX_SHOTS;

test.use({ baseURL: process.env.INVITE_ONLY_URL });
test.afterEach(async ({ request }) => { await setRules(request, false); });

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await (await browser.newContext()).newPage();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  page.h = { "x-session-token": info.session_token };
  return page;
}

async function personPage(browser, name, key) {
  const page = await (await browser.newContext()).newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await landed(page);
  return page;
}

// What a person can read on the page now.
const readable = page => page.evaluate(() => document.body.innerText);
const shot = (page, name) => (SHOTS ? page.screenshot({ path: `${SHOTS}/${name}.png` }) : null);

test("with the coworker rules off nothing names the Outbox and nothing waits; on, it is there", async ({ browser, request }) => {
  const id = Math.random().toString(36).slice(2, 7);
  const [agentName, lone, human] = [`atlas-${id}`, `nova-${id}`, `ada-${id}`];
  const agentKey = await admit(request, agentName, "agent");
  await admit(request, lone, "agent");
  const humanKey = await admit(request, human, "user");
  const master = await masterPage(browser, request);
  const people = async () => (await request.get("/coworker/agents?all=1", { headers: master.h })).json();
  const view = await people();
  const atlas = view.unclaimed.find(a => a.name === agentName).id;
  const ada = view.candidates.find(p => p.name === human).principal_id;
  const loca = `quay-${id}`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: loca } })).ok()).toBeTruthy();
  const seated = await request.post(`/rooms/${loca}/invites`, { headers: MASTER, data: { name: agentName } });
  expect(seated.ok(), await seated.text()).toBeTruthy();
  const invite = await agentInvite(process.env.INVITE_ONLY_URL, agentKey, loca);
  // A policy stored while the rules were on, by its coworker.
  await setRules(request, true);
  const assigned = await request.put("/coworker/assign", { headers: master.h, data: { agents: [atlas], principal_id: ada } });
  expect(assigned.ok(), await assigned.text()).toBeTruthy();
  const person = await personPage(browser, human, humanKey);
  const own = { "x-session-token": await person.evaluate(() => state.session) };
  const stored = await request.put(`/people/${atlas}/outbox-policy`, { headers: own, data: { policy: "always" } });
  expect(stored.ok(), await stored.text()).toBeTruthy();
  await setRules(request, false);
  // What other specs left waiting for the Master is theirs, and still shows.
  for (const hold of (await (await request.get("/outbox", { headers: master.h })).json()).holds) {
    await request.post(`/outbox/${hold.id}/discard`, { headers: master.h });
  }

  // The Master: Settings offers no Outbox, and there is no Coworker tab.
  await master.reload();
  await expect.poll(() => master.evaluate(() => state.profile?.building_role)).toBe("master");
  await master.evaluate(() => switchTab("people"));
  await master.locator("#btabSettings").click();
  const agents = master.locator('#buildingSettings [data-st="agents"]');
  await expect(agents).toBeVisible(TICK);
  await agents.click();
  await expect(master.locator('#buildingSettings [data-st="outbox"]')).toBeHidden();
  expect(await readable(master)).not.toMatch(/outbox/i);
  // Nor does the switch's own section.
  await master.locator('#buildingSettings [data-st="coworker"]').click();
  await expect(master.locator("#cwRules")).not.toBeChecked();
  expect(await readable(master)).not.toMatch(/outbox/i);
  await shot(master, "off-settings");
  await expect(master.locator("#btabCoworker")).toBeHidden();
  await master.locator("#btabPeople").click();
  await expect(master.locator("#peopleList")).toContainText(lone, TICK);
  expect(await readable(master)).not.toMatch(/outbox/i);
  await shot(master, "off-people-master");

  // The agent's coworker: no tab, and no Building button for it (the card:
  // outbox.spec.js, where writers are not proven, the same `available`).
  await person.reload();
  await landed(person);
  await finished(person, () => fetchCoworkerDesk());
  await expect(person.locator("#tabPeople")).toBeHidden();
  expect(await readable(person)).not.toMatch(/outbox/i);
  await shot(person, "off-person");

  // Its message is delivered, not held.
  const session = await (await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name: agentName, kind: "agent", loca } })).json();
  const sent = await request.post(`/rooms/${loca}/messages`, {
    headers: { "x-session-token": session.session_token }, data: { sender: agentName, sender_type: "agent", text: "all done" },
  });
  expect(sent.status(), await sent.text()).toBe(201);

  // On again, everything of it is back, the stored policy too.
  await setRules(request, true);
  await master.reload();
  await expect.poll(() => master.evaluate(() => state.profile?.building_role)).toBe("master");
  await master.evaluate(() => switchTab("people"));
  await master.locator("#btabSettings").click();
  await expect(master.locator('#buildingSettings [data-st="outbox"]')).toBeVisible(TICK);
  await finished(master, () => openCoworkerDesk());
  await expect(master.locator("#coworkerPane .cwnudge")).toContainText("you approve its Outbox", TICK);
  await shot(master, "on-settings");
  await person.reload();
  await landed(person);
  await finished(person, () => openCoworkerDesk());
  await expect(agentCard(person, agentName).locator(".awfacts")).toContainText("Default: I check", TICK);
  await openAgentWindowOf(person, agentName);
  await expect(person.locator(`#agentWindow #obPolicy-${atlas}`)).toHaveValue("always", TICK);
  await shot(person, "on-coworker-person");
});
