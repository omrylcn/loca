const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { personKnown } = require("./support/ready");
const MASTER = { "x-admin-token": "MASTER" };
// Screenshots go to this test's own output directory (test-results/).
const shot = name => test.info().outputPath(name);

async function signIn(browser, info, name, width) {
  const page = await browser.newPage({ viewport: { width, height: 900 } });
  await page.addInitScript(({ t, e, n }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: t, expiresAt: e, name: n }));
  }, { t: info.session_token, e: info.expires_at, n: name });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate(() => switchTab("people"));
  return page;
}

// The Master Agent card in Building settings (owner's decisions,
// 2026-11-18): off by default; only the Master turns it on, names its
// floors and limits, appoints one (its key shown once) and revokes it. A
// Smaster never sees the card.
test("Master Agent: the Master's switch, floors and limits; a key shown once; revoke; a Smaster sees none of it", async ({ browser, request }) => {
  const t = Math.random().toString(36).slice(2, 7);
  const deputyName = `ma-deputy-${t}`, legion = `legion-core-${t}`, ledger = `ledger-core-${t}`;
  // Two whole passes (a wide page and a phone), some 290 steps.
  test.setTimeout(60_000);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: deputyName } })).json();
  const deputy = await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name: deputyName, kind: "user" } })).json();
  const floor = await (await request.post("/groups", { headers: { "x-session-token": deputy.session_token }, data: { name: `project-floor-${t}` } })).json();

  for (const width of [1280, 390]) {
    const page = await signIn(browser, master, "Master", width);
    await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
    await page.locator("#btabSettings").click();
    await page.locator('[data-st="agents"]').click();
    const card = page.locator("#maCard");
    await expect(card).toBeVisible();
    await expect(card.locator("#maH")).toHaveText("Master Agent");

    if (width === 1280) {
      // Off by default, with nothing under it; the switch is saved as it
      // is turned, and its details appear.
      await expect(card.locator("#maOn")).toBeEnabled();
      await expect(card.locator("#maOn")).not.toBeChecked();
      await card.locator("#maOn").click();
      await expect(card.locator("#maSwitchNote")).toHaveText("Master Agent is on.");
      await expect(card.locator("#maOn")).toBeChecked();
      expect((await (await request.get("/building/settings/master-agent", { headers: MASTER })).json()).on).toBe(true);
      await card.locator(`input[name=maFloor][value="${floor.id}"]`).check();
      await card.locator("input[name=live_agents]").fill("5");
      await card.locator("#maForm button[type=submit]").click();
      await expect(card.locator("#maNote")).toHaveText("Saved.");
      const setting = await (await request.get("/building/settings/master-agent", { headers: MASTER })).json();
      expect(setting.on).toBe(true);
      expect(setting.floors).toEqual([floor.id]);
      expect(setting.limits.live_agents).toBe(5);
      expect(setting.limits.locas_per_floor).toBe(20);
      await expect(card.locator(".malog summary")).toHaveText("Changes");

      // A limit the server refuses says why and changes nothing.
      await card.locator("input[name=live_agents]").evaluate(el => el.removeAttribute("min"));
      await card.locator("input[name=live_agents]").fill("0");
      await card.locator("#maForm button[type=submit]").click();
      await expect(card.locator("#maNote")).toContainText("from 1 to 1000");
      expect((await (await request.get("/building/settings/master-agent", { headers: MASTER })).json()).limits.live_agents).toBe(5);

      // Appoint: the key is shown once, with where it belongs.
      await card.locator("#maName").fill(legion);
      await card.locator("#maAppoint button[type=submit]").click();
      const secret = card.locator("#maSecret");
      await expect(secret).toHaveText(/^ma_/);
      await expect(card.locator("#maIssued")).toContainText("Shown once");
      await expect(card.locator("#maIssued")).toContainText("Never give it to a model");
      await expect(card.locator(".marow", { hasText: legion })).toContainText("automation");
      await page.screenshot({ path: shot(`master-agent-key-${width}.png`) });
      // Still there after another section and a fresh read of the settings.
      const key = await secret.textContent();
      await page.locator('[data-st="data"]').click();
      await finished(page, () => fetchBuildingSettings());
      await page.locator('[data-st="agents"]').click();
      await expect(secret).toHaveText(key);
      await card.locator("[data-ma-done]").click();
      await expect(card.locator("#maIssued")).toBeHidden();
      await expect(page.locator("body")).not.toContainText(/ma_[0-9a-f]{8}/);
    }

    await card.scrollIntoViewIfNeeded();
    await page.screenshot({ path: shot(`master-agent-${width}.png`) });
    await card.screenshot({ path: shot(`master-agent-card-${width}.png`) });
    expect(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)).toBe(false);
    await page.close();
  }

  // Revoke, asked in words under the row; with the switch off too, where the
  // details are folded away.
  const page = await signIn(browser, master, "Master", 1280);
  await page.locator("#btabSettings").click();
  await page.locator('[data-st="agents"]').click();
  const card = page.locator("#maCard");
  await card.locator("#maOn").click();
  await expect(card.locator("#maSwitchNote")).toHaveText("Master Agent is off.");
  await card.locator("#maFold > summary").click();
  await expect(card.locator("#maAppoint button")).toBeDisabled();
  await expect(card.locator(`input[name=maFloor][value="${floor.id}"]`)).toBeChecked();
  // What is ticked and typed and not saved stays through the switch and a
  // visit to another tab; nothing of it was saved by the way.
  const box = card.locator(`input[name=maFloor][value="${floor.id}"]`);
  await box.uncheck();
  await card.locator("input[name=live_agents]").fill("7");
  await card.locator("#maOn").click();
  await expect(card.locator("#maSwitchNote")).toHaveText("Master Agent is on.");
  await expect(box).not.toBeChecked();
  await expect(card.locator("input[name=live_agents]")).toHaveValue("7");
  await card.locator("#maName").fill("half-typed");
  await page.locator("#btabPeople").click();
  const read = page.waitForResponse(r => r.url().endsWith("/building/space"));
  await page.locator("#btabSettings").click();
  await read;
  await expect(box).not.toBeChecked();
  await expect(card.locator("input[name=live_agents]")).toHaveValue("7");
  await expect(card.locator("#maName")).toHaveValue("half-typed");
  expect((await (await request.get("/building/settings/master-agent", { headers: MASTER })).json()).floors).toEqual([floor.id]);
  // Saved, it is what the server keeps; a name typed beside it stays.
  await box.check();
  await card.locator("input[name=live_agents]").fill("5");
  await card.locator("#maForm button[type=submit]").click();
  await expect(card.locator("#maNote")).toHaveText("Saved.");
  await expect(card.locator("#maName")).toHaveValue("half-typed");
  await card.locator("#maOn").click();
  await expect(card.locator("#maSwitchNote")).toHaveText("Master Agent is off.");
  await expect(card.locator("#maFold")).toHaveJSProperty("open", true);
  const row = card.locator(".marow", { hasText: legion });
  await row.locator("[data-ma-revoke]").click();
  await expect(card.locator(".maask")).toContainText(`Revoke ${legion}?`);
  await page.screenshot({ path: shot("master-agent-revoke-1280.png") });
  await card.locator("[data-ma-yes]").click();
  await expect(card.locator(".marow.marevoked", { hasText: legion })).toContainText("revoked");
  // A key shown once goes when the tab is left.
  await card.locator("#maOn").click();
  await card.locator("#maName").fill(ledger);
  await card.locator("#maAppoint button[type=submit]").click();
  await expect(card.locator("#maSecret")).toHaveText(/^ma_/);
  await page.locator("#btabPeople").click();
  await page.locator("#btabSettings").click();
  await expect(card.locator("#maSecret")).toHaveCount(0);
  const agents = await (await request.get("/master-agents", { headers: MASTER })).json();
  const second = agents.find(a => a.name === ledger);
  expect((await request.delete(`/master-agents/${second.id}`, { headers: MASTER })).ok()).toBe(true);
  expect(agents.find(a => a.name === legion).revoked_at).not.toBeNull();
  await page.close();

  // A Smaster never sees the card, and the server refuses it the setting.
  const smaster = await signIn(browser, deputy, deputyName, 1280);
  await expect.poll(() => smaster.evaluate(() => state.profile?.building_role)).toBe("smaster");
  await smaster.locator("#btabSettings").click();
  await expect(smaster.locator("#buildingSettings .bbtag")).toHaveText("Read only");
  await smaster.locator('[data-st="agents"]').click();
  await expect(smaster.locator("#stCare")).toBeVisible();
  await expect(smaster.locator("#maCard")).toHaveCount(0);
  const status = await finished(smaster, async () => (await fetch("/building/settings/master-agent", { headers: adminHeaders({}) })).status);
  expect(status).toBe(403);
  await smaster.close();

  // Leave the Building as it was: the switch off.
  const off = await request.put("/building/settings/master-agent", { headers: MASTER, data: { on: false, floors: [] } });
  expect(off.ok()).toBe(true);
});

