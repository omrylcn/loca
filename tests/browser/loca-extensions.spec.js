const { test, expect } = require("./support/suite")(__filename);
const { ownClock, pass } = require("./support/clock");
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { personKnown, inLoca } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage();
  await ownClock(page);
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await personKnown(page);
  return page;
}

async function visibleTabs(page) {
  return page.locator(".tabs [role=tab]:visible").allTextContents();
}

test("the + screen ticks the defaults and creates the loca with the chosen set", async ({ browser, request }) => {
  await provisionRooms(request, ["ext-home"]);
  const page = await masterPage(browser, request);
  await page.evaluate(() => joinRoom("ext-home"));
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  // An existing loca keeps every tab and the live toggle.
  await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Notes", "Focus", "Journal", "Loca Wiki"]);
  await expect(page.locator("#liveToggle")).toBeVisible();

  await page.locator("#newRoomName").fill("ext-new");
  await page.locator("#newRoomBtn").click();
  const dialog = page.locator("#extCreate");
  await expect(dialog).toBeVisible();
  await expect(page.locator("#extCreateName")).toHaveValue("ext-new");
  const defaults = page.locator("#extCreateDefault input");
  await expect(defaults).toHaveCount(4); // Chat (fixed) + notes, journal, wiki
  expect(await defaults.evaluateAll(rows => rows.map(r => [r.disabled ? "chat" : r.value, r.checked, r.disabled])))
    .toEqual([["chat", true, true], ["notes", true, false], ["journal", true, false], ["wiki", true, false]]);
  // Add offers the rest of the server's catalog, none ticked. The catalog itself
  // is the server's test; a new extension changes no list here. The Loca Board
  // needs a Lead, so it is not offered before there is a loca; Live is a button
  // in the top bar, not something to choose.
  const { catalog, defaults: ticked } = await (await request.get("/extensions", { headers: MASTER })).json();
  const offered = catalog.map(spec => spec.id).filter(id => !ticked.includes(id) && !["board", "live"].includes(id));
  expect(offered).toContain("focus");
  expect(await page.locator("#extCreateAdd input").evaluateAll(rows => rows.map(r => [r.value, r.checked])))
    .toEqual(offered.map(id => [id, false]));
  await expect(page.locator("#extCreateTabs")).toHaveText("Tabs in this loca: Chat · Notes · Journal · Loca Wiki");

  // Add Focus, drop the Wiki: the tabs line follows.
  await page.locator("#extCreateAdd .extrow", { hasText: "Focus" }).click();
  await page.locator("#extCreateDefault .extrow", { hasText: "Loca Wiki" }).click();
  await expect(page.locator("#extCreateTabs")).toHaveText("Tabs in this loca: Chat · Notes · Focus · Journal");

  // Cancel leaves nothing behind; reopening starts from the defaults again.
  await page.locator("#extCreateCancel").click();
  await expect(dialog).toBeHidden();
  expect((await request.get("/rooms/ext-new/extensions", { headers: MASTER })).status()).not.toBe(200);
  await page.locator("#newRoomBtn").click();
  await expect(page.locator("#extCreateTabs")).toHaveText("Tabs in this loca: Chat · Notes · Journal · Loca Wiki");
  await page.locator("#extCreateAdd .extrow", { hasText: "Focus" }).click();
  await page.locator("#extCreateDefault .extrow", { hasText: "Loca Wiki" }).click();
  await page.locator("#extCreateSubmit").click();
  await expect(dialog).toBeHidden();
  await expect.poll(() => page.evaluate(() => state.room)).toBe("ext-new");

  const server = await (await request.get("/rooms/ext-new/extensions", { headers: MASTER })).json();
  expect(server.enabled).toEqual(["notes", "focus", "journal"]);
  await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Notes", "Focus", "Journal"]);
  // Nobody chose Live, and its button is there.
  await expect(page.locator("#liveToggle")).toHaveAttribute("aria-pressed", "false");
  // The server refuses the Wiki, not just the tab.
  expect((await request.get("/rooms/ext-new/wiki", { headers: MASTER })).status()).toBe(403);
  await page.close();
});

