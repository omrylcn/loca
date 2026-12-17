// The coworker relation in the page: the named person answers an agent's
// request from its notification (Accept, Decline, and the line each leaves);
// the person card shows an agent's coworker (a person, or the Master again
// once that person left) and a person's agent coworkers. Every name is
// invented per test, so the spec runs again on a server already used.
const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");

const MASTER = { "x-admin-token": "MASTER" };
// A notification rides the 5 s health poll: allow a couple of ticks.
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

// The card shows the relation only while the coworker rules are on, and the
// rules need an invite-only door: these run on the suite's invite-only
// server (playwright.config.js), turn the switch on before a card is read
// (an accept made while it is on waits for the Master), and leave it off.
test.use({ baseURL: process.env.INVITE_ONLY_URL });
async function setRules(request, on) {
  const r = await request.put("/building/settings", { headers: MASTER, data: { coworker_rules: on } });
  expect(r.ok()).toBeTruthy();
}
test.afterEach(async ({ request }) => { await setRules(request, false); });

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  return page;
}

/// A person the Master admits, signed in through the door with their key.
async function openPerson(browser, request, name, viewport) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const context = await browser.newContext(viewport ? { viewport } : {});
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
  return { page, token };
}

/// An agent the Master admits, with a Building session of its own.
async function agent(request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const session = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json();
  return { name, headers: { "x-session-token": session.session_token } };
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

async function ask(request, who, human) {
  const r = await request.put("/profile/coworker", { headers: who.headers, data: { name: human } });
  expect(r.status()).toBe(202);
}

/// The notice an agent's request gave, once the page has polled it in.
async function waitForAsk(page, name) {
  const title = `@${name} asks you to be its coworker`;
  await expect.poll(() => page.evaluate(title => state.notif.items.some(n => n.title === title), title), TICK).toBe(true);
  return page.locator(".notifitem", { hasText: title });
}

// Opened as the bell (or, on a phone, the bottom bar) opens it.
async function openPanel(page) {
  await page.evaluate(() => openNotifPanel());
  await expect(page.locator("#notifPanel")).toBeVisible();
}

async function openCard(page, id) {
  await page.evaluate(() => fetchGroups(false));
  await expect.poll(() => page.evaluate(id => !!personIdentityById(id), id)).toBe(true);
  await page.evaluate(id => openPersonCardById(id), id);
  await expect(page.locator("#personCard")).toBeVisible();
  return page.locator("#personCardCoworker");
}

test("the named person accepts or declines from the notification, and the card shows the relation", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-wren-${t}`, first = `cw-tern-${t}`, second = `cw-gull-${t}`;
  const { page, token } = await openPerson(browser, request, human);
  const tern = await agent(request, first);
  const gull = await agent(request, second);

  await ask(request, tern, human);
  await expect(page.locator("#notifBadge")).toHaveText("1", TICK);
  const asked = await waitForAsk(page, first);
  await openPanel(page);
  await expect(asked.locator("[data-coworker-answer=accept]")).toBeVisible();
  await expect(asked.locator("[data-coworker-answer=decline]")).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("notice-1280.png") });
  await asked.locator("[data-coworker-answer=accept]").click();
  await expect(asked.locator(".notifcoworker")).toHaveText("You accepted: you are its coworker.");
  await expect(asked.locator("[data-coworker-answer]")).toHaveCount(0);

  await ask(request, gull, human);
  const secondAsked = await waitForAsk(page, second);
  await expect(secondAsked.locator("[data-coworker-answer=decline]")).toBeVisible();
  await secondAsked.locator("[data-coworker-answer=decline]").click();
  await expect(secondAsked.locator(".notifcoworker")).toHaveText("You declined.");
  // The panel drawn again from the server says the same.
  await page.keyboard.press("Escape");
  await page.evaluate(() => { state.notif.loaded = false; return pollNotifications(); });
  await openPanel(page);
  await expect(asked.locator(".notifcoworker")).toHaveText("You accepted: you are its coworker.");
  await expect(secondAsked.locator(".notifcoworker")).toHaveText("You declined.");

  await setRules(request, true);
  const master = await masterPage(browser, request);
  const ternId = await principalOf(request, first);
  const humanId = await principalOf(request, human);
  let section = await openCard(master, ternId);
  await expect(section.locator(".extsectionhead")).toHaveText("Coworker");
  await expect(section.locator(".grpmember")).toHaveText(`@${human}`);
  await master.screenshot({ path: testInfo.outputPath("agent-card-1280.png") });
  await master.locator("#personCardClose").click();

  section = await openCard(master, await principalOf(request, second));
  await expect(section.locator(".grpmember")).toContainText("the Master");
  await master.locator("#personCardClose").click();

  section = await openCard(master, humanId);
  await expect(section.locator(".extsectionhead")).toHaveText("Agent coworkers");
  await expect(section.locator(".grpmember")).toHaveText([`@${first}`]);
  await master.screenshot({ path: testInfo.outputPath("human-card-1280.png") });
  await master.locator("#personCardClose").click();
  await expect(section).toBeEmpty();

  // The person leaves the Building: the Master is the agent's coworker again.
  const own = await (await request.post("/sessions", {
    headers: { "x-room-token": token },
    data: { name: human, kind: "user" },
  })).json();
  const left = await request.post("/membership/leave", { headers: { "x-session-token": own.session_token }, data: { confirm: "leave" } });
  expect(left.ok()).toBeTruthy();
  section = await openCard(master, ternId);
  await expect(section.locator(".grpmember")).toContainText("the Master");
  await master.context().close();
  await page.context().close();
});

test("on a phone the answers and the card section fit the screen", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-lark-${t}`, name = `cw-skua-${t}`;
  const phone = { width: 390, height: 844 };
  const { page } = await openPerson(browser, request, human, phone);
  const skua = await agent(request, name);
  await ask(request, skua, human);
  const asked = await waitForAsk(page, name);
  await openPanel(page);
  const accept = asked.locator("[data-coworker-answer=accept]");
  await expect(accept).toBeVisible();
  const box = await accept.boundingBox();
  expect(box.x + box.width).toBeLessThanOrEqual(phone.width);
  await page.screenshot({ path: testInfo.outputPath("notice-390.png") });
  await accept.click();
  await expect(asked.locator(".notifcoworker")).toHaveText("You accepted: you are its coworker.");
  await page.context().close();

  await setRules(request, true);
  const master = await masterPage(browser, request);
  await master.setViewportSize(phone);
  const section = await openCard(master, await principalOf(request, name));
  await expect(section.locator(".grpmember")).toHaveText(`@${human}`);
  await master.screenshot({ path: testInfo.outputPath("agent-card-390.png") });
  await master.locator("#personCardClose").click();
  await openCard(master, await principalOf(request, human));
  await expect(master.locator("#personCardCoworker .grpmember")).toHaveText([`@${name}`]);
  await master.screenshot({ path: testInfo.outputPath("human-card-390.png") });
  await master.context().close();
});

