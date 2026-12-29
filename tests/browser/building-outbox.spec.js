// Building › Settings › Outbox (buildingoutbox.js): the Master connects the
// Building's Outbox model, tests it, saves its key (never shown again, never
// kept by the page), writes the Building rules and the policies; a refusal
// is the server's sentence; a Smaster reads the same rows and changes
// nothing; three failed checks pause the model, the page says until when,
// and a new key resumes it. The model is a fake on loopback
// (support/fakemodel.js). Runs on the suite's invite-only server; the
// Building's Outbox is put back as it was after each test.
const { test, expect } = require("./support/suite")(__filename);
const { setRules, rulesOffAfterEach } = require("./support/rules");
const { doorEmail } = require("./support/door");
const { agentInvite } = require("./support/lobby");
const { startFakeModel, OUTBOX_RESTING } = require("./support/fakemodel");

const MASTER = { "x-admin-token": "MASTER" };
const BASE = process.env.INVITE_ONLY_URL;
test.use({ baseURL: BASE });
rulesOffAfterEach(test);
test.beforeEach(async ({ request }) => { await setRules(request, true); });
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);

let fake = null;
test.beforeAll(async () => { fake = await startFakeModel(); });
test.afterAll(async () => { await fake.close(); });
test.afterEach(async ({ request }) => {
  // A key saved clears a pause (a key is saved for an address); then none is left.
  await request.put("/building/outbox", { headers: MASTER, data: { address: fake.address } });
  await request.put("/building/outbox/key", { headers: MASTER, data: { key: "rest-key-part-one" } });
  await request.delete("/building/outbox/key", { headers: MASTER });
  const r = await request.put("/building/outbox", { headers: MASTER, data: OUTBOX_RESTING });
  expect(r.ok(), await r.text()).toBeTruthy();
});

async function rankPage(browser, request, smaster) {
  let info;
  if (smaster) {
    const made = await (await request.post("/smasters", { headers: MASTER, data: { name: smaster } })).json();
    info = await (await request.post("/sessions", { headers: { "x-admin-token": made.token }, data: { name: smaster, kind: "user" } })).json();
  } else {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  }
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name: smaster || "Master" });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe(smaster ? "smaster" : "master");
  return page;
}
async function openOutboxSettings(page) {
  await page.evaluate(() => switchTab("people"));
  await page.locator("#btabSettings").click();
  await page.locator('#buildingSettings [data-st="outbox"]').click();
  await expect(page.locator("#stTitle")).toHaveText("Outbox");
  await expect(page.locator("#boCard .strow").first()).toBeVisible(TICK);
  return page.locator("#boCard");
}
const said = (card, key) => card.locator(`[data-bo-said="${key}"]`);

test("the Master connects the model, tests it, and saves a key that is never shown again or kept by the page", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const page = await rankPage(browser, request);
  try {
    const card = await openOutboxSettings(page);
    await expect(card.locator("#boEnabled")).not.toBeChecked();
    // On with no model: the server's sentence, and the switch goes back.
    await card.locator("#boEnabled").check();
    await expect(said(card, "enabled")).toHaveText(/^connect a model first/);
    await expect(card.locator("#boEnabled")).not.toBeChecked();

    await expect(card.locator("#boKind option")).toHaveText(["Decision model (System One)", "Chat model"]);
    await expect(card.locator("#boModels option")).toHaveCount(4);
    await card.locator("#boAddress").fill(fake.address);
    await card.locator("#boAddress").press("Tab");
    await expect(said(card, "model")).toHaveText("Saved.");
    await card.locator("#boModel").fill("fake/judge-1");
    await card.locator("#boModel").press("Tab");
    await expect(card.locator("#boModel")).toHaveValue("fake/judge-1");
    await expect(card).toContainText("On this machine:");
    await card.locator("#boEnabled").check();
    await expect(said(card, "enabled")).toHaveText("The Outbox model is on.");

    await card.locator("#boTest").click();
    await expect(card.locator("#boTestSaid")).toHaveText(/^Answered in \d+\.\d s: 1 rule checked on a sample message\.$/, TICK);

    // The key: a password field, emptied as it is sent, refused or not; the page then says only that one is saved.
    const secret = ["sk", "fake", tag(), "part"].join("-");
    const key = card.locator("#boKey");
    await expect(key).toHaveAttribute("type", "password");
    await key.fill(`${secret} two`);
    await card.locator("#boKeySave").click();
    await expect(said(card, "model")).toHaveText(/^the key is one token/);
    await expect(card.locator("#boKey")).toHaveValue("");
    await key.fill(secret);
    await card.locator("#boKeySave").click();
    await expect(card.locator(".boline", { hasText: "never shown again" })).toContainText(/^Saved on .+ by you/);
    await expect(card.locator("#boKey")).toHaveCount(0);
    expect(await page.content()).not.toContain(secret);
    const stored = await page.evaluate(() => JSON.stringify({ ...localStorage }) + JSON.stringify({ ...sessionStorage }) + location.href);
    expect(stored).not.toContain(secret);
    const view = await (await request.get("/building/outbox", { headers: MASTER })).json();
    expect(view.key_set).toBe(true);
    expect(JSON.stringify(view)).not.toContain(secret);
    // Replace opens an empty field; Remove takes the key away.
    await card.getByRole("button", { name: "Replace" }).click();
    await expect(card.locator("#boKey")).toHaveValue("");
    await card.getByRole("button", { name: "Cancel" }).click();
    await card.getByRole("button", { name: "Remove" }).click();
    await expect(card.locator("#boKey")).toBeVisible();
    expect((await (await request.get("/building/outbox", { headers: MASTER })).json()).key_set).toBe(false);
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});