test("This Loca › Extensions shows chips and Manage changes the tabs; a participant only reads", async ({ browser, request }) => {
  const room = "ext-manage";
  const created = await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes", "journal"] } });
  expect([201, 409]).toContain(created.status());
  const page = await masterPage(browser, request);
  await page.evaluate((room) => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  // Focus is off, but its tab keeps Waiting on and Reminders for the
  // loca's operators (Wait and Reminder are core).
  await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Notes", "Focus", "Journal"]);

  await page.evaluate(() => setSidebarView("loca"));
  const block = page.locator("#locaSummary .locaext");
  await expect(block.locator(".extchip")).toHaveText(["Notes", "Journal"]);
  await expect(block.locator("#extManageOpen")).toHaveText("Manage");
  await block.locator("#extManageOpen").click();
  const manage = page.locator("#extManage");
  await expect(manage).toBeVisible();
  const item = (name) => manage.locator(".extitem", { has: page.locator("b", { hasText: new RegExp(`^${name}$`) }) });
  await expect(item("Notes").locator("button")).toHaveText("Added");
  await expect(item("Focus").locator("button")).toHaveText("Add");

  await item("Loca Wiki").locator("button").click();
  await expect(item("Loca Wiki").locator("button")).toHaveText("Added");
  await expect(item("Live")).toHaveCount(0);
  await item("Notes").locator("button").click();
  await expect(item("Notes").locator("button")).toHaveText("Add");
  await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Focus", "Journal", "Loca Wiki"]);
  await expect(block.locator(".extchip")).toHaveText(["Journal", "Loca Wiki"]);
  await page.keyboard.press("Escape");
  await expect(manage).toBeHidden();

  // Live is not in the loca's set, yet its button stands in the top bar for
  // whoever runs the loca, and one click is all it takes.
  await expect(page.locator("#liveToggle")).toHaveAttribute("aria-pressed", "false");
  await page.locator("#liveToggle").click();
  await expect(page.locator("#liveToggle")).toHaveAttribute("aria-pressed", "true");
  // The button says it: one sign, no second one beside the name, no words.
  await expect(page.locator("#liveBadge")).toBeHidden();
  await expect(page.locator("#liveToggle")).toHaveText("");
  await expect(page.locator("#liveToggle")).toHaveAccessibleName("Live");
  await expect(block.locator(".extchip")).toHaveText(["Journal", "Loca Wiki"]);

  // The Journal records who changed what.
  const journal = await (await request.get(`/rooms/${room}/journal`, { headers: MASTER })).json();
  const lines = journal.map(entry => entry.text);
  expect(lines).toEqual(expect.arrayContaining([
    "extensions: added Loca Wiki", "extensions: added Live", "extensions: removed Notes",
  ]));

  // A participant sees the same chips and a read-only list.
  const name = "ext-reader";
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "user" } })).ok()).toBeTruthy();
  const invite = await (await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).json();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": invite.token }, data: { name, kind: "user", loca: room },
  })).json();
  expect((await request.put(`/rooms/${room}/extensions/notes`, {
    headers: { "x-session-token": session.session_token },
  })).status()).toBe(403);
  const reader = await browser.newPage();
  await reader.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await reader.goto("/");
  await reader.locator("#name").fill(name);
  await reader.locator("#roomToken").fill(invite.token);
  await reader.locator("#doorEmail").fill(doorEmail(invite.token));
  await reader.evaluate((room) => window.doConnect(room), room);
  await inLoca(reader, room);
  await expect.poll(() => reader.evaluate(() => state.ws?.readyState)).toBe(1);
  await expect.poll(() => visibleTabs(reader)).toEqual(["Chat", "Files", "Journal", "Loca Wiki"]);
  await reader.evaluate(() => setSidebarView("loca"));
  await expect(reader.locator("#locaSummary .extchip")).toHaveText(["Journal", "Loca Wiki"]);
  // A participant sees that Live is on and has no button for it.
  await expect(reader.locator("#liveBadge")).toBeVisible();
  await expect(reader.locator("#liveToggle")).toBeHidden();
  await expect(reader.locator("#extManageOpen")).toHaveText("View");
  await reader.locator("#extManageOpen").click();
  await expect(reader.locator("#extManage")).toBeVisible();
  await expect(reader.locator("#extManageList button")).toHaveCount(0);
  await expect(reader.locator("#extManageNote")).toContainText("Only this loca's operator");
  await reader.locator("#extManageClose").click();

  await reader.locator("#liveBadge").hover();
  await expect(reader.locator("#tipBubble")).toContainText("Every message reaches everyone");

  // Made the loca's Operator, they get the button. It says Live is on even
  // when their profile, which brings the button, answers after the settings.
  expect((await request.post(`/rooms/${room}/operators`, { headers: MASTER, data: { principal_id: await reader.evaluate(() => state.principalId) } })).ok()).toBeTruthy();
  let answer;
  const held = new Promise(resolve => { answer = resolve; });
  const profileUrl = url => url.pathname === "/profile";
  await reader.route(profileUrl, async route => { await held; await route.continue(); });
  await reader.evaluate((room) => joinRoom(room), room);
  await expect(reader.locator("#liveBadge")).toBeVisible();
  await expect(reader.locator("#liveToggle")).toBeHidden();
  answer();
  await expect(reader.locator("#liveToggle")).toBeVisible();
  await expect(reader.locator("#liveToggle")).toHaveAttribute("aria-pressed", "true");
  await expect(reader.locator("#liveToggle")).toHaveClass(/\bon\b/);
  await expect(reader.locator("#liveBadge")).toBeHidden();
  await reader.unroute(profileUrl);

  // A change by the Master reaches the reader live.
  expect((await request.put(`/rooms/${room}/extensions/focus`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => visibleTabs(reader)).toEqual(["Chat", "Files", "Focus", "Journal", "Loca Wiki"]);
  await reader.close();
  await page.close();
});

