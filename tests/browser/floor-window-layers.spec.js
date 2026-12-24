// The floor window among the page's other layers: a person's card opens over
// it and Escape closes the card alone; a floor one was put on after signing
// in opens; a sign-out leaves nothing of it.
const { test, expect } = require("@playwright/test");

const MASTER = { "x-admin-token": "MASTER" };
const T = Date.now().toString(36).slice(-5);

async function smasterSession(request, name) {
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}
async function openAs(browser, info, name, viewport) {
  const context = await browser.newContext(viewport ? { viewport } : {});
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  return page;
}
async function principalOf(request, as, name) {
  const profiles = await (await request.get("/profiles", { headers: as })).json();
  return profiles.find(p => p.display_name === name).id;
}

for (const [label, viewport] of [["wide", { width: 1280, height: 800 }], ["phone", { width: 390, height: 844 }]]) {
  test(`${label}: a name in the floor window opens its card over the window, and Escape closes the card alone`, async ({ browser, request }) => {
    const owner = `fl-own-${label}-${T}`, other = `fl-two-${label}-${T}`;
    const one = await smasterSession(request, owner);
    await smasterSession(request, other);
    const as = { "x-session-token": one.session_token };
    const floor = await (await request.post("/groups", { headers: as, data: { name: `fl-deck-${label}-${T}` } })).json();
    const otherId = await principalOf(request, as, other);
    expect((await request.put(`/groups/${floor.id}/members/${otherId}`, { headers: as })).ok()).toBeTruthy();
    const page = await openAs(browser, one, owner, viewport);
    await page.evaluate(id => openFloorWindow(id), floor.id);
    const win = page.locator("#floorWindow");
    await expect(win).toBeVisible();
    await win.locator("[data-person-ref]", { hasText: other }).first().click();
    const close = page.locator("#personCardClose");
    await expect(close).toBeVisible();
    // The card is what a click at its Close button reaches: it is not under the window.
    const box = await close.boundingBox();
    const top = await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest("#personCard"), [box.x + box.width / 2, box.y + box.height / 2]);
    expect(top).toBe(true);
    await page.keyboard.press("Escape");
    await expect(page.locator("#personCard")).toBeHidden();
    await expect(win).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(win).toBeHidden();
    expect(page.errors).toEqual([]);
    await page.context().close();
  });
}

test("a floor one is put on after signing in opens from its card, and a sign-out leaves none of it", async ({ browser, request }) => {
  const owner = `fl-own-late-${T}`, late = `fl-late-${T}`;
  const one = await smasterSession(request, owner);
  const two = await smasterSession(request, late);
  const as = { "x-session-token": one.session_token };
  const page = await openAs(browser, two, late);
  await page.locator("#brandOverview").click();
  // Put on a floor with a loca only now.
  const floor = await (await request.post("/groups", { headers: as, data: { name: `fl-late-deck-${T}` } })).json();
  expect((await request.post("/rooms", { headers: as, data: { name: `fl-late-loca-${T}`, group: floor.id } })).status()).toBe(201);
  const lateId = await principalOf(request, as, late);
  expect((await request.put(`/groups/${floor.id}/members/${lateId}`, { headers: as })).ok()).toBeTruthy();
  await page.evaluate(() => refreshRooms());
  const card = page.locator("#homeFloors [data-floor-card]", { hasText: `fl-late-deck-${T}` });
  await expect(card).toBeVisible();
  await card.click();
  await expect(page.locator("#floorWindow")).toBeVisible();
  await expect(page.locator("#floorWindowTitle")).toContainText(`fl-late-deck-${T}`);
  // The session ends under the open window: it goes with the person.
  await page.evaluate(() => clearBuildingData());
  await expect(page.locator("#floorWindow")).toHaveCount(0);
  expect(page.errors).toEqual([]);
  await page.context().close();
});
