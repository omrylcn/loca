const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { personKnown } = require("./support/ready");
const MASTER = { "x-admin-token": "MASTER" };
// Screenshots go to this test's own output directory (test-results/), never
// to a path on somebody's machine.
const shot = name => test.info().outputPath(name);

async function signIn(browser, info, name, width) {
  const page = await browser.newPage({ viewport: { width, height: 860 } });
  await page.addInitScript(({ t, e, n }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: t, expiresAt: e, name: n }));
  }, { t: info.session_token, e: info.expires_at, n: name });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate(() => switchTab("people"));
  return page;
}

// Building › Settings in four sections. What comes from the server's
// environment is in Server, read-only, under its variable's name; a Smaster
// reads the same page and changes nothing.
test("Building settings: the Master names the Building, the rest is the environment's, a Smaster only reads", async ({ browser, request }) => {
  const deputyName = `settings-deputy-${Math.random().toString(36).slice(2, 7)}`;
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: deputyName } })).json();
  const deputy = await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name: deputyName, kind: "user" } })).json();

  for (const width of [1280, 390]) {
    const page = await signIn(browser, master, "Master", width);
    await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
    // The button that opens the Building view is named for it.
    await expect(page.locator("#tabPeople")).toHaveText("Building");
    await expect(page.locator("#btabSettings")).toBeVisible();
    await page.locator("#btabSettings").click();
    const pane = page.locator("#buildingSettings");
    await expect(pane).toBeVisible();
    await expect(page.locator("#peopleList")).toBeHidden();
    await expect(pane.locator(".stnav button")).toHaveText(["General", "Agents", "Coworker", "Outbox", "Data", "Server"]);
    await expect(pane.locator("#stTitle")).toHaveText("General");
    await expect(pane.locator(".bbtag")).toHaveCount(0);
    await expect(pane.locator("#bsAddressH")).toBeVisible();
    await expect(pane.locator("#stServer")).toBeHidden();
    await pane.locator('[data-st="server"]').click();
    await expect(pane.locator("#stTitle")).toHaveText("Server");
    await expect(pane.locator("#stServer")).toBeVisible();
    await expect(pane.locator("#stGeneral")).toBeHidden();
    await expect(pane.locator("#stServer").locator("input, button")).toHaveCount(0);
    await expect(pane.locator("#stServer > dl > div", { hasText: "REQUIRE_INVITE" }))
      .toContainText("off: a shared Building key, if one is set, also opens loca doors");
    // Read-only values carry their variable's name; the file's server
    // sets NOTIFICATION_RATE_LIMIT=1000 and a database.
    for (const variable of ["PUBLIC_SERVER_URL", "REQUIRE_INVITE", "REQUIRE_SESSIONS", "LOCA_CAPACITY", "LOCA_CAPACITY_MAX", "RATE_LIMIT", "RATE_WINDOW_SECS", "NOTIFICATION_RATE_LIMIT", "LOCA_CARETAKERS", "LOCA_AGENT_ROOM", "DB_PATH"]) {
      await expect(pane.locator("code.bsvar", { hasText: new RegExp(`^${variable}$`) })).toHaveCount(1);
    }
    await expect(pane.locator("#stServer")).toContainText("1000 every 10 minutes");
    await expect(pane.locator("#stServer > dl > div", { hasText: "ATTACHMENT_ROOM_MAX_BYTES" })).toContainText(/\d MB|\d GB/);
    await expect(pane.locator("#stServer")).toContainText("kept on disk");
    await page.screenshot({ path: shot(`building-settings-server-${width}.png`) });
    expect(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)).toBe(false);
    // No whole-Building download: the backup doc instead.
    await pane.locator('[data-st="data"]').click();
    await expect(pane.locator("a.bslink")).toHaveAttribute("href", /docs\/backup-restore\.md$/);
    await expect(pane.getByRole("link", { name: /download/i })).toHaveCount(0);
    // This server has the shared Building key (ROOM_TOKEN): the Coworker
    // rules need invite-only entry, so the switch stays off and says why.
    await pane.locator('[data-st="agents"]').click();
    await expect(pane.locator("#stCare")).toContainText("loca-care looks after the Building from the loca iye.");
    await pane.locator('[data-st="coworker"]').click();
    const rulesCard = pane.locator("#cwRulesCard");
    await expect(rulesCard.locator("#cwRules")).toBeDisabled();
    await expect(rulesCard.locator("#cwRules")).not.toBeChecked();
    await expect(rulesCard.locator("#cwRulesWhy")).toContainText("Coworker rules need invite-only entry");
    if (width === 1280) {
      const refused = await request.put("/building/settings", { headers: MASTER, data: { coworker_rules: true } });
      expect(refused.status()).toBe(409);
      expect(await refused.text()).toContain("shared Building key");
    }
    // The section stays chosen when the settings are read again.
    await finished(page, () => fetchBuildingSettings());
    await expect(pane.locator("#stTitle")).toHaveText("Coworker");
    await expect(rulesCard).toBeVisible();
    await pane.locator('[data-st="general"]').click();

    if (width === 1280) {
      await pane.locator("#bsName").fill("  Omnelo   Tower ");
      await pane.locator("#bsNameForm button[type=submit]").click();
      await expect(pane.locator("#bsNameNote")).toHaveText("Saved.");
      await expect(pane.locator("#bsName")).toHaveValue("Omnelo Tower");
      const view = await (await request.get("/building/settings", { headers: MASTER })).json();
      expect(view.name).toBe("Omnelo Tower");

      // A refused name says why and keeps what was saved (the field's own
      // maxlength is lifted to reach the server's rule).
      await page.evaluate(() => $("bsName").removeAttribute("maxlength"));
      await pane.locator("#bsName").fill("x".repeat(65));
      await pane.locator("#bsNameForm button[type=submit]").click();
      await expect(pane.locator("#bsNameNote")).toContainText("at most 64");
      expect((await (await request.get("/building/settings", { headers: MASTER })).json()).name).toBe("Omnelo Tower");
    }
    // The seats of a new loca: saved here, offered where one is opened,
    // and no change to the locas that are there.
    if (width === 1280) {
      const seats = pane.locator("#bsSeats");
      await expect(seats).toHaveValue("7");
      const before = await (await request.get("/rooms/iye/settings", { headers: MASTER })).json();
      await seats.fill("9");
      await pane.locator("#bsSeatsForm button[type=submit]").click();
      await expect(pane.locator("#bsSeatsNote")).toHaveText("Saved: a loca opened from now on has 9 seats. The others keep theirs.");
      expect((await (await request.get("/health")).json()).new_loca_seats).toBe(9);
      await expect.poll(() => page.evaluate(() => LOCA_PRESETS.loca.seats())).toBe(9);
      const opened = await request.post("/rooms", { headers: MASTER, data: { name: `nine-${Date.now().toString(36)}` } });
      const { room } = await opened.json();
      expect(opened.status()).toBe(201);
      expect((await (await request.get(`/rooms/${room}/settings`, { headers: MASTER })).json()).seats).toBe(9);
      expect((await (await request.get("/rooms/iye/settings", { headers: MASTER })).json()).seats).toBe(before.seats);
      // The server's own sentence for a number it refuses.
      await seats.evaluate(el => el.removeAttribute("max"));
      await seats.fill("33");
      await pane.locator("#bsSeatsForm button[type=submit]").click();
      await expect(pane.locator("#bsSeatsNote")).toHaveText("a new loca has 2 to 32 seats on this server");
      expect((await request.put("/building/settings", { headers: MASTER, data: { new_loca_seats: null } })).ok()).toBe(true);
      // The largest file: saved here, and a loca goes by it at once.
      const largest = pane.locator("#bsFileMb");
      await expect(largest).toHaveValue("10");
      await largest.fill("150");
      await pane.locator("#bsFileMbForm button[type=submit]").click();
      await expect(pane.locator("#bsFileMbNote")).toHaveText("Saved: a file may be up to 150 MB from now on.");
      expect((await (await request.get("/rooms/iye/attachments", { headers: MASTER })).json()).max_bytes).toBe(150 * 1024 * 1024);
      await page.screenshot({ path: shot("building-settings-files.png") });
      expect((await request.put("/building/settings", { headers: MASTER, data: { file_limit_mb: null } })).ok()).toBe(true);
    }
    await page.screenshot({ path: shot(`building-settings-master-${width}.png`) });
    expect(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)).toBe(false);
    await page.close();
  }

  // A Smaster sees the same page with nothing to change; the server refuses
  // the change too.
  const page = await signIn(browser, deputy, deputyName, 1280);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("smaster");
  await page.locator("#btabSettings").click();
  const pane = page.locator("#buildingSettings");
  await expect(pane.locator(".bbtag")).toHaveText("Read only");
  await expect(pane).toContainText("Omnelo Tower");
  await expect(pane.locator("input:not([disabled])")).toHaveCount(0);
  await expect(pane.locator("#bsDoorH + p")).toContainText("until the Master or a Smaster approves");
  // Nothing of what is the Master's alone; the rest as the Master reads it.
  await expect(pane.locator("#maCard, #dlCard, #bkCard, #spCard")).toHaveCount(0);
  await expect(pane.locator("#bsSeats")).toHaveText("7");
  await pane.locator('[data-st="data"]').click();
  await expect(pane.locator("a.bslink")).toBeVisible();
  await pane.locator('[data-st="server"]').click();
  await expect(pane.locator("#stServer")).toContainText("LOCA_CAPACITY_MAX");
  // The door's button opens the requests.
  await pane.locator('[data-st="general"]').click();
  await pane.locator("#bsRequests").click();
  await expect(page.locator("#btabRequests")).toHaveAttribute("aria-selected", "true");
  const status = await finished(page, async () => (await fetch("/building/settings", {
    method: "PUT", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify({ name: "Deputy's" }),
  })).status);
  expect(status).toBe(403);
  await page.screenshot({ path: shot("building-settings-smaster-1280.png") });
  await page.close();

  // Clear the name so later specs meet the Building as it was.
  const cleared = await request.put("/building/settings", { headers: MASTER, data: { name: null } });
  expect(cleared.ok()).toBe(true);
});