test("a refused Live says why, and a closed loca has no Live button until it opens again", async ({ browser, request }) => {
  const room = "ext-live-closed";
  await provisionRooms(request, [room]);
  const page = await masterPage(browser, request);
  await page.evaluate((room) => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  const button = page.locator("#liveToggle");
  await expect(button).toHaveAttribute("aria-pressed", "false");

  const settingsUrl = `**/rooms/${room}/settings`;
  await page.route(settingsUrl, (route) => route.request().method() === "PUT"
    ? route.fulfill({ status: 503, body: "could not save the settings" }) : route.fallback());
  const said = page.waitForEvent("dialog").then(async (dialog) => {
    const words = dialog.message();
    await dialog.dismiss();
    return words;
  });
  await button.click();
  expect(await said).toBe("could not save the settings");
  await expect(button).toHaveAttribute("aria-pressed", "false");
  await page.unroute(settingsUrl);

  for (const [archived, there] of [[true, false], [false, true]]) {
    const saved = await request.put(`/rooms/${room}/settings`, { headers: MASTER, data: { archived } });
    expect(saved.ok()).toBeTruthy();
    await expect(button).toBeVisible({ visible: there });
  }
  await button.click();
  await expect(button).toHaveAttribute("aria-pressed", "true");
  await page.close();
});

test("settings that could not be read turn no extension on: no tabs, no extension requests", async ({ browser, request }) => {
  const page = await masterPage(browser, request);
  const cases = [
    ["ext-unknown-503", route => route.fulfill({ status: 503, body: "settings unavailable" })],
    ["ext-unknown-offline", route => route.abort()],
  ];
  for (const [room, fail] of cases) {
    const created = await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes"] } });
    expect([201, 409]).toContain(created.status());
    const asked = [];
    const record = (req) => {
      const path = new URL(req.url()).pathname;
      const match = path.match(new RegExp(`^/rooms/${room}/(notes|tasks|goals|journal|wiki)(/|$)`));
      if (match) asked.push(match[1]);
    };
    page.on("request", record);
    const settingsUrl = `**/rooms/${room}/settings`;
    await page.route(settingsUrl, fail);

    // The settings answer, then the care reads that follow it in the same
    // turn as any extension read: once those are back, nothing else is due.
    const settled = page.waitForEvent("requestfinished", r => r.url().endsWith(`/rooms/${room}/settings`)).catch(() => null);
    const failed = page.waitForEvent("requestfailed", r => r.url().endsWith(`/rooms/${room}/settings`)).catch(() => null);
    const care = page.waitForResponse(r => r.url().endsWith(`/rooms/${room}/attentions`));
    await page.evaluate((room) => joinRoom(room), room);
    await Promise.race([settled, failed]);
    await care;
    await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);

    // Soft, so a regression reports all three: the tabs, the requests, the state.
    expect.soft(await visibleTabs(page)).toEqual(["Chat", "Files"]);
    expect.soft(asked).toEqual([]);
    expect.soft(await page.evaluate(() => [isLocaContextReady("settings"), currentExtensions()])).toEqual([false, null]);
    await expect(page.locator("#liveToggle")).toBeHidden();
    await page.evaluate(() => setSidebarView("loca"));
    await expect(page.locator("#locaSummary .extchip")).toHaveCount(0);
    await expect(page.locator("#locaSummary .extnone")).toHaveText("Loading…");

    // The request above has been answered, so no handler is left waiting.
    await page.unroute(settingsUrl);
    // A later load that succeeds says what is on here, and only that is asked.
    await page.evaluate(() => fetchSettings());
    await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Notes", "Focus"]);
    expect(await page.evaluate(() => currentExtensions())).toEqual(["notes"]);
    await expect(page.locator("#locaSummary .extchip")).toHaveText(["Notes"]);
    expect(asked.filter(name => name !== "notes")).toEqual([]);
    page.off("request", record);
  }
  await page.close();
});

