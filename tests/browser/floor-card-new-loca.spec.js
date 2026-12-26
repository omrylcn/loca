const { test, expect } = require("@playwright/test");

// A loca opened into a floor from the "+ new loca" panel is counted on that
// floor's card in Building › Floors at once, without a reload or a click on
// the tab, and stands in the floor's window.

const MASTER = { "x-admin-token": "MASTER" };

test("a loca opened into a floor shows on the floor's card without a reload", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const floorName = `fc-floor-${tag}`, loca = `fc-loca-${tag}`;
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "fc-master", kind: "user" },
  })).json();
  const floor = await (await request.post("/groups", {
    headers: { "x-session-token": signed.session_token }, data: { name: floorName },
  })).json();
  expect(floor.id).toBeTruthy();

  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "fc-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");

  // The Floors tab is open, and the floor has no loca yet.
  await page.evaluate(() => switchTab("people"));
  await page.locator("#btabGroups").click();
  const card = page.locator("#groupsPane [data-floor-card]", { hasText: floorName });
  await expect(card).toBeVisible();
  await expect(card).toContainText("0 locas");

  // Open a loca on that floor from "+ new loca".
  await page.locator("#newRoomName").fill(loca);
  await page.locator("#newRoomBtn").click();
  await expect(page.locator("#extCreateGroupField")).toBeVisible();
  await page.locator("#extCreateGroup").selectOption(floor.id);
  await page.locator("#extCreateSubmit").click();
  await expect(page.locator("#extCreate")).toBeHidden();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(loca);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  await expect(page.locator("#feed")).toBeVisible();

  // Back in the Building, the Floors tab is still the one shown: its card
  // already counts the new loca, and its window lists it.
  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#groupsPane")).toBeVisible();
  await expect(card).toContainText("1 loca");
  await card.click();
  const window = page.getByRole("dialog", { name: new RegExp(floorName) });
  await window.getByRole("tab", { name: "Locas" }).click();
  await expect(window.locator(".fwloca")).toContainText(loca);
  await page.close();
});

test("the Floors tab chosen stays when the Building is opened before the profile is read again", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const floorName = `fk-floor-${tag}`, loca = `fk-loca-${tag}`;
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "fk-master", kind: "user" },
  })).json();
  const headers = { "x-session-token": signed.session_token };
  expect((await request.post("/groups", { headers, data: { name: floorName } })).ok()).toBeTruthy();
  expect((await request.post("/rooms", { headers: MASTER, data: { name: loca } })).status()).toBe(201);

  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "fk-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  await page.locator("#btabGroups").click();
  await expect(page.locator("#groupsPane [data-floor-card]", { hasText: floorName })).toBeVisible();

  // The profile's next read is held back: the page enters a loca and the
  // person presses Building before their rank is known again.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(/\/profile(\?|$)/, async route => { await held; await route.continue(); });
  await page.evaluate(name => joinRoom(name), loca);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(loca);
  expect(await page.evaluate(() => state.profile)).toBeNull();
  // The floors are read again meanwhile, as after any change to them, which
  // draws the Building's tabs.
  await page.evaluate(() => fetchGroups(false));
  await page.evaluate(() => switchTab("people"));
  release();
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await expect(page.locator("#groupsPane")).toBeVisible();
  await expect(page.locator("#btabGroups")).toHaveAttribute("aria-selected", "true");
  await page.close();
});

test("the sidebar's floor headings only fold; a new loca is offered the floor the sidebar shows alone", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "fn-master", kind: "user" },
  })).json();
  const headers = { "x-session-token": signed.session_token };
  const floor = await (await request.post("/groups", { headers, data: { name: `fn-floor-${tag}` } })).json();
  expect((await request.post("/rooms", { headers, data: { name: `fn-first-${tag}`, group: floor.id } })).status()).toBe(201);
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "fn-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  const heading = page.locator("#roomList details.floor > summary", { hasText: `fn-floor-${tag}` });
  await expect(heading).toBeVisible();
  await expect.poll(() => page.evaluate(() => state.groupsLoaded)).toBe(true);
  await expect(page.locator("#roomList summary button")).toHaveCount(0);

  const chosen = page.locator("#extCreateGroup");
  const openPanel = async () => {
    await page.locator("#newRoomBtn").click();
    await expect(page.locator("#extCreateGroupField")).toBeVisible();
  };
  // All floors: the Ground floor first, as before.
  await openPanel();
  await expect(chosen).toHaveValue("");
  await page.keyboard.press("Escape");
  await expect(page.locator("#extCreate")).toBeHidden();
  // One floor shown: that floor, and it can still be changed.
  await page.locator("#floorPickSelect").selectOption(floor.id);
  await openPanel();
  await expect(chosen).toHaveValue(floor.id);
  await chosen.selectOption("");
  await expect(chosen).toHaveValue("");
  // The floor stands beside the name, in sight without scrolling.
  const [name, field] = [await page.locator("#extCreateName").boundingBox(), await chosen.boundingBox()];
  expect(Math.abs(name.y - field.y)).toBeLessThan(4);
  expect(field.x).toBeGreaterThan(name.x + name.width);
  await page.keyboard.press("Escape");
  await expect(page.locator("#extCreate")).toBeHidden();

  // Enter in the box and Enter on Create, before the floors are read again:
  // the loca is on the floor shown.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(url => url.pathname === "/groups", async route => { await held; await route.continue(); });
  const quick = `fn-quick-${tag}`;
  await page.locator("#newRoomName").fill(quick);
  await page.locator("#newRoomName").press("Enter");
  await expect(page.locator("#extCreateSubmit")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await (await request.get("/rooms", { headers })).json()).find(r => r.room === quick)?.group_id).toBe(floor.id);
  release();
  await page.unroute(url => url.pathname === "/groups").catch(() => {});
  await expect.poll(() => page.evaluate(() => state.room)).toBe(quick);

  // One opened on another floor is not hidden behind the picker.
  await expect(page.locator("#floorPickSelect")).toHaveValue(floor.id);
  await openPanel();
  await chosen.selectOption("");
  await page.locator("#extCreateName").fill(`fn-ground-${tag}`);
  await page.locator("#extCreateSubmit").click();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(`fn-ground-${tag}`);
  await expect(page.locator("#floorPickSelect")).toHaveValue("all");
  await expect(page.locator("#roomList .rname", { hasText: `fn-ground-${tag}` })).toBeVisible();
  await page.close();
});

