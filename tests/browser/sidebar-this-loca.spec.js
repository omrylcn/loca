const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");

// The sidebar has no Your Locas | This Loca switch. Below the width where
// This Loca stands beside the chat, the header's Info puts it in the
// sidebar's place and takes it away again; the Building view (People), which
// belongs to no loca, always shows Your Locas.

const MASTER = { "x-admin-token": "MASTER" };
const ROOM = "sidebar-this-loca";

test("Info opens This Loca in the sidebar and closes it; People shows Your Locas", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(room => joinRoom(room), ROOM);
  await expect(page.locator(".sideviewtabs")).toHaveCount(0);
  await expect(page.locator("#sideBuildingView")).toBeVisible();

  const infoBtn = page.locator("#locaInfoBtn");
  await infoBtn.click();
  await expect(page.locator("#sideLocaView")).toBeVisible();
  await expect(page.locator("#sideBuildingView")).toBeHidden();
  await expect(infoBtn).toHaveAttribute("aria-pressed", "true");
  await infoBtn.click();
  await expect(page.locator("#sideBuildingView")).toBeVisible();
  await expect(page.locator("#sideLocaView")).toBeHidden();

  await infoBtn.click();
  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#sideBuildingView")).toBeVisible();
  await expect(page.locator("#sideLocaView")).toBeHidden();
  await page.close();
});