test("an extension switched off under an open tab closes its tab, returns the reader to Chat and stops asking", async ({ browser, request }) => {
  const room = "ext-under-tab";
  const created = await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes", "journal"] } });
  expect([201, 409]).toContain(created.status());
  const name = "ext-tab-reader";
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "user" } })).ok()).toBeTruthy();
  const invite = await (await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).json();
  const reader = await browser.newPage();
  await reader.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await reader.goto("/");
  await reader.locator("#name").fill(name);
  await reader.locator("#roomToken").fill(invite.token);
  await reader.locator("#doorEmail").fill(doorEmail(invite.token));
  await reader.evaluate((room) => window.doConnect(room), room);
  await expect.poll(() => reader.evaluate(() => state.ws?.readyState)).toBe(1);
  await expect.poll(() => visibleTabs(reader)).toEqual(["Chat", "Files", "Notes", "Journal"]);
  await reader.locator(".tabs [role=tab]", { hasText: "Notes" }).click();
  await expect.poll(() => reader.evaluate(() => state.tab)).toBe("notes");

  const asked = [];
  const record = (req) => {
    if (new URL(req.url()).pathname.startsWith(`/rooms/${room}/notes`)) asked.push(req.url());
  };
  reader.on("request", record);
  // Someone else turns Notes off while the reader is looking at it.
  expect((await request.delete(`/rooms/${room}/extensions/notes`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => visibleTabs(reader)).toEqual(["Chat", "Files", "Journal"]);
  await expect.poll(() => reader.evaluate(() => state.tab)).toBe("chat");
  await expect(reader.locator("#tabChat")).toHaveClass(/active/);
  expect(asked).toEqual([]);

  // Back on: the tab returns, the reader is not moved, and only now are the
  // notes asked for again.
  expect((await request.put(`/rooms/${room}/extensions/notes`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => visibleTabs(reader)).toEqual(["Chat", "Files", "Notes", "Journal"]);
  expect(await reader.evaluate(() => state.tab)).toBe("chat");
  await expect.poll(() => asked.length).toBeGreaterThan(0);
  reader.off("request", record);
  await reader.close();
});

test("the tabs come from the server's catalog, even when it arrives after the loca's settings", async ({ browser, request }) => {
  const room = "ext-late-catalog";
  const created = await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes", "focus"] } });
  expect([201, 409]).toContain(created.status());
  const page = await masterPage(browser, request);
  // Hold the catalog (GET /extensions and the loca's view, which carries it
  // too) until the settings have been applied.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route("**/extensions", async route => { await held; await route.continue(); });
  await page.evaluate((room) => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => isLocaContextReady("settings"))).toBe(true);
  expect(await page.evaluate(() => currentExtensions())).toEqual(["notes", "focus"]);
  // Until the catalog says which tab is whose, the page does not guess.
  expect(await visibleTabs(page)).toEqual(["Chat", "Files"]);
  await page.evaluate(() => setSidebarView("loca"));
  await expect(page.locator("#locaSummary .extnone")).toHaveText("Loading…");

  release();
  await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Notes", "Focus"]);
  await expect(page.locator("#locaSummary .extchip")).toHaveText(["Notes", "Focus"]);
  expect(await page.evaluate(() => extensionOfTab("tasks")?.id)).toBe("focus");
  await page.unroute("**/extensions");
  await page.close();
});

// Both catalog reads: GET /extensions and the loca's view, which carries it.
const CATALOG_READS = "**/extensions";

test("a catalog that could not be read is asked for again, and the tabs appear without any action", async ({ browser, request }) => {
  const room = "ext-catalog-retry";
  const created = await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes", "focus"] } });
  expect([201, 409]).toContain(created.status());
  const page = await masterPage(browser, request);
  let failing = true;
  let reads = 0;
  await page.route(CATALOG_READS, route => {
    reads += 1;
    return failing ? route.fulfill({ status: 503, body: "catalog unavailable" }) : route.continue();
  });
  await page.evaluate((room) => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => isLocaContextReady("settings"))).toBe(true);
  // The first attempt has failed: no tab is guessed, and This Loca waits.
  await expect.poll(() => reads).toBeGreaterThanOrEqual(2);
  expect(await visibleTabs(page)).toEqual(["Chat", "Files"]);
  await page.evaluate(() => setSidebarView("loca"));
  await expect(page.locator("#locaSummary .extnone")).toHaveText("Loading…");

  // The server answers again: the page asks on its own, with no navigation.
  failing = false;
  await expect.poll(() => visibleTabs(page), { timeout: 10_000 }).toEqual(["Chat", "Files", "Notes", "Focus"]);
  await expect(page.locator("#locaSummary .extchip")).toHaveText(["Notes", "Focus"]);
  expect(await page.evaluate(() => state.room)).toBe(room);
  await page.unroute(CATALOG_READS);
  await page.close();
});

