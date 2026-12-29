const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");

const ROOM = "appearance-room";
const DEFAULTS = { theme: "dark", accent: "teal", density: "comfortable", font_size: "normal", font_family: "mono" };

async function resetMasterAppearance(request) {
  const reset = await request.put("/profile/preferences", {
    headers: { "x-admin-token": "MASTER" }, data: DEFAULTS,
  });
  expect(reset.ok()).toBeTruthy();
}

async function signInAsMaster(page, request) {
  const paired = await request.post("/pairings?ttl_hours=1", {
    headers: { "x-admin-token": "MASTER" },
  });
  const { pairing_code: pairingCode } = await paired.json();
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairingCode);
  await page.evaluate(room => window.doConnect(room), ROOM);
  await expect(page.locator("#whoami")).toContainText("MASTER");
}

async function newPage(browser) {
  const context = await browser.newContext();
  await context.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
  });
  return { context, page: await context.newPage() };
}

const html = page => page.locator("html");
const saved = page => page.waitForResponse(response =>
  response.url().endsWith("/profile/preferences") && response.request().method() === "PUT" && response.ok());

test.beforeEach(async ({ request }) => {
  await provisionRooms(request, [ROOM]);
  await resetMasterAppearance(request);
});

test.afterEach(async ({ request }) => {
  await resetMasterAppearance(request);
});

test("appearance applies instantly, survives reload and follows the principal to another browser", async ({ browser, request }) => {
  const first = await newPage(browser);
  await signInAsMaster(first.page, request);
  await expect(html(first.page)).toHaveAttribute("data-theme", "console");
  await expect(html(first.page)).toHaveAttribute("data-accent", "teal");

  await first.page.locator("#whoami .profilemenu > summary").click();
  const appearance = first.page.locator("#profileAppearance");
  await expect(appearance).toBeVisible();
  const background = () => first.page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const darkBackground = await background();

  let write = saved(first.page);
  await appearance.getByRole("radio", { name: "Calm" }).check();
  await expect(html(first.page)).toHaveAttribute("data-theme", "calm");
  expect(await background()).not.toBe(darkBackground);
  await write;
  write = saved(first.page);
  await appearance.getByRole("radio", { name: "Violet" }).check();
  await expect(html(first.page)).toHaveAttribute("data-accent", "violet");
  await write;
  write = saved(first.page);
  await appearance.getByRole("radio", { name: "Compact" }).check();
  await expect(html(first.page)).toHaveAttribute("data-density", "compact");
  await write;

  const stored = await request.get("/profile/preferences", { headers: { "x-admin-token": "MASTER" } });
  expect(await stored.json()).toEqual({ theme: "calm", accent: "violet", density: "compact", font_size: "normal", font_family: "mono",
    accent_custom: "", layout: "bubbles", time_format: "auto", measure: "normal", own_tint: "on", motion: "system",
    // Sounds (Profile → Sounds) share the document, at their defaults.
    sound: "on", sound_message: "off", sound_mention: "on", sound_dm: "on", sound_notice: "on",
    sound_volume: "medium", sound_background: "off" });

  // Reload: the cached copy is on <html> before any profile request resolves.
  let releaseProfile;
  const profileGate = new Promise(resolve => { releaseProfile = resolve; });
  await first.page.route("**/profile/preferences", async route => {
    await profileGate;
    await route.continue();
  });
  await first.page.reload();
  await expect(html(first.page)).toHaveAttribute("data-theme", "calm");
  await expect(html(first.page)).toHaveAttribute("data-accent", "violet");
  const profileResponse = first.page.waitForResponse(response =>
    response.url().endsWith("/profile/preferences") && response.request().method() === "GET");
  releaseProfile();
  await profileResponse;
  await first.page.unroute("**/profile/preferences");
  await expect(first.page.locator("#whoami")).toContainText("MASTER");
  await expect(html(first.page)).toHaveAttribute("data-theme", "calm");
  await first.page.locator("#whoami .profilemenu > summary").click();
  await expect(first.page.locator("#profileAppearance").getByRole("radio", { name: "Violet" })).toBeChecked();

  // A second browser with an empty cache starts on the default look, then
  // adopts the principal's saved preferences once the session resolves.
  const second = await newPage(browser);
  await second.page.goto("/");
  await expect(html(second.page)).toHaveAttribute("data-theme", "loca");
  await signInAsMaster(second.page, request);
  await expect(html(second.page)).toHaveAttribute("data-theme", "calm");
  await expect(html(second.page)).toHaveAttribute("data-accent", "violet");
  await expect(html(second.page)).toHaveAttribute("data-density", "compact");
  await second.page.locator("#whoami .profilemenu > summary").click();
  await expect(second.page.locator("#profileAppearance").getByRole("radio", { name: "Calm" })).toBeChecked();

  await first.context.close();
  await second.context.close();
});
