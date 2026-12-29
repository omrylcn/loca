// Locas to choose in the page: an agent called into a loca while its Outbox
// works brings its coworker one notice, whose button opens the agent's window
// at Locas (agentwindow.js, agentlocas.js), whichever list the Master left
// the tab on; the window says how many locas wait for a choice and keeps the
// default for all of them at once, or for one floor's. An entry request's
// Accept sends the level its select shows, of those the Building allows, and
// then nothing asks. While the rules are off no notice has a button. Every
// name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { askCoworker, setRules, rulesOffAfterEach } = require("./support/rules");
const { doorEmail } = require("./support/door");
const { openAgentWindowOf, landed } = require("./support/agentwindow");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

const MASTER = { "x-admin-token": "MASTER" };
// The Outbox works only on the suite's invite-only server.
const BASE = process.env.INVITE_ONLY_URL;
test.use({ baseURL: BASE });
rulesOffAfterEach(test);
test.afterEach(async ({ request }) => { await setLeast(request, "free"); });
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);
const SHOTS = process.env.OUTBOX_CHOOSE_SHOTS;

async function setLeast(request, least) {
  const r = await request.put("/building/outbox", { headers: MASTER, data: { least_policy: least } });
  expect(r.ok(), await r.text()).toBeTruthy();
}

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}

async function sessionOf(request, key, name, kind) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return { "x-session-token": (await r.json()).session_token };
}