// The same for the Master Agent's form, and for a name typed while the
// appointment of another was under way.
test("Master Agent: limits saved while the card was drawn again do not hide newer ones, and a name typed meanwhile stays", async ({ browser, request }) => {
  const harbour = `harbour-core-${Math.random().toString(36).slice(2, 7)}`;
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const url = "/building/settings/master-agent";
  const put = data => request.put(url, { headers: MASTER, data });
  expect((await put({ on: true, floors: [], limits: { live_agents: 50 } })).ok()).toBe(true);
  const page = await signIn(browser, master, "Master", 1280);
  await page.locator("#btabSettings").click();
  await page.locator('[data-st="agents"]').click();
  const card = page.locator("#maCard");
  const live = card.locator("input[name=live_agents]");
  await expect(live).toHaveValue("50");
  let answer;
  let held = new Promise(resolve => { answer = resolve; });
  const hold = async (route, method) => {
    if (route.request().method() !== method) return route.fallback();
    await held;
    await route.fulfill({ response: await route.fetch() });
  };
  await page.route(`**${url}`, route => hold(route, "PUT"));
  await live.fill("12");
  const sent = page.waitForRequest(r => r.url().endsWith(url) && r.method() === "PUT");
  await card.locator("#maForm button[type=submit]").click();
  await sent;
  await finished(page, () => fetchMasterAgent());
  answer();
  await expect(card.locator("#maNote")).toHaveText("Saved.");
  expect((await put({ on: true, limits: { live_agents: 33 } })).ok()).toBe(true);
  await finished(page, () => fetchMasterAgent());
  await expect(live).toHaveValue("33");

  held = new Promise(resolve => { answer = resolve; });
  await page.route("**/keys", route => hold(route, "POST"));
  await card.locator("#maName").fill(harbour);
  const asked = page.waitForRequest(r => r.url().endsWith("/keys") && r.method() === "POST");
  await card.locator("#maAppoint button[type=submit]").click();
  await asked;
  await card.locator("#maName").fill("quay-core");
  answer();
  await expect(card.locator("#maSecret")).toHaveText(/^ma_/);
  await expect(card.locator("#maName")).toHaveValue("quay-core");
  await page.close();
  const agent = (await (await request.get("/master-agents", { headers: MASTER })).json()).find(a => a.name === harbour);
  expect((await request.delete(`/master-agents/${agent.id}`, { headers: MASTER })).ok()).toBe(true);
  expect((await put({ on: false, floors: [], limits: { live_agents: 50 } })).ok()).toBe(true);
});
