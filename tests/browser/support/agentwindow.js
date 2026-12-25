// An agent's window in Building › Coworker (agentwindow.js), opened from its
// card as a person does, and the people who open it: the specs of what moved
// into it from the card. Pages open on the test's own server.
const { expect } = require("@playwright/test");
const { finished } = require("./finished");
const { doorEmail } = require("./door");

const MASTER = { "x-admin-token": "MASTER" };
const TICK = { timeout: 15_000 };

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}
async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

// Signed in at the door: the page, its session's header, and its script errors.
// A person's sign-in (or a reload with their seat kept) ends by opening a
// loca, which leaves the Building view; a view opened before that is left.
async function landed(page) {
  await expect.poll(() => page.evaluate(() => state.authStatus === "authenticated" && !!state.room), TICK).toBe(true);
}

async function personPage(browser, name, key, viewport = { width: 1280, height: 860 }) {
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus === "authenticated" && !!state.session), TICK).toBe(true);
  await landed(page);
  page.h = { "x-session-token": await page.evaluate(() => state.session) };
  return page;
}

async function masterPage(browser, request, viewport = { width: 1280, height: 860 }) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  return page;
}

// Nothing waits for whoever `page` is signed in as: what an earlier spec left
// waiting on the shared server is discarded. A waiting message keeps the
// Coworker tab while the rules are off.
async function nothingWaits(request, page) {
  const headers = { "x-session-token": await page.evaluate(() => state.session) };
  const waiting = async () => (await (await request.get("/outbox", { headers })).json()).holds;
  for (const hold of await waiting()) {
    const r = await request.post(`/outbox/${hold.id}/discard`, { headers });
    expect(r.ok(), await r.text()).toBeTruthy();
  }
  expect(await waiting()).toEqual([]);
  await finished(page, () => outbox.load());
}

const agentCard = (page, name) => page.locator("#cwDesk .awcard", { has: page.locator(".grpname", { hasText: new RegExp(`^@${name}`) }) });

async function openAgentWindowOf(page, name, tab = "") {
  await agentCard(page, name).locator("[data-aw-open]").click();
  const w = page.locator("#agentWindow");
  await expect(w).toBeVisible();
  await expect(page.locator("#agentWindowTitle")).toContainText(`@${name}`);
  if (tab) await w.getByRole("tab", { name: tab }).click();
  return w;
}

module.exports = { agentCard, openAgentWindowOf, admit, principalOf, personPage, masterPage, landed, nothingWaits };