test("a member's own card lists a request waiting for them; the Master sees it from both sides; the open card follows a switch", async ({ browser, request }) => {
  const t = tag();
  const human = `cw-tit-${t}`, name = `cw-auk-${t}`, other = `cw-ern-${t}`;
  const { page } = await openPerson(browser, request, human);
  const auk = await agent(request, name);
  await agent(request, other);
  const humanId = await principalOf(request, human);
  await setRules(request, true);
  await ask(request, auk, human);
  const set = await request.put(`/people/${await principalOf(request, other)}/coworker`, { headers: MASTER, data: { principal_id: humanId } });
  expect(set.ok()).toBeTruthy();

  // A plain member opens their own card: their agent and the request.
  let section = await openCard(page, humanId);
  await expect(section.locator(".extsectionhead")).toHaveText("Agent coworkers");
  await expect(section.locator(".grpmember")).toHaveText([`@${other}`, `@${name}asks you; answer in Notifications`]);
  await page.context().close();

  const master = await masterPage(browser, request);
  section = await openCard(master, humanId);
  await expect(section.locator(".grpmember").nth(1)).toHaveText(`@${name}asks them; not answered yet`);
  // Switched to the agent while open: the section is the agent's now.
  const aukId = await principalOf(request, name);
  await expect.poll(() => master.evaluate(id => !!personIdentityById(id), aukId)).toBe(true);
  await master.evaluate(id => openPersonCardById(id), aukId);
  await expect(master.locator("#personCardHero")).toContainText(`@${name}`);
  await expect(section.locator(".extsectionhead")).toHaveText("Coworker");
  await expect(section.locator(".grpmember")).toHaveText(["None (the Master)no other coworker has accepted", `@${human}asked, not answered yet`]);
  // The Set list chooses the human its request names (offered from the
  // card's own names, whether or not the People list was read), so Set left
  // as it opened records them; None changes nothing and the request waits.
  const pick = master.locator("#personCardCoworkerPick");
  await expect(pick).toHaveValue(humanId);
  await expect(pick.locator("option:checked")).toHaveText(`@${human}`);
  await pick.selectOption("");
  await master.locator("#personCardCoworkerSet").click();
  await expect(pick).toHaveValue(humanId);
  await expect(section.locator(".grpmember")).toHaveText(["None (the Master)no other coworker has accepted", `@${human}asked, not answered yet`]);
  await master.context().close();
});

