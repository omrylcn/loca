// A page restored from a stored session, on a slow connection, with or
// without a remembered seat: it learns who it is only once its scripts are
// there to draw it, so a rank's tools are there; and an account menu opened before the profile came shows it.
const { test, expect } = require("./support/suite")(__filename);

const MASTER = { "x-admin-token": "MASTER" };

async function masterContext(browser, request, seat = null) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const context = await browser.newContext();
  await context.addInitScript(({ token, expiresAt, seat }) => {
    if (seat) localStorage.setItem("loca-seat", JSON.stringify(seat));
    // Whether the page ever said it has no profile (it reads a lost one
    // again within seconds, so the end alone does not tell).
    window.lostProfile = false;
    new MutationObserver(() => {
      if (document.getElementById("whoami")?.textContent.includes("Profile is unavailable")) window.lostProfile = true;
    }).observe(document, { childList: true, subtree: true });
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at, seat });
  return context;
}

// The first script after app.js that comes late, one in the middle and the last.
const SEAT = { name: "Master", room: "iye" };
for (const [late, seat] of [["composer.js", null], ["personemail.js", null], ["home.js", null], ["composer.js", SEAT], ["personemail.js", SEAT]]) {
  test(`the Master keeps their rank when ${late} comes late${seat ? ", back in a remembered seat" : ""}`, async ({ browser, request }) => {
    const context = await masterContext(browser, request, seat);
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", error => errors.push(String(error)));
    let release;
    const held = new Promise(resolve => { release = resolve; });
    await page.route(`**/assets/${late}`, async route => { await held; await route.continue(); });
    const session = page.waitForResponse(r => new URL(r.url()).pathname === "/whoami");
    const opened = page.goto("/");
    await session;
    // Time for a page that does not wait to ask, draw and fail.
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 500)));
    release();
    await opened;
    await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
    await expect(page.locator("#whoami .profilerank")).toHaveText("Master");
    expect(await page.evaluate(() => window.lostProfile)).toBe(false);
    expect(errors).toEqual([]);
    await context.close();
  });
}

test("an account menu opened before the profile came shows the profile when it comes", async ({ browser, request }) => {
  const context = await masterContext(browser, request);
  const page = await context.newPage();
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => { state.profile = null; renderProfile(true); });
  await page.locator("#whoami .profilemenu > summary").click();
  await expect(page.locator("#whoami .profileempty")).toBeVisible();
  await page.evaluate(() => fetchProfile());
  await expect(page.locator("#profileEmailInput")).toBeVisible();
  await context.close();
});