test("a catalog that stays unreadable is asked for a few times, then This Loca says so and tries again on request", async ({ browser, request }) => {
  const room = "ext-catalog-down";
  const created = await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes"] } });
  expect([201, 409]).toContain(created.status());
  const page = await masterPage(browser, request);
  let reads = 0;
  let open = 0;
  let mostOpen = 0;
  await page.route(CATALOG_READS, async route => {
    reads += 1;
    open += 1;
    mostOpen = Math.max(mostOpen, open);
    await new Promise(resolve => setTimeout(resolve, 100));
    open -= 1;
    await route.abort();
  });
  await page.evaluate((room) => joinRoom(room), room);
  await page.evaluate(() => setSidebarView("loca"));
  const unavailable = page.locator("#locaSummary #extUnavailable");
  await expect(unavailable).toHaveText("Could not load the extension list.", { timeout: 15_000 });
  // The first attempt and three more, each the catalog and the loca's view
  // read together, never two attempts at once; then nothing more.
  expect(reads).toBe(8);
  expect(mostOpen).toBe(2);
  await pass(page, 5_000);
  expect(reads).toBe(8);
  expect(await visibleTabs(page)).toEqual(["Chat", "Files"]);

  // Try again, with the server back: the tabs and chips come.
  await page.unroute(CATALOG_READS);
  await page.locator("#locaSummary #extRetry").click();
  await expect.poll(() => visibleTabs(page)).toEqual(["Chat", "Files", "Notes", "Focus"]);
  await expect(page.locator("#locaSummary .extchip")).toHaveText(["Notes"]);
  await page.close();
});