test("a signed-in page reloads into its seat without a page error, and the card still draws its sections", async ({ browser, request }) => {
  const t = tag();
  const name = `cw-teal-${t}`;
  await agent(request, name);
  await setRules(request, true);
  const master = await masterPage(browser, request);
  const errors = [];
  master.on("pageerror", error => errors.push(String(error)));
  // The Master's remembered seat: Care, where a rank sits by default.
  await master.evaluate(() => window.doConnect("iye"));
  await expect.poll(() => master.evaluate(() => state.room)).toBe("iye");

  await master.reload();
  await expect.poll(() => master.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => master.evaluate(() => state.room)).toBe("iye");
  const section = await openCard(master, await principalOf(request, name));
  await expect(section.locator(".grpmember")).toContainText("the Master");
  await expect(master.locator("#personCardBody .extsectionhead")).toHaveText("Floors");
  await master.locator("#personCardClose").click();
  await expect(section).toBeEmpty();
  expect(errors).toEqual([]);
  await master.context().close();
});

test("the Set coworker list starts with None, the People list names each agent's coworker, and with the rules off the card shows none", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-coot-${t}`, paired = `cw-rail-${t}`, lone = `cw-smew-${t}`;
  const admitted = await request.post("/members", { headers: MASTER, data: { name: human, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  await agent(request, paired);
  await agent(request, lone);
  const humanId = await principalOf(request, human);
  const pairedId = await principalOf(request, paired);
  const set = await request.put(`/people/${pairedId}/coworker`, { headers: MASTER, data: { principal_id: humanId } });
  expect(set.ok()).toBeTruthy();
  await setRules(request, true);

  const master = await masterPage(browser, request);
  // The Set list offers the Building's people: read them first.
  await master.evaluate(async () => { await fetchBuildingSettings(); await fetchPeople(); });
  // An agent with no human: None is chosen, and first.
  let section = await openCard(master, await principalOf(request, lone));
  await expect(section.locator(".grpmember")).toHaveText("None (the Master)no other coworker has accepted");
  const pick = master.locator("#personCardCoworkerPick");
  await expect(pick.locator("option").first()).toHaveText("None (the Master)");
  await expect(pick).toHaveValue("");
  await master.locator("#personCardClose").click();
  // An agent with a human: that human is chosen, None still first.
  section = await openCard(master, pairedId);
  await expect(pick.locator("option").first()).toHaveText("None (the Master)");
  await expect(pick).toHaveValue(humanId);
  // None clears it: the Master is its coworker again.
  await pick.selectOption("");
  await master.locator("#personCardCoworkerSet").click();
  await expect(section.locator(".grpmember")).toHaveText("None (the Master)no other coworker has accepted");
  await master.locator("#personCardClose").click();
  const again = await request.put(`/people/${pairedId}/coworker`, { headers: MASTER, data: { principal_id: humanId } });
  expect(again.ok()).toBeTruthy();

  // The People list: each agent row says its coworker.
  await master.evaluate(async () => { await fetchBuildingSettings(); await fetchPeople(); });
  await master.evaluate(() => switchTab("people"));
  const row = name => master.locator("#peoplePanel .prow")
    .filter({ has: master.getByRole("button", { name: `View profile of @${name}`, exact: true }) }).first();
  await expect(row(paired).locator(".pcoworker")).toHaveText(`Coworker: @${human}`, TICK);
  await expect(row(lone).locator(".pcoworker")).toHaveText("Coworker: None (the Master)");
  await master.screenshot({ path: testInfo.outputPath("people-coworker-1280.png") });

  // Off: the card shows no coworker section.
  await setRules(request, false);
  section = await openCard(master, pairedId);
  await expect(master.locator("#personCardBody .extsectionhead").first()).toBeVisible();
  await expect(section).toBeEmpty();
  await master.context().close();
});