test("a model reached online is named, and who is told of it, never as whose the agent is", async ({ browser, request }) => {
  const page = await rankPage(browser, request);
  try {
    await page.route("**/building/outbox", async route => {
      if (route.request().method() !== "GET") return route.fallback();
      const response = await route.fetch();
      return route.fulfill({ response, json: { ...(await response.json()), online_host: "model.example" } });
    });
    const card = await openOutboxSettings(page);
    const line = card.locator(".bsnote", { hasText: "Online:" });
    await expect(line).toContainText("sent to model.example to be checked. People who choose a model check for an agent are told this");
  } finally {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    await page.context().close();
  }
});

test("Building rules, the policy for a new agent and the least an approver may choose are the Master's", async ({ browser, request }) => {
  const page = await rankPage(browser, request);
  const reader = await rankPage(browser, request, `om-selin-${tag()}`);
  try {
    const card = await openOutboxSettings(page);
    await expect(card.locator(".borules")).toContainText("Approvers add rules for the agents they approve;");
    await card.locator("#boRuleNew").fill("No keys, passwords or tokens.");
    await card.locator("#boRuleNew").press("Enter");
    await expect(card.locator(".borules li")).toHaveText(["No keys, passwords or tokens.✕"]);
    await expect(card.locator("#boRuleNew")).toHaveValue("");
    await card.locator("#boRuleNew").fill("Polite and on the loca's subject.");
    await card.getByRole("button", { name: "Add" }).click();
    await expect(card.locator(".borules li")).toHaveCount(2);
    await card.getByRole("button", { name: "Remove the rule: No keys, passwords or tokens." }).click();
    await expect(card.locator(".borules li")).toHaveText(["Polite and on the loca's subject.✕"]);

    await card.locator("#boNewPolicy").selectOption("outside");
    await expect(said(card, "new_agent_policy")).toHaveText("Saved: an agent that joins from now on starts with it.");
    // One line, in the server's words, says what the chosen policy does.
    await expect(card.locator("#boNewSays")).toHaveText("Its messages wait for its approver, except in the approver's Birebir with it and in the approver's My loca.");
    await card.locator("#boLeast").selectOption("outside");
    await expect(said(card, "least_policy")).toHaveText("Saved.");
    await expect(card.locator("#boLeastH + p")).toHaveText("Ask me outside our places: approvers choose Ask me outside our places, Ask me always. "
      + "Raised, agents below it are raised too and their approvers are told.");
    const view = await (await request.get("/building/outbox", { headers: MASTER })).json();
    expect([view.rules, view.new_agent_policy, view.least_policy]).toEqual([["Polite and on the loca's subject."], "outside", "outside"]);

    // A Smaster reads the same, and changes nothing.
    const theirs = await openOutboxSettings(reader);
    await expect(reader.locator("#buildingSettings .sthead .bbtag")).toHaveText("Read only");
    await expect(theirs.locator(".borules li")).toHaveText(["Polite and on the loca's subject."]);
    await expect(theirs.locator("#boEnabled")).toBeDisabled();
    await expect(theirs.locator("#boAddress")).toBeDisabled();
    await expect(theirs.locator("#boLeast")).toBeDisabled();
    await expect(theirs.locator("#boLeast")).toHaveValue("outside");
    await expect(theirs.locator("button")).toHaveCount(0);
    await expect(theirs.locator("#boKey, #boRuleNew")).toHaveCount(0);
    expect([...page.errors, ...reader.errors]).toEqual([]);
  } finally {
    await page.context().close();
    await reader.context().close();
  }
});