test("a floor is renamed, archived and deleted in its window; a picked floor that is gone is not offered", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "fd-master", kind: "user" },
  })).json();
  const headers = { "x-session-token": signed.session_token };
  const floor = await (await request.post("/groups", { headers, data: { name: `fd-floor-${tag}` } })).json();
  const loca = `fd-loca-${tag}`, ground = `fd-ground-${tag}`;
  expect((await request.post("/rooms", { headers, data: { name: loca, group: floor.id } })).status()).toBe(201);
  expect((await request.post("/rooms", { headers, data: { name: ground } })).status()).toBe(201);
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "fd-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");

  // The Overview's cards say what is unread, the Ground floor's too.
  await page.locator("#brandOverview").click();
  const first = page.locator("#homeFloors [data-floor-card]").first();
  await expect(first).toContainText("Ground floor");
  await page.evaluate(room => { state.unread[room] = 3; refreshHome(); }, ground);
  await expect(first.locator(".homenew")).toContainText("new");

  await page.locator("#floorPickSelect").selectOption(floor.id);
  await page.evaluate(() => switchTab("people"));
  await page.locator("#btabGroups").click();
  // A name half typed for a new floor outlives the list being drawn again.
  await page.locator("#groupName").fill("half a na");
  await page.evaluate(() => renderGroupsPane());
  await expect(page.locator("#groupName")).toHaveValue("half a na");
  await expect(page.locator("#groupName")).toBeFocused();
  await page.locator("#groupName").fill("");
  await page.locator("#groupsPane [data-floor-card]", { hasText: `fd-floor-${tag}` }).click();
  const window = page.locator("#floorWindow");
  // Adding a person stands above the people.
  expect(await window.locator(".grpadd").evaluate(el => !!(el.compareDocumentPosition(document.querySelector("#floorWindow .fwlist")) & Node.DOCUMENT_POSITION_FOLLOWING))).toBe(true);
  await window.getByRole("tab", { name: "Settings" }).click();
  await window.getByLabel("Floor name").fill(`fd-named-${tag}`);
  await window.getByRole("button", { name: "Rename" }).click();
  await expect(page.locator("#floorWindowNotice")).toHaveText("Renamed.");
  const card = page.locator("#groupsPane [data-floor-card]", { hasText: `fd-named-${tag}` });
  await expect(card).toHaveCount(1);
  page.on("dialog", dialog => dialog.accept());
  await window.getByRole("button", { name: "Archive" }).click();
  await expect(page.locator("#floorWindowNotice")).toContainText("Archived");
  await expect(card).toContainText("archived");

  // Deleted: the window goes, the tab says so and keeps the focus.
  await window.getByRole("button", { name: "Delete" }).click();
  await expect(window).toBeHidden();
  await expect(page.locator("#groupNotice")).toHaveText(`Floor fd-named-${tag} deleted.`);
  await expect(card).toHaveCount(0);
  await expect(page.locator("#btabGroups")).toBeFocused();
  // Its closed loca still names it: no card on the Overview for that.
  await expect(page.locator("#homeFloors [data-floor-card]", { hasText: `fd-named-${tag}` })).toHaveCount(0);
  await expect(page.locator("#floorPickSelect option", { hasText: `fd-named-${tag}` })).toHaveCount(0);
  // The picker shows every floor again, and a new loca is offered the Ground floor.
  await expect.poll(() => page.evaluate(() => shownFloorPick())).toBe("all");
  expect(await page.evaluate(() => [floorPick(), floorForNewLoca()])).toEqual([floor.id, ""]);
  await page.close();
});