async function signIn(browser, name, key, width = 1280) {
  const context = await browser.newContext({ viewport: { width, height: 860 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await landed(page);
  await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
  return { page, errors };
}

// A person and the agent whose coworker they are, a Ground loca the person
// sits in; the rules on.
async function stage(request) {
  const t = tag();
  const names = { person: `oc-ada-${t}`, agent: `oc-atlas-${t}`, room: `oc-room-${t}`, other: `oc-den-${t}` };
  const personKey = await admit(request, names.person, "user");
  const agentKey = await admit(request, names.agent, "agent");
  const personH = await sessionOf(request, personKey, names.person, "user");
  const agentH = await sessionOf(request, agentKey, names.agent, "agent");
  const asked = await askCoworker(request, agentH, names.person);
  expect(asked.status(), await asked.text()).toBe(202);
  const accepted = await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: personH });
  expect(accepted.ok(), await accepted.text()).toBeTruthy();
  for (const room of [names.room, names.other]) {
    const made = await request.post("/rooms", { headers: MASTER, data: { name: room } });
    expect(made.status(), await made.text()).toBe(201);
  }
  const seated = await request.post(`/rooms/${names.room}/call`, { headers: MASTER, data: { name: names.person } });
  expect(seated.ok(), await seated.text()).toBeTruthy();
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  const agentId = profiles.find(p => p.display_name === names.agent).id;
  await setRules(request, true);
  return { names, personKey, personH, agentId };
}

// A Smaster calls the agent into the loca its coworker is not in: the id of
// the entry request that waits.
async function entryAsked(request, s) {
  const deputyName = `oc-kite-${tag()}`;
  const minted = await request.post("/smasters", { headers: MASTER, data: { name: deputyName } });
  expect(minted.status(), await minted.text()).toBe(201);
  const deputyKey = (await minted.json()).token;
  const deputy = await request.post("/sessions", { headers: { "x-admin-token": deputyKey }, data: { name: deputyName, kind: "user" } });
  const deputyH = { "x-session-token": (await deputy.json()).session_token };
  const asked = await request.post(`/rooms/${s.names.other}/call`, { headers: deputyH, data: { name: s.names.agent } });
  expect(asked.status(), await asked.text()).toBe(202);
  return (await asked.json()).request;
}

const chooseNotice = (page, agent) => page.locator(".notifitem", { hasText: `@${agent} came into` });

test("a call brings one notice, and the agent's window keeps the default for its locas", async ({ browser, request }) => {
  const s = await stage(request);
  const called = await request.post(`/rooms/${s.names.room}/call`, { headers: MASTER, data: { name: s.names.agent } });
  expect(called.status(), await called.text()).toBeLessThan(300);
  expect(called.status()).not.toBe(202);

  const person = await signIn(browser, s.names.person, s.personKey);
  const title = `@${s.names.agent} came into ${s.names.room} — choose its Outbox there`;
  await expect.poll(() => person.page.evaluate(() => state.notif.items.filter(n => n.action === "outbox-locas").length), TICK).toBe(1);
  await person.page.locator("#notifBell").click();
  const notice = person.page.locator(".notifitem", { hasText: title });
  await expect(notice).toContainText("Until you choose, its default holds there");
  await expect(notice).toContainText(`Choose in Building › Coworker, on @${s.names.agent}'s card.`);
  // As wide as its words, not the row.
  const [button, row] = await Promise.all([notice.locator(".notifaction").boundingBox(), notice.boundingBox()]);
  expect(button.width).toBeLessThan(row.width / 2);
  if (SHOTS) await person.page.screenshot({ path: `${SHOTS}/notice-1280.png` });
  await notice.getByRole("button", { name: "Choose its Outbox", exact: true }).click();

  // The window opens on the agent, at Locas.
  const w = person.page.locator("#agentWindow");
  await expect(w).toBeVisible(TICK);
  await expect(person.page.locator("#agentWindowTitle")).toContainText(`@${s.names.agent}`);
  await expect(w.getByRole("tab", { name: "Locas" })).toHaveAttribute("aria-selected", "true");
  const line = w.locator(".awtochoose");
  await expect(line).toContainText("1 loca to choose.", TICK);
  await expect(w.locator(".awloca", { hasText: s.names.room })).toContainText("to choose");
  if (SHOTS) {
    await w.screenshot({ path: `${SHOTS}/window-1280.png` });
    await person.page.setViewportSize({ width: 390, height: 860 });
    await w.screenshot({ path: `${SHOTS}/window-390.png` });
    await person.page.setViewportSize({ width: 1280, height: 860 });
  }
  await line.getByRole("button", { name: "Keep the default for all" }).click();
  await expect(w).toContainText("It follows its default in 1 loca, also when the default changes later.");
  await expect(line).toHaveCount(0);
  const levels = await (await request.get(`/coworker/agents/${s.agentId}/outbox/locas`, { headers: s.personH })).json();
  expect(levels.locas.find(l => l.loca === s.names.room)).toMatchObject({ chosen: false, kept_default: true, level: null, in_force: "free", to_choose: false });
  // What it said is so: the default changes, and what holds there with it.
  await person.page.locator(`#obPolicy-${s.agentId}`).selectOption("outside");
  await expect.poll(async () => {
    const now = await (await request.get(`/coworker/agents/${s.agentId}/outbox/locas`, { headers: s.personH })).json();
    return now.locas.find(l => l.loca === s.names.room)?.in_force;
  }).toBe("me");
  await expect(line).toHaveCount(0);
  expect(person.errors).toEqual([]);
});

test("the window keeps the default on one floor, then for all the rest", async ({ browser, request }) => {
  const s = await stage(request);
  const floorName = `OC deck ${tag()}`;
  const made = await request.post("/groups", { headers: MASTER, data: { name: floorName } });
  expect(made.ok(), await made.text()).toBeTruthy();
  const floor = (await made.json()).id;
  const decks = [1, 2].map(i => `oc-deck${i}-${tag()}`);
  for (const room of decks) {
    const room_made = await request.post("/rooms", { headers: MASTER, data: { name: room, group: floor } });
    expect(room_made.status(), await room_made.text()).toBe(201);
  }
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  const personId = profiles.find(p => p.display_name === s.names.person).id;
  // The coworker first, so the agent's add does not wait for them.
  for (const who of [personId, s.agentId]) {
    const added = await request.put(`/groups/${floor}/members/${who}`, { headers: MASTER });
    expect(added.status(), await added.text()).toBe(200);
  }
  const called = await request.post(`/rooms/${s.names.room}/call`, { headers: MASTER, data: { name: s.names.agent } });
  expect(called.status(), await called.text()).toBeLessThan(300);

  const person = await signIn(browser, s.names.person, s.personKey);
  await finished(person.page, () => openCoworkerDesk());
  const w = await openAgentWindowOf(person.page, s.names.agent);
  const line = w.locator(".awtochoose");
  await expect(line).toContainText("3 locas to choose.", TICK);
  const deck = w.locator(".awgroup", { hasText: floorName });
  await deck.getByRole("button", { name: "Keep the default on this floor" }).click();
  await expect(deck).toContainText("It follows its default in 2 locas, also when the default changes later.");
  await expect(deck.getByRole("button", { name: "Keep the default on this floor" })).toHaveCount(0);
  await expect(line).toContainText("1 loca to choose.");
  let levels = await (await request.get(`/coworker/agents/${s.agentId}/outbox/locas`, { headers: s.personH })).json();
  for (const room of decks) expect(levels.locas.find(l => l.loca === room)).toMatchObject({ kept_default: true, level: null, to_choose: false });
  expect(levels.locas.find(l => l.loca === s.names.room)).toMatchObject({ kept_default: false, to_choose: true });

  await line.getByRole("button", { name: "Keep the default for all" }).click();
  await expect(w).toContainText("It follows its default in 1 loca, also when the default changes later.");
  await expect(line).toHaveCount(0);
  levels = await (await request.get(`/coworker/agents/${s.agentId}/outbox/locas`, { headers: s.personH })).json();
  expect(levels.locas.filter(l => l.to_choose)).toEqual([]);
  expect(person.errors).toEqual([]);
});

test("an Accept that carries a level writes it and nothing asks", async ({ browser, request }) => {
  const s = await stage(request);
  const request_id = await entryAsked(request, s);

  for (const width of SHOTS ? [390, 1280] : [1280]) {
    const person = await signIn(browser, s.names.person, s.personKey, width);
    await finished(person.page, () => openCoworkerDesk());
    const select = person.page.locator(`#cwOutbox-${request_id}`);
    await expect(select).toBeVisible(TICK);
    if (SHOTS) await person.page.locator(".cwrequest").first().screenshot({ path: `${SHOTS}/accept-${width}.png` });
    if (width !== 1280) { await person.page.context().close(); continue; }
    await select.selectOption("me");
    await person.page.locator(`[data-cw-request="${request_id}"][data-cw-act="accept"]`).click();
    await expect(person.page.locator("#cwNotice")).toHaveText("Accepted: both are in.");
    const levels = await (await request.get(`/coworker/agents/${s.agentId}/outbox/locas`, { headers: s.personH })).json();
    expect(levels.locas.find(l => l.loca === s.names.other)).toMatchObject({ chosen: true, level: "me", to_choose: false });
    await expect.poll(() => person.page.evaluate(() => state.notif.items.filter(n => n.action === "outbox-locas").length), TICK).toBe(0);
    // Nothing asks: the agent's window has no loca to choose.
    const w = await openAgentWindowOf(person.page, s.names.agent);
    await expect(w.locator(".awloca", { hasText: s.names.other })).toBeVisible(TICK);
    await expect(w.locator(".awtochoose")).toHaveCount(0);
    expect(person.errors).toEqual([]);
  }
});

test("the Accept sends what its select shows after a redraw, and offers no level below the least", async ({ browser, request }) => {
  const s = await stage(request);
  const request_id = await entryAsked(request, s);
  const person = await signIn(browser, s.names.person, s.personKey);
  await finished(person.page, () => openCoworkerDesk());
  const select = person.page.locator(`#cwOutbox-${request_id}`);
  await expect(select).toBeVisible(TICK);
  await expect(select.locator("option[value=free]")).toHaveCount(1);
  await select.selectOption("free");
  // The Master raises the least meanwhile: free is offered no more, and the
  // redrawn select says "later".
  await setLeast(request, "outside");
  await finished(person.page, () => fetchCoworkerDesk());
  await expect(select.locator("option[value=free]")).toHaveCount(0);
  await expect(select.locator("option[value=me]")).toHaveCount(1);
  await expect(select).toHaveValue("");
  const sent = person.page.waitForRequest(r => r.url().endsWith(`/coworker/entry-requests/${request_id}/accept`));
  await person.page.locator(`[data-cw-request="${request_id}"][data-cw-act="accept"]`).click();
  expect((await sent).postData() || "").not.toContain("outbox");
  await expect(person.page.locator("#cwNotice")).toHaveText("Accepted: both are in.");
  const levels = await (await request.get(`/coworker/agents/${s.agentId}/outbox/locas`, { headers: s.personH })).json();
  expect(levels.locas.find(l => l.loca === s.names.other)).toMatchObject({ level: null, to_choose: true });
  expect(person.errors).toEqual([]);
});

test("a refused Accept is sent once, says the server's sentence and keeps what was chosen", async ({ browser, request }) => {
  const s = await stage(request);
  const request_id = await entryAsked(request, s);
  const person = await signIn(browser, s.names.person, s.personKey);
  await finished(person.page, () => openCoworkerDesk());
  const select = person.page.locator(`#cwOutbox-${request_id}`);
  await expect(select).toBeVisible(TICK);
  await select.selectOption("me");
  const bodies = [];
  await person.page.route(`**/coworker/entry-requests/${request_id}/accept`, route => {
    bodies.push(route.request().postDataJSON());
    return route.fulfill({ status: 503, body: "could not read the Outbox — try again" });
  });
  await person.page.locator(`[data-cw-request="${request_id}"][data-cw-act="accept"]`).click();
  await expect(person.page.locator("#cwNotice")).toHaveText("could not read the Outbox — try again");
  await expect(person.page.locator(`[data-cw-request="${request_id}"][data-cw-act="accept"]`)).toBeEnabled();
  await expect(select).toHaveValue("me");
  expect(bodies).toEqual([{ outbox: "me" }]);
  expect(person.errors).toEqual([]);
});

test("the Master's notice opens the agent's window whichever list the tab was left on, and has no button once the rules are off", async ({ browser, request }) => {
  const t = tag();
  const [agent, room] = [`oc-lone-${t}`, `oc-booth-${t}`];
  await admit(request, agent, "agent");
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  await setRules(request, true);
  const called = await request.post(`/rooms/${room}/call`, { headers: MASTER, data: { name: agent } });
  expect(called.status(), await called.text()).toBeLessThan(300);
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  const id = profiles.find(p => p.display_name === agent).id;

  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await (await browser.newContext()).newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await finished(page, () => openCoworkerDesk());
  await page.locator("[data-cw-filter=everyone]").click();
  await expect(page.locator("[data-cw-filter=everyone]")).toHaveAttribute("aria-pressed", "true");
  const card = page.locator(`[data-cw-card="${id}"]`);
  await expect(card).toHaveCount(0);

  await page.locator("#notifBell").click();
  const button = chooseNotice(page, agent).getByRole("button", { name: "Choose its Outbox", exact: true });
  await button.click();
  const w = page.locator("#agentWindow");
  await expect(w).toBeVisible(TICK);
  await expect(page.locator("#agentWindowTitle")).toContainText(`@${agent}`);
  await expect(w.getByRole("tab", { name: "Locas" })).toHaveAttribute("aria-selected", "true");
  await expect(w.locator(".awtochoose")).toContainText("1 loca to choose.");
  // Behind it, the list its card is in; Escape gives that card the focus.
  await expect(page.locator("[data-cw-filter=none]")).toHaveAttribute("aria-pressed", "true");
  await expect(card.locator(".awbadge.choose")).toHaveText("1 to choose");
  await page.keyboard.press("Escape");
  await expect(w).toBeHidden();
  await expect(card.locator("[data-aw-open]")).toBeFocused();

  // Off, the notice stays as it was told; its button is gone, open or not.
  await page.locator("#notifBell").click();
  await expect(button).toBeVisible();
  await setRules(request, false);
  await expect(button).toHaveCount(0, TICK);
  await expect(chooseNotice(page, agent)).toBeVisible();
  expect(errors).toEqual([]);
});