// What a person typed and has not saved is still there after another section
// and a fresh read of the settings; leaving the tab takes nothing with it but
// a key shown once (master-agent.spec.js).
test("Building settings: an unsaved name survives another section and a fresh read", async ({ browser, request }) => {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await signIn(browser, master, "Master", 1280);
  await page.locator("#btabSettings").click();
  const pane = page.locator("#buildingSettings");
  await pane.locator("#bsName").fill("Half typed");
  await pane.locator('[data-st="agents"]').click();
  await finished(page, () => fetchBuildingSettings());
  await pane.locator('[data-st="general"]').click();
  await expect(pane.locator("#bsName")).toHaveValue("Half typed");
  // Nor does a number typed beside a name that was saved, on leaving the tab
  // and coming back, where the page reads and draws everything again.
  await pane.locator("#bsNameForm button").click();
  await expect(pane.locator("#bsNameNote")).toHaveText("Saved.");
  await pane.locator("#bsSeats").fill("9");
  await page.locator("#btabPeople").click();
  const read = page.waitForResponse(r => r.url().endsWith("/building/space"));
  await page.locator("#btabSettings").click();
  await read;
  await expect(pane.locator("#bsName")).toHaveValue("Half typed");
  await expect(pane.locator("#bsSeats")).toHaveValue("9");
  expect((await request.put("/building/settings", { headers: MASTER, data: { name: null } })).ok()).toBe(true);
  // Signed out, nothing of it stays in the page.
  await page.evaluate(() => clearBuildingData());
  await expect(pane.locator("#bsName")).toHaveCount(0);
  await page.close();
});

