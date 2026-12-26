const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");
const { finished } = require("./support/finished");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

// The Getting Started guide auto-shows on a fresh browser (empty localStorage)
// and its backdrop intercepts clicks. These specs drive the connected app, not
// onboarding, so start past the guide. (getting-started.spec.js deliberately
// does NOT seed this — it tests the first-open guide itself.)
test.beforeEach(async ({ page, request }) => {
  await provisionRooms(request, ["preference-security"]);
  await page.addInitScript(() => {
    try {
      localStorage.setItem("loca-gs-seen", "1");
    } catch (e) {}
  });
});

test("unresolved or failed identity never sees or mutates another principal's loca preferences", async ({ page, request }) => {
  const paired = await request.post("/pairings?ttl_hours=1", {
    headers: { "x-admin-token": "MASTER" },
  });
  const { pairing_code: pairingCode } = await paired.json();
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairingCode);
  await page.evaluate(() => window.doConnect("preference-security"));
  await expect(page.locator("#whoami")).toContainText("MASTER");
  await page.evaluate(() => setSidebarView("building"));
  // The locas below are the test's own: the health tick's read of the real
  // list would replace them, so none starts and the one under way ends first.
  await page.evaluate(async () => {
    window.refreshRooms = async () => {};
    while (roomsRefreshing !== false) await new Promise(r => setTimeout(r, 20));
    state.rooms = [{ room: "private-a" }, { room: "private-b" }];
    renderRooms();
  });
  const item = room => page.locator("#roomList .roomitem").filter({
    has: page.locator(".rname", { hasText: room }),
  });
  const choose = async (room, action) => {
    await item(room).locator(".roompreftrigger").click();
    await item(room).locator(`[data-room-preference="${action}"]`).click();
  };
  await choose("private-b", "pin");
  await choose("private-a", "hide");
  const principalA = await page.evaluate(() => state.principalId);
  const keyA = `loca-room-preferences:${new URL(page.url()).origin}:${principalA}`;
  const storedA = await page.evaluate(key => localStorage.getItem(key), keyA);
  expect(JSON.parse(storedA).pinned).toContain("private-b");
  expect(JSON.parse(storedA).hidden).toContain("private-a");

  let releaseB;
  const bGate = new Promise(resolve => { releaseB = resolve; });
  await page.route("**/profile?room=preference-security", async route => {
    await bGate;
    await route.fulfill({
      contentType: "application/json",
      body: JSON.stringify({
        principal: { id: "principal-b", display_name: "second", kind: "user" },
        building_role: "member",
        loca: { room: "preference-security", roles: ["participant"] },
        session: { bounded: true, expires_at: Date.now() + 60_000 },
      }),
    });
  });
  await page.evaluate(() => {
    resetRoomPreferenceIdentity();
    state.profile = null;
    state.rooms = [{ room: "private-a" }, { room: "private-b" }];
    window.__delayedPrincipalB = fetchProfile();
    renderRooms();
  });
  await expect(item("private-a")).toHaveCount(1);
  await expect(item("private-b")).toHaveCount(1);
  await expect(page.locator("#hiddenLocas")).toBeHidden();
  await expect(page.locator("#roomList [data-room-preference]").first()).toBeDisabled();
  await page.evaluate(() => updateRoomPreference("hide", "private-b"));
  expect(await page.evaluate(key => localStorage.getItem(key), keyA)).toBe(storedA);

  releaseB();
  await page.evaluate(() => window.__delayedPrincipalB);
  await expect(page.locator("#roomList [data-room-preference]").first()).toBeEnabled();
  await expect(item("private-a")).toHaveCount(1);
  await expect(item("private-b")).toHaveCount(1);
  await choose("private-a", "pin");
  expect(await page.evaluate(key => localStorage.getItem(key), keyA)).toBe(storedA);
  const keyB = `loca-room-preferences:${new URL(page.url()).origin}:principal-b`;
  expect(JSON.parse(await page.evaluate(key => localStorage.getItem(key), keyB)).pinned).toContain("private-a");

  await page.unroute("**/profile?room=preference-security");
  await page.route("**/profile?room=preference-security", route => route.fulfill({ status: 503 }));
  await page.evaluate(async () => {
    resetRoomPreferenceIdentity();
    state.profile = null;
    await fetchProfile();
    renderRooms();
  });
  await expect(item("private-a")).toHaveCount(1);
  await expect(item("private-b")).toHaveCount(1);
  await expect(page.locator("#hiddenLocas")).toBeHidden();
  await expect(page.locator("#roomList [data-room-preference]").first()).toBeDisabled();
  expect(await page.evaluate(key => localStorage.getItem(key), keyA)).toBe(storedA);
});

test("a restored session hides what its person hid before any loca is entered", async ({ browser, request }) => {
  const MASTER = { "x-admin-token": "MASTER" };
  const key = async name => (await (await request.post("/smasters", { headers: MASTER, data: { name } })).json()).token;
  const session = async (token, name) => (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
  const info = await session(await key("rs-sa"), "rs-sa");
  await key("rs-sb");

  // Signed in from a stored session alone: no remembered seat, so the page
  // restores the identity and enters no loca.
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "rs-sa" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");

  // A conversation is opened and then closed (hidden), and a loca is hidden.
  await finished(page, () => openDm("rs-sb"));
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
  await expect(page.locator("#dmList")).toContainText("rs-sb");
  await page.locator("#dmList .roompreftrigger").first().click();
  page.once("dialog", dialog => dialog.accept());
  await page.locator("#dmList [data-dm-delete]").click();
  await expect(page.locator("#dmList")).not.toContainText("rs-sb");
  await page.evaluate(() => updateRoomPreference("hide", "preference-security"));
  await expect(page.locator("#roomList")).not.toContainText("preference-security");

  // Reload. No loca is entered, and what was hidden stays hidden.
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => state.rooms.some(r => r.room === "preference-security") && state.dms.length)).toBeTruthy();
  expect(await page.evaluate(() => state.room)).toBeNull();
  await expect(page.locator("#dmList")).not.toContainText("rs-sb");
  await expect(page.locator("#roomList")).not.toContainText("preference-security");
  await expect(page.locator("#hiddenRoomList")).toContainText("preference-security");
  await context.close();
});