test("three failed checks pause the model: the page says until when, and a new key resumes it", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const t = tag();
  const r = await request.put("/building/outbox", { headers: MASTER, data: { enabled: true, kind: "decision", address: fake.address, model: "fake/judge-1", rules: ["Polite."] } });
  expect(r.ok(), await r.text()).toBeTruthy();
  fake.mode = "500";
  // An agent whose messages the Master checks with the model's advice.
  const name = `om-pause-${t}`, room = `om-pause-room-${t}`;
  const agentKey = (await (await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } })).json()).token;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  const invite = await agentInvite(BASE, agentKey, room);
  const seated = await (await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name, kind: "agent", loca: room } })).json();
  // A key saved before: the pause says it can be resumed by replacing it.
  expect((await request.put("/building/outbox/key", { headers: MASTER, data: { key: ["sk", "fake", t, "first"].join("-") } })).ok()).toBeTruthy();
  const page = await rankPage(browser, request);
  try {
    const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
    const id = profiles.find(p => p.display_name === name).id;
    const masterH = { "x-session-token": await page.evaluate(() => state.session) };
    const set = await request.put(`/people/${id}/outbox-policy`, { headers: masterH, data: { policy: "always", check: "advise" } });
    expect(set.ok(), await set.text()).toBeTruthy();
    // The section is open while the model pauses: the Master's notice
    // (`action: outbox-model`) has it read again.
    const card = await openOutboxSettings(page);
    await expect(card.locator("#boTestSaid")).not.toHaveText(/Paused/);
    // The page has read its notices once: what comes now arrives as new.
    await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
    for (let i = 0; i < 3; i++) {
      const held = await request.post(`/rooms/${room}/messages`, { headers: { "x-session-token": seated.session_token }, data: { sender: name, sender_type: "agent", text: `report ${i} ${t}` } });
      expect(held.status(), await held.text()).toBe(202);
    }
    await expect.poll(async () => (await (await request.get("/building/outbox", { headers: MASTER })).json()).paused_until, TICK).not.toBeNull();
    await expect(card.locator("#boTestSaid")).toHaveText(/^Paused: three checks in a row failed\. Held messages wait for people\. Tries again at .+; replacing the key tries again now\.$/, { timeout: 30_000 });
    await expect(card.locator("#boTestSaid")).toHaveClass(/bad/);
    // Resume: a key saved clears the pause.
    fake.mode = "kept";
    await card.getByRole("button", { name: "Replace" }).click();
    await card.locator("#boKey").fill(["sk", "fake", t, "again"].join("-"));
    await card.locator("#boKeySave").click();
    await expect(card.locator("#boTestSaid")).not.toHaveText(/Paused/);
    expect((await (await request.get("/building/outbox", { headers: MASTER })).json()).paused_until).toBeNull();
    expect(page.errors).toEqual([]);
  } finally {
    fake.mode = "kept";
    await page.context().close();
  }
});

test("a select sends its change once: a refused one goes back and is not sent again", async ({ browser, request }) => {
  const page = await rankPage(browser, request);
  try {
    const card = await openOutboxSettings(page);
    const puts = [];
    let refuse = true;
    await page.route("**/building/outbox", async route => {
      const req = route.request();
      if (req.method() !== "PUT") return route.continue();
      puts.push(req.postDataJSON());
      if (refuse) return route.fulfill({ status: 503, body: "could not read the Outbox — try again" });
      return route.continue();
    });
    const least = () => puts.filter(b => "least_policy" in b).length;
    await card.locator("#boLeast").selectOption("always");
    await expect(said(card, "least_policy")).toHaveText("could not read the Outbox — try again");
    await expect(card.locator("#boLeast")).toHaveValue("free");
    // One more change that goes through, and its answer: anything the
    // refused pick would send again has been sent by then.
    refuse = false;
    await card.locator("#boNewPolicy").selectOption("outside");
    await expect(said(card, "new_agent_policy")).toHaveText("Saved: an agent that joins from now on starts with it.");
    expect(least()).toBe(1);
    await card.locator("#boLeast").selectOption("outside");
    await expect(said(card, "least_policy")).toHaveText("Saved.");
    await card.locator("#boNewPolicy").selectOption("always");
    await expect(said(card, "new_agent_policy")).toHaveText("Saved: an agent that joins from now on starts with it.");
    expect(least()).toBe(2);
    expect(puts.filter(b => "new_agent_policy" in b).length).toBe(2);
    await expect(card.locator("#boLeast")).toHaveValue("outside");
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});

test("a key goes with the address it was saved for: another address asks for it again", async ({ browser, request }) => {
  const r = await request.put("/building/outbox", { headers: MASTER, data: { kind: "decision", address: fake.address, model: "fake/judge-1" } });
  expect(r.ok(), await r.text()).toBeTruthy();
  expect((await request.put("/building/outbox/key", { headers: MASTER, data: { key: ["sk", "fake", tag(), "moved"].join("-") } })).ok()).toBeTruthy();
  const page = await rankPage(browser, request);
  try {
    const card = await openOutboxSettings(page);
    await expect(card.locator(".boline", { hasText: "never shown again" })).toBeVisible();
    await card.locator("#boAddress").fill(fake.address.replace("/v1", "/v2").replace(/:(\d+)\//, (_, p) => `:${Number(p) + 1}/`));
    await card.locator("#boAddress").press("Tab");
    await expect(said(card, "model")).toHaveText("Saved. The key was saved for the model's old address or kind: enter it again.");
    await expect(card.locator("#boKey")).toBeVisible();
    expect((await (await request.get("/building/outbox", { headers: MASTER })).json()).key_set).toBe(false);
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});
