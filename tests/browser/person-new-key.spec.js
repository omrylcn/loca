// Building › a row's ⋯ › New key: the Master gives a person a new key. The
// same person (name, seats, conversations), a new key shown once, the other
// keys ended only when the Master leaves that choice on; the person reads
// "Your key was renewed" in their own profile.
const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");

const MASTER = { "x-admin-token": "MASTER" };
const unique = prefix => `${prefix}-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4).toString(36)}`;
// Each test seats its people in a loca of its own: repeated runs share one
// server, and a loca's seats are limited.
let ROOM = "";
test.beforeEach(async ({ request }) => {
  ROOM = unique("nk-room");
  await provisionRooms(request, [ROOM]);
});

async function masterPeople(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "nk-master", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "nk-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  return page;
}

// Open the row's ⋯ and choose New key. The menu closes on any scroll, and
// the list may still be drawing when the page has just opened: open it again
// until the item is there.
async function chooseNewKey(page, row) {
  const item = page.locator("#peopleRowMenu [data-row-newkey]");
  await expect(async () => {
    if (!(await item.isVisible())) await row.locator("[data-row-menu]").click();
    await expect(item).toBeVisible({ timeout: 2_000 });
  }).toPass();
  await item.click();
}

async function admitted(request, name, kind = "user") {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.status(), await r.text()).toBe(201);
  expect((await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  return (await r.json()).token;
}

test("People ⋯ › New key gives the same person a new key, ends the old one, and shows the key once", async ({ browser, request }) => {
  const name = unique("nk-ayse");
  const oldKey = await admitted(request, name);
  const old = await (await request.post("/sessions", {
    headers: { "x-room-token": oldKey }, data: { name, kind: "user" },
  })).json();
  const before = (await (await request.get("/profile", { headers: { "x-session-token": old.session_token } })).json()).principal.id;

  const page = await masterPeople(browser, request);
  const row = page.locator("#peopleList .prow", { hasText: name });
  await chooseNewKey(page, row);
  const ask = page.locator("#peopleList .newkey");
  await expect(ask).toContainText(`New key for ${name}`);
  // Ending the other keys is the default, and says what it does.
  await expect(ask.locator("[data-newkey-end]")).toBeChecked();
  await expect(ask).toContainText(`Every other key of @${name} stops working now`);
  await expect(ask).toContainText("the new key brings their seats back.");
  // A person's browser has no delivery window: the agent's sentence is not theirs.
  await expect(ask).not.toContainText("24 hours");
  await ask.locator("[data-newkey-end]").uncheck();
  await expect(ask).toContainText("Their other keys keep working.");
  await ask.locator("[data-newkey-end]").check();
  // Cancel does nothing.
  await ask.locator("[data-newkey-cancel]").click();
  await expect(page.locator("#peopleList .newkey")).toHaveCount(0);
  expect((await request.get("/profile", { headers: { "x-session-token": old.session_token } })).status()).toBe(200);

  await chooseNewKey(page, row);
  await expect(page.locator("#peopleList .newkey")).toContainText("their seat invitations are replaced");
  await page.locator("#peopleList .newkey [data-newkey-give]").click();
  const shown = page.locator("#peopleKeyIssued");
  await expect(shown).toContainText("Shown once");
  await expect(shown).toContainText("1 key and 1 session ended, and 1 seat invitation replaced. They were told in their notifications.");
  const secret = (await shown.locator(".keysecret code").textContent()).trim();
  expect(secret).toMatch(/^ak_/);
  // The secret is never kept in the page's state, and a redraw of the list
  // leaves the key where it is until "I've sent it".
  expect(await page.evaluate(s => JSON.stringify(state).includes(s), secret)).toBe(false);
  await page.evaluate(() => renderPeople());
  await expect(shown.locator(".keysecret code")).toHaveText(secret);

  // The old session ended at once; the new key is the same person.
  expect((await request.get("/profile", { headers: { "x-session-token": old.session_token } })).status()).toBe(401);
  const fresh = await (await request.post("/sessions", {
    headers: { "x-room-token": secret }, data: { name, kind: "user" },
  })).json();
  const after = (await (await request.get("/profile", { headers: { "x-session-token": fresh.session_token } })).json()).principal.id;
  expect(after).toBe(before);
  expect((await request.get(`/rooms/${ROOM}/messages`, { headers: { "x-session-token": fresh.session_token } })).status()).toBe(200);

  await shown.locator("[data-key-done]").click();
  await expect(shown).toBeHidden();
  await expect(shown.locator(".keysecret")).toHaveCount(0);
  await page.close();
});

test("a refused new key is said in the question, and nothing changes", async ({ browser, request }) => {
  const name = unique("nk-gone");
  const key = await admitted(request, name, "agent");
  const page = await masterPeople(browser, request);
  await page.evaluate(() => clearInterval(healthTimer));
  const row = page.locator("#peopleList .prow", { hasText: name });
  await chooseNewKey(page, row);
  // Revoked meanwhile, by someone else.
  const members = await (await request.get("/members", { headers: MASTER })).json();
  const id = members.find(m => m.name === name).id;
  expect((await request.delete(`/members/${id}`, { headers: MASTER })).ok()).toBeTruthy();
  await page.locator("#peopleList .newkey [data-newkey-give]").click();
  await expect(page.locator("#peopleList .newkey [role=alert]")).toContainText("No key was given: this person is suspended or removed");
  expect((await request.get("/whoami", { headers: { "x-room-token": key } })).ok()).toBe(false);
  await page.close();
});

test("a Smaster's row has New key too, and the person reads 'Your key was renewed' in their profile", async ({ browser, request }) => {
  const name = unique("nk-deputy");
  await request.post("/smasters", { headers: MASTER, data: { name } });
  const page = await masterPeople(browser, request);
  const row = page.locator("#peopleList .prow.rankrow", { hasText: name });
  await chooseNewKey(page, row);
  await page.locator("#peopleList .newkey [data-newkey-give]").click();
  const shown = page.locator("#peopleKeyIssued");
  await expect(shown).toContainText("They choose Smaster at sign-in and paste it.");
  const secret = (await shown.locator(".keysecret code").textContent()).trim();
  await page.close();

  const signed = await (await request.post("/sessions", {
    headers: { "x-admin-token": secret }, data: { name, kind: "user" },
  })).json();
  const person = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await person.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: signed.session_token, expiresAt: signed.expires_at, name });
  await person.goto("/");
  await expect.poll(() => person.evaluate(() => state.profile?.building_role)).toBe("smaster");
  await person.locator("#whoami .profilemenu > summary").click();
  const renewed = person.locator("#whoami .profilerenewed");
  await expect(renewed).toContainText("Your key was renewed.");
  await expect(renewed).toContainText("1 older key was ended with it.");
  await expect(person.locator("#whoami .credentialrow", { hasText: "From the Master" })).toContainText("Given by the Master");
  await person.close();
});

