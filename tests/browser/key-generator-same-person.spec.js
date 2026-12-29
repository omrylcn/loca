// Keys › Key generator: a name someone already wears is never a new person.
// The page asks as the Master types ("@name is already <Full Name>. The same
// person? Give them a new key."), the server confirms on Generate, and the
// answer runs the same New key as People does: the same principal.
const { test, expect } = require("./support/suite")(__filename);

const MASTER = { "x-admin-token": "MASTER" };
const unique = prefix => `${prefix}-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4).toString(36)}`;

async function masterKeys(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "sp-master", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "sp-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  await page.locator("#btabKeys").click();
  await page.locator("#keyKind").selectOption("smaster");
  return page;
}

test("typing a Smaster's name asks 'the same person?' and gives that person a new key", async ({ browser, request }) => {
  const name = unique("sp-ayse");
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  expect((await request.put("/profile/card", { headers: { "x-admin-token": token }, data: { full_name: "Ayşe Yılmaz" } })).ok()).toBeTruthy();
  const before = (await (await request.get("/profile", { headers: { "x-admin-token": token } })).json()).principal.id;
  const page = await masterKeys(browser, request);
  await expect.poll(() => page.evaluate(n => (state.ranks || []).some(r => r.name === n), name)).toBe(true);

  await page.locator("#keyName").fill(name.toUpperCase());
  const ask = page.locator("#keyIssued .samperson");
  await expect(ask).toContainText(`@${name} is already Ayşe Yılmaz.`);
  await expect(ask).toContainText("The same person? Give them a new key. Someone else? Choose another username.");
  // A name nobody wears takes the question away.
  await page.locator("#keyName").fill(`${name}-x`);
  await expect(ask).toHaveCount(0);
  await page.locator("#keyName").fill(name);
  await ask.locator("[data-same-newkey]").click();

  const dialog = page.locator("#keyIssued .newkey");
  await expect(dialog.locator("[data-newkey-end]")).toBeChecked();
  await dialog.locator("[data-newkey-give]").click();
  const shown = page.locator("#keyIssued .keyissued, #keyIssued");
  await expect(page.locator("#keyIssued")).toContainText("1 key and 0 sessions ended. They were told in their notifications.");
  // Typing a name now keeps the key on screen, and says why.
  await page.locator("#keyName").fill("someone-else");
  await expect(page.locator("#keyIssued .keysecret")).toBeVisible();
  await expect(page.locator("#keyIssued .keywait")).toContainText("Send this key first");
  const secret = (await page.locator("#keyIssued .keysecret code").textContent()).trim();
  const after = (await (await request.get("/profile", { headers: { "x-admin-token": secret } })).json()).principal.id;
  expect(after).toBe(before);
  expect((await request.get("/profile", { headers: { "x-admin-token": token } })).ok()).toBe(false);
  await shown.locator("[data-key-done]").first().click();
  await expect(page.locator("#keyIssued")).toBeHidden();
  await page.close();
});

test("a name the page did not know yet is caught by the server: the same agent?", async ({ browser, request }) => {
  const page = await masterKeys(browser, request);
  const name = unique("sp-bot");
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } })).status()).toBe(201);
  // Typed into a page that does not list the agent yet: the server answers.
  await page.evaluate(n => {
    clearInterval(healthTimer);
    state.people = (state.people || []).filter(p => p.name !== n);
  }, name);
  await page.locator("#keyName").fill(name);
  await expect(page.locator("#keyIssued .samperson")).toHaveCount(0);
  await page.locator("#keyForm button[type=submit]").click();
  const ask = page.locator("#keyIssued .samperson");
  await expect(ask).toContainText(`@${name} is already an agent here.`);
  await expect(ask).toContainText("The same agent? Give it a new key. Another agent? Choose another name.");
  await expect(ask.locator("[data-same-newkey]")).toHaveText(`Give @${name} a new key`);
  // Nobody new was made.
  const ranks = await (await request.get("/building/ranks", { headers: MASTER })).json();
  expect(ranks.some(r => r.name === name)).toBe(false);
  await page.close();
});
