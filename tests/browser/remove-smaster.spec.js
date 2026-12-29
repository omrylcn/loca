const { test, expect } = require("./support/suite")(__filename);
const { personKnown } = require("./support/ready");

// Building › Ranks: beside a Smaster the Master has Remove (no Rename: a
// Smaster names themselves at sign-in). Remove asks in words under the row.

const MASTER = { "x-admin-token": "MASTER" };

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "rs-master", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "rs-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await personKnown(page);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  return page;
}

test("the Master removes a Smaster after a yes in words; No keeps them; the removed one is signed out", async ({ browser, request }) => {
  const name = `rs-deputy-${Date.now().toString(36)}`;
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  const deputy = await (await request.post("/sessions", {
    headers: { "x-admin-token": token }, data: { name, kind: "user" },
  })).json();
  expect((await request.get("/rooms", { headers: { "x-session-token": deputy.session_token } })).status()).toBe(200);

  const page = await masterPage(browser, request);
  const row = page.locator("#peopleList .prow.rankrow", { hasText: name });
  await expect(row).toBeVisible();
  // The Master only removes; a Smaster names themselves.
  await expect(row.locator(".pacts .btn")).toHaveText(["Remove"]);

  // No: nothing happens.
  await row.locator("[data-remove-smaster]").click();
  const ask = page.locator("#peopleList .rankconfirm");
  await expect(ask).toContainText(`Remove ${name} from the Building?`);
  await expect(ask).toContainText("Every key they hold stops working");
  await expect(ask).toContainText("signed out");
  await expect(ask).toContainText("floors they founded pass to the Master");
  await ask.locator("[data-remove-smaster-no]").click();
  await expect(ask).toHaveCount(0);
  await expect(row).toBeVisible();
  expect((await request.get("/rooms", { headers: { "x-session-token": deputy.session_token } })).status()).toBe(200);

  // Yes: gone from Ranks, and the page says what ended; their session and
  // their key open nothing.
  await row.locator("[data-remove-smaster]").click();
  await ask.locator("[data-remove-smaster-yes]").click();
  await expect(page.locator("#peopleNotice")).toHaveText(`${name} is no longer a Smaster: 1 key and 1 session ended; floors they founded are yours now`);
  await expect(page.locator("#peopleList .prow.rankrow", { hasText: name })).toHaveCount(0);
  await expect.poll(async () => (await request.get("/rooms", {
    headers: { "x-session-token": deputy.session_token },
  })).status()).toBe(401);
  const again = await request.post("/sessions", {
    headers: { "x-admin-token": token }, data: { name, kind: "user" },
  });
  expect(again.ok()).toBe(false);
  await page.close();
});

test("an unused Smaster code is offered for deletion, in words about the code", async ({ browser, request }) => {
  const name = `rs-unused-${Date.now().toString(36)}`;
  await request.post("/smasters", { headers: MASTER, data: { name } });
  const page = await masterPage(browser, request);
  const row = page.locator("#peopleList .prow.rankrow", { hasText: name });
  await expect(row).toContainText("unused code");
  await row.locator("[data-remove-smaster]").click();
  const ask = page.locator("#peopleList .rankconfirm");
  await expect(ask).toContainText(`Delete the unused Smaster code ${name}?`);
  await ask.locator("[data-remove-smaster-yes]").click();
  await expect(page.locator("#peopleNotice")).toContainText(`${name} is no longer a Smaster: 1 key and 0 sessions ended`);
  await expect(page.locator("#peopleList .prow.rankrow", { hasText: name })).toHaveCount(0);
  await page.close();
});

test("a Remove the server refuses is said on the page, never dropped", async ({ browser, request }) => {
  const name = `rs-gone-${Date.now().toString(36)}`;
  await request.post("/smasters", { headers: MASTER, data: { name } });
  const page = await masterPage(browser, request);
  const row = page.locator("#peopleList .prow.rankrow", { hasText: name });
  await expect(row).toBeVisible();
  // The list is not redrawn by the poll while the question is open here,
  // so the stale row stays as a Master who left the page open would see it.
  await page.evaluate(() => clearInterval(healthTimer));
  await row.locator("[data-remove-smaster]").click();
  // Someone else removed them while the question was open.
  const { id } = (await (await request.get("/smasters", { headers: MASTER })).json()).find(r => r.name === name);
  expect((await request.delete(`/smasters/${id}`, { headers: MASTER })).status()).toBe(200);
  await page.locator("#peopleList .rankconfirm [data-remove-smaster-yes]").click();
  await expect(page.locator("#peopleNotice")).toContainText(`${name} was not removed: they are not in the Smaster registry any more`);
  await page.close();
});