const AGENT_SEATS_BACK = "If whoever runs it puts the new key in and restarts it within 24 hours, it takes its seats back by itself; after that, call it into each loca again.";

test("an agent's new key says how long its seats come back by themselves; a key shown once leaves with a tab switch", async ({ browser, request }) => {
  const name = unique("nk-tab");
  await admitted(request, name, "agent");
  const page = await masterPeople(browser, request);
  await chooseNewKey(page, page.locator("#peopleList .prow", { hasText: name }));
  const ask = page.locator("#peopleList .newkey");
  await expect(ask).toContainText(AGENT_SEATS_BACK);
  await expect(ask).not.toContainText("the new key brings their seats back");
  await ask.locator("[data-newkey-end]").uncheck();
  await expect(ask).not.toContainText("24 hours");
  await ask.locator("[data-newkey-end]").check();
  await page.locator("#peopleList .newkey [data-newkey-give]").click();
  const shown = page.locator("#peopleKeyIssued");
  await expect(shown).toContainText("connect.sh setup");
  await expect(shown).toContainText(`then restart that agent's runtime. ${AGENT_SEATS_BACK}`);
  await page.locator("#btabKeys").click();
  await page.locator("#btabPeople").click();
  await expect(shown).toBeHidden();
  await expect(page.locator(".keysecret")).toHaveCount(0);
  await page.close();
});

test("the ledger ends one key of a person, says so, and the person stays", async ({ browser, request }) => {
  const name = unique("nk-ledger");
  const key = await admitted(request, name, "agent");
  const principal = (await (await request.get("/whoami", { headers: { "x-room-token": key } })).json()).principal_id;
  const given = await (await request.post(`/people/${principal}/keys`, { headers: MASTER, data: { revoke_others: false } })).json();
  const page = await masterPeople(browser, request);
  await page.locator("#btabKeys").click();
  const row = page.locator("#keyLedger .keyrow", { hasText: name }).filter({ hasText: "New key for a person" });
  await row.locator("[data-key-revoke]").click();
  const ask = page.locator("#keyLedger .keyrevokeask");
  await expect(ask).toContainText(`End this key of ${name}? Only this key stops working`);
  await ask.locator("[data-key-revoke-no]").click();
  await expect(ask).toHaveCount(0);
  await row.locator("[data-key-revoke]").click();
  await page.locator("#keyLedger .keyrevokeask [data-key-revoke-yes]").click();
  await expect(page.locator("#peopleNotice")).toHaveText(`${name}'s key ended. Their other keys still work.`);
  expect((await request.get("/whoami", { headers: { "x-room-token": given.secret } })).ok()).toBe(false);
  expect((await request.get("/whoami", { headers: { "x-room-token": key } })).ok()).toBe(true);
  await page.close();
});