// The page reads and draws itself again while a save is on its way:
// the answer belongs to the field that is there then. Settled on the one that
// was there at the click, the saved name counts as typed for ever and hides
// every later one.
test("Building settings: a name saved while the page was drawn again does not hide a newer one", async ({ browser, request }) => {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await signIn(browser, master, "Master", 1280);
  await page.locator("#btabSettings").click();
  const pane = page.locator("#buildingSettings");
  await expect(pane.locator("#bsName")).toHaveValue("");
  const put = data => request.put("/building/settings", { headers: MASTER, data });
  let answer;
  const held = new Promise(resolve => { answer = resolve; });
  await page.route("**/building/settings", async route => {
    if (route.request().method() !== "PUT") return route.fallback();
    await held;
    await route.fulfill({ response: await route.fetch() });
  });
  await pane.locator("#bsName").fill("Gull House");
  const sent = page.waitForRequest(r => r.url().endsWith("/building/settings") && r.method() === "PUT");
  await pane.locator("#bsNameForm button").click();
  await sent;
  // Something else changed too, so General is drawn again, with a new field.
  expect((await put({ new_loca_seats: 11 })).ok()).toBe(true);
  await finished(page, () => fetchBuildingSettings());
  await expect(pane.locator("#bsSeats")).toHaveValue("11");
  await expect(pane.locator("#bsName")).toHaveValue("Gull House");
  answer();
  await expect(pane.locator("#bsNameNote")).toHaveText("Saved.");
  // Renamed elsewhere, and read again: the page shows the newer name.
  expect((await put({ name: "Heron Yard", new_loca_seats: null })).ok()).toBe(true);
  await finished(page, () => fetchBuildingSettings());
  await expect(pane.locator("#bsName")).toHaveValue("Heron Yard");
  await expect(pane.locator("#bsSeats")).toHaveValue("7");
  expect((await put({ name: null })).ok()).toBe(true);
  await page.close();
});
